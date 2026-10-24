use async_trait::async_trait;
use linewise_app::preparation::PrepareCourseRequest;
use linewise_bootstrap::{assemble, WiringSpec};
use linewise_core::{
    cachekey::content_hash,
    dispatch_audit::DispatchAuditEvent,
    execution::Material,
    ports::{CheckpointRepo, MaterialRepo},
    Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
enum Reply {
    Json(serde_json::Value),
    Malformed(Vec<u8>),
    Unknown,
}
struct Sent {
    operation: String,
    task_id: String,
    raw: Option<Vec<u8>>,
}
struct Recorded {
    responses: BTreeMap<String, Reply>,
    sent: Mutex<Vec<Sent>>,
    calls: AtomicUsize,
}
#[async_trait]
impl RawProvider for Recorded {
    fn identity(&self) -> &str {
        "recorded-chat-test"
    }
    async fn send(&self, task: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let request: serde_json::Value = serde_json::from_slice(request).unwrap();
        let operation = request["operation"].as_str().unwrap();
        let reply = self
            .responses
            .get(operation)
            .expect("unconfigured operation must not be sent");
        let raw = match reply {
            Reply::Json(value) => {
                Some(serde_json::to_vec(&serde_json::json!({"wire":value})).unwrap())
            }
            Reply::Malformed(bytes) => Some(bytes.clone()),
            Reply::Unknown => None,
        };
        self.sent.lock().unwrap().push(Sent {
            operation: operation.into(),
            task_id: task.into(),
            raw: raw.clone(),
        });
        raw.ok_or_else(|| ProviderError::Ambiguous {
            task_ref: task.into(),
        })
    }
    fn decode_response(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
        let v: serde_json::Value = serde_json::from_slice(raw).map_err(|e| e.to_string())?;
        Ok(serde_json::to_vec(&v["wire"]).unwrap())
    }
}
#[test]
fn semantic_guard_and_translation_share_recorded_driver_and_survive_replay() {
    futures::executor::block_on(async {
        for pass in [true, false] {
            let stores = SqliteStores::memory().unwrap();
            let raw = Subtitle {
                lang: "en".into(),
                cues: vec![SubtitleCue {
                    id: 1,
                    start_ms: 0,
                    end_ms: 2000,
                    end_estimated: false,
                    text: "um we can go home now".into(),
                    words: reliable_words("um we can go home now"),
                }],
            };
            stores
                .materials
                .put(&Material {
                    material_id: "c".into(),
                    source_hash: "s".into(),
                    processing_fingerprint: "p".into(),
                    sentences: linewise_core::segment_cues(&raw.cues, &[vec![0]]).unwrap(),
                    raw: raw.clone(),
                    linear: raw,
                })
                .unwrap();
            let original = "um we can go home now";
            let script = serde_json::json!({"schema_version":2,"ops":[{"op":"delete","src_span":{"start":0,"end":3},"new_text":null,"ts":null,"grounded":null,"reason":"filler"},{"op":"keep","src_span":{"start":3,"end":original.chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}]});
            let provider = Arc::new(Recorded {
                responses: BTreeMap::from([
                    ("rewrite_sentence".into(), Reply::Json(script)),
                    (
                        "verify_equivalence".into(),
                        Reply::Json(if pass {
                            serde_json::json!({"verdict":"pass"})
                        } else {
                            serde_json::json!({"verdict":"mismatch","locations":["meaning"]})
                        }),
                    ),
                    (
                        "translate".into(),
                        Reply::Json(serde_json::json!({"translation":"我们现在可以回家"})),
                    ),
                ]),
                sent: Mutex::new(vec![]),
                calls: AtomicUsize::new(0),
            });
            let mut app = assemble(WiringSpec {
                stores,
                provider: provider.clone(),
            });
            let request = PrepareCourseRequest {
                text_batch_recipe: None,
                batch_review: None,
                request_id: "019a0000-0000-7000-8000-000000000010".into(),
                material_id: "c".into(),
                target_language: "zh".into(),
            };
            let result = app.prepare_course(request.clone(), 100).await.unwrap();
            assert_eq!(result.sentences[0].raw_text, original);
            assert_eq!(
                result.sentences[0].clean_text,
                if pass { "we can go home now" } else { original }
            );
            assert_eq!(
                result.sentences[0].translation.as_deref(),
                Some("我们现在可以回家")
            );
            app.prepare_course(request, 101).await.unwrap();
            assert_eq!(provider.calls.load(Ordering::SeqCst), 3);
            assert_eq!(
                operations(&provider),
                ["rewrite_sentence", "verify_equivalence", "translate"]
            );
            let scored = app
                .submit_dictation(linewise_app::workspace::DictationRequest {
                    request_id: "019a0000-0000-7000-8000-000000000011".into(),
                    material_id: "c".into(),
                    sentence_id: result.sentences[0].sentence_id.clone(),
                    input: original.into(),
                    composition_active: false,
                    now_ms: 102,
                })
                .unwrap();
            assert!(
                matches!(scored,linewise_core::scoring::ScoreOutcome::Scored(s) if !s.has_wrong() && !s.needs_review())
            );
        }
    });
}

#[test]
fn production_preparation_rejects_literal_edits_before_semantic_dispatch() {
    futures::executor::block_on(async {
        for (literal, symbol) in [
            ("https://example.org/path", '/'),
            ("x + y = z", '+'),
            ("sin(θ)", 'θ'),
            ("\\[\\frac{a}{b}\\]", '{'),
        ] {
            let stores = SqliteStores::memory().unwrap();
            let original = format!("we carefully keep {literal} intact while ordinary words around it can still be cleaned today");
            let raw = Subtitle {
                lang: "en".into(),
                cues: vec![SubtitleCue {
                    id: 1,
                    start_ms: 0,
                    end_ms: 3000,
                    end_estimated: false,
                    text: original.clone(),
                    words: vec![],
                }],
            };
            stores
                .materials
                .put(&Material {
                    material_id: "literal".into(),
                    source_hash: "s".into(),
                    processing_fingerprint: "p".into(),
                    sentences: linewise_core::segment_cues(&raw.cues, &[vec![0]]).unwrap(),
                    raw: raw.clone(),
                    linear: raw,
                })
                .unwrap();
            let begin = original.chars().position(|c| c == symbol).unwrap();
            let mut ops = vec![];
            if begin > 0 {
                ops.push(serde_json::json!({"op":"keep","src_span":{"start":0,"end":begin},"new_text":null,"ts":null,"grounded":null,"reason":null}));
            }
            ops.push(serde_json::json!({"op":"substitute","src_span":{"start":begin,"end":begin+1},"new_text":"Q","ts":null,"grounded":null,"reason":"asr_error"}));
            ops.push(serde_json::json!({"op":"keep","src_span":{"start":begin+1,"end":original.chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}));
            let provider = Arc::new(Recorded {
                responses: BTreeMap::from([
                    (
                        "rewrite_sentence".into(),
                        Reply::Json(serde_json::json!({"schema_version":2,"ops":ops})),
                    ),
                    (
                        "translate".into(),
                        Reply::Json(serde_json::json!({"translation":"原句译文"})),
                    ),
                ]),
                sent: Mutex::new(vec![]),
                calls: AtomicUsize::new(0),
            });
            let mut app = assemble(WiringSpec {
                stores,
                provider: provider.clone(),
            });
            let request = PrepareCourseRequest {
                text_batch_recipe: None,
                batch_review: None,
                request_id: "019a0000-0000-7000-8000-000000000060".into(),
                material_id: "literal".into(),
                target_language: "zh".into(),
            };
            let view = app.prepare_course(request.clone(), 100).await.unwrap();
            assert_eq!(view.sentences[0].clean_text, original);
            assert!(view.sentences[0]
                .fallback_reason
                .as_deref()
                .is_some_and(|reason| reason.contains("允许范围")));
            assert_eq!(provider.calls.load(Ordering::SeqCst),2,"only rewrite and translation; a rule failure must never call semantic verification");
            assert_eq!(operations(&provider), ["rewrite_sentence", "translate"]);
            app.prepare_course(request, 101).await.unwrap();
            assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
        }
    });
}

const ORIGINAL: &str = "um we can go home now";
fn reliable_words(text: &str) -> Vec<WordSpan> {
    text.split_whitespace()
        .enumerate()
        .map(|(i, word)| WordSpan {
            text: word.into(),
            start_ms: 50 + i as u64 * 300,
            end_ms: 350 + i as u64 * 300,
            confidence: None,
        })
        .collect()
}
fn operations(provider: &Recorded) -> Vec<String> {
    provider
        .sent
        .lock()
        .unwrap()
        .iter()
        .map(|call| call.operation.clone())
        .collect()
}
fn deletion() -> serde_json::Value {
    serde_json::json!({"schema_version":2,"ops":[
        {"op":"delete","src_span":{"start":0,"end":3},"new_text":null,"ts":null,"grounded":null,"reason":"filler"},
        {"op":"keep","src_span":{"start":3,"end":ORIGINAL.chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}
    ]})
}
fn request() -> PrepareCourseRequest {
    PrepareCourseRequest {
        text_batch_recipe: None,
        batch_review: None,
        request_id: "019a0000-0000-7000-8000-000000000070".into(),
        material_id: "c".into(),
        target_language: "zh".into(),
    }
}
struct Fixture {
    app: linewise_app::App,
    provider: Arc<Recorded>,
    journal: Arc<dyn CheckpointRepo>,
    materials: Arc<dyn MaterialRepo>,
}
fn fixture(rewrite: Reply, verify: Reply, words: bool) -> Fixture {
    let stores = SqliteStores::memory().unwrap();
    let raw = Subtitle {
        lang: "en".into(),
        cues: vec![SubtitleCue {
            id: 0,
            start_ms: 0,
            end_ms: 2000,
            end_estimated: false,
            text: ORIGINAL.into(),
            words: if words {
                reliable_words(ORIGINAL)
            } else {
                vec![]
            },
        }],
    };
    stores
        .materials
        .put(&Material {
            material_id: "c".into(),
            source_hash: "s".into(),
            processing_fingerprint: "p".into(),
            sentences: linewise_core::segment_cues(&raw.cues, &[vec![0]]).unwrap(),
            raw: raw.clone(),
            linear: raw,
        })
        .unwrap();
    let journal = stores.checkpoints.clone();
    let materials = stores.materials.clone();
    let provider = Arc::new(Recorded {
        responses: BTreeMap::from([
            ("rewrite_sentence".into(), rewrite),
            ("verify_equivalence".into(), verify),
            (
                "translate".into(),
                Reply::Json(serde_json::json!({"translation":"原句译文"})),
            ),
        ]),
        sent: Mutex::new(vec![]),
        calls: AtomicUsize::new(0),
    });
    Fixture {
        app: assemble(WiringSpec {
            stores,
            provider: provider.clone(),
        }),
        provider,
        journal,
        materials,
    }
}
fn assert_original_audit(provider: &Recorded, journal: &dyn CheckpointRepo) {
    for call in provider.sent.lock().unwrap().iter() {
        let checkpoint = journal.latest(&call.task_id).unwrap().unwrap();
        let audit = journal.dispatch_audit(&call.task_id).unwrap();
        assert_eq!(audit.len(), 2);
        assert!(audit.iter().all(|entry| entry.attempt == 1));
        assert_eq!(audit[0].event, DispatchAuditEvent::Intent);
        match &call.raw {
            Some(bytes) => {
                assert_eq!(
                    journal.raw_response(&call.task_id).unwrap().as_ref(),
                    Some(bytes)
                );
                let hash = content_hash(bytes);
                assert_eq!(checkpoint.response_hash.as_deref(), Some(hash.as_str()));
                assert_eq!(
                    audit[1].event,
                    DispatchAuditEvent::ResponsePersisted {
                        response_hash: hash
                    }
                );
            }
            None => {
                assert!(journal.raw_response(&call.task_id).unwrap().is_none());
                assert_eq!(audit[1].event, DispatchAuditEvent::Ambiguous);
                assert_eq!(checkpoint.step, linewise_core::DispatchStep::Sent);
            }
        }
    }
}
async fn rejects_then_replays(rewrite: Reply, verify: Reply, words: bool, expected: &[&str]) {
    let Fixture {
        mut app,
        provider,
        journal,
        materials,
    } = fixture(rewrite, verify, words);
    let original = serde_json::to_vec(&materials.get("c").unwrap()).unwrap();
    let view = app.prepare_course(request(), 100).await.unwrap();
    assert_eq!(view.sentences[0].raw_text, ORIGINAL);
    assert_eq!(view.sentences[0].clean_text, ORIGINAL);
    assert_eq!(view.sentences[0].translation.as_deref(), Some("原句译文"));
    assert!(view.sentences[0].fallback_reason.is_some());
    assert!(app.audio_plan("c").unwrap().spans.is_empty());
    assert_eq!(operations(&provider), expected);
    assert_original_audit(&provider, &*journal);
    let snapshot = serde_json::to_vec(&view).unwrap();
    assert_eq!(
        serde_json::to_vec(&app.prepare_course(request(), 101).await.unwrap()).unwrap(),
        snapshot
    );
    assert_eq!(
        operations(&provider),
        expected,
        "completed UUID must not resend an unknown optional verification"
    );
    assert_original_audit(&provider, &*journal);
    assert_eq!(
        serde_json::to_vec(&materials.get("c").unwrap()).unwrap(),
        original,
        "candidate rejection must not rewrite raw material or words"
    );
}

#[test]
fn actual_invalid_strip_reason_combinations_retain_source_translation_and_raw_on_replay() {
    futures::executor::block_on(async {
        for reason in ["filler", "self_correction"] {
            let mut script = deletion();
            script["ops"][0]["op"] = serde_json::json!("strip");
            script["ops"][0]["reason"] = serde_json::json!(reason);
            rejects_then_replays(
                Reply::Json(script),
                Reply::Unknown,
                true,
                &["rewrite_sentence", "translate"],
            )
            .await;
        }
    });
}

#[test]
fn malformed_candidate_envelope_or_schema_is_raw_first_reading_fallback_not_a_resend() {
    futures::executor::block_on(async {
        for reply in [
            Reply::Malformed(b"{malformed saved response".to_vec()),
            Reply::Json(serde_json::json!({"schema_version":2,"ops":"not-an-operation-array"})),
        ] {
            rejects_then_replays(
                reply,
                Reply::Unknown,
                true,
                &["rewrite_sentence", "translate"],
            )
            .await;
        }
    });
}

#[test]
fn legitimate_word_grounded_filler_still_requires_successful_independent_verification() {
    futures::executor::block_on(async {
        for verify in [
            Reply::Json(serde_json::json!({"verdict":"mismatch","locations":["meaning"]})),
            Reply::Unknown,
            Reply::Malformed(b"incomplete verification envelope".to_vec()),
        ] {
            rejects_then_replays(
                Reply::Json(deletion()),
                verify,
                true,
                &["rewrite_sentence", "verify_equivalence", "translate"],
            )
            .await;
        }
    });
}

#[test]
fn deletion_without_word_evidence_cannot_diverge_clean_text_from_original_sound() {
    futures::executor::block_on(rejects_then_replays(
        Reply::Json(deletion()),
        Reply::Unknown,
        false,
        &["rewrite_sentence", "translate"],
    ));
}

#[test]
fn unchanged_candidate_skips_edit_verification_but_original_group_coverage_stays_strict() {
    futures::executor::block_on(async {
        let no_op = serde_json::json!({"schema_version":2,"ops":[{"op":"keep","src_span":{"start":0,"end":ORIGINAL.chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}]});
        let Fixture {
            mut app,
            provider,
            journal,
            ..
        } = fixture(Reply::Json(no_op), Reply::Unknown, false);
        let view = app.prepare_course(request(), 100).await.unwrap();
        assert_eq!(view.sentences[0].clean_text, ORIGINAL);
        assert!(view.sentences[0].fallback_reason.is_none());
        assert_eq!(operations(&provider), ["rewrite_sentence", "translate"]);
        app.prepare_course(request(), 101).await.unwrap();
        assert_eq!(operations(&provider), ["rewrite_sentence", "translate"]);
        assert_original_audit(&provider, &*journal);

        let stores = SqliteStores::memory().unwrap();
        let journal = stores.checkpoints.clone();
        let materials = stores.materials.clone();
        let provider = Arc::new(Recorded {
            responses: BTreeMap::from([(
                "group_fragments".into(),
                Reply::Json(serde_json::json!({"groups":[[0,0]]})),
            )]),
            sent: Mutex::new(vec![]),
            calls: AtomicUsize::new(0),
        });
        let mut app = assemble(WiringSpec {
            stores,
            provider: provider.clone(),
        });
        let input = linewise_app::contract::ProcessSubtitleRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000071".into(),
            source: b"1\n00:00:00,000 --> 00:00:02,000\nwe keep the source\n".to_vec(),
            format: linewise_core::SubtitleFormat::Srt,
            language: "en".into(),
            media_duration_ms: None,
        };
        assert!(app.process_subtitle(input.clone(), 100).await.is_err());
        assert!(app.process_subtitle(input, 101).await.is_err());
        assert!(materials.list().unwrap().is_empty());
        assert_eq!(operations(&provider), ["group_fragments"]);
        assert_original_audit(&provider, &*journal);
    });
}
