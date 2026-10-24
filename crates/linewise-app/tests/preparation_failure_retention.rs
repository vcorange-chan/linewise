//! Optional preparation failures never discard a reliable base course.
//! Synthetic provider + private SQLite; no network, models or user data.
use async_trait::async_trait;
use linewise_app::{
    preparation::{CoursePreparationSpec, PreparationTranslationRecipe},
    App, AppError,
};
use linewise_core::{
    cachekey::content_hash,
    dispatch_audit::{DispatchAuditEntry, DispatchAuditEvent},
    execution::{Checkpoint, Material},
    ports::CheckpointRepo,
    DispatchStep, Subtitle, SubtitleCue,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::sync::{Arc, Mutex};
#[derive(Clone, Copy)]
enum Fault {
    Schema,
    Rejected,
    Unknown,
    None,
}
struct Provider {
    fault: Fault,
    calls: Mutex<Vec<String>>,
}
#[async_trait]
impl RawProvider for Provider {
    fn identity(&self) -> &str {
        "optional-preparation-retention"
    }
    async fn send_detailed(
        &self,
        task: &str,
        bytes: &[u8],
    ) -> Result<Vec<u8>, linewise_providers::transport::ProviderFailure> {
        self.send(task, bytes).await.map_err(|error| {
            let details = matches!(error, ProviderError::RejectedPermanent { .. }).then(|| {
                Box::new(linewise_core::processing_queue::ProviderFailureDetails {
                    http_status: Some(401),
                    ws_message_type: None,
                    vendor_code: Some("invalid_api_key".into()),
                    message: "Credential rejected by synthetic service".into(),
                    request_id: Some("synthetic-request".into()),
                })
            });
            linewise_providers::transport::ProviderFailure { error, details }
        })
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let input: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        let op = input["operation"].as_str().unwrap();
        self.calls.lock().unwrap().push(op.into());
        if op == "rewrite_sentence" {
            // This missing ops field exercises a precise safe schema diagnostic.
            return Ok(br#"{"schema_version":2}"#.to_vec());
        }
        assert_eq!(op, "translate");
        if input["text"] == "First complete sentence." {
            match self.fault {
                Fault::Schema => return Ok(br#"{"translation":123}"#.to_vec()),
                Fault::Rejected => {
                    return Err(ProviderError::RejectedPermanent {
                        code: 401,
                        detail: "private API credential must not appear".into(),
                    })
                }
                Fault::Unknown => {
                    return Err(ProviderError::Ambiguous {
                        task_ref: task.into(),
                    })
                }
                Fault::None => {}
            }
        }
        Ok(br#"{"translation":"Synthetic translation"}"#.to_vec())
    }
}
fn fixture(fault: Fault) -> (App, Arc<Provider>, Arc<dyn CheckpointRepo>, Material) {
    let stores = SqliteStores::memory().unwrap();
    let raw = Subtitle {
        lang: "en".into(),
        cues: ["First complete sentence.", "Second complete sentence."]
            .into_iter()
            .enumerate()
            .map(|(i, text)| SubtitleCue {
                id: i as u64,
                start_ms: i as u64 * 2000,
                end_ms: i as u64 * 2000 + 1900,
                end_estimated: false,
                text: text.into(),
                words: vec![],
            })
            .collect(),
    };
    let material = Material {
        material_id: "reliable-course".into(),
        source_hash: content_hash(b"original"),
        processing_fingerprint: "fixture".into(),
        sentences: linewise_core::segment_cues(&raw.cues, &[vec![0], vec![1]]).unwrap(),
        raw: raw.clone(),
        linear: raw,
    };
    stores.materials.put(&material).unwrap();
    let journal = stores.checkpoints.clone();
    let provider = Arc::new(Provider {
        fault,
        calls: Mutex::new(vec![]),
    });
    (
        App::new(stores, provider.clone()),
        provider,
        journal,
        material,
    )
}
fn spec() -> CoursePreparationSpec {
    CoursePreparationSpec {
        text_batch_recipe: None,
        target_language: "zh".into(),
        translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        batch_review: None,
    }
}
#[test]
fn model_schema_rejection_and_unknown_preserve_base_and_other_translations_without_resending() {
    for (fault, detail) in [
        (Fault::Schema, "category=Data"),
        (Fault::Rejected, "状态码 401"),
        (Fault::Unknown, "result_unknown"),
    ] {
        let (mut app, provider, journal, m) = fixture(fault);
        let before = app.course(&m.material_id).unwrap();
        let result =
            futures::executor::block_on(app.prepare_course_candidate(&m.material_id, &spec()))
                .unwrap();
        assert!(result.course.sentences[0].translation.is_none());
        assert!(result.course.sentences[1].translation.is_some());
        let reason = result.course.sentences[0]
            .fallback_reason
            .as_deref()
            .unwrap();
        assert!(reason.contains(detail), "{reason}");
        assert!(!reason.contains("private API credential"));
        if matches!(fault, Fault::Rejected) {
            assert!(reason.contains("invalid_api_key"));
            assert!(reason.contains("Credential rejected by synthetic service"));
            assert!(reason.contains("synthetic-request"));
        }
        assert_eq!(
            result.course.sentences[0].clean_text,
            m.sentences[0].raw_text
        );
        assert!(result.mute_spans.spans.is_empty());
        let original = result
            .original_fallback("处理音轨未完成：已保留原文原声")
            .unwrap();
        assert!(original.course.sentences[0]
            .fallback_reason
            .as_deref()
            .unwrap()
            .contains(detail));
        assert_eq!(
            app.course(&m.material_id).unwrap().sentences[0].translation,
            before.sentences[0].translation
        );
        let count = provider.calls.lock().unwrap().len();
        let replay =
            futures::executor::block_on(app.prepare_course_candidate(&m.material_id, &spec()))
                .unwrap();
        assert!(replay.course.sentences[1].translation.is_some());
        assert_eq!(provider.calls.lock().unwrap().len(), count);
        // At least the malformed cleanup wire is durable, not invented success.
        let request=serde_json::to_vec(&serde_json::json!({"operation":"rewrite_sentence","language":"en","sentence":m.sentences[0]})).unwrap();
        let task =
            content_hash(format!("{}:{}", provider.identity(), content_hash(&request)).as_bytes());
        assert!(journal.raw_response(&task).unwrap().is_some());
    }
}
#[test]
fn legacy_code_only_rejection_falls_back_only_with_matching_durable_task_evidence() {
    for changed_hash in [false, true] {
        let (mut app, provider, journal, m) = fixture(Fault::None);
        let request=serde_json::to_vec(&serde_json::json!({"operation":"rewrite_sentence","language":"en","sentence":m.sentences[0]})).unwrap();
        let task =
            content_hash(format!("{}:{}", provider.identity(), content_hash(&request)).as_bytes());
        let hash = content_hash(if changed_hash {
            b"different input"
        } else {
            &request
        });
        for step in [DispatchStep::Dispatched, DispatchStep::Sent] {
            journal
                .save(&Checkpoint {
                    task_id: task.clone(),
                    request_hash: hash.clone(),
                    step,
                    response_hash: None,
                })
                .unwrap();
        }
        for event in [
            DispatchAuditEvent::Intent,
            DispatchAuditEvent::PermanentRejected {
                code: 403,
                details: None,
            },
        ] {
            journal
                .append_dispatch_audit(&DispatchAuditEntry {
                    task_id: task.clone(),
                    request_hash: hash.clone(),
                    attempt: 1,
                    event,
                })
                .unwrap();
        }
        let trace = journal.trace(&task).unwrap();
        let result =
            futures::executor::block_on(app.prepare_course_candidate(&m.material_id, &spec()));
        if changed_hash {
            assert!(matches!(result, Err(AppError::Invalid(_))));
            assert!(provider.calls.lock().unwrap().is_empty());
        } else {
            let candidate = result.unwrap();
            assert!(candidate.course.sentences[0]
                .fallback_reason
                .as_deref()
                .unwrap()
                .contains("状态码 403"));
            assert!(candidate
                .course
                .sentences
                .iter()
                .all(|s| s.translation.is_some()));
            assert_eq!(
                provider
                    .calls
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|op| op.as_str() == "rewrite_sentence")
                    .count(),
                1
            );
        }
        assert_eq!(journal.trace(&task).unwrap(), trace);
        assert!(journal.raw_response(&task).unwrap().is_none());
    }
}
