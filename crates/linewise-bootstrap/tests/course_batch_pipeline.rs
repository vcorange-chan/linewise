#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
use async_trait::async_trait;
use linewise_app::{audio_import::LocalAsrRequest, App};
use linewise_bootstrap::{
    assemble, defaults,
    processing_queue::{ProcessingCommand, QueueIngress},
    processing_runtime::{ProcessingHandle, ProcessingRuntime},
    speech::{AudioFileRequest, WhisperConfig},
};
use linewise_core::{course_batches::CourseBatchPolicy, Subtitle, SubtitleCue, TaskLifecycle};
use linewise_media::{process::ProcessControl, wav};
use linewise_providers::{
    transport::{ProviderExecutionContext, ProviderFailure, RawProvider},
    ProviderError,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
struct Speech {
    calls: AtomicUsize,
    policy: AtomicBool,
    second: Option<mpsc::Sender<()>>,
    release: Mutex<Option<futures::channel::oneshot::Receiver<()>>>,
    unknown_second: bool,
    first_gate: Mutex<Option<(mpsc::Sender<()>, futures::channel::oneshot::Receiver<()>)>>,
}
fn cue(id: u64, start_ms: u64, end_ms: u64, text: &str) -> SubtitleCue {
    SubtitleCue {
        id,
        start_ms,
        end_ms,
        end_estimated: false,
        text: text.into(),
        words: vec![],
    }
}
#[async_trait]
impl RawProvider for Speech {
    fn identity(&self) -> &str {
        "batch-cloud-controlled-v1"
    }
    fn course_batch_policy(&self) -> Option<CourseBatchPolicy> {
        self.policy
            .load(Ordering::Acquire)
            .then_some(CourseBatchPolicy::TenMinuteOriginalV1)
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.send_detailed_with_context(
            task,
            bytes,
            ProviderExecutionContext {
                cancelled: Arc::new(AtomicBool::new(false)),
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
        context: ProviderExecutionContext,
    ) -> Result<Vec<u8>, ProviderFailure> {
        let request: LocalAsrRequest = serde_json::from_slice(bytes).unwrap();
        let info = wav::inspect(Path::new(&request.audio_path)).unwrap();
        let hash = linewise_media::checksum::file_sha256(
            Path::new(&request.audio_path),
            &ProcessControl::default(),
        )
        .unwrap();
        assert_eq!(hash, request.source_hash);
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        if call == 0 {
            let gate = self.first_gate.lock().unwrap().take();
            if let Some((entered, release)) = gate {
                let _ = entered.send(());
                release.await.map_err(|_| ProviderError::Cancelled)?;
            }
        }
        if call == 1 {
            if let Some(signal) = &self.second {
                let _ = signal.send(());
            }
            if self.unknown_second {
                return Err(ProviderError::Ambiguous {
                    task_ref: task.into(),
                }
                .into());
            }
            let release = self.release.lock().unwrap().take();
            if let Some(release) = release {
                let mut release = Box::pin(release);
                loop {
                    if context.cancelled.load(Ordering::Acquire) {
                        return Err(ProviderError::Ambiguous {
                            task_ref: task.into(),
                        }
                        .into());
                    }
                    match futures::poll!(&mut release) {
                        std::task::Poll::Ready(_) => break,
                        std::task::Poll::Pending => {}
                    }
                    // This fixture executes on the detached ASR thread; the
                    // real HTTP adapter awaits actual IO and polls its token.
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
        let duration = info.duration_ms();
        let cues = if duration > 500_000 {
            vec![
                cue(0, 0, 1000, "First complete sentence."),
                cue(1, 1000, 599000, "Second complete sentence."),
                cue(2, 599000, 600000, "Unfinished thought"),
            ]
        } else {
            vec![cue(0, 0, duration, "Unfinished thought completed.")]
        };
        Ok(serde_json::to_vec(&Subtitle {
            lang: request.language,
            cues,
        })
        .unwrap())
    }
}
struct Text {
    calls: AtomicUsize,
    entered: Option<mpsc::Sender<()>>,
    release: Mutex<Option<futures::channel::oneshot::Receiver<()>>>,
}
#[async_trait]
impl RawProvider for Text {
    fn identity(&self) -> &str {
        "batch-text-controlled-v1"
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let value: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        if call == 0 {
            if let Some(signal) = &self.entered {
                let _ = signal.send(());
            }
        }
        let release = self.release.lock().unwrap().take();
        if let Some(release) = release {
            let _ = release.await;
        }
        let count = value["cues"].as_array().unwrap().len();
        Ok(serde_json::to_vec(
            &serde_json::json!({"groups":(0..count).map(|index|vec![index]).collect::<Vec<_>>()}),
        )
        .unwrap())
    }
}
fn root() -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "linewise-batch-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&p).unwrap();
    p
}
fn write_audio(path: &Path) {
    use std::io::Write;
    let frames = 601_000u32 * 16;
    let size = frames * 2;
    let mut f = std::fs::File::create(path).unwrap();
    f.write_all(b"RIFF").unwrap();
    f.write_all(&(size + 36).to_le_bytes()).unwrap();
    f.write_all(b"WAVEfmt ").unwrap();
    f.write_all(&16u32.to_le_bytes()).unwrap();
    f.write_all(&1u16.to_le_bytes()).unwrap();
    f.write_all(&1u16.to_le_bytes()).unwrap();
    f.write_all(&16000u32.to_le_bytes()).unwrap();
    f.write_all(&32000u32.to_le_bytes()).unwrap();
    f.write_all(&2u16.to_le_bytes()).unwrap();
    f.write_all(&16u16.to_le_bytes()).unwrap();
    f.write_all(b"data").unwrap();
    f.write_all(&size.to_le_bytes()).unwrap();
    f.set_len(u64::from(size) + 44).unwrap();
    f.sync_all().unwrap();
}
fn command(path: &Path, n: u64) -> ProcessingCommand {
    ProcessingCommand::AudioPcm {
        request: AudioFileRequest {
            sentence_policy: None,
            preparation: None,
            idempotency_key: format!("019a0000-0000-7000-8000-{n:012}"),
            pcm_path: path.into(),
            language: "en".into(),
        },
        config: WhisperConfig {
            executable: "".into(),
            ffmpeg: "".into(),
            ffprobe_path: None,
            model_dir: "".into(),
            model: "".into(),
            job_root: path.parent().unwrap().join("speech"),
            runtime: None,
            offline_alignment: None,
        },
    }
}
fn app(path: &Path, text: Arc<Text>, speech: Arc<Speech>) -> App {
    let mut app = assemble(defaults::sqlite(path, text.clone()).unwrap());
    app.replace_services(text, Some(speech));
    app
}
fn wait(handle: &ProcessingHandle, key: &str) -> linewise_core::processing_queue::ProcessingJob {
    let handle = handle.clone();
    let key = key.to_owned();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(futures::executor::block_on(handle.wait(&key)));
    });
    rx.recv_timeout(Duration::from_secs(30)).unwrap().unwrap()
}
fn published(handle: &ProcessingHandle, key: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(id) = handle.display(key).unwrap().material_id {
            return id;
        }
        assert!(
            Instant::now() < deadline,
            "first publication timed out: {:?}",
            handle.get(key).unwrap()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn speech(
    second: Option<mpsc::Sender<()>>,
    release: Option<futures::channel::oneshot::Receiver<()>>,
    unknown_second: bool,
) -> Arc<Speech> {
    Arc::new(Speech {
        calls: AtomicUsize::new(0),
        policy: AtomicBool::new(true),
        second,
        release: Mutex::new(release),
        unknown_second,
        first_gate: Mutex::new(None),
    })
}
fn text(
    entered: Option<mpsc::Sender<()>>,
    release: Option<futures::channel::oneshot::Receiver<()>>,
) -> Arc<Text> {
    Arc::new(Text {
        calls: AtomicUsize::new(0),
        entered,
        release: Mutex::new(release),
    })
}
#[test]
fn next_asr_overlaps_current_text_and_first_course_is_readable_before_next_asr_finishes() {
    let root = root();
    let audio = root.join("long.wav");
    write_audio(&audio);
    let (asr_entered, asr_read) = mpsc::channel();
    let (asr_release, asr_wait) = futures::channel::oneshot::channel();
    let (text_entered, text_read) = mpsc::channel();
    let (text_release, text_wait) = futures::channel::oneshot::channel();
    let speech = speech(Some(asr_entered), Some(asr_wait), false);
    let text = text(Some(text_entered), Some(text_wait));
    let mut runtime = ProcessingRuntime::start(
        app(&root.join("state.sqlite"), text.clone(), speech.clone()),
        "batch-one".into(),
    )
    .unwrap();
    let handle = runtime.handle();
    let original = command(&audio, 7001);
    let job = handle
        .enqueue(original.clone(), 100, &ProcessControl::default())
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&job.command.payload).unwrap()
            ["course_batch_policy"],
        "ten_minute_original_v1"
    );
    asr_read.recv_timeout(Duration::from_secs(15)).unwrap();
    text_read.recv_timeout(Duration::from_secs(15)).unwrap();
    text_release.send(()).unwrap();
    let material = published(&handle, &job.command.request_id);
    let first = futures::executor::block_on(async {
        let app = handle.lock_app().await.unwrap();
        app.material(&material).unwrap().unwrap()
    });
    assert_eq!(first.sentences.len(), 2);
    assert!(!first
        .raw
        .cues
        .iter()
        .any(|cue| cue.text == "Unfinished thought"));
    assert!(matches!(
        handle.get(&job.command.request_id).unwrap().unwrap().state,
        TaskLifecycle::Active
    ));
    asr_release.send(()).unwrap();
    let done = wait(&handle, &job.command.request_id);
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    let second = futures::executor::block_on(async {
        let app = handle.lock_app().await.unwrap();
        app.material(&material).unwrap().unwrap()
    });
    assert!(second.raw.cues.starts_with(&first.raw.cues));
    assert!(second.sentences.starts_with(&first.sentences));
    assert_eq!(second.sentences.len(), 3);
    assert_eq!(second.sentences[2].start_ms, 599000);
    assert_eq!(speech.calls.load(Ordering::SeqCst), 2);
    let progress = handle.stage_progress(&job.command.request_id).unwrap();
    assert!(progress.iter().any(|row| row.measurement.stage
        == linewise_core::course_batches::CourseBatchStage::Publish
        && row.measurement.completed == 2));
    let second_request = handle
        .enqueue(command(&audio, 7091), 200, &ProcessControl::default())
        .unwrap();
    assert_eq!(
        wait(&handle, &second_request.command.request_id).state,
        TaskLifecycle::Completed
    );
    assert_eq!(speech.calls.load(Ordering::SeqCst), 2);
    runtime.shutdown().unwrap();
    std::fs::remove_file(&audio).unwrap();
    let mut reopened = ProcessingRuntime::start(
        app(&root.join("state.sqlite"), text.clone(), speech.clone()),
        "batch-reopened".into(),
    )
    .unwrap();
    let reopened_handle = reopened.handle();
    let replay = reopened_handle
        .enqueue(original, 300, &ProcessControl::default())
        .unwrap();
    assert_eq!(replay.state, TaskLifecycle::Completed);
    assert_eq!(speech.calls.load(Ordering::SeqCst), 2);
    let retained = futures::executor::block_on(async {
        let app = reopened_handle.lock_app().await.unwrap();
        let assets = app.media_assets(&material).unwrap().unwrap();
        assert_eq!(
            wav::inspect(Path::new(&assets.raw_audio_path))
                .unwrap()
                .duration_ms(),
            601000
        );
        assert_eq!(assets.raw_audio_path, assets.clean_audio_path);
        app.material(&material).unwrap().unwrap()
    });
    assert_eq!(retained, second);
    reopened.shutdown().unwrap();
}
#[test]
fn cancel_joins_next_asr_and_keeps_the_committed_prefix() {
    let root = root();
    let audio = root.join("long.wav");
    write_audio(&audio);
    let (asr_entered, asr_read) = mpsc::channel();
    let (_release, gate) = futures::channel::oneshot::channel();
    let speech = speech(Some(asr_entered), Some(gate), false);
    let mut runtime = ProcessingRuntime::start(
        app(&root.join("state.sqlite"), text(None, None), speech.clone()),
        "batch-cancel".into(),
    )
    .unwrap();
    let handle = runtime.handle();
    let job = handle
        .enqueue(command(&audio, 7002), 100, &ProcessControl::default())
        .unwrap();
    asr_read.recv_timeout(Duration::from_secs(15)).unwrap();
    let material = published(&handle, &job.command.request_id);
    let current = handle.get(&job.command.request_id).unwrap().unwrap();
    handle
        .cancel(&job.command.request_id, current.revision)
        .unwrap();
    assert_eq!(
        wait(&handle, &job.command.request_id).state,
        TaskLifecycle::Cancelled
    );
    let course = futures::executor::block_on(async {
        let app = handle.lock_app().await.unwrap();
        assert!(app.check_cancelled().is_ok());
        app.material(&material).unwrap().unwrap()
    });
    assert_eq!(course.sentences.len(), 2);
    assert_eq!(speech.calls.load(Ordering::SeqCst), 2);
    runtime.shutdown().unwrap();
}
#[test]
fn unknown_prefetch_is_not_sent_again_on_original_job_resume() {
    let root = root();
    let audio = root.join("long.wav");
    write_audio(&audio);
    let speech = speech(None, None, true);
    let mut runtime = ProcessingRuntime::start(
        app(&root.join("state.sqlite"), text(None, None), speech.clone()),
        "batch-unknown".into(),
    )
    .unwrap();
    let handle = runtime.handle();
    let job = handle
        .enqueue(command(&audio, 7003), 100, &ProcessControl::default())
        .unwrap();
    let paused = wait(&handle, &job.command.request_id);
    assert_eq!(paused.state, TaskLifecycle::NeedsManual);
    let material = published(&handle, &job.command.request_id);
    runtime.shutdown().unwrap();
    let mut runtime = ProcessingRuntime::start(
        app(&root.join("state.sqlite"), text(None, None), speech.clone()),
        "batch-unknown-reopened".into(),
    )
    .unwrap();
    let handle = runtime.handle();
    let paused = handle.get(&job.command.request_id).unwrap().unwrap();
    handle
        .resume(&job.command.request_id, paused.revision)
        .unwrap();
    let again = wait(&handle, &job.command.request_id);
    assert_eq!(again.state, TaskLifecycle::NeedsManual);
    assert_eq!(speech.calls.load(Ordering::SeqCst), 2);
    let retained = futures::executor::block_on(async {
        let app = handle.lock_app().await.unwrap();
        app.material(&material).unwrap().unwrap()
    });
    assert_eq!(retained.sentences.len(), 2);
    runtime.shutdown().unwrap();
}
#[test]
fn old_payload_without_recipe_stays_whole_file_when_adapter_gains_batch_capability() {
    let root = root();
    let audio = root.join("long.wav");
    write_audio(&audio);
    let speech = speech(None, None, false);
    speech.policy.store(false, Ordering::Release);
    let app = app(&root.join("state.sqlite"), text(None, None), speech.clone());
    let ingress = QueueIngress::from_app(&app);
    let original = command(&audio, 7004);
    let old = ingress
        .enqueue(original.clone(), 100, &ProcessControl::default())
        .unwrap();
    assert!(
        serde_json::from_slice::<serde_json::Value>(&old.command.payload)
            .unwrap()
            .get("course_batch_policy")
            .is_none()
    );
    speech.policy.store(true, Ordering::Release);
    let refreshed = QueueIngress::from_app(&app);
    let replay = refreshed
        .enqueue(original, 200, &ProcessControl::default())
        .unwrap();
    assert_eq!(replay.command.payload, old.command.payload);
    assert_eq!(replay.command.created_at_ms, 100);
    let next = command(&audio, 7005);
    let batched = refreshed
        .enqueue(next.clone(), 300, &ProcessControl::default())
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&batched.command.payload).unwrap()
            ["course_batch_policy"],
        "ten_minute_original_v1"
    );
    speech.policy.store(false, Ordering::Release);
    let later = QueueIngress::from_app(&app)
        .enqueue(next, 400, &ProcessControl::default())
        .unwrap();
    assert_eq!(later.command.payload, batched.command.payload);
    let text_command = ProcessingCommand::Subtitle {
        request: linewise_app::contract::ProcessSubtitleRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000007006".into(),
            source: b"1\n00:00:00,000 --> 00:00:01,000\nText only.\n".to_vec(),
            format: linewise_core::SubtitleFormat::Srt,
            language: "en".into(),
            media_duration_ms: None,
        },
    };
    let text_job = QueueIngress::from_app(&app)
        .enqueue(text_command.clone(), 500, &ProcessControl::default())
        .unwrap();
    speech.policy.store(true, Ordering::Release);
    let text_replay = QueueIngress::from_app(&app)
        .enqueue(text_command, 600, &ProcessControl::default())
        .unwrap();
    assert_eq!(text_job.command, text_replay.command);
    assert!(
        serde_json::from_slice::<serde_json::Value>(&text_job.command.payload)
            .unwrap()
            .get("course_batch_policy")
            .is_none()
    );
}

struct PreparedText {
    seen: Mutex<Vec<serde_json::Value>>,
}
#[async_trait]
impl RawProvider for PreparedText {
    fn identity(&self) -> &str {
        "batch-prepared-text-v1"
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let input: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        self.seen.lock().unwrap().push(input.clone());
        let reply = if let Some(cues) = input["cues"].as_array() {
            serde_json::json!({"groups":(0..cues.len()).map(|i|vec![i]).collect::<Vec<_>>()})
        } else {
            match input["operation"].as_str().unwrap() {
                "rewrite_sentence" => {
                    let text = input["sentence"]["raw_text"].as_str().unwrap();
                    serde_json::json!({"schema_version":2,"ops":[{"op":"keep","src_span":{"start":0,"end":text.chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}]})
                }
                "translate" => {
                    serde_json::json!({"translation":format!("translated:{}:{}",input["text"].as_str().unwrap(),input["context"]["after"].as_str().unwrap())})
                }
                op => panic!("unexpected {op}"),
            }
        };
        Ok(serde_json::to_vec(&reply).unwrap())
    }
}
#[test]
fn chosen_preparation_publishes_translations_before_next_asr_and_replays_without_calls() {
    use linewise_app::playback::PlaybackIntent;
    use linewise_core::course_batches::{CoursePreparationSpec, PreparationTranslationRecipe};
    let root = root();
    let source = root.join("course.wav");
    write_audio(&source);
    let (asr_entered, asr_read) = mpsc::channel();
    let (asr_release, asr_wait) = futures::channel::oneshot::channel();
    let speech = speech(Some(asr_entered), Some(asr_wait), false);
    let text = Arc::new(PreparedText {
        seen: Mutex::new(vec![]),
    });
    let make_app = || {
        let mut app = assemble(defaults::sqlite(root.join("state.sqlite"), text.clone()).unwrap());
        app.replace_services(text.clone(), Some(speech.clone()));
        app
    };
    let mut runtime = ProcessingRuntime::start(make_app(), "batch-auto-prefix".into()).unwrap();
    let handle = runtime.handle();
    let mut original = command(&source, 8305);
    if let ProcessingCommand::AudioPcm { request, .. } = &mut original {
        request.preparation = Some(CoursePreparationSpec {
            text_batch_recipe: None,
            batch_review: None,
            target_language: "zh".into(),
            translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        });
    }
    let job = handle
        .enqueue(original.clone(), 100, &ProcessControl::default())
        .unwrap();
    asr_read.recv_timeout(Duration::from_secs(15)).unwrap();
    let material = published(&handle, &job.command.request_id);
    let deadline = Instant::now() + Duration::from_secs(15);
    let initial = futures::executor::block_on(async {
        loop {
            let app = handle.lock_app().await.unwrap();
            let course = app.course(&material).unwrap();
            if course.sentences.len() == 2
                && course.sentences.iter().all(|s| {
                    s.translation
                        .as_ref()
                        .is_some_and(|t| t.starts_with("translated:"))
                })
            {
                break course;
            }
            drop(app);
            assert!(
                Instant::now() < deadline,
                "prefix translations did not become readable"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    assert_eq!(
        handle.get(&job.command.request_id).unwrap().unwrap().state,
        TaskLifecycle::Active
    );
    assert_eq!(speech.calls.load(Ordering::SeqCst), 2);
    let prior = futures::executor::block_on(async {
        let app = handle.lock_app().await.unwrap();
        app.playback(&material, PlaybackIntent::Seek { position_ms: 1500 })
            .unwrap();
        app.playback(&material, PlaybackIntent::Play {}).unwrap()
    });
    asr_release.send(()).unwrap();
    let completed = wait(&handle, &job.command.request_id);
    assert_eq!(
        completed.state,
        TaskLifecycle::Completed,
        "{:?}",
        completed.failure
    );
    let final_course = futures::executor::block_on(async {
        let app = handle.lock_app().await.unwrap();
        let course = app.course(&material).unwrap();
        let current = app
            .playback(&material, PlaybackIntent::Snapshot {})
            .unwrap();
        assert_eq!(current.generation, prior.generation);
        assert_eq!(current.position_ms, prior.position_ms);
        assert_eq!(current.playing, prior.playing);
        assert_eq!(current.sentence_id, prior.sentence_id);
        let assets = app.media_assets(&material).unwrap().unwrap();
        assert_eq!(assets.raw_audio_path, assets.clean_audio_path);
        course
    });
    assert_eq!(final_course.sentences.len(), 3);
    assert_eq!(
        final_course.sentences[0].translation,
        initial.sentences[0].translation
    );
    assert_ne!(
        final_course.sentences[1].translation,
        initial.sentences[1].translation
    );
    assert!(final_course.sentences[2].translation.is_some());
    let before = text.seen.lock().unwrap().len();
    let counts = text
        .seen
        .lock()
        .unwrap()
        .iter()
        .filter(|v| v["operation"] == "translate")
        .count();
    assert_eq!(
        counts, 4,
        "only the newly supplied neighbor should revise an old translation"
    );
    runtime.shutdown().unwrap();
    std::fs::remove_file(&source).unwrap();
    let mut reopened = ProcessingRuntime::start(make_app(), "batch-auto-reopen".into()).unwrap();
    let handle = reopened.handle();
    assert_eq!(
        handle
            .enqueue(original, 200, &ProcessControl::default())
            .unwrap()
            .state,
        TaskLifecycle::Completed
    );
    assert_eq!(speech.calls.load(Ordering::SeqCst), 2);
    assert_eq!(text.seen.lock().unwrap().len(), before);
    let restored = futures::executor::block_on(async {
        handle.lock_app().await.unwrap().course(&material).unwrap()
    });
    assert_eq!(
        serde_json::to_value(restored).unwrap(),
        serde_json::to_value(final_course).unwrap()
    );
    reopened.shutdown().unwrap();
}

#[test]
fn known_source_duration_is_visible_while_the_first_asr_request_is_waiting() {
    use linewise_core::course_batches::{CourseBatchStage, StageActivity};
    let root = root();
    let audio = root.join("duration-before-response.wav");
    write_audio(&audio);
    let duration = wav::inspect(&audio).unwrap().duration_ms();
    let speech = speech(None, None, false);
    let (entered, observed) = mpsc::channel();
    let (release, gate_wait) = futures::channel::oneshot::channel();
    *speech.first_gate.lock().unwrap() = Some((entered, gate_wait));
    let mut runtime = ProcessingRuntime::start(
        app(&root.join("state.sqlite"), text(None, None), speech.clone()),
        "initial-asr-progress".into(),
    )
    .unwrap();
    let handle = runtime.handle();
    let job = handle
        .enqueue(command(&audio, 7999), 100, &ProcessControl::default())
        .unwrap();
    observed.recv_timeout(Duration::from_secs(15)).unwrap();
    let rows = handle.stage_progress(&job.command.request_id).unwrap();
    let asr = rows
        .iter()
        .find(|row| row.measurement.stage == CourseBatchStage::Asr)
        .unwrap();
    assert_eq!(asr.measurement.total, Some(duration));
    assert_eq!(asr.measurement.completed, 0);
    assert_eq!(asr.measurement.status, StageActivity::Running);
    assert_eq!(speech.calls.load(Ordering::SeqCst), 1);
    assert!(handle
        .get(&job.command.request_id)
        .unwrap()
        .unwrap()
        .result
        .is_none());
    release.send(()).unwrap();
    assert_eq!(
        wait(&handle, &job.command.request_id).state,
        TaskLifecycle::Completed
    );
    runtime.shutdown().unwrap();
    let _ = std::fs::remove_dir_all(root);
}

struct ReviewedBatchText {
    fail_review: bool,
    seen: Mutex<Vec<serde_json::Value>>,
    first_review: Mutex<Option<(mpsc::Sender<()>, futures::channel::oneshot::Receiver<()>)>>,
}
#[async_trait]
impl RawProvider for ReviewedBatchText {
    fn identity(&self) -> &str {
        "reviewed-audio-batch-fixture"
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let input: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        self.seen.lock().unwrap().push(input.clone());
        let value = match input["operation"].as_str().unwrap() {
            "group_fragments" => {
                let count = input["cues"].as_array().unwrap().len();
                serde_json::json!({"groups":(0..count).map(|i|vec![i]).collect::<Vec<_>>()})
            }
            "rewrite_sentence" => {
                let n = input["sentence"]["raw_text"]
                    .as_str()
                    .unwrap()
                    .chars()
                    .count();
                serde_json::json!({"schema_version":2,"ops":[{"op":"keep","src_span":{"start":0,"end":n},"new_text":null,"ts":null,"grounded":null,"reason":null}]})
            }
            "translate" => serde_json::json!({"translation":"processor translation"}),
            "review_batch" => {
                let gate = self.first_review.lock().unwrap().take();
                if let Some((entered, release)) = gate {
                    let _ = entered.send(());
                    let _ = release.await;
                }
                if self.fail_review {
                    return Err(ProviderError::RejectedPermanent {
                        code: 400,
                        detail: "synthetic optional review failure".into(),
                    });
                }
                serde_json::json!({"schema_version":1,"corrections":input["items"].as_array().unwrap().iter().map(|item|serde_json::json!({"sentence_id":item["sentence_id"],"translation":"reviewer translation"})).collect::<Vec<_>>()})
            }
            op => panic!("unexpected {op}"),
        };
        Ok(serde_json::to_vec(&value).unwrap())
    }
}
fn reviewed_audio_batch_fixture(fail_review: bool) {
    use linewise_core::course_batches::{
        BatchReviewMode, BatchReviewSpec, BatchReviewThinkingRecipe, CoursePreparationSpec,
        PreparationTranslationRecipe,
    };
    let root = root();
    let source = root.join("reviewed.wav");
    write_audio(&source);
    let (asr_signal, asr_read) = mpsc::channel();
    let (asr_release, asr_wait) = futures::channel::oneshot::channel();
    let speech = speech(Some(asr_signal), Some(asr_wait), false);
    let (review_signal, review_read) = mpsc::channel();
    let (review_release, review_wait) = futures::channel::oneshot::channel();
    let text = Arc::new(ReviewedBatchText {
        fail_review,
        seen: Mutex::new(vec![]),
        first_review: Mutex::new(Some((review_signal, review_wait))),
    });
    let make_app = || {
        let mut app = assemble(defaults::sqlite(root.join("state.sqlite"), text.clone()).unwrap());
        app.replace_services(text.clone(), Some(speech.clone()));
        app
    };
    let mut runtime =
        ProcessingRuntime::start(make_app(), "reviewed-batch-publication".into()).unwrap();
    let handle = runtime.handle();
    let mut original = command(&source, 8401);
    if let ProcessingCommand::AudioPcm { request, .. } = &mut original {
        request.preparation = Some(CoursePreparationSpec {
            text_batch_recipe: None,
            target_language: "zh".into(),
            translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
            batch_review: Some(BatchReviewSpec {
                mode: BatchReviewMode::Configured,
                thinking_recipe: Some(BatchReviewThinkingRecipe::EnabledV1),
            }),
        });
    }
    let job = handle
        .enqueue(original.clone(), 100, &ProcessControl::default())
        .unwrap();
    review_read.recv_timeout(Duration::from_secs(15)).unwrap();
    asr_read.recv_timeout(Duration::from_secs(15)).unwrap();
    assert!(
        handle
            .display(&job.command.request_id)
            .unwrap()
            .material_id
            .is_none(),
        "a configured review is before publication"
    );
    review_release.send(()).unwrap();
    let id = published(&handle, &job.command.request_id);
    let first = futures::executor::block_on(async {
        handle.lock_app().await.unwrap().course(&id).unwrap()
    });
    assert_eq!(first.sentences.len(), 2);
    for s in &first.sentences {
        assert_eq!(
            s.translation.as_deref(),
            Some(if fail_review {
                "processor translation"
            } else {
                "reviewer translation"
            })
        );
        if fail_review {
            assert!(s
                .fallback_reason
                .as_deref()
                .unwrap()
                .contains("批次核对未完成"));
        }
    }
    let first_ids = first
        .sentences
        .iter()
        .map(|s| s.sentence_id.clone())
        .collect::<Vec<_>>();
    asr_release.send(()).unwrap();
    let done = wait(&handle, &job.command.request_id);
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    let course = futures::executor::block_on(async {
        handle.lock_app().await.unwrap().course(&id).unwrap()
    });
    assert_eq!(course.sentences.len(), 3);
    assert_eq!(
        course.sentences[..2]
            .iter()
            .map(|s| s.sentence_id.clone())
            .collect::<Vec<_>>(),
        first_ids
    );
    assert!(!first_ids.contains(&course.sentences[2].sentence_id));
    let seen = text.seen.lock().unwrap().clone();
    let reviews = seen
        .iter()
        .filter(|v| v["operation"] == "review_batch")
        .collect::<Vec<_>>();
    assert_eq!(
        reviews.len(),
        2,
        "one review per unpublished batch; no final whole-course review"
    );
    assert_eq!(reviews[0]["items"].as_array().unwrap().len(), 2);
    assert_eq!(reviews[1]["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        reviews[1]["items"][0]["sentence_id"],
        course.sentences[2].sentence_id
    );
    let calls = seen.len();
    runtime.shutdown().unwrap();
    let mut reopened =
        ProcessingRuntime::start(make_app(), "reviewed-batch-reopen".into()).unwrap();
    let handle = reopened.handle();
    assert_eq!(
        handle
            .enqueue(original, 200, &ProcessControl::default())
            .unwrap()
            .state,
        TaskLifecycle::Completed
    );
    assert_eq!(text.seen.lock().unwrap().len(), calls);
    assert_eq!(speech.calls.load(Ordering::SeqCst), 2);
    let cold = futures::executor::block_on(async {
        handle.lock_app().await.unwrap().course(&id).unwrap()
    });
    assert_eq!(
        serde_json::to_value(cold).unwrap(),
        serde_json::to_value(course).unwrap()
    );
    reopened.shutdown().unwrap();
}
#[test]
fn reviewed_audio_batches_publish_only_after_legal_review_with_global_ids_and_no_final_rereview() {
    reviewed_audio_batch_fixture(false);
}
#[test]
fn failed_optional_batch_review_still_publishes_processor_translation_and_reopens_without_calls() {
    reviewed_audio_batch_fixture(true);
}

struct JointPrimaryText {
    seen: Mutex<Vec<serde_json::Value>>,
    first: Mutex<Option<(mpsc::Sender<()>, futures::channel::oneshot::Receiver<()>)>>,
}
#[async_trait]
impl RawProvider for JointPrimaryText {
    fn identity(&self) -> &str {
        "joint-primary-course-fixture"
    }
    fn text_batch_capability(
        &self,
        mt: bool,
    ) -> Option<linewise_core::text_batch::TextBatchCapability> {
        Some(linewise_core::text_batch::TextBatchCapability {
            joint: true,
            rewrite: true,
            translate: mt,
        })
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let v: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        self.seen.lock().unwrap().push(v.clone());
        match v["operation"].as_str().unwrap() {
            "process_transcript_batch_v1" => {
                let gate = self.first.lock().unwrap().take();
                if let Some((entered, release)) = gate {
                    let _ = entered.send(());
                    let _ = release.await;
                }
                let cues = v["cues"].as_array().unwrap();
                let groups=(0..cues.len()).map(|i|{
                    let n=cues[i]["text"].as_str().unwrap().chars().count();
                    serde_json::json!({"cue_indices":[i],"script":{"schema_version":2,"ops":[{"op":"keep","src_span":{"start":0,"end":n},"new_text":null,"ts":null,"grounded":null,"reason":null}]},"translation":if v["target_language"]=="" {serde_json::Value::Null}else{serde_json::json!("联合批译文")}})
                }).collect::<Vec<_>>();
                Ok(
                    serde_json::to_vec(&serde_json::json!({"schema_version":1,"groups":groups}))
                        .unwrap(),
                )
            }
            op => panic!("new joint primary must not dispatch legacy/per-item operation {op}"),
        }
    }
}
#[test]
fn joint_primary_queue_batches_reuse_asr_overlap_and_do_not_repeat_individual_text_calls() {
    use linewise_core::course_batches::{CoursePreparationSpec, PreparationTranslationRecipe};
    let root = root();
    let source = root.join("joint.wav");
    write_audio(&source);
    let (asr_signal, asr_read) = mpsc::channel();
    let (asr_release, asr_wait) = futures::channel::oneshot::channel();
    let speech = speech(Some(asr_signal), Some(asr_wait), false);
    let (text_signal, text_read) = mpsc::channel();
    let (text_release, text_wait) = futures::channel::oneshot::channel();
    let text = Arc::new(JointPrimaryText {
        seen: Mutex::new(vec![]),
        first: Mutex::new(Some((text_signal, text_wait))),
    });
    let make_app = || {
        let mut app = assemble(defaults::sqlite(root.join("state.sqlite"), text.clone()).unwrap());
        app.replace_services(text.clone(), Some(speech.clone()));
        app
    };
    let mut runtime = ProcessingRuntime::start(make_app(), "joint-primary-fixture".into()).unwrap();
    let handle = runtime.handle();
    let mut original = command(&source, 8601);
    if let ProcessingCommand::AudioPcm { request, .. } = &mut original {
        request.preparation = Some(CoursePreparationSpec {
            target_language: "zh".into(),
            translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
            batch_review: None,
            text_batch_recipe: None,
        });
    }
    let job = handle
        .enqueue(original.clone(), 1, &ProcessControl::default())
        .unwrap();
    text_read.recv_timeout(Duration::from_secs(15)).unwrap();
    asr_read.recv_timeout(Duration::from_secs(15)).unwrap();
    assert!(handle
        .display(&job.command.request_id)
        .unwrap()
        .material_id
        .is_none());
    let payload: serde_json::Value = serde_json::from_slice(&job.command.payload).unwrap();
    assert_eq!(
        payload["command"]["audio_pcm"]["request"]["preparation"]["text_batch_recipe"],
        "cue_groups_and_text_v4"
    );
    text_release.send(()).unwrap();
    let id = published(&handle, &job.command.request_id);
    let first = futures::executor::block_on(async {
        handle.lock_app().await.unwrap().course(&id).unwrap()
    });
    assert_eq!(first.sentences.len(), 2);
    assert!(first
        .sentences
        .iter()
        .all(|s| s.translation.as_deref() == Some("联合批译文")));
    assert_eq!(text.seen.lock().unwrap().len(), 1);
    asr_release.send(()).unwrap();
    let done = wait(&handle, &job.command.request_id);
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    assert_eq!(text.seen.lock().unwrap().len(),2,"one combined request per small transcript fixture batch, not per sentence and no final rerun");
    assert_eq!(speech.calls.load(Ordering::SeqCst), 2);
    runtime.shutdown().unwrap();
    let mut cold = ProcessingRuntime::start(make_app(), "joint-primary-cold".into()).unwrap();
    assert_eq!(
        cold.handle()
            .enqueue(original, 2, &ProcessControl::default())
            .unwrap()
            .state,
        TaskLifecycle::Completed
    );
    assert_eq!(text.seen.lock().unwrap().len(), 2);
    assert_eq!(speech.calls.load(Ordering::SeqCst), 2);
    cold.shutdown().unwrap();
}

#[path = "support/course_batch_semantic_tail.rs"]
mod semantic_tail_tests;

#[path = "support/course_batch_thirty_minutes.rs"]
mod thirty_minute_tests;
