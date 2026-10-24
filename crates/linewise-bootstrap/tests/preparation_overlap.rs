//! Deterministic bounded overlap. Synthetic async provider, no real network.
use async_trait::async_trait;
use futures::channel::oneshot;
use linewise_app::{
    preparation::{PreparationTranslationRecipe, PrepareCourseRequest},
    App, AppError,
};
use linewise_core::{execution::Material, ports::CheckpointRepo, Subtitle, SubtitleCue};
use linewise_providers::{
    transport::{ProviderExecutionContext, ProviderFailure, RawProvider},
    ProviderError,
};
use linewise_storage::SqliteStores;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex,
};
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario {
    Success,
    TranslationUnknown,
    CleanupMalformed,
    Cancel,
}
struct Call {
    task: String,
    input: serde_json::Value,
    raw: Option<Vec<u8>>,
}
struct Provider {
    scenario: Scenario,
    queue: Arc<dyn linewise_core::ports::ProcessingQueueRepo>,
    release: Mutex<Option<oneshot::Sender<()>>>,
    wait: Mutex<Option<oneshot::Receiver<()>>>,
    drain_release: Mutex<Option<oneshot::Sender<()>>>,
    drain_wait: Mutex<Option<oneshot::Receiver<()>>>,
    translation_started: AtomicBool,
    cleanup_started: AtomicBool,
    translation_returned: AtomicBool,
    cleanup_returned: AtomicBool,
    active: AtomicUsize,
    peak: AtomicUsize,
    calls: Mutex<Vec<Call>>,
    tokens: Mutex<Vec<Arc<AtomicBool>>>,
}
struct Active<'a>(&'a AtomicUsize);
impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
#[async_trait]
impl RawProvider for Provider {
    fn identity(&self) -> &str {
        "bounded-translation-test"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        panic!("cooperative context path required")
    }
    async fn send_detailed_with_context(
        &self,
        task: &str,
        bytes: &[u8],
        context: ProviderExecutionContext,
    ) -> Result<Vec<u8>, ProviderFailure> {
        let current = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(current, Ordering::SeqCst);
        let _active = Active(&self.active);
        self.tokens.lock().unwrap().push(context.cancelled.clone());
        let input: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        let op = input["operation"].as_str().unwrap();
        let first_translation = op == "translate" && input["text"] == "Alpha complete sentence.";
        let second_cleanup =
            op == "rewrite_sentence" && input["sentence"]["raw_text"] == "Beta complete sentence.";
        if first_translation {
            self.translation_started.store(true, Ordering::SeqCst);
            let wait = self.wait.lock().unwrap().take().unwrap();
            wait.await.unwrap();
        }
        if second_cleanup {
            assert!(self.translation_started.load(Ordering::SeqCst));
            self.cleanup_started.store(true, Ordering::SeqCst);
            if self.scenario == Scenario::Cancel {
                context.cancelled.store(true, Ordering::SeqCst);
            }
            if let Some(release) = self.release.lock().unwrap().take() {
                let _ = release.send(());
            }
            if matches!(
                self.scenario,
                Scenario::TranslationUnknown | Scenario::Cancel
            ) {
                let drain = self.drain_wait.lock().unwrap().take().unwrap();
                drain.await.unwrap();
            }
        }
        let raw = if first_translation && self.scenario == Scenario::TranslationUnknown {
            None
        } else if second_cleanup && self.scenario == Scenario::CleanupMalformed {
            Some(b"{not-a-valid-model-response".to_vec())
        } else if op == "translate" {
            Some(serde_json::to_vec(&serde_json::json!({"translation":format!("Translated {}",input["text"].as_str().unwrap())})).unwrap())
        } else {
            let text = input["sentence"]["raw_text"].as_str().unwrap();
            Some(serde_json::to_vec(&serde_json::json!({"schema_version":2,"ops":[{"op":"keep","src_span":{"start":0,"end":text.chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}]})).unwrap())
        };
        self.calls.lock().unwrap().push(Call {
            task: task.into(),
            input,
            raw: raw.clone(),
        });
        if first_translation {
            self.translation_returned.store(true, Ordering::SeqCst)
        }
        if second_cleanup {
            self.cleanup_returned.store(true, Ordering::SeqCst)
        }
        raw.ok_or_else(|| {
            ProviderError::Ambiguous {
                task_ref: task.into(),
            }
            .into()
        })
    }
}
fn fixture(
    scenario: Scenario,
) -> (
    App,
    Arc<Provider>,
    PrepareCourseRequest,
    Arc<dyn CheckpointRepo>,
) {
    let stores = SqliteStores::memory().unwrap();
    let journal = stores.checkpoints.clone();
    let raw = Subtitle {
        lang: "en".into(),
        cues: ["Alpha complete sentence.", "Beta complete sentence."]
            .iter()
            .enumerate()
            .map(|(i, text)| SubtitleCue {
                id: i as u64,
                start_ms: i as u64 * 1000,
                end_ms: i as u64 * 1000 + 900,
                end_estimated: false,
                text: (*text).into(),
                words: vec![],
            })
            .collect(),
    };
    stores
        .materials
        .put(&Material {
            material_id: "bounded".into(),
            source_hash: "source".into(),
            processing_fingerprint: "recipe".into(),
            sentences: linewise_core::segment_cues(&raw.cues, &[vec![0], vec![1]]).unwrap(),
            raw: raw.clone(),
            linear: raw,
        })
        .unwrap();
    let (release, wait) = oneshot::channel();
    let (drain_release, drain_wait) = oneshot::channel();
    let provider = Arc::new(Provider {
        scenario,
        queue: stores.queue.clone(),
        release: Mutex::new(Some(release)),
        wait: Mutex::new(Some(wait)),
        drain_release: Mutex::new(Some(drain_release)),
        drain_wait: Mutex::new(Some(drain_wait)),
        translation_started: AtomicBool::new(false),
        cleanup_started: AtomicBool::new(false),
        translation_returned: AtomicBool::new(false),
        cleanup_returned: AtomicBool::new(false),
        active: AtomicUsize::new(0),
        peak: AtomicUsize::new(0),
        calls: Mutex::new(vec![]),
        tokens: Mutex::new(vec![]),
    });
    let app = App::new(stores, provider.clone());
    (
        app,
        provider,
        PrepareCourseRequest {
            text_batch_recipe: None,
            batch_review: None,
            request_id: "019a0000-0000-7000-8000-000000009980".into(),
            material_id: "bounded".into(),
            target_language: "zh-CN".into(),
        },
        journal,
    )
}
fn run(
    scenario: Scenario,
) -> (
    Result<linewise_app::workspace::CourseView, AppError>,
    Arc<Provider>,
    Arc<dyn CheckpointRepo>,
) {
    let (mut app, provider, request, journal) = fixture(scenario);
    let payload = b"{}".to_vec();
    provider
        .queue
        .enqueue(
            &linewise_core::processing_queue::NewProcessingJob {
                request_id: request.request_id.clone(),
                operation: linewise_core::processing_queue::ProcessingOperation::Prepare,
                payload_hash: linewise_core::cachekey::content_hash(&payload),
                payload,
                service_identity: provider.identity().into(),
                file_envelope: None,
                created_at_ms: 100,
            },
            None,
        )
        .unwrap();
    let worker = provider
        .queue
        .start_worker(
            &linewise_core::processing_queue::ExclusiveWorkerProof::after_acquiring_process_lock(
                "overlap-fixture".into(),
            ),
        )
        .unwrap();
    let job = provider.queue.claim_next(&worker).unwrap().unwrap();
    let guard = app.enter_processing_progress(&job).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _guard = guard;
        let result = futures::executor::block_on(app.prepare_course_with_recipe(
            request,
            Some(PreparationTranslationRecipe::NeighborContextV1),
            100,
        ));
        tx.send(result).unwrap();
    });
    if matches!(scenario, Scenario::TranslationUnknown | Scenario::Cancel) {
        for _ in 0..200 {
            if provider.translation_returned.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(provider.translation_returned.load(Ordering::SeqCst));
        assert!(!provider.cleanup_returned.load(Ordering::SeqCst));
        assert!(matches!(rx.try_recv(),Err(std::sync::mpsc::TryRecvError::Empty)),"parent must wait for the still-live cleanup even after translation failed or cancellation latched");
        provider
            .drain_release
            .lock()
            .unwrap()
            .take()
            .unwrap()
            .send(())
            .unwrap();
    }
    let result = rx.recv_timeout(std::time::Duration::from_secs(5));
    if result.is_err() {
        if let Some(release) = provider.release.lock().unwrap().take() {
            let _ = release.send(());
        }
        let _ = rx.recv_timeout(std::time::Duration::from_secs(2));
    }
    worker.join().unwrap();
    let result = result.expect(
        "first translation and second cleanup must overlap, not wait for each other sequentially",
    );
    assert!(provider.translation_started.load(Ordering::SeqCst));
    assert!(provider.cleanup_started.load(Ordering::SeqCst));
    assert!(provider.translation_returned.load(Ordering::SeqCst));
    assert!(provider.cleanup_returned.load(Ordering::SeqCst));
    assert_eq!(provider.active.load(Ordering::SeqCst), 0);
    assert_eq!(provider.peak.load(Ordering::SeqCst), 2);
    let tokens = provider.tokens.lock().unwrap();
    assert!(tokens.iter().all(|t| Arc::ptr_eq(t, &tokens[0])));
    drop(tokens);
    for call in provider.calls.lock().unwrap().iter() {
        if let Some(raw) = &call.raw {
            assert_eq!(
                journal.raw_response(&call.task).unwrap().as_deref(),
                Some(raw.as_slice())
            );
        }
    }
    let rows = provider
        .queue
        .stage_progress("019a0000-0000-7000-8000-000000009980")
        .unwrap();
    assert!(rows.iter().all(|r| r
        .measurement
        .total
        .is_none_or(|n| r.measurement.completed <= n)));
    if scenario != Scenario::Cancel {
        let cleanup = rows
            .iter()
            .find(|r| {
                r.measurement.stage == linewise_core::course_batches::CourseBatchStage::Cleanup
            })
            .unwrap();
        assert_eq!(cleanup.measurement.completed, 2);
        assert_eq!(cleanup.measurement.total, Some(2));
    }
    (result, provider, journal)
}
#[test]
fn translation_n_and_cleanup_n_plus_one_are_both_started_with_capacity_one_lookahead() {
    let (result, provider, _) = run(Scenario::Success);
    let course = result.unwrap();
    assert!(course.sentences.iter().all(|s| s.translation.is_some()));
    let calls = provider.calls.lock().unwrap();
    let translate = calls
        .iter()
        .filter(|c| c.input["operation"] == "translate")
        .collect::<Vec<_>>();
    assert_eq!(translate.len(), 2);
    assert_eq!(
        translate[0].input["context"]["after"],
        "Beta complete sentence."
    );
    assert_eq!(
        translate[1].input["context"]["before"],
        "Alpha complete sentence."
    );
}
#[test]
fn unknown_translation_still_drains_cleanup_and_retains_its_original_response() {
    let (result, _, _) = run(Scenario::TranslationUnknown);
    let course = result.unwrap();
    assert!(course.sentences[0].translation.is_none());
    assert!(course.sentences[1].translation.is_some());
}
#[test]
fn malformed_cleanup_still_drains_translation_and_keeps_both_wire_responses() {
    let (result, _, _) = run(Scenario::CleanupMalformed);
    let course = result.unwrap();
    assert!(course.sentences[0].translation.is_some());
    assert!(course.sentences[1].translation.is_some());
    assert!(course.sentences[1].fallback_reason.is_some());
}
#[test]
fn cancellation_uses_one_real_token_and_waits_for_both_returns_before_error() {
    let (result, provider, _) = run(Scenario::Cancel);
    assert!(matches!(result, Err(AppError::Cancelled)));
    assert_eq!(provider.calls.lock().unwrap().len(), 3);
}
