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
    failed_projection: AtomicBool,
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
        let response: &[u8] = if w.index == 0 && self.failed_projection.load(Ordering::SeqCst) {
            include_bytes!("common/failed_projection_response.json")
        } else {
            br#"{"language":"en","segments":[{"start":0,"end":0.5,"text":"hello","words":[]}]}"#
        };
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

#[test]
fn actual_executor_carries_local_degradation_and_replays_complete_manifest_without_new_calls() {
    let f = Fixture::new(false);
    f.io.failed_projection.store(true, Ordering::SeqCst);
    let task = f.task();
    let decoded: serde_json::Value = futures::executor::block_on(executor::execute(
        &*f.stores.checkpoints,
        &f.provider(),
        &task,
        &f.request,
    ))
    .unwrap();
    assert_eq!(
        decoded["timing_degradations"],
        serde_json::json!([
            {"cue_id":0,"code":"asr.zero_width_segment_retained"}
        ])
    );
    assert_eq!(*f.io.calls.lock().unwrap(), vec![0, 1, 2]);
    let saved = f
        .stores
        .asr_chunks
        .journal_for_task(&task)
        .unwrap()
        .unwrap();
    let original = f
        .stores
        .asr_chunks
        .raw_chunk(&saved.plan.id().unwrap(), 0)
        .unwrap()
        .unwrap();
    let raw_manifest = f.stores.checkpoints.raw_response(&task).unwrap().unwrap();
    let replay: serde_json::Value = futures::executor::block_on(executor::execute(
        &*f.stores.checkpoints,
        &f.provider(),
        &task,
        &f.request,
    ))
    .unwrap();
    assert_eq!(decoded, replay);
    assert_eq!(*f.io.calls.lock().unwrap(), vec![0, 1, 2]);
    assert_eq!(f.io.loads.load(Ordering::SeqCst), 1);
    assert_eq!(f.legacy.0.load(Ordering::SeqCst), 0);
    assert_eq!(
        f.stores.checkpoints.raw_response(&task).unwrap().unwrap(),
        raw_manifest
    );
    assert_eq!(
        f.stores
            .asr_chunks
            .raw_chunk(&saved.plan.id().unwrap(), 0)
            .unwrap()
            .unwrap(),
        original
    );
}

struct ChangedIdentity;
#[async_trait]
impl RawProvider for ChangedIdentity {
    fn identity(&self) -> &str {
        "different-local-identity"
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        panic!("complete-cache validation must never send")
    }
}

#[test]
fn complete_manifest_reuses_original_asr_for_new_outer_uuid_with_strict_runtime_and_source_identity(
) {
    let f = Fixture::new(false);
    let identities =
        linewise_app::local_request_identity_candidates(f.legacy.identity(), &f.request).unwrap();
    let task = identities[0].0.clone();
    let original: serde_json::Value = futures::executor::block_on(executor::execute(
        &*f.stores.checkpoints,
        &f.provider(),
        &task,
        &f.request,
    ))
    .unwrap();
    let manifest_raw = f.stores.checkpoints.raw_response(&task).unwrap().unwrap();
    let saved = f
        .stores
        .asr_chunks
        .journal_for_task(&task)
        .unwrap()
        .unwrap();
    let originals: Vec<_> = (0..saved.cursor.next_index)
        .map(|i| {
            f.stores
                .asr_chunks
                .raw_chunk(&saved.plan.id().unwrap(), i)
                .unwrap()
                .unwrap()
        })
        .collect();
    let mut new_context = f.context.clone();
    new_context.job.command.request_id = "019a0000-0000-7000-8000-000000008766".into();
    let provider = ChunkedAsrProvider::new(f.legacy.clone(), new_context.clone());
    let cached: serde_json::Value = futures::executor::block_on(executor::execute(
        &*f.stores.checkpoints,
        &provider,
        &task,
        &f.request,
    ))
    .unwrap();
    assert_eq!(cached, original);
    assert_eq!(
        provider
            .decode_response_for(&f.request, &manifest_raw)
            .unwrap(),
        serde_json::to_vec(&serde_json::from_value::<Subtitle>(original).unwrap()).unwrap()
    );
    assert_eq!(
        futures::executor::block_on(provider.continue_local_chunks(&task, &f.request))
            .unwrap()
            .unwrap(),
        manifest_raw
    );
    for field in ["model", "engine", "provider", "source", "language"] {
        let mut context = new_context.clone();
        let mut request: serde_json::Value = serde_json::from_slice(&f.request).unwrap();
        let mut legacy: Arc<dyn RawProvider> = f.legacy.clone();
        match field {
            "model" => context.model.sha256 = content_hash(b"different-model"),
            "engine" => context.engine_recipe_hash = content_hash(b"different-engine"),
            "provider" => legacy = Arc::new(ChangedIdentity),
            "source" => request["source_hash"] = content_hash(b"different-pcm").into(),
            "language" => request["language"] = "zh".into(),
            _ => unreachable!(),
        }
        let request_bytes = if matches!(field, "source" | "language") {
            serde_json::to_vec(&request).unwrap()
        } else {
            f.request.clone()
        };
        assert!(
            ChunkedAsrProvider::new(legacy, context)
                .decode_response_for(&request_bytes, &manifest_raw)
                .is_err(),
            "{field}"
        );
    }
    assert_eq!(
        f.stores
            .asr_chunks
            .journal_for_task(&task)
            .unwrap()
            .unwrap(),
        saved
    );
    for (index, bytes) in originals.into_iter().enumerate() {
        assert_eq!(
            f.stores
                .asr_chunks
                .raw_chunk(&saved.plan.id().unwrap(), index as u64)
                .unwrap()
                .unwrap(),
            bytes
        );
    }
    assert_eq!(
        f.stores.checkpoints.raw_response(&task).unwrap().unwrap(),
        manifest_raw
    );
    assert_eq!(*f.io.calls.lock().unwrap(), vec![0, 1, 2]);
    assert_eq!(f.io.loads.load(Ordering::SeqCst), 1);
    assert_eq!(f.legacy.0.load(Ordering::SeqCst), 0);
}

#[test]
fn a_partial_journal_cannot_move_to_another_outer_uuid_or_look_like_a_complete_cache() {
    let f = Fixture::new(true);
    let task = linewise_app::local_request_identity_candidates(f.legacy.identity(), &f.request)
        .unwrap()[0]
        .0
        .clone();
    assert!(futures::executor::block_on(executor::execute::<Subtitle>(
        &*f.stores.checkpoints,
        &f.provider(),
        &task,
        &f.request,
    ))
    .is_err());
    let saved = f
        .stores
        .asr_chunks
        .journal_for_task(&task)
        .unwrap()
        .unwrap();
    assert_eq!(saved.cursor.next_index, 1);
    assert!(saved.manifest.is_none());
    let original = f
        .stores
        .asr_chunks
        .raw_chunk(&saved.plan.id().unwrap(), 0)
        .unwrap()
        .unwrap();
    let mut context = f.context.clone();
    context.job.command.request_id = "019a0000-0000-7000-8000-000000008766".into();
    let provider = ChunkedAsrProvider::new(f.legacy.clone(), context);
    assert!(
        futures::executor::block_on(provider.continue_local_chunks(&task, &f.request))
            .unwrap()
            .is_err()
    );
    let forged = linewise_bootstrap::asr_chunk_stage::ChunkManifestResponse::encode(
        linewise_core::asr_chunks::AsrChunkManifest {
            version: 1,
            plan_id: saved.plan.id().unwrap(),
            chunk_count: saved.cursor.next_index,
            total_frames: saved.plan.total_frames,
            chain_hash: saved.cursor.chain_hash.clone(),
        },
    )
    .unwrap();
    assert!(provider.decode_response_for(&f.request, &forged).is_err());
    assert_eq!(
        f.stores
            .asr_chunks
            .journal_for_task(&task)
            .unwrap()
            .unwrap(),
        saved
    );
    assert_eq!(
        f.stores
            .asr_chunks
            .raw_chunk(&saved.plan.id().unwrap(), 0)
            .unwrap()
            .unwrap(),
        original
    );
    assert_eq!(*f.io.calls.lock().unwrap(), vec![0, 1]);
}

#[test]
fn logical_complete_manifest_reuses_after_source_path_change_but_unproven_original_execution_is_rejected(
) {
    use linewise_core::{
        asr_chunks::FreshLocalDispatchProof, dispatch_audit::DispatchAuditEntry,
        execution::Checkpoint, DispatchStep,
    };
    let f = Fixture::new(false);
    let identities =
        linewise_app::local_request_identity_candidates(f.legacy.identity(), &f.request).unwrap();
    let (task, request_hash) = identities.last().unwrap().clone();
    let mut checkpoint = Checkpoint {
        task_id: task.clone(),
        request_hash: request_hash.clone(),
        step: DispatchStep::Dispatched,
        response_hash: None,
    };
    f.stores.checkpoints.save(&checkpoint).unwrap();
    checkpoint.step = DispatchStep::Sent;
    f.stores.checkpoints.save(&checkpoint).unwrap();
    f.stores
        .checkpoints
        .append_dispatch_audit(&DispatchAuditEntry {
            task_id: task.clone(),
            request_hash: request_hash.clone(),
            attempt: 1,
            event: DispatchAuditEvent::Intent,
        })
        .unwrap();
    let raw = futures::executor::block_on(f.provider().send_fresh_local(
        &task,
        &f.request,
        &FreshLocalDispatchProof::after_first_local_intent(task.clone(), request_hash),
    ))
    .unwrap();
    let saved = f
        .stores
        .asr_chunks
        .journal_for_task(&task)
        .unwrap()
        .unwrap();
    assert!(saved.manifest.is_some());
    let mut context = f.context.clone();
    context.job.command.request_id = "019a0000-0000-7000-8000-000000008766".into();
    let provider = ChunkedAsrProvider::new(f.legacy.clone(), context);
    let mut relocated: LocalAsrRequest = serde_json::from_slice(&f.request).unwrap();
    relocated.audio_path = "a-new-sealed-input-copy.wav".into();
    let request = serde_json::to_vec(&relocated).unwrap();
    let actual = provider.decode_response_for(&request, &raw).unwrap();
    assert_eq!(
        actual,
        f.provider().decode_response_for(&f.request, &raw).unwrap()
    );
    let old_stage = f
        .stores
        .native_stages
        .list_for_job(&saved.plan.request_id)
        .unwrap()
        .remove(0);
    let unproven = linewise_core::native_stage::NativeStageRequest::new(
        content_hash(b"later-unproven-execution"),
        old_stage.request.operation,
    )
    .unwrap();
    let directory = f.context.root.join("unproven");
    std::fs::create_dir_all(&directory).unwrap();
    f.stores
        .native_stages
        .permit(
            f.context.job.worker.as_ref().unwrap(),
            &saved.plan.request_id,
            f.context.job.generation,
            &unproven,
            "not-exited",
            directory.join("result.json").to_str().unwrap(),
        )
        .unwrap();
    assert!(provider.decode_response_for(&request, &raw).is_err());
    assert_eq!(
        f.stores
            .asr_chunks
            .journal_for_task(&task)
            .unwrap()
            .unwrap(),
        saved
    );
    assert_eq!(*f.io.calls.lock().unwrap(), vec![0, 1, 2]);
    assert_eq!(f.io.loads.load(Ordering::SeqCst), 1);
}
