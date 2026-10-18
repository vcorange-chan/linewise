use linewise_bootstrap::asr_chunks::ChunkCoordinator;
use linewise_core::{
    asr_chunks::{AsrChunkPlan, AsrContextPolicy, FreshLocalDispatchProof},
    cachekey::content_hash,
    dispatch_audit::{DispatchAuditEntry, DispatchAuditEvent},
    execution::Checkpoint,
    native_stage::{
        NativeExecutionProcesses, NativeFileRef, NativeProcessPlatform, NativeStageKey,
        NativeStageOperation, NativeStageRequest, ProcessIncarnation,
    },
    ports::StoreBundle,
    processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
    DispatchStep,
};
use serde_json::{json, Value};

pub struct Fixture {
    pub stores: StoreBundle,
    pub key: NativeStageKey,
    pub plan: AsrChunkPlan,
    pub path: std::path::PathBuf,
}
impl Fixture {
    pub fn new() -> Self {
        Self::with_language("en")
    }
    pub fn with_language(language: &str) -> Self {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/shared-chunk-tests");
        std::fs::create_dir_all(&root).unwrap();
        static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = root.join(format!(
            "{}-{}-{}.sqlite",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let stores = linewise_storage::SqliteStores::open(&path).unwrap();
        let attempt = path.with_extension("files").join("attempt-1");
        std::fs::create_dir_all(&attempt).unwrap();
        let attempt = std::fs::canonicalize(attempt).unwrap();
        let worker = stores
            .queue
            .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
                "wire-fixture".into(),
            ))
            .unwrap();
        let request_id = "019a0000-0000-7000-8000-000000009891";
        stores
            .queue
            .enqueue(
                &NewProcessingJob {
                    request_id: request_id.into(),
                    operation: ProcessingOperation::AudioPcm,
                    payload: b"{}".to_vec(),
                    payload_hash: content_hash(b"{}"),
                    service_identity: "local-fixture".into(),
                    file_envelope: None,
                    created_at_ms: 0,
                },
                None,
            )
            .unwrap();
        let job = stores.queue.claim_next(&worker).unwrap().unwrap();
        let file = |path: &str, bytes: &[u8]| NativeFileRef {
            path: path.into(),
            sha256: content_hash(bytes),
            byte_len: bytes.len() as u64,
        };
        let request = NativeStageRequest::new(
            content_hash(b"asr"),
            NativeStageOperation::Transcribe {
                pcm: file("owned.wav", b"pcm"),
                model: file("model.bin", b"model"),
                language: language.into(),
            },
        )
        .unwrap();
        let permit = stores
            .native_stages
            .permit(
                &worker,
                request_id,
                job.generation,
                &request,
                "session",
                attempt.join("result.json").to_str().unwrap(),
            )
            .unwrap();
        let plan = AsrChunkPlan {
            version: 1,
            request_id: request_id.into(),
            parent_task_id: content_hash(b"task"),
            parent_request_hash: content_hash(b"request"),
            source_pcm_hash: content_hash(b"pcm"),
            model_hash: content_hash(b"model"),
            engine_recipe_hash: content_hash(b"independent-resampler-v1"),
            language: language.into(),
            sample_rate: 44_100,
            channels: 2,
            total_frames: 44_100 * 61 + 17,
            chunk_frames: 44_100 * 30,
            context_policy: AsrContextPolicy::Independent,
        };
        let mut cp = Checkpoint {
            task_id: plan.parent_task_id.clone(),
            request_hash: plan.parent_request_hash.clone(),
            step: DispatchStep::Dispatched,
            response_hash: None,
        };
        stores.checkpoints.save(&cp).unwrap();
        cp.step = DispatchStep::Sent;
        stores.checkpoints.save(&cp).unwrap();
        stores
            .checkpoints
            .append_dispatch_audit(&DispatchAuditEntry {
                task_id: cp.task_id.clone(),
                request_hash: cp.request_hash.clone(),
                attempt: 1,
                event: DispatchAuditEvent::Intent,
            })
            .unwrap();
        let fresh = FreshLocalDispatchProof::after_first_local_intent(cp.task_id, cp.request_hash);
        stores
            .asr_chunks
            .begin_plan(&permit.key, &plan, &fresh)
            .unwrap();
        let process = ProcessIncarnation {
            platform: NativeProcessPlatform::Windows,
            boot_identity: "fixture-boot".into(),
            pid: 1,
            start_token: "fixture-rust".into(),
        };
        let bound = stores
            .native_stages
            .bind_execution_process(
                &permit.key,
                permit.revision,
                &NativeExecutionProcesses {
                    coordinator: process.clone(),
                    runner: ProcessIncarnation {
                        pid: 2,
                        start_token: "fixture-python".into(),
                        ..process
                    },
                },
            )
            .unwrap();
        let running = stores
            .native_stages
            .mark_running(&permit.key, bound.revision)
            .unwrap();
        Self {
            stores,
            key: running.key,
            plan,
            path,
        }
    }
    pub fn coordinator(&self) -> ChunkCoordinator {
        ChunkCoordinator::new(self.stores.asr_chunks.clone())
    }
    pub fn wire(&self, index: u64) -> Value {
        json!({"version":2,"plan_id":self.plan.id().unwrap(),"execution":self.key,"window":self.plan.window(index).unwrap(),"complete":true,
            "response":{"language":"en","segments":[{"start":0.0,"end":0.5,"text":"a","words":[{"start":0.0,"end":0.5,"word":"a","probability":0.95}]}]}})
    }
}
pub fn encode(mut wire: Value) -> Vec<u8> {
    wire["response_sha256"] = content_hash(&serde_json::to_vec(&wire["response"]).unwrap()).into();
    serde_json::to_vec(&wire).unwrap()
}
