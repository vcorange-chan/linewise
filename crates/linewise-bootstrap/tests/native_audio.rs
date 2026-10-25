#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
//! Controlled native IO through the actual durable runtime/course pipeline.
//! This is not Android device, JNI, or model-quality acceptance.
use async_trait::async_trait;
use linewise_app::App;
use linewise_bootstrap::{
    asr_chunk_stage::{ChunkSessionError, ChunkSessionIo},
    native_audio::{NativeAudioConfig, NativeAudioPlatform},
    native_stage::{NativeCall, NativeOutcome, NativeStagePort},
    processing_queue::ProcessingCommand,
    processing_runtime::ProcessingRuntime,
    speech::AudioFileRequest,
};
use linewise_core::{
    asr_chunks::{AsrChunkPlan, AsrChunkWindow},
    cachekey::content_hash,
    native_stage::{
        NativeExecutionProcesses, NativeFileRef, NativeProcessDeathProof, NativeProcessPlatform,
        NativeStageArtifact, NativeStageKey, NativeStageOperation, NativeStageRecord,
        NativeStageState, NativeStopProof, ProcessIncarnation,
    },
    ports::StoreBundle,
    TaskLifecycle,
};
use linewise_media::process::ProcessControl;
use linewise_providers::{transport::RawProvider, ProviderError};
use std::{
    io::Write,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
struct Groups;
#[async_trait]
impl RawProvider for Groups {
    fn identity(&self) -> &str {
        "native-pipeline-groups-fixture"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        Ok(br#"{"groups":[[0]]}"#.to_vec())
    }
}
struct FailFirstGroups(AtomicUsize);
#[async_trait]
impl RawProvider for FailFirstGroups {
    fn identity(&self) -> &str {
        "native-pipeline-groups-fixture"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
            return Err(ProviderError::NotSent {
                cause: linewise_providers::NotSentCause::TransportBeforeSend {
                    detail: "controlled service unavailable".into(),
                },
            });
        }
        Ok(br#"{"groups":[[0]]}"#.to_vec())
    }
}
struct SemanticGroups(Arc<AtomicUsize>);
#[async_trait]
impl RawProvider for SemanticGroups {
    fn identity(&self) -> &str {
        "native-semantic-pipeline-fixture"
    }
    fn supports_source_text_batch(&self, _: bool) -> bool {
        true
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
        self.0.fetch_add(1, Ordering::SeqCst);
        let input: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(input["operation"], "process_source_text_batch_v1");
        let source = input["source_text"].as_str().unwrap();
        let boundary = source.find(". ").unwrap() + 1;
        Ok(serde_json::to_vec(&serde_json::json!({"schema_version":1,"sentences":[
            {"source_text":&source[..boundary],"edit_script":null,"translation":null},
            {"source_text":source[boundary..].trim_start(),"edit_script":null,"translation":null}
        ]})).unwrap())
    }
}
#[derive(Default)]
struct Native {
    unavailable: AtomicBool,
    decode: AtomicUsize,
    load: AtomicUsize,
    current: Mutex<Option<(NativeStageRecord, AsrChunkPlan)>>,
    calls: Mutex<Vec<u64>>,
    stop_gate: Option<Arc<StopGate>>,
    semantic: bool,
}
fn domain() -> NativeExecutionProcesses {
    let p = ProcessIncarnation {
        platform: NativeProcessPlatform::Android,
        boot_identity: "controlled-boot".into(),
        pid: 12,
        start_token: "controlled-start".into(),
    };
    NativeExecutionProcesses {
        coordinator: p.clone(),
        runner: p,
    }
}
fn publish(path: &Path, raw: &[u8]) {
    let mut f = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .unwrap();
    f.write_all(raw).unwrap();
    f.sync_all().unwrap();
}
impl NativeStagePort for Native {
    fn execute(&self, r: &NativeStageRecord) -> NativeCall {
        self.decode.fetch_add(1, Ordering::SeqCst);
        let NativeStageOperation::Decode { source } = &r.request.operation else {
            panic!("decode only")
        };
        let raw = std::fs::read(&source.path).unwrap();
        publish(Path::new(&r.output_path), &raw);
        NativeCall {
            artifact: Some(NativeStageArtifact {
                file: NativeFileRef {
                    path: r.output_path.clone(),
                    sha256: content_hash(&raw),
                    byte_len: raw.len() as u64,
                },
            }),
            outcome: NativeOutcome::Artifact,
            exit: Some(NativeStopProof::after_actual_exit(r.key.clone())),
        }
    }
    fn request_cancel(&self, _: &NativeStageKey) {}
    fn wait_for_exit(&self, k: &NativeStageKey) -> NativeStopProof {
        NativeStopProof::after_actual_exit(k.clone())
    }
    fn release(&self, _: &NativeStageKey) {}
}
impl ChunkSessionIo for Native {
    fn prepare(
        &self,
        r: &NativeStageRecord,
        p: &AsrChunkPlan,
        _: u64,
    ) -> Result<NativeExecutionProcesses, ChunkSessionError> {
        *self.current.lock().unwrap() = Some((r.clone(), p.clone()));
        Ok(domain())
    }
    fn load(&self, _: &NativeStageKey) -> Result<(), ChunkSessionError> {
        self.load.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn next(
        &self,
        _: &NativeStageKey,
        w: &AsrChunkWindow,
        path: &Path,
    ) -> Result<(), ChunkSessionError> {
        self.calls.lock().unwrap().push(w.index);
        if let Some(gate) = &self.stop_gate {
            if w.index == 1 && !gate.blocked.swap(true, Ordering::SeqCst) {
                wait_until(|| gate.stop_requested.load(Ordering::SeqCst));
                return Err(ChunkSessionError::Cancelled);
            }
        }
        let (r, p) = self.current.lock().unwrap().clone().unwrap();
        let text = if self.semantic {
            "First sentence. Second sentence."
        } else {
            "hello"
        };
        let response = serde_json::json!({"language":"en","segments":[{"start":0,"end":0.5,"text":text,"words":[]}]});
        let raw=serde_json::to_vec(&serde_json::json!({"version":2,"plan_id":p.id().unwrap(),"execution":r.key,"window":w,"complete":true,"response_sha256":content_hash(&serde_json::to_vec(&response).unwrap()),"response":response})).unwrap();
        publish(path, &raw);
        Ok(())
    }
    fn publish_manifest(&self, r: &NativeStageRecord, b: &[u8]) -> Result<(), ChunkSessionError> {
        publish(Path::new(&r.output_path), b);
        Ok(())
    }
    fn request_cancel(&self, _: &NativeStageKey) {
        if let Some(gate) = &self.stop_gate {
            gate.stop_requested.store(true, Ordering::SeqCst);
        }
    }
    fn close(&self, k: &NativeStageKey) -> Option<NativeStopProof> {
        if let Some(gate) = &self.stop_gate {
            if gate.blocked.load(Ordering::SeqCst) {
                gate.closing.store(true, Ordering::SeqCst);
                wait_until(|| gate.allow_exit.load(Ordering::SeqCst));
            }
        }
        Some(NativeStopProof::after_actual_exit(k.clone()))
    }
    fn wait_for_exit(&self, k: &NativeStageKey) -> NativeStopProof {
        NativeStopProof::after_actual_exit(k.clone())
    }
    fn release(&self, _: &NativeStageKey) {}
}
struct Platform(Arc<Native>);
impl NativeAudioPlatform for Platform {
    fn decode_port(&self) -> Result<Arc<dyn NativeStagePort>, String> {
        if self.0.unavailable.load(Ordering::SeqCst) {
            return Err("bridge removed".into());
        }
        Ok(self.0.clone())
    }
    fn chunk_io(&self) -> Result<Arc<dyn ChunkSessionIo>, String> {
        if self.0.unavailable.load(Ordering::SeqCst) {
            return Err("bridge removed".into());
        }
        Ok(self.0.clone())
    }
    fn recipe_hash(&self) -> String {
        content_hash(b"controlled-native-recipe")
    }
    fn processes(&self) -> Result<NativeExecutionProcesses, String> {
        if self.0.unavailable.load(Ordering::SeqCst) {
            return Err("bridge removed".into());
        }
        Ok(domain())
    }
    fn prove_old_exit(
        &self,
        _: &NativeStageKey,
        _: &NativeExecutionProcesses,
    ) -> Option<NativeProcessDeathProof> {
        None
    }
}
#[test]
fn native_source_runs_under_one_queue_job_and_completed_request_replays_after_inputs_removed() {
    run_pipeline(false);
}
#[test]
fn saved_asr_response_resumes_course_without_model_or_registered_native_bridge() {
    run_pipeline(true);
}
#[test]
fn native_v5_ctc_reaches_shared_alignment_and_unavailable_platform_preserves_course() {
    run_pipeline_with_alignment(false, true);
}
fn run_pipeline(fail_after_asr: bool) {
    run_pipeline_with_alignment(fail_after_asr, false);
}
fn run_pipeline_with_alignment(fail_after_asr: bool, semantic: bool) {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/native-audio-pipeline-tests")
        .join(format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let source = root.join("input.wav");
    let model = root.join("model.bin");
    let mut pcm = Vec::new();
    pcm.extend(b"RIFF");
    pcm.extend(16_036u32.to_le_bytes());
    pcm.extend(b"WAVEfmt ");
    pcm.extend(16u32.to_le_bytes());
    pcm.extend(1u16.to_le_bytes());
    pcm.extend(1u16.to_le_bytes());
    pcm.extend(8_000u32.to_le_bytes());
    pcm.extend(16_000u32.to_le_bytes());
    pcm.extend(2u16.to_le_bytes());
    pcm.extend(16u16.to_le_bytes());
    pcm.extend(b"data");
    pcm.extend(16_000u32.to_le_bytes());
    pcm.resize(16_044, 0);
    std::fs::write(&source, &pcm).unwrap();
    std::fs::write(&model, b"controlled-model").unwrap();
    let path = root.join("state.sqlite");
    let stores = linewise_storage::SqliteStores::open(&path).unwrap();
    let store_reader = linewise_storage::SqliteStores::open(&path).unwrap();
    let native = Arc::new(Native {
        semantic,
        ..Default::default()
    });
    let semantic_calls = Arc::new(AtomicUsize::new(0));
    let provider: Arc<dyn RawProvider> = if semantic {
        Arc::new(SemanticGroups(semantic_calls.clone()))
    } else if fail_after_asr {
        Arc::new(FailFirstGroups(AtomicUsize::new(0)))
    } else {
        Arc::new(Groups)
    };
    let mut runtime = ProcessingRuntime::start_suspended_with_native(
        App::new(stores, provider.clone()),
        "native-pipeline".into(),
        Arc::new(Platform(native.clone())),
    )
    .unwrap();
    let handle = runtime.handle();
    futures::executor::block_on(handle.replace_provider(provider)).unwrap();
    let command = ProcessingCommand::NativeAudioSource {
        request: AudioFileRequest {
            sentence_policy: None,
            preparation: semantic.then(|| linewise_core::course_batches::CoursePreparationSpec {
                target_language: String::new(),
                translation_recipe:
                    linewise_core::course_batches::PreparationTranslationRecipe::NeighborContextV1,
                batch_review: Some(linewise_core::course_batches::BatchReviewSpec {
                    mode: linewise_core::course_batches::BatchReviewMode::Disabled,
                    thinking_recipe: None,
                }),
                text_batch_recipe: Some(
                    linewise_core::text_batch::BatchTextRecipe::SemanticTextFirstV5,
                ),
            }),
            idempotency_key: "019a0000-0000-7000-8000-000000007654".into(),
            pcm_path: source.clone(),
            language: "en".into(),
        },
        config: NativeAudioConfig {
            offline_alignment: semantic.then(|| {
                linewise_bootstrap::native_alignment::NativeCtcConfig {
                    model_path: root.join("ctc-not-loaded.onnx"),
                    job_root: root.join("ctc-jobs"),
                    decode: None,
                    acoustic: None,
                    evaluation: None,
                }
            }),
            model_path: model.clone(),
            job_root: root.join("jobs"),
        },
    };
    let job = handle
        .enqueue(command.clone(), 0, &ProcessControl::default())
        .unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let waiting = handle.clone();
    let id = job.command.request_id.clone();
    std::thread::spawn(move || {
        tx.send(futures::executor::block_on(waiting.wait(&id)))
            .unwrap()
    });
    let mut completed = rx
        .recv_timeout(std::time::Duration::from_secs(15))
        .unwrap()
        .unwrap();
    if fail_after_asr {
        assert_ne!(completed.state, TaskLifecycle::Completed);
        assert_eq!(native.decode.load(Ordering::SeqCst), 1);
        assert_eq!(native.load.load(Ordering::SeqCst), 1);
        std::fs::remove_file(&model).unwrap();
        native.unavailable.store(true, Ordering::SeqCst);
        handle
            .resume(&job.command.request_id, completed.revision)
            .unwrap();
        completed = futures::executor::block_on(handle.wait(&job.command.request_id)).unwrap();
    }
    assert_eq!(completed.state, TaskLifecycle::Completed);
    assert_eq!(native.decode.load(Ordering::SeqCst), 1);
    assert_eq!(native.load.load(Ordering::SeqCst), 1);
    let stages = store_reader
        .native_stages
        .list_for_job(&job.command.request_id)
        .unwrap();
    assert_eq!(stages.len(), 2);
    assert!(stages
        .iter()
        .all(|s| s.state == NativeStageState::Stopped && s.stop.is_some() && s.artifact.is_some()));
    let result: serde_json::Value =
        serde_json::from_slice(completed.result.as_ref().unwrap()).unwrap();
    let material = store_reader
        .materials
        .get(result["material_id"].as_str().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(
        material.raw.cues[0].text,
        if semantic {
            "First sentence. Second sentence."
        } else {
            "hello"
        }
    );
    if semantic {
        assert_eq!(semantic_calls.load(Ordering::SeqCst), 1);
        let sql = rusqlite::Connection::open(&path).unwrap();
        let mut statement = sql.prepare("SELECT bytes FROM raw_responses").unwrap();
        let bodies = statement
            .query_map([], |r| r.get::<_, Vec<u8>>(0))
            .unwrap()
            .map(|r| serde_json::from_slice::<serde_json::Value>(&r.unwrap()).unwrap())
            .collect::<Vec<_>>();
        assert!(bodies
            .iter()
            .any(|v| v["reason"] == "alignment_evaluation_unavailable"));
        // The existing platform fixture deliberately cannot align. This proves
        // provider/platform wiring and safe coarse publication, not CTC quality.
    }
    for stage in stages {
        assert!(store_reader
            .native_stages
            .execution_process(&stage.key)
            .unwrap()
            .is_some());
    }
    std::fs::remove_file(source).unwrap();
    if model.exists() {
        std::fs::remove_file(model).unwrap();
    }
    let app_handle = handle.app();
    let mut app = futures::executor::block_on(app_handle.lock());
    let ProcessingCommand::NativeAudioSource { request, config } = command else {
        unreachable!()
    };
    let replayed = futures::executor::block_on(linewise_bootstrap::native_audio::process_source(
        &mut app,
        request,
        config,
        &completed,
        Arc::new(Platform(native.clone())),
        1,
    ))
    .unwrap();
    assert_eq!(serde_json::to_value(replayed).unwrap(), result);
    drop(app);
    let replay = handle.get(&job.command.request_id).unwrap().unwrap();
    assert_eq!(replay.result, completed.result);
    assert_eq!(native.decode.load(Ordering::SeqCst), 1);
    assert_eq!(native.load.load(Ordering::SeqCst), 1);
    if semantic {
        assert_eq!(semantic_calls.load(Ordering::SeqCst), 1);
    }
    runtime.shutdown().unwrap();
    drop(store_reader);
    let reopened: StoreBundle = linewise_storage::SqliteStores::open(path).unwrap();
    assert_eq!(
        reopened
            .queue
            .get(&job.command.request_id)
            .unwrap()
            .unwrap()
            .result,
        completed.result
    );
}

#[derive(Default)]
struct StopGate {
    blocked: AtomicBool,
    stop_requested: AtomicBool,
    closing: AtomicBool,
    allow_exit: AtomicBool,
}
fn wait_until(mut ready: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !ready() {
        assert!(
            std::time::Instant::now() < deadline,
            "controlled native gate timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}
struct TwoGroups;
#[async_trait]
impl RawProvider for TwoGroups {
    fn identity(&self) -> &str {
        "two-chunk-groups-fixture"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        Ok(br#"{"groups":[[0],[1]]}"#.to_vec())
    }
}
#[test]
fn native_shutdown_preserves_prefix_and_reopen_resumes_without_repeating_saved_chunk() {
    stop_second_chunk(false);
}
#[test]
fn explicit_native_cancel_waits_for_exit_and_remains_terminal_after_reopen() {
    stop_second_chunk(true);
}
fn stop_second_chunk(user_cancel: bool) {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/native-audio-shutdown-tests")
        .join(format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let source = root.join("31-seconds.wav");
    let frames = 8_000u32 * 31;
    let mut pcm = Vec::new();
    pcm.extend(b"RIFF");
    pcm.extend((36 + frames * 2).to_le_bytes());
    pcm.extend(b"WAVEfmt ");
    pcm.extend(16u32.to_le_bytes());
    pcm.extend(1u16.to_le_bytes());
    pcm.extend(1u16.to_le_bytes());
    pcm.extend(8_000u32.to_le_bytes());
    pcm.extend(16_000u32.to_le_bytes());
    pcm.extend(2u16.to_le_bytes());
    pcm.extend(16u16.to_le_bytes());
    pcm.extend(b"data");
    pcm.extend((frames * 2).to_le_bytes());
    pcm.resize(44 + frames as usize * 2, 0);
    std::fs::write(&source, pcm).unwrap();
    let model = root.join("controlled-model.bin");
    std::fs::write(&model, b"controlled model identity only; not loaded").unwrap();
    let path = root.join("state.sqlite");
    let reader = linewise_storage::SqliteStores::open(&path).unwrap();
    let gate = Arc::new(StopGate::default());
    let native = Arc::new(Native {
        stop_gate: Some(gate.clone()),
        ..Default::default()
    });
    let open = |owner: &str| {
        let stores = linewise_storage::SqliteStores::open(&path).unwrap();
        let runtime = ProcessingRuntime::start_suspended_with_native(
            App::new(stores, Arc::new(TwoGroups)),
            owner.into(),
            Arc::new(Platform(native.clone())),
        )
        .unwrap();
        futures::executor::block_on(runtime.handle().replace_provider(Arc::new(TwoGroups)))
            .unwrap();
        runtime
    };
    let runtime = open("before-close");
    let handle = runtime.handle();
    let key = "019a0000-0000-7000-8000-000000007655";
    handle
        .enqueue(
            ProcessingCommand::NativeAudioSource {
                request: AudioFileRequest {
                    sentence_policy: None,
                    preparation: None,
                    idempotency_key: key.into(),
                    pcm_path: source,
                    language: "en".into(),
                },
                config: NativeAudioConfig {
                    offline_alignment: None,
                    model_path: model,
                    job_root: root.join("jobs"),
                },
            },
            0,
            &ProcessControl::default(),
        )
        .unwrap();
    wait_until(|| gate.blocked.load(Ordering::SeqCst));
    let stages = reader.native_stages.list_for_job(key).unwrap();
    let stage = stages
        .iter()
        .find(|s| {
            s.request.operation.kind() == linewise_core::native_stage::NativeStageKind::Transcribe
        })
        .unwrap();
    let stage_key = stage.key.clone();
    let plan_id = native
        .current
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .1
        .id()
        .unwrap();
    let plan = reader.asr_chunks.journal(&plan_id).unwrap().unwrap();
    let prefix = reader.asr_chunks.raw_chunk(&plan_id, 0).unwrap().unwrap();
    assert_eq!(plan.cursor.next_index, 1);
    if user_cancel {
        let job = handle.get(key).unwrap().unwrap();
        assert_eq!(
            handle.cancel(key, job.revision).unwrap().state,
            TaskLifecycle::Cancelling
        );
    }
    let (done, complete) = std::sync::mpsc::channel();
    let closing = std::thread::spawn(move || {
        let mut runtime = runtime;
        done.send(runtime.shutdown()).unwrap();
    });
    wait_until(|| gate.closing.load(Ordering::SeqCst));
    assert!(matches!(
        complete.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));
    let stopping = reader.queue.get(key).unwrap().unwrap();
    assert_eq!(stopping.cancel_requested, user_cancel);
    assert_eq!(
        stopping.state,
        if user_cancel {
            TaskLifecycle::Cancelling
        } else {
            TaskLifecycle::Active
        }
    );
    assert_ne!(
        reader.native_stages.get(&stage_key).unwrap().unwrap().state,
        NativeStageState::Stopped
    );
    let competitor = ProcessingRuntime::start(
        App::new(
            linewise_storage::SqliteStores::open(&path).unwrap(),
            Arc::new(TwoGroups),
        ),
        "too-early".into(),
    );
    assert!(
        competitor.is_err(),
        "the OS worker lock must remain held until actual exit"
    );
    gate.allow_exit.store(true, Ordering::SeqCst);
    complete
        .recv_timeout(std::time::Duration::from_secs(15))
        .unwrap()
        .unwrap();
    closing.join().unwrap();
    let stopped = reader.native_stages.get(&stage_key).unwrap().unwrap();
    assert_eq!(stopped.state, NativeStageState::Stopped);
    assert!(stopped.stop.is_some());
    let paused = reader.queue.get(key).unwrap().unwrap();
    assert_eq!(paused.cancel_requested, user_cancel);
    assert_eq!(
        paused.state,
        if user_cancel {
            TaskLifecycle::Cancelled
        } else {
            TaskLifecycle::NeedsManual
        }
    );
    assert_eq!(
        reader.asr_chunks.raw_chunk(&plan_id, 0).unwrap().unwrap(),
        prefix
    );
    let mut reopened = open("after-close");
    let fresh = reopened.handle();
    if user_cancel {
        assert!(fresh.resume(key, paused.revision).is_err());
        assert_eq!(*native.calls.lock().unwrap(), vec![0, 1]);
        assert_eq!(
            fresh.get(key).unwrap().unwrap().state,
            TaskLifecycle::Cancelled
        );
    } else {
        fresh.resume(key, paused.revision).unwrap();
        wait_until(|| {
            matches!(
                fresh.get(key).unwrap().unwrap().state,
                TaskLifecycle::Completed
                    | TaskLifecycle::NeedsManual
                    | TaskLifecycle::AwaitingRetry
                    | TaskLifecycle::Cancelled
            )
        });
        let completed = fresh.get(key).unwrap().unwrap();
        assert_eq!(
            completed.state,
            TaskLifecycle::Completed,
            "{:?}",
            completed.failure
        );
        assert_eq!(*native.calls.lock().unwrap(), vec![0, 1, 1]);
        assert_eq!(native.decode.load(Ordering::SeqCst), 1);
        assert_eq!(
            reader.asr_chunks.raw_chunk(&plan_id, 0).unwrap().unwrap(),
            prefix
        );
        let journal = reader.asr_chunks.journal(&plan_id).unwrap().unwrap();
        assert_eq!(journal.cursor.next_index, 2);
    }
    reopened.shutdown().unwrap();
}
