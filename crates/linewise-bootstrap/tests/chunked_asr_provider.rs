#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
//! SQLite + controlled model transport; no real-model or process-kill claim.
use async_trait::async_trait;
use linewise_app::{audio_import::LocalAsrRequest, cancellation::CancellationToken, executor};
use linewise_bootstrap::{
    asr_chunk_stage::{ChunkSessionError, ChunkSessionIo},
    chunked_asr_provider::{ChunkProviderContext, ChunkedAsrProvider},
};
use linewise_core::{
    asr_chunks::{AsrChunkPlan, AsrChunkWindow},
    cachekey::content_hash,
    dispatch_audit::DispatchAuditEvent,
    native_stage::{
        NativeExecutionProcesses, NativeFileRef, NativeProcessPlatform, NativeStageKey,
        NativeStageRecord, NativeStopProof, ProcessIncarnation,
    },
    ports::StoreBundle,
    processing_queue::{
        ExclusiveWorkerProof, FailureKind, JobFailure, NewProcessingJob, ProcessingOperation,
    },
    Subtitle,
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    ProviderError,
};
use std::{
    io::Write,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

struct Legacy(AtomicUsize);
#[async_trait]
impl RawProvider for Legacy {
    fn identity(&self) -> &str {
        "existing-local-identity"
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(
            br#"{"language":"en","segments":[{"start":0,"end":0.5,"text":"old","words":[]}]}"#
                .to_vec(),
        )
    }
    fn decode_response_for(&self, _: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        let s =
            linewise_media::speech::parse_whisper_response(raw).map_err(|_| "invalid legacy")?;
        serde_json::to_vec(&s).map_err(|_| "invalid legacy".into())
    }
}
#[derive(Default)]
struct Session {
    current: Mutex<Option<(NativeStageRecord, AsrChunkPlan)>>,
    loads: AtomicUsize,
    calls: Mutex<Vec<u64>>,
    fail_second: AtomicBool,
}
fn publish(path: &Path, raw: &[u8]) {
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap();
    f.write_all(raw).unwrap();
    f.sync_all().unwrap();
}
impl ChunkSessionIo for Session {
    fn prepare(
        &self,
        r: &NativeStageRecord,
        p: &AsrChunkPlan,
        _: u64,
    ) -> Result<NativeExecutionProcesses, ChunkSessionError> {
        *self.current.lock().unwrap() = Some((r.clone(), p.clone()));
        let c = ProcessIncarnation {
            platform: NativeProcessPlatform::Windows,
            boot_identity: "controlled-boot".into(),
            pid: 11,
            start_token: "controlled-start".into(),
        };
        Ok(NativeExecutionProcesses {
            coordinator: c.clone(),
            runner: ProcessIncarnation { pid: 12, ..c },
        })
    }
    fn load(&self, _: &NativeStageKey) -> Result<(), ChunkSessionError> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn next(
        &self,
        _: &NativeStageKey,
        w: &AsrChunkWindow,
        path: &Path,
    ) -> Result<(), ChunkSessionError> {
        self.calls.lock().unwrap().push(w.index);
        if w.index == 1 && self.fail_second.swap(false, Ordering::SeqCst) {
            return Err(ChunkSessionError::Uncertain);
        }
        let (r, p) = self.current.lock().unwrap().clone().unwrap();
        let response =
            br#"{"language":"en","segments":[{"start":0,"end":0.5,"text":"hello","words":[]}]}"#;
        let raw=serde_json::to_vec(&serde_json::json!({"version":2,"plan_id":p.id().unwrap(),"execution":r.key,"window":w,"complete":true,
            "response_sha256":content_hash(response),"response":serde_json::from_slice::<serde_json::Value>(response).unwrap()})).unwrap();
        // Hash the exact embedded representation (serde maps use sorted keys).
        let mut v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        v["response_sha256"] = content_hash(&serde_json::to_vec(&v["response"]).unwrap()).into();
        publish(path, &serde_json::to_vec(&v).unwrap());
        Ok(())
    }
    fn publish_manifest(&self, r: &NativeStageRecord, b: &[u8]) -> Result<(), ChunkSessionError> {
        publish(Path::new(&r.output_path), b);
        Ok(())
    }
    fn request_cancel(&self, _: &NativeStageKey) {}
    fn close(&self, k: &NativeStageKey) -> Option<NativeStopProof> {
        Some(NativeStopProof::after_actual_exit(k.clone()))
    }
    fn wait_for_exit(&self, k: &NativeStageKey) -> NativeStopProof {
        NativeStopProof::after_actual_exit(k.clone())
    }
    fn release(&self, _: &NativeStageKey) {}
}
struct Fixture {
    stores: StoreBundle,
    context: ChunkProviderContext,
    request: Vec<u8>,
    legacy: Arc<Legacy>,
    io: Arc<Session>,
}
impl Fixture {
    fn new(fail: bool) -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/chunk-provider-tests")
            .join(format!(
                "{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                SEQ.fetch_add(1, Ordering::SeqCst)
            ));
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let pcm = root.join("source.wav");
        let frames = 8_000u32 * 61;
        let mut wav = Vec::new();
        wav.extend(b"RIFF");
        wav.extend((36 + frames * 2).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(8_000u32.to_le_bytes());
        wav.extend(16_000u32.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend((frames * 2).to_le_bytes());
        wav.resize(44 + frames as usize * 2, 0);
        std::fs::write(&pcm, &wav).unwrap();
        let model = root.join("model.bin");
        std::fs::write(&model, b"controlled-model").unwrap();
        let stores = linewise_storage::SqliteStores::open(root.join("state.sqlite")).unwrap();
        let lease = stores
            .queue
            .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
                "controlled".into(),
            ))
            .unwrap();
        stores
            .queue
            .enqueue(
                &NewProcessingJob {
                    request_id: "019a0000-0000-7000-8000-000000008765".into(),
                    operation: ProcessingOperation::AudioPcm,
                    payload: b"{}".to_vec(),
                    payload_hash: content_hash(b"{}"),
                    service_identity: "service".into(),
                    file_envelope: None,
                    created_at_ms: 0,
                },
                None,
            )
            .unwrap();
        let job = stores.queue.claim_next(&lease).unwrap().unwrap();
        let io = Arc::new(Session {
            fail_second: AtomicBool::new(fail),
            ..Default::default()
        });
        let context = ChunkProviderContext {
            job,
            stages: stores.native_stages.clone(),
            chunks: stores.asr_chunks.clone(),
            queue: stores.queue.clone(),
            io: io.clone(),
            model: NativeFileRef {
                path: model.to_str().unwrap().into(),
                sha256: content_hash(b"controlled-model"),
                byte_len: 16,
            },
            engine_recipe_hash: content_hash(b"controlled-recipe"),
            root: root.join("native"),
            broker_session: "controlled-session".into(),
            cancellation: CancellationToken::default(),
        };
        let request = serde_json::to_vec(&LocalAsrRequest {
            operation: "transcribe_audio".into(),
            audio_path: pcm.to_str().unwrap().into(),
            source_hash: content_hash(&wav),
            language: "en-US".into(),
        })
        .unwrap();
        Self {
            stores,
            context,
            request,
            legacy: Arc::new(Legacy(AtomicUsize::new(0))),
            io,
        }
    }
    fn provider(&self) -> ChunkedAsrProvider {
        ChunkedAsrProvider::new(self.legacy.clone(), self.context.clone())
    }
    fn task(&self) -> String {
        content_hash(b"logical-local-asr-task")
    }
}
#[test]
fn actual_executor_persists_manifest_before_decoding_and_replay_runs_no_model() {
    let f = Fixture::new(false);
    let p = f.provider();
    let task = f.task();
    let subtitle: Subtitle = futures::executor::block_on(executor::execute(
        &*f.stores.checkpoints,
        &p,
        &task,
        &f.request,
    ))
    .unwrap();
    assert_eq!(subtitle.cues.len(), 3);
    assert_eq!(subtitle.lang, "en-US");
    assert_eq!(subtitle.cues[1].start_ms, 30_000);
    assert_eq!(f.io.loads.load(Ordering::SeqCst), 1);
    assert_eq!(*f.io.calls.lock().unwrap(), vec![0, 1, 2]);
    assert_eq!(f.legacy.0.load(Ordering::SeqCst), 0);
    let raw = f.stores.checkpoints.raw_response(&task).unwrap().unwrap();
    assert!(serde_json::from_slice::<serde_json::Value>(&raw)
        .unwrap()
        .get("manifest")
        .is_some());
    let replay: Subtitle = futures::executor::block_on(executor::execute(
        &*f.stores.checkpoints,
        &p,
        &task,
        &f.request,
    ))
    .unwrap();
    assert_eq!(replay, subtitle);
    assert_eq!(f.io.loads.load(Ordering::SeqCst), 1);
}
#[test]
fn same_task_continues_prefix_after_uncertain_chunk_without_second_intent_or_legacy_send() {
    let mut f = Fixture::new(true);
    let task = f.task();
    assert!(futures::executor::block_on(executor::execute::<Subtitle>(
        &*f.stores.checkpoints,
        &f.provider(),
        &task,
        &f.request
    ))
    .is_err());
    let old = f
        .stores
        .queue
        .get(&f.context.job.command.request_id)
        .unwrap()
        .unwrap();
    let worker = old.worker.as_ref().unwrap();
    let failed = f
        .stores
        .queue
        .fail(
            worker,
            &old.command.request_id,
            old.generation,
            old.revision,
            &JobFailure {
                kind: FailureKind::Manual,
                code: "controlled_interruption".into(),
                task_id: Some(task.clone()),
                details: None,
            },
        )
        .unwrap();
    f.context.job = f
        .stores
        .queue
        .resume(worker, &old.command.request_id, failed.revision)
        .unwrap();
    let subtitle: Subtitle = futures::executor::block_on(executor::execute(
        &*f.stores.checkpoints,
        &f.provider(),
        &task,
        &f.request,
    ))
    .unwrap();
    assert_eq!(subtitle.cues.len(), 3);
    assert_eq!(*f.io.calls.lock().unwrap(), vec![0, 1, 1, 2]);
    assert_eq!(f.legacy.0.load(Ordering::SeqCst), 0);
    let audit = f.stores.checkpoints.dispatch_audit(&task).unwrap();
    assert_eq!(
        audit
            .iter()
            .filter(|a| a.event == DispatchAuditEvent::Intent)
            .count(),
        1
    );
    assert!(audit
        .iter()
        .any(|a| a.event == DispatchAuditEvent::Ambiguous));
}
#[test]
fn saved_legacy_json_uses_original_decoder_and_new_malformed_format_cannot_fall_back() {
    let f = Fixture::new(false);
    let p = f.provider();
    let old = br#"{"language":"en","segments":[{"start":0,"end":0.5,"text":"old","words":[]}]}"#;
    assert!(p.decode_response_for(&f.request, old).is_ok());
    assert!(p
        .decode_response_for(
            &f.request,
            br#"{"format":"linewise-asr-chunks-v1","language":"en","segments":[]}"#
        )
        .is_err());
    assert_eq!(f.io.loads.load(Ordering::SeqCst), 0);
}
#[test]
fn old_sent_without_chunk_plan_has_no_continuation_and_wrong_manifest_request_is_rejected() {
    let f = Fixture::new(false);
    let p = f.provider();
    let task = f.task();
    assert!(futures::executor::block_on(p.continue_local_chunks(&task, &f.request)).is_none());
    let _: Subtitle = futures::executor::block_on(executor::execute(
        &*f.stores.checkpoints,
        &p,
        &task,
        &f.request,
    ))
    .unwrap();
    let raw = f.stores.checkpoints.raw_response(&task).unwrap().unwrap();
    let mut input: LocalAsrRequest = serde_json::from_slice(&f.request).unwrap();
    input.language = "zh".into();
    assert!(p
        .decode_response_for(&serde_json::to_vec(&input).unwrap(), &raw)
        .is_err());
    let mut v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    v["manifest"]["chain_hash"] = content_hash(b"tampered").into();
    assert!(p
        .decode_response_for(&f.request, &serde_json::to_vec(&v).unwrap())
        .is_err());
}
