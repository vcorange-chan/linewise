//! Two saved reviewer corrections, projected to a test-only identity. No API.
use async_trait::async_trait;
use linewise_app::{
    preparation::{
        BatchReviewMode, BatchReviewSpec, BatchReviewThinkingRecipe, CoursePreparationSpec,
        PreparationTranslationRecipe,
    },
    App,
};
use linewise_core::{
    cachekey::content_hash,
    course_batches::{CourseBatchStage, StageActivity},
    execution::MaterialReviewSnapshot,
    processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
#[derive(Clone, Copy)]
enum Reply {
    RealSubset,
    DuplicateAfterValid,
    UnknownAfterValid,
    BadSchemaAfterValid,
    InvalidSentenceCoverage,
}
struct Replay {
    response: Value,
    reply: Reply,
    fail_processor_mt: bool,
    sends: AtomicUsize,
    reviewed_input: Mutex<Option<Value>>,
}
#[async_trait]
impl RawProvider for Replay {
    fn identity(&self) -> &str {
        "batch-review-partial-recorded-fixture"
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.sends.fetch_add(1, Ordering::SeqCst);
        let request: Value = serde_json::from_slice(bytes).unwrap();
        let response = match request["operation"].as_str().unwrap() {
            "rewrite_sentence" => {
                json!({"schema_version":2,"ops":[{"op":"keep","src_span":{"start":0,"end":request["sentence"]["raw_text"].as_str().unwrap().chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}]})
            }
            "verify_equivalence" => {
                panic!("configured batch review must not verify every sentence twice")
            }
            "translate" if self.fail_processor_mt => {
                return Err(ProviderError::RejectedPermanent {
                    code: 429,
                    detail: "synthetic processor capacity limit".into(),
                })
            }
            "translate" => json!({"translation":"processor baseline translation"}),
            "review_batch" => {
                *self.reviewed_input.lock().unwrap() = Some(request.clone());
                let mut response = self.response.clone();
                match self.reply {
                    Reply::RealSubset => {}
                    Reply::DuplicateAfterValid => {
                        response["corrections"] =
                            json!([response["corrections"][0], response["corrections"][0]]);
                    }
                    Reply::UnknownAfterValid => {
                        response["corrections"][1]["sentence_id"] = json!("unknown-test-identity");
                    }
                    Reply::BadSchemaAfterValid => {
                        response["corrections"][1]["unexpected_field"] = json!(true);
                    }
                    Reply::InvalidSentenceCoverage => {
                        response["corrections"][1]["script"]["ops"] = json!([{"op":"keep","src_span":{"start":0,"end":1},"new_text":null,"ts":null,"grounded":null,"reason":null}]);
                    }
                }
                response
            }
            other => panic!("unexpected operation {other}"),
        };
        Ok(serde_json::to_vec(&response).unwrap())
    }
}
fn data() -> Value {
    serde_json::from_str(include_str!("fixtures/batch_review_real_subset.json")).unwrap()
}
fn spec() -> CoursePreparationSpec {
    CoursePreparationSpec {
        text_batch_recipe: None,
        target_language: "zh".into(),
        translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        batch_review: Some(BatchReviewSpec {
            mode: BatchReviewMode::Configured,
            thinking_recipe: Some(BatchReviewThinkingRecipe::EnabledV1),
        }),
    }
}
fn root() -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!(
        "batch-review-partial-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&p).unwrap();
    p
}
fn make_app(path: &Path, service: Arc<Replay>) -> App {
    App::new(SqliteStores::open(path).unwrap(), service)
}
fn observe(
    app: &App,
) -> (
    linewise_app::processing_progress::ProcessingProgressGuard,
    String,
) {
    let repo = app.processing_queue_repo();
    let payload = b"{}".to_vec();
    let id = "019a0000-0000-7000-8000-000000009922".to_owned();
    repo.enqueue(
        &NewProcessingJob {
            request_id: id.clone(),
            operation: ProcessingOperation::Prepare,
            payload_hash: content_hash(&payload),
            payload,
            service_identity: "batch-review-partial-recorded-fixture".into(),
            file_envelope: None,
            created_at_ms: 100,
        },
        None,
    )
    .unwrap();
    let worker = repo
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "batch-review-test-owner".into(),
        ))
        .unwrap();
    let job = repo.claim_next(&worker).unwrap().unwrap();
    (app.enter_processing_progress(&job).unwrap(), id)
}
#[test]
fn real_subset_keeps_valid_translation_and_rejects_only_bad_sentence_as_one_version() {
    futures::executor::block_on(async {
        for fail_mt in [false, true] {
            let data = data();
            let snapshot: MaterialReviewSnapshot =
                serde_json::from_value(data["snapshot"].clone()).unwrap();
            let service = Arc::new(Replay {
                response: data["response"].clone(),
                reply: Reply::RealSubset,
                fail_processor_mt: fail_mt,
                sends: AtomicUsize::new(0),
                reviewed_input: Mutex::new(None),
            });
            let path = root().join("state.sqlite");
            let mut app = make_app(&path, service.clone());
            let (guard, key) = observe(&app);
            let result = app
                .prepare_unpublished_batch(snapshot.clone(), &spec())
                .await
                .unwrap();
            let good = result
                .analyses
                .iter()
                .find(|a| a.sentence_id == data["good_sentence_id"])
                .unwrap();
            let bad = result
                .analyses
                .iter()
                .find(|a| a.sentence_id == data["rejected_sentence_id"])
                .unwrap();
            assert_eq!(
                good.translation,
                data["response"]["corrections"][0]["translation"]
            );
            assert!(good
                .fallback_reason
                .as_deref()
                .is_none_or(|r| !r.contains("本句核对候选未采用")));
            assert!(good
                .fallback_reason
                .as_deref()
                .is_none_or(|r| !r.contains("本句翻译未完成：")));
            assert!(good
                .fallback_reason
                .as_deref()
                .unwrap()
                .contains("保留原句声音范围提示"));
            let incoming = service.reviewed_input.lock().unwrap().clone().unwrap();
            assert_eq!(
                serde_json::to_value(&bad.script).unwrap(),
                incoming["items"][1]["script"]
            );
            assert_eq!(bad.translation, incoming["items"][1]["translation"]);
            assert_ne!(
                bad.translation,
                data["response"]["corrections"][1]["translation"]
            );
            assert_eq!(
                bad.translation,
                if fail_mt {
                    ""
                } else {
                    "processor baseline translation"
                }
            );
            let warning = bad.fallback_reason.as_deref().unwrap();
            assert!(warning.contains("本句核对候选未采用"));
            assert!(warning.contains(bad.sentence_id.as_str()));
            assert!(warning.contains("保留原句声音范围提示"));
            let row = app
                .processing_queue_repo()
                .stage_progress(&key)
                .unwrap()
                .into_iter()
                .find(|r| r.measurement.stage == CourseBatchStage::Verification)
                .unwrap();
            assert_eq!(row.measurement.status, StageActivity::Failed);
            assert_eq!(row.measurement.completed, 1);
            assert_eq!(row.measurement.total, Some(2));
            let expected = serde_json::to_value(&result.course).unwrap();
            let sends = service.sends.load(Ordering::SeqCst);
            assert!(
                app.material(&snapshot.material.material_id)
                    .unwrap()
                    .is_none(),
                "candidate generation must not change live courses"
            );
            drop(guard);
            drop(app);
            let mut reopened = make_app(&path, service.clone());
            let replay = reopened
                .prepare_unpublished_batch(snapshot, &spec())
                .await
                .unwrap();
            assert_eq!(serde_json::to_value(&replay.course).unwrap(), expected);
            assert_eq!(
                service.sends.load(Ordering::SeqCst),
                sends,
                "cold replay must reuse saved original/cache"
            );
        }
    });
}
#[test]
fn known_sentence_with_invalid_span_coverage_cannot_poison_other_translation() {
    futures::executor::block_on(async {
        let data = data();
        let snapshot: MaterialReviewSnapshot =
            serde_json::from_value(data["snapshot"].clone()).unwrap();
        let service = Arc::new(Replay {
            response: data["response"].clone(),
            reply: Reply::InvalidSentenceCoverage,
            fail_processor_mt: false,
            sends: AtomicUsize::new(0),
            reviewed_input: Mutex::new(None),
        });
        let mut app = make_app(&root().join("state.sqlite"), service);
        let result = app
            .prepare_unpublished_batch(snapshot.clone(), &spec())
            .await
            .unwrap();
        assert_eq!(
            result.analyses[0].translation,
            data["response"]["corrections"][0]["translation"]
        );
        assert!(result.analyses[1]
            .script
            .as_ref()
            .unwrap()
            .ops
            .iter()
            .all(|op| op.op == linewise_core::EditOpKind::Keep));
        assert_eq!(
            result.analyses[1].translation,
            "processor baseline translation"
        );
        assert!(result.analyses[1]
            .fallback_reason
            .as_deref()
            .unwrap()
            .contains("本句核对候选未采用"));
    });
}
#[test]
fn structural_response_failure_discards_even_the_valid_prefix_correction() {
    futures::executor::block_on(async {
        for reply in [
            Reply::DuplicateAfterValid,
            Reply::UnknownAfterValid,
            Reply::BadSchemaAfterValid,
        ] {
            let data = data();
            let snapshot: MaterialReviewSnapshot =
                serde_json::from_value(data["snapshot"].clone()).unwrap();
            let service = Arc::new(Replay {
                response: data["response"].clone(),
                reply,
                fail_processor_mt: false,
                sends: AtomicUsize::new(0),
                reviewed_input: Mutex::new(None),
            });
            let mut app = make_app(&root().join("state.sqlite"), service);
            let result = app
                .prepare_unpublished_batch(snapshot, &spec())
                .await
                .unwrap();
            assert!(result
                .analyses
                .iter()
                .all(|a| a.translation == "processor baseline translation"));
            assert!(result.analyses.iter().all(|a| a
                .fallback_reason
                .as_deref()
                .unwrap()
                .contains("批次核对未完成")));
        }
    });
}
