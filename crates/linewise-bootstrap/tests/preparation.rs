use async_trait::async_trait;
use linewise_app::preparation::PrepareCourseRequest;
use linewise_bootstrap::{assemble, WiringSpec};
use linewise_core::{execution::Material, Subtitle, SubtitleCue};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
struct Recorded {
    responses: Mutex<std::collections::VecDeque<serde_json::Value>>,
    calls: AtomicUsize,
}
#[async_trait]
impl RawProvider for Recorded {
    fn identity(&self) -> &str {
        "recorded-chat-test"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::to_vec(
            &serde_json::json!({"wire":self.responses.lock().unwrap().pop_front().unwrap()}),
        )
        .unwrap())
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
                    words: vec![],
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
                responses: Mutex::new(
                    vec![
                        script,
                        if pass {
                            serde_json::json!({"verdict":"pass"})
                        } else {
                            serde_json::json!({"verdict":"mismatch","locations":["meaning"]})
                        },
                        serde_json::json!({"translation":"我们现在可以回家"}),
                    ]
                    .into(),
                ),
                calls: AtomicUsize::new(0),
            });
            let mut app = assemble(WiringSpec {
                stores,
                provider: provider.clone(),
            });
            let request = PrepareCourseRequest {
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
                responses: Mutex::new(
                    vec![
                        serde_json::json!({"schema_version":2,"ops":ops}),
                        serde_json::json!({"translation":"原句译文"}),
                    ]
                    .into(),
                ),
                calls: AtomicUsize::new(0),
            });
            let mut app = assemble(WiringSpec {
                stores,
                provider: provider.clone(),
            });
            let request = PrepareCourseRequest {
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
            app.prepare_course(request, 101).await.unwrap();
            assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
        }
    });
}
