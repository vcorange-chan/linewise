#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
//! Shared raw-first validation tests with real SQLite. No model/platform claims.
use linewise_bootstrap::asr_chunks::{ChunkCoordinator, ChunkError};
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

struct Fixture {
    stores: StoreBundle,
    key: NativeStageKey,
    plan: AsrChunkPlan,
    path: std::path::PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/shared-chunk-tests");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join(format!(
            "{}-{}.sqlite",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let stores = linewise_storage::SqliteStores::open(&path).unwrap();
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
                language: "en".into(),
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
                "attempt/result.json",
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
            language: "en".into(),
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
    fn coordinator(&self) -> ChunkCoordinator {
        ChunkCoordinator::new(self.stores.asr_chunks.clone())
    }
    fn wire(&self, index: u64) -> Value {
        json!({"version":1,"plan_id":self.plan.id().unwrap(),"window":self.plan.window(index).unwrap(),"complete":true,
            "response":{"language":"en","segments":[{"start":0.0,"end":0.5,"text":"a","words":[{"start":0.0,"end":0.5,"word":"a","probability":0.95}]}]}})
    }
}

#[test]
fn exact_frame_chunks_preserve_raw_then_advance_and_form_a_small_manifest() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let mut state = coordinator.restore(&fixture.plan.id().unwrap()).unwrap();
    assert!(coordinator.finish(&fixture.key, &state).is_err());
    for index in 0..3 {
        let raw = serde_json::to_vec(&fixture.wire(index)).unwrap();
        let window = state.next_window().unwrap().unwrap();
        let subtitle = coordinator
            .preserve_and_accept(&fixture.key, &mut state, &window, &raw)
            .unwrap();
        assert_eq!(subtitle.cues[0].start_ms, index * 30_000);
        assert_eq!(subtitle.cues[0].end_ms, index * 30_000 + 500);
        assert_eq!(subtitle.cues[0].id, index << 32);
        assert_eq!(
            fixture
                .stores
                .asr_chunks
                .raw_chunk(&fixture.plan.id().unwrap(), index)
                .unwrap()
                .unwrap()
                .1,
            raw
        );
        assert_eq!(state.cursor().next_index, index + 1);
    }
    assert!(state.next_window().unwrap().is_none());
    let manifest = coordinator.finish(&fixture.key, &state).unwrap();
    assert_eq!(manifest.total_frames, fixture.plan.total_frames);
    assert_eq!(manifest.chunk_count, 3);
    assert!(serde_json::to_vec(&manifest).unwrap().len() < 512);
    assert_eq!(
        coordinator
            .restore(&fixture.plan.id().unwrap())
            .unwrap()
            .cursor(),
        state.cursor()
    );
}

#[test]
fn raw_saved_cursor_gap_reopens_and_accepts_existing_bytes_without_inference() {
    let fixture = Fixture::new();
    let plan_id = fixture.plan.id().unwrap();
    let initial = fixture.plan.initial_cursor().unwrap();
    let raw = serde_json::to_vec(&fixture.wire(0)).unwrap();
    fixture
        .stores
        .asr_chunks
        .preserve_raw(
            &fixture.key,
            &plan_id,
            initial.revision,
            &fixture.plan.window(0).unwrap(),
            &raw,
        )
        .unwrap();
    let path = fixture.path.clone();
    let key = fixture.key.clone();
    drop(fixture);
    let stores = linewise_storage::SqliteStores::open(path).unwrap();
    let coordinator = ChunkCoordinator::new(stores.asr_chunks.clone());
    let mut state = coordinator.restore(&plan_id).unwrap();
    assert_eq!(state.cursor().next_index, 0);
    let saved = coordinator
        .accept_pending(&key, &mut state)
        .unwrap()
        .unwrap();
    assert_eq!(saved.cues[0].text, "a");
    assert_eq!(state.cursor().next_index, 1);
    assert!(coordinator
        .accept_pending(&key, &mut state)
        .unwrap()
        .is_none());
    assert_eq!(
        stores.asr_chunks.raw_chunk(&plan_id, 0).unwrap().unwrap().1,
        raw
    );
}

#[test]
fn parser_rejection_retains_exact_raw_and_does_not_advance_or_replace_it() {
    for bad in [
        "language",
        "frame_overrun",
        "incomplete",
        "wrong_plan",
        "unknown_metadata",
        "partial_whole_task",
        "inner_incomplete",
    ] {
        let fixture = Fixture::new();
        let coordinator = fixture.coordinator();
        let plan_id = fixture.plan.id().unwrap();
        let mut state = coordinator.restore(&plan_id).unwrap();
        let mut wire = fixture.wire(0);
        match bad {
            "language" => wire["response"]["language"] = "zh".into(),
            "frame_overrun" => wire["response"]["segments"][0]["end"] = 30.000_001.into(),
            "incomplete" => wire["complete"] = false.into(),
            "wrong_plan" => wire["plan_id"] = content_hash(b"different").into(),
            "unknown_metadata" => wire["stopped"] = true.into(),
            "partial_whole_task" => {
                wire["response"].as_object_mut().unwrap().remove("segments");
                wire["response"]["partial_segments"] = json!([]);
            }
            "inner_incomplete" => wire["response"]["runtime"]["complete"] = false.into(),
            _ => unreachable!(),
        }
        let raw = serde_json::to_vec(&wire).unwrap();
        let window = fixture.plan.window(0).unwrap();
        assert!(
            matches!(
                coordinator.preserve_and_accept(&fixture.key, &mut state, &window, &raw),
                Err(ChunkError::Invalid(_))
            ),
            "{bad}"
        );
        assert_eq!(state.cursor().next_index, 0, "{bad}");
        assert_eq!(
            fixture
                .stores
                .asr_chunks
                .raw_chunk(&plan_id, 0)
                .unwrap()
                .unwrap()
                .1,
            raw
        );
        assert!(coordinator
            .accept_pending(&fixture.key, &mut state)
            .is_err());
        let correct = serde_json::to_vec(&fixture.wire(0)).unwrap();
        assert!(coordinator
            .preserve_and_accept(&fixture.key, &mut state, &window, &correct)
            .is_err());
    }
}

#[test]
fn cancel_keeps_already_completed_chunk_but_is_not_permission_to_start_next() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let mut state = coordinator.restore(&fixture.plan.id().unwrap()).unwrap();
    let job = fixture
        .stores
        .queue
        .get(&fixture.key.request_id)
        .unwrap()
        .unwrap();
    fixture
        .stores
        .queue
        .cancel(&job.command.request_id, job.revision)
        .unwrap();
    let stage = fixture
        .stores
        .native_stages
        .get(&fixture.key)
        .unwrap()
        .unwrap();
    fixture
        .stores
        .native_stages
        .request_cancel(&fixture.key, stage.revision)
        .unwrap();
    let raw = serde_json::to_vec(&fixture.wire(0)).unwrap();
    coordinator
        .preserve_and_accept(
            &fixture.key,
            &mut state,
            &fixture.plan.window(0).unwrap(),
            &raw,
        )
        .unwrap();
    assert_eq!(state.cursor().next_index, 1);
    assert!(
        fixture
            .stores
            .queue
            .get(&fixture.key.request_id)
            .unwrap()
            .unwrap()
            .cancel_requested
    );
    assert!(coordinator.finish(&fixture.key, &state).is_err());
}

#[test]
fn silence_is_a_complete_chunk_and_duplicate_response_fields_are_refused() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let mut state = coordinator.restore(&fixture.plan.id().unwrap()).unwrap();
    let mut wire = fixture.wire(0);
    wire["response"]["segments"] = json!([]);
    let raw = serde_json::to_vec(&wire).unwrap();
    assert!(coordinator
        .preserve_and_accept(
            &fixture.key,
            &mut state,
            &fixture.plan.window(0).unwrap(),
            &raw
        )
        .unwrap()
        .cues
        .is_empty());
    let wire = fixture.wire(1);
    let raw=format!("{{\"version\":1,\"plan_id\":{},\"window\":{},\"complete\":true,\"response\":{{\"language\":\"en\",\"language\":\"zh\",\"segments\":[]}}}}",wire["plan_id"],wire["window"]).into_bytes();
    assert!(coordinator
        .preserve_and_accept(
            &fixture.key,
            &mut state,
            &fixture.plan.window(1).unwrap(),
            &raw
        )
        .is_err());
    assert_eq!(state.cursor().next_index, 1);
}
