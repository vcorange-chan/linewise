//! Batch review fixtures use private SQLite and a synthetic recorded service.
use async_trait::async_trait;
use linewise_app::{
    preparation::{
        BatchReviewMode, BatchReviewSpec, BatchReviewThinkingRecipe, CoursePreparationSpec,
        PreparationTranslationRecipe,
    },
    App, AppError,
};
use linewise_core::{
    cachekey::content_hash,
    execution::{Material, MaterialReviewSnapshot, SentenceChoice},
    Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use std::sync::{Arc, Mutex};
#[derive(Clone, Copy)]
enum Reply {
    Good,
    Http,
    Json,
    Duplicate,
    UnknownId,
    Unknown,
    MissingMatchingTranslation,
    NoChange,
    Cancel,
    RawTranslationUnknown,
}
struct Service {
    reply: Reply,
    seen: Mutex<Vec<serde_json::Value>>,
    cancel: Mutex<Option<linewise_app::cancellation::CancellationToken>>,
}
fn keep(raw: &str) -> serde_json::Value {
    serde_json::json!({"schema_version":2,"ops":[{"op":"keep","src_span":{"start":0,"end":raw.chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}]})
}
#[async_trait]
impl RawProvider for Service {
    fn identity(&self) -> &str {
        "batch-review-fixture"
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let input: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        self.seen.lock().unwrap().push(input.clone());
        let value = match input["operation"].as_str().unwrap() {
            "rewrite_sentence" => {
                let raw = input["sentence"]["raw_text"].as_str().unwrap();
                if raw.starts_with("um ") {
                    serde_json::json!({"schema_version":2,"ops":[{"op":"delete","src_span":{"start":0,"end":3},"new_text":null,"ts":null,"grounded":null,"reason":"filler"},{"op":"keep","src_span":{"start":3,"end":raw.chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}]})
                } else {
                    keep(raw)
                }
            }
            "verify_equivalence" => serde_json::json!({"verdict":"pass"}),
            "translate" => {
                if matches!(self.reply, Reply::RawTranslationUnknown)
                    && input["text"].as_str().unwrap().starts_with("um ")
                {
                    return Err(ProviderError::Ambiguous {
                        task_ref: task.into(),
                    });
                }
                serde_json::json!({"translation":"draft translation"})
            }
            "review_batch" => {
                assert_eq!(input["review_recipe"], "batch_review_v1");
                assert_eq!(input["thinking_recipe"], "enabled_v1");
                assert!(input["scope_hash"].as_str().unwrap().len() == 64);
                assert!(!input["items"][0]["words"].as_array().unwrap().is_empty());
                let id = &input["items"][0]["sentence_id"];
                let raw = input["items"][0]["raw_text"].as_str().unwrap();
                match self.reply {
                    Reply::Http => {
                        return Err(ProviderError::RejectedPermanent {
                            code: 400,
                            detail: "synthetic reviewer rejected".into(),
                        })
                    }
                    Reply::Json => return Ok(b"not-json".to_vec()),
                    Reply::Unknown => {
                        return Err(ProviderError::Ambiguous {
                            task_ref: task.into(),
                        })
                    }
                    Reply::Duplicate => {
                        serde_json::json!({"schema_version":1,"corrections":[{"sentence_id":id,"translation":"bad duplicate candidate"},{"sentence_id":id,"translation":"other"}]})
                    }
                    Reply::UnknownId => {
                        serde_json::json!({"schema_version":1,"corrections":[{"sentence_id":"not-in-this-batch","translation":"unrelated correction"}]})
                    }
                    Reply::MissingMatchingTranslation => {
                        serde_json::json!({"schema_version":1,"corrections":[{"sentence_id":id,"script":keep(raw)}]})
                    }
                    Reply::NoChange => serde_json::json!({"schema_version":1,"corrections":[]}),
                    Reply::Good | Reply::Cancel | Reply::RawTranslationUnknown => {
                        if matches!(self.reply, Reply::Cancel) {
                            self.cancel.lock().unwrap().as_ref().unwrap().cancel();
                        }
                        serde_json::json!({"schema_version":1,"corrections":[{"sentence_id":id,"script":keep(raw),"translation":"reviewed faithful translation"}]})
                    }
                }
            }
            op => panic!("unexpected operation {op}"),
        };
        Ok(serde_json::to_vec(&value).unwrap())
    }
}
type Fixture = (
    App,
    Arc<Service>,
    MaterialReviewSnapshot,
    Arc<dyn linewise_core::ports::MaterialRepo>,
    Arc<dyn linewise_core::ports::CheckpointRepo>,
);
fn fixture(reply: Reply) -> Fixture {
    let stores = linewise_storage::SqliteStores::memory().unwrap();
    let raw = Subtitle {
        lang: "en".into(),
        cues: ["um we can go home now", "Second complete statement."]
            .iter()
            .enumerate()
            .map(|(i, text)| SubtitleCue {
                id: i as u64,
                start_ms: i as u64 * 3000,
                end_ms: i as u64 * 3000 + 2900,
                end_estimated: false,
                text: (*text).into(),
                words: text
                    .split_whitespace()
                    .enumerate()
                    .map(|(j, w)| WordSpan {
                        text: w.into(),
                        start_ms: i as u64 * 3000 + 100 + j as u64 * 400,
                        end_ms: i as u64 * 3000 + 400 + j as u64 * 400,
                        confidence: None,
                    })
                    .collect(),
            })
            .collect(),
    };
    let material = Material {
        material_id: "unpublished-review".into(),
        source_hash: content_hash(b"raw PCM"),
        processing_fingerprint: "recipe".into(),
        sentences: linewise_core::segment_cues(&raw.cues, &[vec![0], vec![1]]).unwrap(),
        raw: raw.clone(),
        linear: raw,
    };
    let expected = MaterialReviewSnapshot {
        choices: material
            .sentence_ids()
            .into_iter()
            .map(|sentence_id| SentenceChoice {
                playback_bounds: None,
                sentence_id,
                restored: false,
                adopted_ungrounded: false,
            })
            .collect(),
        analyses: vec![None, None],
        material,
    };
    let service = Arc::new(Service {
        reply,
        seen: Mutex::new(vec![]),
        cancel: Mutex::new(None),
    });
    let materials = stores.materials.clone();
    let journal = stores.checkpoints.clone();
    let app = App::new(stores, service.clone());
    *service.cancel.lock().unwrap() = Some(app.cancellation_token());
    (app, service, expected, materials, journal)
}
fn spec(mode: Option<BatchReviewMode>, target: &str) -> CoursePreparationSpec {
    CoursePreparationSpec {
        text_batch_recipe: None,
        target_language: target.into(),
        translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        batch_review: mode.map(|mode| BatchReviewSpec {
            mode,
            thinking_recipe: (mode == BatchReviewMode::Configured)
                .then_some(BatchReviewThinkingRecipe::EnabledV1),
        }),
    }
}
fn calls(service: &Service, op: &str) -> usize {
    service
        .seen
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r["operation"] == op)
        .count()
}
#[test]
fn legacy_none_and_new_disabled_keep_distinct_verification_policy() {
    for mode in [None, Some(BatchReviewMode::Disabled)] {
        let (mut app, service, expected, materials, _) = fixture(Reply::Good);
        let result = futures::executor::block_on(
            app.prepare_unpublished_batch(expected.clone(), &spec(mode, "zh")),
        )
        .unwrap();
        assert_eq!(
            calls(&service, "verify_equivalence"),
            if mode.is_none() { 1 } else { 0 }
        );
        assert_eq!(calls(&service, "review_batch"), 0);
        assert_eq!(result.course.sentences[0].clean_text, "we can go home now");
        assert!(materials
            .get(&expected.material.material_id)
            .unwrap()
            .is_none());
    }
}
#[test]
fn reviewer_valid_result_wins_without_changing_source_or_live_course_and_raw_replays() {
    let (mut app, service, expected, materials, _) = fixture(Reply::Good);
    let frozen = serde_json::to_vec(&expected).unwrap();
    let recipe = spec(Some(BatchReviewMode::Configured), "zh");
    let result =
        futures::executor::block_on(app.prepare_unpublished_batch(expected.clone(), &recipe))
            .unwrap();
    assert_eq!(calls(&service, "verify_equivalence"), 0);
    assert_eq!(calls(&service, "review_batch"), 1);
    assert_eq!(
        result.course.sentences[0].clean_text,
        expected.material.sentences[0].raw_text
    );
    assert_eq!(
        result.course.sentences[0].translation.as_deref(),
        Some("reviewed faithful translation")
    );
    assert_eq!(
        result.analyses[0].translation_source_hash,
        Some(content_hash(
            expected.material.sentences[0].raw_text.as_bytes()
        ))
    );
    assert!(result.mute_spans.spans.is_empty());
    assert_eq!(serde_json::to_vec(&expected).unwrap(), frozen);
    assert!(materials
        .get(&expected.material.material_id)
        .unwrap()
        .is_none());
    let count = service.seen.lock().unwrap().len();
    futures::executor::block_on(app.prepare_unpublished_batch(expected, &recipe)).unwrap();
    assert_eq!(service.seen.lock().unwrap().len(), count);
}
#[test]
fn failed_or_invalid_review_keeps_current_cleaned_draft_translation_and_durable_evidence() {
    for reply in [
        Reply::Http,
        Reply::Json,
        Reply::Duplicate,
        Reply::UnknownId,
        Reply::Unknown,
        Reply::MissingMatchingTranslation,
    ] {
        let (mut app, service, expected, materials, journal) = fixture(reply);
        let recipe = spec(Some(BatchReviewMode::Configured), "zh");
        let result =
            futures::executor::block_on(app.prepare_unpublished_batch(expected.clone(), &recipe))
                .unwrap();
        assert_eq!(result.course.sentences[0].clean_text, "we can go home now");
        assert_eq!(
            result.course.sentences[0].translation.as_deref(),
            Some("draft translation")
        );
        assert!(result.course.sentences[0]
            .fallback_reason
            .as_deref()
            .unwrap()
            .contains("批次核对未完成"));
        assert!(!result.mute_spans.spans.is_empty());
        assert!(materials
            .get(&expected.material.material_id)
            .unwrap()
            .is_none());
        let input = service
            .seen
            .lock()
            .unwrap()
            .iter()
            .find(|v| v["operation"] == "review_batch")
            .unwrap()
            .clone();
        let task = content_hash(
            format!(
                "{}:{}",
                service.identity(),
                content_hash(&serde_json::to_vec(&input).unwrap())
            )
            .as_bytes(),
        );
        let raw = journal.raw_response(&task).unwrap();
        if matches!(reply, Reply::Http | Reply::Unknown) {
            assert!(raw.is_none());
        } else {
            assert!(raw.is_some());
        }
        let count = service.seen.lock().unwrap().len();
        futures::executor::block_on(app.prepare_unpublished_batch(expected, &recipe)).unwrap();
        assert_eq!(service.seen.lock().unwrap().len(), count);
        assert_eq!(journal.raw_response(&task).unwrap(), raw);
    }
}
#[test]
fn source_only_batch_review_does_not_generate_translation_and_cancel_keeps_review_raw() {
    for reply in [Reply::NoChange, Reply::Good] {
        let (mut app, service, expected, _, _) = fixture(reply);
        let result = futures::executor::block_on(
            app.prepare_unpublished_batch(expected, &spec(Some(BatchReviewMode::Configured), "")),
        )
        .unwrap();
        assert_eq!(calls(&service, "translate"), 0);
        assert_eq!(calls(&service, "review_batch"), 1);
        assert!(result
            .analyses
            .iter()
            .all(|a| a.translation.is_empty() && a.translation_source_hash.is_none()));
    }
    let (mut app, service, expected, materials, journal) = fixture(Reply::Cancel);
    assert!(matches!(
        futures::executor::block_on(app.prepare_unpublished_batch(
            expected.clone(),
            &spec(Some(BatchReviewMode::Configured), "zh")
        )),
        Err(AppError::Cancelled)
    ));
    let input = service
        .seen
        .lock()
        .unwrap()
        .iter()
        .find(|v| v["operation"] == "review_batch")
        .unwrap()
        .clone();
    let task = content_hash(
        format!(
            "{}:{}",
            service.identity(),
            content_hash(&serde_json::to_vec(&input).unwrap())
        )
        .as_bytes(),
    );
    assert!(journal.raw_response(&task).unwrap().is_some());
    assert!(materials
        .get(&expected.material.material_id)
        .unwrap()
        .is_none());
}

#[test]
fn optional_media_fallback_translates_actual_raw_once_and_keeps_candidate_unchanged() {
    futures::executor::block_on(async {
        let (mut app, service, expected, materials, _) = fixture(Reply::NoChange);
        let candidate = app
            .prepare_unpublished_batch(
                expected.clone(),
                &spec(Some(BatchReviewMode::Disabled), "zh"),
            )
            .await
            .unwrap();
        let draft = candidate.analyses.clone();
        let before = calls(&service, "translate");
        let fallback = app
            .prepare_candidate_media_fallback(
                &candidate,
                linewise_app::preparation::PreparedFallbackBasis::Original,
                "zh",
                "render unavailable",
            )
            .await
            .unwrap();
        assert_eq!(
            fallback.course.sentences[0].clean_text,
            expected.material.sentences[0].raw_text
        );
        assert_eq!(
            fallback.analyses[0].translation_source_hash,
            Some(content_hash(
                expected.material.sentences[0].raw_text.as_bytes()
            ))
        );
        assert_eq!(calls(&service, "translate"), before + 1);
        assert_eq!(candidate.analyses, draft);
        app.prepare_candidate_media_fallback(
            &candidate,
            linewise_app::preparation::PreparedFallbackBasis::Original,
            "zh",
            "render unavailable",
        )
        .await
        .unwrap();
        assert_eq!(calls(&service, "translate"), before + 1);
        assert!(materials
            .get(&expected.material.material_id)
            .unwrap()
            .is_none());
    });
}
#[test]
fn optional_media_unknown_raw_translation_is_not_retried_or_retagged() {
    futures::executor::block_on(async {
        let (mut app, service, expected, _, _) = fixture(Reply::RawTranslationUnknown);
        let candidate = app
            .prepare_unpublished_batch(expected, &spec(Some(BatchReviewMode::Disabled), "zh"))
            .await
            .unwrap();
        assert!(!candidate.analyses[0].translation.is_empty());
        let fallback = app
            .prepare_candidate_media_fallback(
                &candidate,
                linewise_app::preparation::PreparedFallbackBasis::Original,
                "zh",
                "render unavailable",
            )
            .await
            .unwrap();
        assert!(fallback.analyses[0].translation.is_empty());
        assert!(fallback.analyses[0].translation_source_hash.is_none());
        assert!(fallback.analyses[0]
            .fallback_reason
            .as_deref()
            .unwrap()
            .contains("本句译文未匹配"));
        let count = calls(&service, "translate");
        app.prepare_candidate_media_fallback(
            &candidate,
            linewise_app::preparation::PreparedFallbackBasis::Original,
            "zh",
            "render unavailable",
        )
        .await
        .unwrap();
        assert_eq!(calls(&service, "translate"), count);
    });
}
#[test]
fn stable_published_snapshot_fallback_keeps_matching_clean_translation_without_calls() {
    futures::executor::block_on(async {
        let (mut app, service, expected, _, _) = fixture(Reply::NoChange);
        let mut candidate = app
            .prepare_unpublished_batch(expected, &spec(Some(BatchReviewMode::Disabled), "zh"))
            .await
            .unwrap();
        candidate.expected.analyses = candidate.analyses.iter().cloned().map(Some).collect();
        let clean = candidate.course.sentences[0].clean_text.clone();
        let script = candidate.analyses[0].script.clone();
        let count = calls(&service, "translate");
        let fallback = app
            .prepare_candidate_media_fallback(
                &candidate,
                linewise_app::preparation::PreparedFallbackBasis::PublishedSnapshot,
                "zh",
                "render unavailable",
            )
            .await
            .unwrap();
        assert_eq!(fallback.course.sentences[0].clean_text, clean);
        assert_eq!(fallback.analyses[0].script, script);
        assert_eq!(
            fallback.analyses[0].translation,
            candidate.analyses[0].translation
        );
        assert_eq!(calls(&service, "translate"), count);
    });
}

#[test]
fn successful_review_replaces_stale_review_notice_but_preserves_acoustic_warning() {
    futures::executor::block_on(async {
        let (mut old_app, _, expected, _, _) = fixture(Reply::Http);
        let recipe = spec(Some(BatchReviewMode::Configured), "zh");
        let old = old_app
            .prepare_unpublished_batch(expected.clone(), &recipe)
            .await
            .unwrap();
        assert!(old.analyses[0]
            .fallback_reason
            .as_deref()
            .unwrap()
            .contains("批次核对未完成"));
        let mut restored = expected;
        restored.analyses = old
            .analyses
            .into_iter()
            .map(|mut a| {
                a.fallback_reason = Some(format!(
                    "{}\n句界为粗范围，需试听",
                    a.fallback_reason.unwrap_or_default()
                ));
                Some(a)
            })
            .collect();
        // A newly configured successful reviewer gets its own recorded store.
        let (mut app, service, _, _, _) = fixture(Reply::NoChange);
        let next = app
            .prepare_unpublished_batch(restored, &recipe)
            .await
            .unwrap();
        assert_eq!(calls(&service, "review_batch"), 1);
        let notice = next.analyses[0].fallback_reason.as_deref().unwrap();
        assert!(!notice.contains("批次核对未完成"));
        assert!(notice.contains("句界为粗范围，需试听"));
    });
}
