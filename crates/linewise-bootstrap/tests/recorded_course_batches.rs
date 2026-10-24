#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
use async_trait::async_trait;
use linewise_app::{audio_import::LocalAsrRequest, App};
use linewise_bootstrap::{
    assemble, defaults,
    processing_queue::ProcessingCommand,
    processing_runtime::{ProcessingHandle, ProcessingRuntime},
    speech::{AudioFileRequest, WhisperConfig},
};
use linewise_core::{
    processing_queue::ProcessingJob,
    text_failure_resolution::{TextFailureAction, TextFailureResolutionRequest},
    Subtitle, SubtitleCue, TaskLifecycle,
};
use linewise_media::process::ProcessControl;
use linewise_providers::{transport::RawProvider, ProviderError};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

struct SavedSpeech(AtomicUsize);
#[async_trait]
impl RawProvider for SavedSpeech {
    fn identity(&self) -> &str {
        "recorded-course-speech-v1"
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let request: LocalAsrRequest = serde_json::from_slice(bytes).unwrap();
        let cue = |id, start_ms, end_ms, text: &str| SubtitleCue {
            id,
            start_ms,
            end_ms,
            end_estimated: false,
            text: text.into(),
            words: vec![],
        };
        Ok(serde_json::to_vec(&Subtitle {
            lang: request.language,
            cues: vec![
                cue(0, 0, 1000, "First complete sentence."),
                cue(1, 590000, 591000, "Second complete sentence."),
                cue(2, 599000, 600000, "Unfinished thought"),
                cue(3, 600000, 601000, "continued to completion."),
            ],
        })
        .unwrap())
    }
}
struct FailedText(AtomicUsize);
#[async_trait]
impl RawProvider for FailedText {
    fn identity(&self) -> &str {
        "recorded-course-text-v1"
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let call = self.0.fetch_add(1, Ordering::SeqCst);
        // Initial whole-input grouping fails. After the explicit retry, the
        // first local batch succeeds and a later batch independently fails.
        if call == 0 || call >= 2 {
            return Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            });
        }
        assert_eq!(call, 1, "no text request is allowed after KeepOriginal");
        let input: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        let count = input["cues"].as_array().unwrap().len();
        assert_eq!(
            count, 2,
            "retry must group the first bounded prefix, not the whole transcript"
        );
        Ok(serde_json::to_vec(&serde_json::json!({
            "groups": (0..count).map(|i| vec![i]).collect::<Vec<_>>()
        }))
        .unwrap())
    }
}
struct TestDirectory(PathBuf);
impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn directory() -> TestDirectory {
    let path = std::env::temp_dir().join(format!(
        "linewise-recorded-course-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&path).unwrap();
    TestDirectory(path)
}
fn audio(path: &Path) {
    let frames = 601000u32 * 16;
    let size = frames * 2;
    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(b"RIFF").unwrap();
    file.write_all(&(size + 36).to_le_bytes()).unwrap();
    file.write_all(b"WAVEfmt ").unwrap();
    file.write_all(&16u32.to_le_bytes()).unwrap();
    file.write_all(&1u16.to_le_bytes()).unwrap();
    file.write_all(&1u16.to_le_bytes()).unwrap();
    file.write_all(&16000u32.to_le_bytes()).unwrap();
    file.write_all(&32000u32.to_le_bytes()).unwrap();
    file.write_all(&2u16.to_le_bytes()).unwrap();
    file.write_all(&16u16.to_le_bytes()).unwrap();
    file.write_all(b"data").unwrap();
    file.write_all(&size.to_le_bytes()).unwrap();
    file.set_len(u64::from(size) + 44).unwrap();
    file.sync_all().unwrap();
}
fn app(root: &Path, speech: Arc<SavedSpeech>, text: Arc<FailedText>) -> App {
    let mut app = assemble(defaults::sqlite(root.join("state.sqlite"), text.clone()).unwrap());
    app.replace_services(text, Some(speech));
    app
}
fn wait(handle: &ProcessingHandle, key: &str) -> ProcessingJob {
    let handle = handle.clone();
    let key = key.to_owned();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(futures::executor::block_on(handle.wait(&key)));
    });
    rx.recv_timeout(Duration::from_secs(30))
        .expect("bounded queue wait")
        .unwrap()
}
fn choose(handle: &ProcessingHandle, job: &ProcessingJob, n: u64, action: TextFailureAction) {
    let view = handle
        .text_failure_decision(&job.command.request_id)
        .unwrap()
        .expect("shared choice view");
    let request = TextFailureResolutionRequest {
        control_request_id: format!("019a0000-0000-7000-8000-{n:012}"),
        request_id: job.command.request_id.clone(),
        expected_revision: job.revision,
        failed_task_id: view.failed_task_id,
        action,
        now_ms: 1000 + n as i64,
    };
    let wire = serde_json::json!({"queue_resolve_text_failure":request}).to_string();
    let response = linewise_bootstrap::processing_api::command(handle, &wire)
        .unwrap()
        .unwrap();
    let response: serde_json::Value = serde_json::from_str(&response).unwrap();
    assert_eq!(
        response["record"]["request"]["request_id"],
        job.command.request_id
    );
    assert_eq!(response["job"]["request_id"], job.command.request_id);
    assert!(
        response["job"].get("command").is_none(),
        "public controls do not echo private source payloads"
    );
}
#[test]
fn recorded_asr_retry_publishes_a_prefix_then_local_continue_survives_reopen_without_asr() {
    let root = directory();
    let source = root.0.join("source.wav");
    audio(&source);
    let speech = Arc::new(SavedSpeech(AtomicUsize::new(0)));
    let text = Arc::new(FailedText(AtomicUsize::new(0)));
    let mut runtime = ProcessingRuntime::start(
        app(&root.0, speech.clone(), text.clone()),
        "recorded-initial".into(),
    )
    .unwrap();
    let handle = runtime.handle();
    let command = ProcessingCommand::AudioPcm {
        request: AudioFileRequest {
            sentence_policy: None,
            preparation: None,
            idempotency_key: "019a0000-0000-7000-8000-000000009501".into(),
            pcm_path: source,
            language: "en".into(),
        },
        config: WhisperConfig {
            executable: "".into(),
            ffmpeg: "".into(),
            ffprobe_path: None,
            model_dir: "".into(),
            model: "".into(),
            job_root: root.0.join("speech"),
            runtime: None,
            offline_alignment: None,
        },
    };
    let job = handle
        .enqueue(command.clone(), 100, &ProcessControl::default())
        .unwrap();
    let failed = wait(&handle, &job.command.request_id);
    assert!(
        matches!(
            failed.state,
            TaskLifecycle::NeedsManual | TaskLifecycle::AwaitingRetry
        ),
        "initial failure: {failed:?}"
    );
    assert_eq!(speech.0.load(Ordering::SeqCst), 1);
    assert_eq!(text.0.load(Ordering::SeqCst), 1);
    let decision = handle
        .text_failure_decision(&job.command.request_id)
        .unwrap()
        .unwrap();
    let snapshot = linewise_bootstrap::processing_api::command(&handle, r#"{"queue_snapshot":{}}"#)
        .unwrap()
        .unwrap();
    let snapshot: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
    assert_eq!(
        snapshot["current_text_service_identity"],
        "recorded-course-text-v1"
    );
    let failure = &snapshot["jobs"][0]["text_failure_decision"];
    assert_eq!(failure["reason_code"], "result_unknown");
    assert!(failure["occurred_at_ms"].is_null());
    assert!(failure["can_retry"].as_bool().unwrap());
    assert_eq!(failure["stage"], "segment");
    assert!(decision.can_retry);
    assert!(!decision.can_keep_original);
    choose(&handle, &failed, 9502, TextFailureAction::RetryOnce {});
    let second_failure = wait(&handle, &job.command.request_id);
    assert!(
        matches!(
            second_failure.state,
            TaskLifecycle::NeedsManual | TaskLifecycle::AwaitingRetry
        ),
        "retry must stop only at later failed batch: {second_failure:?}"
    );
    assert_eq!(
        speech.0.load(Ordering::SeqCst),
        1,
        "saved ASR must not run again"
    );
    assert_eq!(
        text.0.load(Ordering::SeqCst),
        3,
        "retry failure stage={:?}, failure={:?}",
        second_failure.stage,
        second_failure.failure
    );
    let display = handle.display(&job.command.request_id).unwrap();
    let material_id = display
        .material_id
        .expect("first successful prefix remains learnable");
    let before = futures::executor::block_on(async {
        handle
            .lock_app()
            .await
            .unwrap()
            .material(&material_id)
            .unwrap()
            .unwrap()
    });
    assert_eq!(
        before.raw.cues.len(),
        2,
        "unfinished tail must carry into the next batch"
    );
    assert_eq!(before.sentences.len(), 2);
    let previous_ids = before.sentence_ids();
    runtime.shutdown().unwrap();

    let mut runtime = ProcessingRuntime::start(
        app(&root.0, speech.clone(), text.clone()),
        "recorded-reopened".into(),
    )
    .unwrap();
    let handle = runtime.handle();
    let failed = handle.get(&job.command.request_id).unwrap().unwrap();
    let decision = handle
        .text_failure_decision(&job.command.request_id)
        .unwrap()
        .unwrap();
    assert!(
        decision.can_retry,
        "a later batch has its own retry decision"
    );
    assert!(!decision.can_keep_original);
    choose(&handle, &failed, 9503, TextFailureAction::RetryOnce {});
    let failed = wait(&handle, &job.command.request_id);
    assert_eq!(text.0.load(Ordering::SeqCst), 4);
    assert_eq!(speech.0.load(Ordering::SeqCst), 1);
    let decision = handle
        .text_failure_decision(&job.command.request_id)
        .unwrap()
        .unwrap();
    assert!(decision.can_keep_original);
    assert!(!decision.can_retry);
    choose(&handle, &failed, 9504, TextFailureAction::KeepOriginal {});
    let complete = wait(&handle, &job.command.request_id);
    assert_eq!(complete.state, TaskLifecycle::Completed, "{complete:?}");
    assert_eq!(speech.0.load(Ordering::SeqCst), 1);
    assert_eq!(
        text.0.load(Ordering::SeqCst),
        4,
        "confirmed original must not call text preparation"
    );
    let after = futures::executor::block_on(async {
        handle
            .lock_app()
            .await
            .unwrap()
            .material(&material_id)
            .unwrap()
            .unwrap()
    });
    assert_eq!(after.raw.cues.len(), 4);
    assert_eq!(&after.sentence_ids()[..previous_ids.len()], previous_ids);
    assert_eq!(&after.sentences[..before.sentences.len()], before.sentences);
    assert!(after.sentences.len() > before.sentences.len());
    assert!(handle
        .text_failure_decision(&job.command.request_id)
        .unwrap()
        .is_none());
    runtime.shutdown().unwrap();
    let mut runtime = ProcessingRuntime::start(
        app(&root.0, speech.clone(), text.clone()),
        "recorded-final-reopen".into(),
    )
    .unwrap();
    assert_eq!(
        runtime
            .handle()
            .enqueue(command, 10000, &ProcessControl::default())
            .unwrap()
            .state,
        TaskLifecycle::Completed
    );
    assert_eq!(speech.0.load(Ordering::SeqCst), 1);
    assert_eq!(
        text.0.load(Ordering::SeqCst),
        4,
        "retry failure stage={:?}, failure={:?}",
        second_failure.stage,
        second_failure.failure
    );
    runtime.shutdown().unwrap();
}

#[derive(Clone, Copy)]
enum ParallelOutcome {
    Success,
    UnknownNext,
    Cancel,
}
struct ActiveLeaf<'a>(&'a AtomicUsize);
impl Drop for ActiveLeaf<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
struct ParallelText {
    active: AtomicUsize,
    groups: AtomicUsize,
    translations: AtomicUsize,
    translation_entered: std::sync::mpsc::Sender<()>,
    next_group_entered: std::sync::mpsc::Sender<()>,
    release: std::sync::Mutex<Option<futures::channel::oneshot::Receiver<()>>>,
    outcome: ParallelOutcome,
}
impl ParallelText {
    async fn hold(
        release: Option<futures::channel::oneshot::Receiver<()>>,
        cancelled: Arc<std::sync::atomic::AtomicBool>,
        active: &AtomicUsize,
    ) -> Result<(), ProviderError> {
        use std::future::Future;
        active.fetch_add(1, Ordering::AcqRel);
        let _active = ActiveLeaf(active);
        let mut release = release.map(Box::pin);
        futures::future::poll_fn(move |cx| {
            if cancelled.load(Ordering::Acquire) {
                return std::task::Poll::Ready(Err(ProviderError::Cancelled));
            }
            if let Some(wait) = &mut release {
                if wait.as_mut().poll(cx).is_ready() {
                    return std::task::Poll::Ready(Ok(()));
                }
            }
            // Deterministic fixture wake only; production transport awaits IO.
            cx.waker().wake_by_ref();
            std::task::Poll::Pending
        })
        .await
    }
}
#[async_trait]
impl RawProvider for ParallelText {
    fn identity(&self) -> &str {
        "recorded-parallel-text-v1"
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.send_detailed_with_context(
            task,
            bytes,
            linewise_providers::transport::ProviderExecutionContext {
                cancelled: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                progress: None,
            },
        )
        .await
        .map_err(|failure| failure.error)
    }
    async fn send_detailed_with_context(
        &self,
        task: &str,
        bytes: &[u8],
        context: linewise_providers::transport::ProviderExecutionContext,
    ) -> Result<Vec<u8>, linewise_providers::transport::ProviderFailure> {
        let input: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        let reply = match input["operation"].as_str().unwrap() {
            "group_fragments" => {
                let call = self.groups.fetch_add(1, Ordering::SeqCst);
                if call == 0 {
                    return Err(ProviderError::Ambiguous {
                        task_ref: task.into(),
                    }
                    .into());
                }
                if call > 2 && matches!(self.outcome, ParallelOutcome::UnknownNext) {
                    return Err(ProviderError::Ambiguous {
                        task_ref: task.into(),
                    }
                    .into());
                }
                if call == 2 {
                    self.next_group_entered.send(()).unwrap();
                    match self.outcome {
                        ParallelOutcome::UnknownNext => {
                            return Err(ProviderError::Ambiguous {
                                task_ref: task.into(),
                            }
                            .into());
                        }
                        ParallelOutcome::Cancel => {
                            Self::hold(None, context.cancelled, &self.active).await?
                        }
                        ParallelOutcome::Success => {}
                    }
                }
                let count = input["cues"].as_array().unwrap().len();
                serde_json::json!({"groups":(0..count).map(|i|vec![i]).collect::<Vec<_>>()})
            }
            "rewrite_sentence" => {
                let text = input["sentence"]["raw_text"].as_str().unwrap();
                serde_json::json!({"schema_version":2,"ops":[{"op":"keep","src_span":{"start":0,"end":text.chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}]})
            }
            "translate" => {
                if self.translations.fetch_add(1, Ordering::SeqCst) == 0 {
                    self.translation_entered.send(()).unwrap();
                    let release = self.release.lock().unwrap().take();
                    Self::hold(release, context.cancelled, &self.active).await?;
                }
                serde_json::json!({"translation":format!("译文:{}",input["text"].as_str().unwrap())})
            }
            operation => panic!("unexpected text operation {operation}"),
        };
        Ok(serde_json::to_vec(&reply).unwrap())
    }
}

fn recorded_parallel_fixture(outcome: ParallelOutcome) {
    use linewise_core::course_batches::{CoursePreparationSpec, PreparationTranslationRecipe};
    let root = directory();
    let source = root.0.join("parallel.wav");
    audio(&source);
    let speech = Arc::new(SavedSpeech(AtomicUsize::new(0)));
    let (translation_entered, translation_seen) = std::sync::mpsc::channel();
    let (next_group_entered, next_group_seen) = std::sync::mpsc::channel();
    let (release, wait_translation) = futures::channel::oneshot::channel();
    let text = Arc::new(ParallelText {
        active: AtomicUsize::new(0),
        groups: AtomicUsize::new(0),
        translations: AtomicUsize::new(0),
        translation_entered,
        next_group_entered,
        release: std::sync::Mutex::new(Some(wait_translation)),
        outcome,
    });
    let mut app = assemble(defaults::sqlite(root.0.join("state.sqlite"), text.clone()).unwrap());
    app.replace_services(text.clone(), Some(speech.clone()));
    let mut runtime = ProcessingRuntime::start(app, "recorded-parallel".into()).unwrap();
    let handle = runtime.handle();
    let command = ProcessingCommand::AudioPcm {
        request: AudioFileRequest {
            sentence_policy: None,
            idempotency_key: "019a0000-0000-7000-8000-000000009601".into(),
            pcm_path: source,
            language: "en".into(),
            preparation: Some(CoursePreparationSpec {
                text_batch_recipe: None,
                batch_review: None,
                target_language: "zh".into(),
                translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
            }),
        },
        config: WhisperConfig {
            executable: "".into(),
            ffmpeg: "".into(),
            ffprobe_path: None,
            model_dir: "".into(),
            model: "".into(),
            job_root: root.0.join("speech"),
            runtime: None,
            offline_alignment: None,
        },
    };
    let job = handle
        .enqueue(command, 100, &ProcessControl::default())
        .unwrap();
    let failed = wait(&handle, &job.command.request_id);
    choose(&handle, &failed, 9602, TextFailureAction::RetryOnce {});
    translation_seen
        .recv_timeout(Duration::from_secs(15))
        .expect("first prefix translation entered");
    next_group_seen
        .recv_timeout(Duration::from_secs(15))
        .expect("next grouping must start while previous translation is held");
    let material_id = handle
        .display(&job.command.request_id)
        .unwrap()
        .material_id
        .unwrap();
    let prefix = futures::executor::block_on(async {
        handle
            .lock_app()
            .await
            .unwrap()
            .material(&material_id)
            .unwrap()
            .unwrap()
    });
    assert_eq!(
        prefix.raw.cues.len(),
        2,
        "next batch cannot publish ahead of prior preparation"
    );
    let prefix_ids = prefix.sentence_ids();
    if matches!(outcome, ParallelOutcome::Cancel) {
        let current = handle.get(&job.command.request_id).unwrap().unwrap();
        handle
            .cancel(&job.command.request_id, current.revision)
            .unwrap();
    } else {
        release.send(()).unwrap();
    }
    let settled = wait(&handle, &job.command.request_id);
    assert_eq!(
        speech.0.load(Ordering::Acquire),
        1,
        "parallel text never reruns saved ASR"
    );
    let result = futures::executor::block_on(async {
        handle
            .lock_app()
            .await
            .unwrap()
            .material(&material_id)
            .unwrap()
            .unwrap()
    });
    assert_eq!(&result.sentence_ids()[..prefix_ids.len()], &prefix_ids);
    match outcome {
        ParallelOutcome::Success => {
            assert_eq!(settled.state, TaskLifecycle::Completed, "{settled:?}");
            assert_eq!(result.raw.cues.len(), 4);
            assert_eq!(text.groups.load(Ordering::Acquire), 3);
        }
        ParallelOutcome::UnknownNext => {
            assert!(matches!(
                settled.state,
                TaskLifecycle::NeedsManual | TaskLifecycle::AwaitingRetry
            ));
            assert_eq!(result.raw.cues.len(), 2);
            let decision = handle
                .text_failure_decision(&job.command.request_id)
                .unwrap()
                .unwrap();
            assert!(
                decision.can_retry,
                "next batch has independent retry budget"
            );
            assert!(!decision.can_keep_original);
            assert_eq!(
                handle
                    .stage_progress(&job.command.request_id)
                    .unwrap()
                    .iter()
                    .find(|p| p.measurement.stage
                        == linewise_core::course_batches::CourseBatchStage::Publish)
                    .unwrap()
                    .measurement
                    .completed,
                1
            );
            choose(&handle, &settled, 9603, TextFailureAction::RetryOnce {});
            let failed_again = wait(&handle, &job.command.request_id);
            assert!(matches!(
                failed_again.state,
                TaskLifecycle::NeedsManual | TaskLifecycle::AwaitingRetry
            ));
            assert_eq!(text.groups.load(Ordering::Acquire), 4);
        }
        ParallelOutcome::Cancel => {
            assert_eq!(settled.state, TaskLifecycle::Cancelled, "{settled:?}");
            assert_eq!(
                result.raw.cues.len(),
                2,
                "cancelled prefetch cannot publish late"
            );
            assert_eq!(
                text.active.load(Ordering::Acquire),
                0,
                "all parallel leaves actually exited"
            );
        }
    }
    runtime.shutdown().unwrap();
}
#[test]
fn recorded_next_group_overlaps_prefix_translation_and_publishes_in_order() {
    recorded_parallel_fixture(ParallelOutcome::Success);
}
#[test]
fn recorded_unknown_prefetch_keeps_prefix_and_uses_actual_next_batch_scope() {
    recorded_parallel_fixture(ParallelOutcome::UnknownNext);
}
#[test]
fn recorded_cancel_waits_for_translation_and_grouping_exit_without_late_publish() {
    recorded_parallel_fixture(ParallelOutcome::Cancel);
}
