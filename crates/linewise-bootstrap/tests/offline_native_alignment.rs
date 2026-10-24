#![cfg(all(windows, feature = "factory-media", feature = "factory-sqlite"))]
//! Declared CTC responses over real SQLite, queue, native-stage and media IO.
//! ASR raw is durably seeded; no Whisper, ONNX model, Python or cloud is run.
use async_trait::async_trait;
use linewise_app::App;
use linewise_bootstrap::{
    asr_chunk_stage::ChunkSessionIo,
    native_alignment::NativeCtcConfig,
    native_audio::NativeAudioPlatform,
    native_stage::{NativeCall, NativeOutcome, NativeStagePort},
    processing_queue::{ProcessingCommand, QueueIngress},
    processing_runtime::{ProcessingHandle, ProcessingRuntime},
    speech::{whisper_provider, AudioFileRequest, WhisperConfig, WhisperRuntime},
};
use linewise_core::{
    cachekey::content_hash,
    dispatch_audit::{DispatchAuditEntry, DispatchAuditEvent},
    execution::Checkpoint,
    native_stage::{
        NativeExecutionProcesses, NativeFileRef, NativeProcessDeathProof, NativeProcessPlatform,
        NativeStageArtifact, NativeStageKey, NativeStageOperation, NativeStageRecord,
        NativeStageState, NativeStopProof, ProcessIncarnation,
    },
    ports::{CheckpointRepo, StorageError, StoreBundle},
    processing_queue::ProcessingJob,
    DispatchStep, TaskLifecycle,
};
use linewise_media::process::ProcessControl;
use linewise_providers::{transport::RawProvider, ProviderError};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc,
    },
};

const ID: &str = "019a0000-0000-7000-8000-000000009571";
struct NoCloud;
#[async_trait]
impl RawProvider for NoCloud {
    fn identity(&self) -> &str {
        "must-not-dispatch-offline-ctc-control"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        panic!("offline audio must never dispatch a cloud provider")
    }
}

struct Native {
    calls: AtomicUsize,
    // 0: declared aligned evidence; 1: declared low-confidence failure;
    // 2: confirmed native exit with no raw result (ambiguous parent outcome).
    mode: AtomicUsize,
    unavailable: AtomicBool,
}
impl NativeStagePort for Native {
    fn execute(&self, record: &NativeStageRecord) -> NativeCall {
        assert!(!self.unavailable.load(Ordering::SeqCst));
        self.calls.fetch_add(1, Ordering::SeqCst);
        let NativeStageOperation::Align { sentences, .. } = &record.request.operation else {
            panic!("the offline CTC adapter must not decode or transcribe")
        };
        let mode = self.mode.load(Ordering::SeqCst);
        if mode == 2 {
            std::thread::spawn(|| ()).join().unwrap();
            return NativeCall {
                artifact: None,
                outcome: NativeOutcome::Failed,
                exit: Some(NativeStopProof::after_actual_exit(record.key.clone())),
            };
        }
        let raw = if mode == 1 {
            serde_json::to_vec(&json!({
                "status":"failed", "subtitle":null, "reason":"ctc_evidence_below_threshold"
            }))
            .unwrap()
        } else {
            let cues: Vec<_> = sentences
                .iter()
                .enumerate()
                .map(|(index, text)| {
                    let tokens: Vec<_> = text.split_whitespace().collect();
                    let start = index as u64 * 1000;
                    let words: Vec<_> = tokens
                        .iter()
                        .enumerate()
                        .map(|(word, token)| {
                            json!({"text":token,"start_ms":start+word as u64*400,
                        "end_ms":start+word as u64*400+350,"confidence":1.0})
                        })
                        .collect();
                    json!({"id":index,"start_ms":start,"end_ms":start+900,
                    "end_estimated":false,"text":text,"words":words})
                })
                .collect();
            serde_json::to_vec(&json!({"status":"aligned", "reason":null,
                "subtitle":{"lang":"en","cues":cues}}))
            .unwrap()
        };
        let output = record.output_path.clone();
        let raw = std::thread::spawn(move || {
            let mut file = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(output)
                .unwrap();
            file.write_all(&raw).unwrap();
            file.sync_all().unwrap();
            raw
        })
        .join()
        .unwrap();
        NativeCall {
            artifact: Some(NativeStageArtifact {
                file: NativeFileRef {
                    path: record.output_path.clone(),
                    sha256: content_hash(&raw),
                    byte_len: raw.len() as u64,
                },
            }),
            outcome: NativeOutcome::Artifact,
            exit: Some(NativeStopProof::after_actual_exit(record.key.clone())),
        }
    }
    fn request_cancel(&self, _: &NativeStageKey) {}
    fn wait_for_exit(&self, _: &NativeStageKey) -> NativeStopProof {
        panic!("controlled call is joined")
    }
    fn release(&self, _: &NativeStageKey) {}
}
struct Platform(Arc<Native>);
impl NativeAudioPlatform for Platform {
    fn decode_port(&self) -> Result<Arc<dyn NativeStagePort>, String> {
        if self.0.unavailable.load(Ordering::SeqCst) {
            Err("controlled native adapter unavailable".into())
        } else {
            Ok(self.0.clone())
        }
    }
    fn chunk_io(&self) -> Result<Arc<dyn ChunkSessionIo>, String> {
        panic!("Windows offline ASR must keep its existing chunk factory")
    }
    fn recipe_hash(&self) -> String {
        content_hash(b"unused controlled ASR")
    }
    fn alignment_recipe_hash(&self) -> Result<String, String> {
        if self.0.unavailable.load(Ordering::SeqCst) {
            Err("controlled CTC runtime unavailable".into())
        } else {
            Ok(content_hash(b"controlled offline CTC recipe"))
        }
    }
    fn processes(&self) -> Result<NativeExecutionProcesses, String> {
        let current = ProcessIncarnation {
            platform: NativeProcessPlatform::Android,
            boot_identity: "controlled-boot".into(),
            pid: 12,
            start_token: "controlled-current".into(),
        };
        Ok(NativeExecutionProcesses {
            coordinator: current.clone(),
            runner: current,
        })
    }
    fn prove_old_exit(
        &self,
        _: &NativeStageKey,
        _: &NativeExecutionProcesses,
    ) -> Option<NativeProcessDeathProof> {
        None
    }
}

struct LoseCtcResponseOnce {
    inner: Arc<dyn CheckpointRepo>,
    enabled: Arc<AtomicBool>,
}
impl CheckpointRepo for LoseCtcResponseOnce {
    fn latest(&self, task: &str) -> Result<Option<Checkpoint>, StorageError> {
        self.inner.latest(task)
    }
    fn save(&self, cp: &Checkpoint) -> Result<(), StorageError> {
        self.inner.save(cp)
    }
    fn save_response(&self, cp: &Checkpoint, bytes: &[u8]) -> Result<(), StorageError> {
        let is_ctc = serde_json::from_slice::<Value>(bytes).is_ok_and(|v| v["status"] == "aligned");
        if is_ctc && self.enabled.swap(false, Ordering::SeqCst) {
            return Err(StorageError::Io(
                "controlled checkpoint response acknowledgement loss".into(),
            ));
        }
        self.inner.save_response(cp, bytes)
    }
    fn raw_response(&self, task: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.inner.raw_response(task)
    }
    fn trace(&self, task: &str) -> Result<Vec<Checkpoint>, StorageError> {
        self.inner.trace(task)
    }
    fn dispatch_audit(&self, task: &str) -> Result<Vec<DispatchAuditEntry>, StorageError> {
        self.inner.dispatch_audit(task)
    }
    fn append_dispatch_audit(&self, entry: &DispatchAuditEntry) -> Result<(), StorageError> {
        self.inner.append_dispatch_audit(entry)
    }
}

struct Fixture {
    root: PathBuf,
    db: PathBuf,
    command: ProcessingCommand,
    asr_task: String,
    asr_raw: Vec<u8>,
    asr_trace: Vec<u8>,
    asr_audit: Vec<u8>,
}
impl Fixture {
    fn new(pcm: bool, needs_alignment: bool, model_present: bool) -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "linewise-offline-ctc-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("selected-source.wav");
        let mut wave = b"RIFF".to_vec();
        wave.extend(64036_u32.to_le_bytes());
        wave.extend(b"WAVEfmt ");
        wave.extend(16_u32.to_le_bytes());
        wave.extend(1_u16.to_le_bytes());
        wave.extend(1_u16.to_le_bytes());
        wave.extend(16000_u32.to_le_bytes());
        wave.extend(32000_u32.to_le_bytes());
        wave.extend(2_u16.to_le_bytes());
        wave.extend(16_u16.to_le_bytes());
        wave.extend(b"data");
        wave.extend(64000_u32.to_le_bytes());
        wave.resize(64044, 0);
        std::fs::write(&source, &wave).unwrap();
        let model = root.join("ctc.onnx");
        if model_present {
            std::fs::write(&model, b"declared CTC fixture, not model weights").unwrap();
        }
        let config = WhisperConfig {
            executable: root.join("absent-whisper-worker.exe"),
            ffmpeg: "unused-for-wav.exe".into(),
            ffprobe_path: None,
            model_dir: root.join("absent-whisper-model"),
            model: "absent.bin".into(),
            job_root: root.join("speech"),
            runtime: Some(WhisperRuntime::WhisperCppCudaOfflineV1),
            offline_alignment: Some(NativeCtcConfig {
                evaluation: None,
                model_path: model,
                job_root: root.join("ctc"),
                decode: None,
                acoustic: None,
            }),
        };
        let asr_identity = whisper_provider(config.clone())
            .unwrap()
            .identity()
            .to_owned();
        let request = AudioFileRequest {
            sentence_policy: None,
            preparation: None,
            idempotency_key: ID.into(),
            pcm_path: source,
            language: "en".into(),
        };
        let command = if pcm {
            ProcessingCommand::AudioPcm { request, config }
        } else {
            ProcessingCommand::AudioSource { request, config }
        };
        let db = root.join("state.sqlite");
        let stores = linewise_storage::SqliteStores::open(&db).unwrap();
        let checkpoints = stores.checkpoints.clone();
        let mut app = App::new(stores, Arc::new(NoCloud));
        app.replace_services(Arc::new(NoCloud), Some(Arc::new(NoCloud)));
        QueueIngress::from_app(&app)
            .enqueue(command.clone(), 100, &ProcessControl::default())
            .unwrap_or_else(|error| {
                panic!("fixture enqueue failed at {}: {error}", root.display())
            });
        let source_hash = content_hash(&wave);
        let logical = serde_json::to_vec(&json!({"operation":"transcribe_audio",
            "audio_path":format!("linewise-local-v1:sha256:{source_hash}"),"source_hash":source_hash,"language":"en"})).unwrap();
        let request_hash = content_hash(&logical);
        let asr_task = content_hash(format!("{asr_identity}:{request_hash}").as_bytes());
        let text = if needs_alignment {
            "One sentence. Next sentence."
        } else {
            "One sentence."
        };
        let asr_raw = serde_json::to_vec(
            &json!({"language":"en","segments":[{"start":0.0,"end":2.0,"text":text}]}),
        )
        .unwrap();
        let mut cp = Checkpoint {
            task_id: asr_task.clone(),
            request_hash: request_hash.clone(),
            step: DispatchStep::Dispatched,
            response_hash: None,
        };
        checkpoints.save(&cp).unwrap();
        cp.step = DispatchStep::Sent;
        checkpoints.save(&cp).unwrap();
        checkpoints
            .append_dispatch_audit(&DispatchAuditEntry {
                task_id: asr_task.clone(),
                request_hash: request_hash.clone(),
                attempt: 1,
                event: DispatchAuditEvent::Intent,
            })
            .unwrap();
        cp.step = DispatchStep::ResponsePersisted;
        cp.response_hash = Some(content_hash(&asr_raw));
        checkpoints.save_response(&cp, &asr_raw).unwrap();
        checkpoints
            .append_dispatch_audit(&DispatchAuditEntry {
                task_id: asr_task.clone(),
                request_hash,
                attempt: 1,
                event: DispatchAuditEvent::ResponsePersisted {
                    response_hash: content_hash(&asr_raw),
                },
            })
            .unwrap();
        let asr_trace = serde_json::to_vec(&checkpoints.trace(&asr_task).unwrap()).unwrap();
        let asr_audit =
            serde_json::to_vec(&checkpoints.dispatch_audit(&asr_task).unwrap()).unwrap();
        drop(app);
        drop(checkpoints);
        Self {
            root,
            db,
            command,
            asr_task,
            asr_raw,
            asr_trace,
            asr_audit,
        }
    }
    fn stores(&self) -> StoreBundle {
        linewise_storage::SqliteStores::open(&self.db).unwrap()
    }
    fn start(
        &self,
        native: Arc<Native>,
        lose: Arc<AtomicBool>,
    ) -> (ProcessingRuntime, ProcessingHandle) {
        let mut stores = self.stores();
        stores.checkpoints = Arc::new(LoseCtcResponseOnce {
            inner: stores.checkpoints,
            enabled: lose,
        });
        let app = App::new(stores, Arc::new(NoCloud));
        let runtime = ProcessingRuntime::start_suspended_with_native(
            app,
            format!(
                "offline-ctc-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ),
            Arc::new(Platform(native)),
        )
        .unwrap();
        let handle = runtime.handle();
        futures::executor::block_on(handle.replace_provider(Arc::new(NoCloud))).unwrap();
        (runtime, handle)
    }
    fn wait(&self, handle: &ProcessingHandle) -> ProcessingJob {
        futures::executor::block_on(handle.wait(ID)).unwrap()
    }
    fn assert_asr_unchanged(&self) {
        let stores = self.stores();
        assert_eq!(
            stores
                .checkpoints
                .raw_response(&self.asr_task)
                .unwrap()
                .unwrap(),
            self.asr_raw
        );
        assert_eq!(
            serde_json::to_vec(&stores.checkpoints.trace(&self.asr_task).unwrap()).unwrap(),
            self.asr_trace
        );
        assert_eq!(
            serde_json::to_vec(&stores.checkpoints.dispatch_audit(&self.asr_task).unwrap())
                .unwrap(),
            self.asr_audit
        );
        assert!(!self.root.join("absent-whisper-worker.exe").exists());
    }
    fn raw_count(&self) -> u64 {
        rusqlite::Connection::open(&self.db)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM raw_responses", [], |row| row.get(0))
            .unwrap()
    }
    fn raw_rows(&self) -> Vec<(String, Vec<u8>)> {
        let connection = rusqlite::Connection::open(&self.db).unwrap();
        let mut query = connection
            .prepare("SELECT hash,bytes FROM raw_responses ORDER BY hash")
            .unwrap();
        let rows = query
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap();
        rows.map(Result::unwrap).collect()
    }
    fn completed_receipts(&self, table: &str) -> Vec<Vec<u8>> {
        assert!(matches!(table, "processing_commands" | "file_commands"));
        let connection = rusqlite::Connection::open(&self.db).unwrap();
        let mut query = connection
            .prepare(&format!(
                "SELECT result FROM {table} WHERE result IS NOT NULL ORDER BY rowid"
            ))
            .unwrap();
        let rows = query.query_map([], |row| row.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }
    fn model(&self) -> PathBuf {
        self.root.join("ctc.onnx")
    }
    fn cleanup(self) {
        std::fs::remove_dir_all(self.root).unwrap();
    }
}
fn native(mode: usize) -> Arc<Native> {
    Arc::new(Native {
        calls: AtomicUsize::new(0),
        mode: AtomicUsize::new(mode),
        unavailable: AtomicBool::new(false),
    })
}
fn stop(mut runtime: ProcessingRuntime, handle: ProcessingHandle) {
    runtime.shutdown().unwrap();
    drop(handle);
    drop(runtime);
}

#[test]
fn selected_but_missing_ctc_does_not_block_reliable_asr_and_only_changes_outer_identity() {
    for pcm in [false, true] {
        let fixture = Fixture::new(pcm, false, false);
        let native = native(0);
        native.unavailable.store(true, Ordering::SeqCst);
        let (runtime, handle) = fixture.start(native.clone(), Arc::new(AtomicBool::new(false)));
        let done = fixture.wait(&handle);
        assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
        assert_eq!(native.calls.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.raw_count(), 1);
        fixture.assert_asr_unchanged();
        let stores = fixture.stores();
        assert!(stores.native_stages.alignment_model(ID).unwrap().is_none());
        assert!(stores
            .native_stages
            .alignment_unavailable(ID)
            .unwrap()
            .is_none());
        let app = futures::executor::block_on(handle.lock_app()).unwrap();
        let mut changed = fixture.command.clone();
        let config = match &mut changed {
            ProcessingCommand::AudioSource { config, .. }
            | ProcessingCommand::AudioPcm { config, .. } => config,
            _ => unreachable!(),
        };
        let before = whisper_provider(config.clone())
            .unwrap()
            .identity()
            .to_owned();
        config.offline_alignment = None;
        assert_eq!(before, whisper_provider(config.clone()).unwrap().identity());
        assert!(QueueIngress::from_app(&app)
            .enqueue(changed, 200, &ProcessControl::default())
            .unwrap_err()
            .contains("conflicts"));
        drop(app);
        drop(stores);
        stop(runtime, handle);
        fixture.cleanup();
    }
}

#[test]
fn missing_ctc_is_not_sent_and_cold_resume_aligns_without_whisper_or_external_source() {
    for pcm in [false, true] {
        let fixture = Fixture::new(pcm, true, false);
        let native = native(0);
        let (runtime, handle) = fixture.start(native.clone(), Arc::new(AtomicBool::new(false)));
        let failed = fixture.wait(&handle);
        assert_ne!(failed.state, TaskLifecycle::Completed);
        assert_eq!(native.calls.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.raw_count(), 1);
        fixture.assert_asr_unchanged();
        let stores = fixture.stores();
        assert!(stores
            .native_stages
            .alignment_unavailable(ID)
            .unwrap()
            .is_none());
        assert!(stores.native_stages.alignment_model(ID).unwrap().is_none());
        drop(stores);
        stop(runtime, handle);
        std::fs::remove_file(fixture.root.join("selected-source.wav")).unwrap();
        std::fs::write(fixture.model(), b"declared CTC fixture, not model weights").unwrap();
        let (runtime, handle) = fixture.start(native.clone(), Arc::new(AtomicBool::new(false)));
        handle.resume(ID, failed.revision).unwrap();
        let done = fixture.wait(&handle);
        assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
        assert_eq!(native.calls.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.raw_count(), 2);
        fixture.assert_asr_unchanged();
        let app = futures::executor::block_on(handle.lock_app()).unwrap();
        let result: Value = serde_json::from_slice(done.result.as_ref().unwrap()).unwrap();
        let material = app
            .material(result["material_id"].as_str().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(material.raw.cues.len(), 1);
        assert_eq!(material.raw.cues[0].text, "One sentence. Next sentence.");
        assert_eq!(material.sentences.len(), 2);
        let assets = app.media_assets(&material.material_id).unwrap().unwrap();
        assert_eq!(
            assets.contract.source_pcm_samples,
            assets.contract.rendered_pcm_samples
        );
        drop(app);
        stop(runtime, handle);
        fixture.cleanup();
    }
}

#[test]
fn saved_ctc_quality_failure_is_replayed_without_whisper_or_another_alignment() {
    for pcm in [false, true] {
        let fixture = Fixture::new(pcm, true, true);
        let native = native(1);
        let (runtime, handle) = fixture.start(native.clone(), Arc::new(AtomicBool::new(false)));
        let first = fixture.wait(&handle);
        assert_eq!(first.state, TaskLifecycle::Completed, "{:?}", first.failure);
        assert_eq!(native.calls.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.raw_count(), 2);
        fixture.assert_asr_unchanged();
        // ADR13 retains the reliable original [0,2000] Whisper range. Failed
        // CTC supplies no usable internal boundary, so neither sentence may be
        // cut using invented timing or a rejected word candidate.
        let first_result: Value = serde_json::from_slice(first.result.as_ref().unwrap()).unwrap();
        let material_id = first_result["material_id"].as_str().unwrap();
        let app = futures::executor::block_on(handle.lock_app()).unwrap();
        let material = app.material(material_id).unwrap().unwrap();
        assert_eq!(material.raw.cues.len(), 1);
        assert_eq!(material.raw.cues[0].text, "One sentence. Next sentence.");
        assert_eq!(
            (material.raw.cues[0].start_ms, material.raw.cues[0].end_ms),
            (0, 2000)
        );
        assert_eq!(material.sentences.len(), 1);
        let coarse = &material.sentences[0];
        assert_eq!(coarse.raw_text, "One sentence. Next sentence.");
        assert_eq!((coarse.start_ms, coarse.end_ms), (0, 2000));
        assert_eq!(coarse.fidelity, linewise_core::SplitFidelity::Degraded);
        assert!(coarse.words.is_empty());
        assert!(!app.course(material_id).unwrap().reading_only);
        assert!(app.course(material_id).unwrap().sentences[0]
            .fallback_reason
            .as_ref()
            .is_some_and(|reason| reason.contains("粗块")));
        let assets = app.media_assets(material_id).unwrap().unwrap();
        assert_eq!(
            assets.contract.source_pcm_samples,
            assets.contract.rendered_pcm_samples
        );
        assert!(std::path::Path::new(&assets.raw_audio_path).is_file());
        assert!(std::path::Path::new(&assets.clean_audio_path).is_file());
        drop(app);
        let original_raw = fixture.raw_rows();
        let original_stages =
            serde_json::to_vec(&fixture.stores().native_stages.list_for_job(ID).unwrap()).unwrap();
        let processing_receipts = fixture.completed_receipts("processing_commands");
        let file_receipts = fixture.completed_receipts("file_commands");
        assert!(!processing_receipts.is_empty());
        assert!(!file_receipts.is_empty());
        assert!(processing_receipts
            .iter()
            .any(|bytes| Some(bytes) == first.result.as_ref()));
        assert!(file_receipts
            .iter()
            .any(|bytes| Some(bytes) == first.result.as_ref()));
        stop(runtime, handle);
        std::fs::remove_file(fixture.model()).unwrap();
        native.mode.store(0, Ordering::SeqCst);
        native.unavailable.store(true, Ordering::SeqCst);
        let (runtime, handle) = fixture.start(native.clone(), Arc::new(AtomicBool::new(false)));
        assert_eq!(
            handle
                .enqueue(fixture.command.clone(), 200, &ProcessControl::default())
                .unwrap(),
            first
        );
        let repeated = fixture.wait(&handle);
        assert_eq!(repeated, first);
        assert_eq!(native.calls.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.raw_count(), 2);
        fixture.assert_asr_unchanged();
        assert_eq!(fixture.raw_rows(), original_raw);
        assert_eq!(
            serde_json::to_vec(&fixture.stores().native_stages.list_for_job(ID).unwrap()).unwrap(),
            original_stages
        );
        assert_eq!(
            fixture.completed_receipts("processing_commands"),
            processing_receipts
        );
        assert_eq!(fixture.completed_receipts("file_commands"), file_receipts);
        let app = futures::executor::block_on(handle.lock_app()).unwrap();
        assert_eq!(app.material(material_id).unwrap().unwrap(), material);
        assert!(!app.course(material_id).unwrap().reading_only);
        drop(app);
        stop(runtime, handle);
        fixture.cleanup();
    }
}

#[test]
fn stopped_ctc_artifact_bridges_lost_response_but_unknown_without_raw_never_redispatches() {
    for mode in [0, 2] {
        let fixture = Fixture::new(false, true, true);
        let native = native(mode);
        let loss = Arc::new(AtomicBool::new(mode == 0));
        let (runtime, handle) = fixture.start(native.clone(), loss);
        let first = fixture.wait(&handle);
        assert_ne!(first.state, TaskLifecycle::Completed);
        assert_eq!(native.calls.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.raw_count(), 1);
        let rows = fixture.stores().native_stages.list_for_job(ID).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].state, NativeStageState::Stopped);
        assert_eq!(rows[0].artifact.is_some(), mode == 0);
        stop(runtime, handle);
        std::fs::remove_file(fixture.model()).unwrap();
        native.unavailable.store(true, Ordering::SeqCst);
        let (runtime, handle) = fixture.start(native.clone(), Arc::new(AtomicBool::new(false)));
        handle.resume(ID, first.revision).unwrap();
        let resumed = fixture.wait(&handle);
        assert_eq!(
            resumed.state == TaskLifecycle::Completed,
            mode == 0,
            "{:?}",
            resumed.failure
        );
        assert_eq!(native.calls.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.raw_count(), if mode == 0 { 2 } else { 1 });
        fixture.assert_asr_unchanged();
        assert_eq!(
            fixture
                .stores()
                .native_stages
                .list_for_job(ID)
                .unwrap()
                .len(),
            1
        );
        stop(runtime, handle);
        fixture.cleanup();
    }
}
