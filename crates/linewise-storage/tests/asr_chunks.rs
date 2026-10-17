//! Real SQLite/CAS fixtures. These do not stand in for model/platform tests.
use linewise_core::{
    asr_chunks::{
        AsrChunkPlan, AsrContextPolicy, CompleteChainProof, FreshLocalDispatchProof,
        ValidatedChunkProof,
    },
    cachekey::content_hash,
    dispatch_audit::{DispatchAuditEntry, DispatchAuditEvent},
    execution::Checkpoint,
    native_stage::{
        NativeExecutionProcesses, NativeFileRef, NativeProcessPlatform, NativeStageKey,
        NativeStageOperation, NativeStageRecord, NativeStageRequest, ProcessIncarnation,
    },
    ports::StoreBundle,
    processing_queue::{
        ExclusiveWorkerProof, NewProcessingJob, ProcessingJob, ProcessingOperation, WorkerLease,
    },
    DispatchStep,
};
use linewise_storage::SqliteStores;
use std::path::PathBuf;

fn path() -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/asr-chunk-tests");
    std::fs::create_dir_all(&root).unwrap();
    root.join(format!(
        "{}-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}
fn file(name: &str, bytes: &[u8]) -> NativeFileRef {
    NativeFileRef {
        path: name.into(),
        sha256: content_hash(bytes),
        byte_len: bytes.len() as u64,
    }
}
fn setup(stores: &StoreBundle) -> (WorkerLease, ProcessingJob, NativeStageRecord, AsrChunkPlan) {
    let worker = stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "chunk-fixture".into(),
        ))
        .unwrap();
    let payload = b"{}".to_vec();
    stores
        .queue
        .enqueue(
            &NewProcessingJob {
                request_id: "019a0000-0000-7000-8000-000000000099".into(),
                operation: ProcessingOperation::AudioPcm,
                payload_hash: content_hash(&payload),
                payload,
                service_identity: "local-fixture".into(),
                file_envelope: None,
                created_at_ms: 1,
            },
            None,
        )
        .unwrap();
    let job = stores.queue.claim_next(&worker).unwrap().unwrap();
    let request = NativeStageRequest::new(
        content_hash(b"asr"),
        NativeStageOperation::Transcribe {
            pcm: file("owned/pcm.wav", b"pcm"),
            model: file("model.bin", b"model"),
            language: "en".into(),
        },
    )
    .unwrap();
    let stage = stores
        .native_stages
        .permit(
            &worker,
            &job.command.request_id,
            job.generation,
            &request,
            "session-1",
            "attempt-1/result.json",
        )
        .unwrap();
    let plan = AsrChunkPlan {
        version: 1,
        request_id: job.command.request_id.clone(),
        parent_task_id: content_hash(b"original-provider-task"),
        parent_request_hash: content_hash(b"original-provider-request"),
        source_pcm_hash: content_hash(b"pcm"),
        model_hash: content_hash(b"model"),
        engine_recipe_hash: content_hash(b"explicit-no-context-sinc-v1"),
        language: "en".into(),
        sample_rate: 16_000,
        channels: 1,
        total_frames: 16_000 * 61,
        chunk_frames: 16_000 * 30,
        context_policy: AsrContextPolicy::Independent,
    };
    (worker, job, stage, plan)
}
fn raw(index: u64) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({"complete":true,"chunk_index":index,"segments":[]}))
        .unwrap()
}
fn validated(
    receipt: linewise_core::asr_chunks::AsrChunkRawReceipt,
    bytes: &[u8],
) -> ValidatedChunkProof {
    let value: serde_json::Value = serde_json::from_slice(bytes).unwrap();
    assert_eq!(value["complete"], true);
    assert_eq!(value["chunk_index"], receipt.window.index);
    ValidatedChunkProof::after_validating_persisted_raw(receipt)
}
fn fresh(stores: &StoreBundle, plan: &AsrChunkPlan) -> FreshLocalDispatchProof {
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
    FreshLocalDispatchProof::after_first_local_intent(cp.task_id, cp.request_hash)
}
fn begin(
    stores: &StoreBundle,
    stage: &NativeStageRecord,
    plan: &AsrChunkPlan,
) -> linewise_core::asr_chunks::AsrChunkJournal {
    stores
        .asr_chunks
        .begin_plan(&stage.key, plan, &fresh(stores, plan))
        .unwrap()
}
fn running(stores: &StoreBundle, stage: &NativeStageRecord) -> NativeStageKey {
    let process = ProcessIncarnation {
        platform: NativeProcessPlatform::Windows,
        boot_identity: "fixture-boot".into(),
        pid: std::process::id(),
        start_token: "fixture-test-process".into(),
    };
    let bound = stores
        .native_stages
        .bind_execution_process(
            &stage.key,
            stage.revision,
            &NativeExecutionProcesses {
                coordinator: process.clone(),
                runner: process,
            },
        )
        .unwrap();
    stores
        .native_stages
        .mark_running(&stage.key, bound.revision)
        .unwrap()
        .key
}

#[test]
fn plan_creation_is_not_a_dispatch_checkpoint_and_legacy_dispatch_cannot_be_adopted() {
    let stores = SqliteStores::memory().unwrap();
    let (_, _, stage, plan) = setup(&stores);
    let fresh = fresh(&stores, &plan);
    let before = stores.checkpoints.trace(&plan.parent_task_id).unwrap();
    let created = stores
        .asr_chunks
        .begin_plan(&stage.key, &plan, &fresh)
        .unwrap();
    assert_eq!(created.cursor.next_frame, 0);
    assert_eq!(
        stores.checkpoints.trace(&plan.parent_task_id).unwrap(),
        before
    );
    assert_eq!(
        stores
            .checkpoints
            .dispatch_audit(&plan.parent_task_id)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        stores
            .asr_chunks
            .begin_plan(&stage.key, &plan, &fresh)
            .unwrap(),
        created
    );
    let mut changed = plan.clone();
    changed.engine_recipe_hash = content_hash(b"changed");
    assert!(stores
        .asr_chunks
        .begin_plan(&stage.key, &changed, &fresh)
        .is_err());
    let other = SqliteStores::memory().unwrap();
    let (_, _, stage, plan) = setup(&other);
    other
        .checkpoints
        .save(&Checkpoint {
            task_id: plan.parent_task_id.clone(),
            request_hash: plan.parent_request_hash.clone(),
            step: DispatchStep::Dispatched,
            response_hash: None,
        })
        .unwrap();
    let wrong = FreshLocalDispatchProof::after_first_local_intent(
        content_hash(b"another-task"),
        plan.parent_request_hash.clone(),
    );
    assert!(other
        .asr_chunks
        .begin_plan(&stage.key, &plan, &wrong)
        .is_err());
    assert!(other
        .asr_chunks
        .journal(&plan.id().unwrap())
        .unwrap()
        .is_none());
}

#[test]
fn durable_raw_survives_reopen_before_cursor_and_cannot_be_replaced_or_skipped() {
    let path = path();
    let stores = SqliteStores::open(&path).unwrap();
    let (_, _, stage, plan) = setup(&stores);
    let journal = begin(&stores, &stage, &plan);
    let key = running(&stores, &stage);
    let id = plan.id().unwrap();
    let bytes = raw(0);
    let receipt = stores
        .asr_chunks
        .preserve_raw(&key, &id, 0, &plan.window(0).unwrap(), &bytes)
        .unwrap();
    assert_eq!(
        stores.asr_chunks.journal(&id).unwrap().unwrap().cursor,
        journal.cursor
    );
    drop(stores);
    let stores = SqliteStores::open(&path).unwrap();
    let (saved, saved_raw) = stores.asr_chunks.raw_chunk(&id, 0).unwrap().unwrap();
    assert_eq!(saved, receipt);
    assert_eq!(saved_raw, bytes);
    assert!(stores
        .asr_chunks
        .preserve_raw(&key, &id, 0, &plan.window(0).unwrap(), b"different")
        .is_err());
    assert!(stores
        .asr_chunks
        .preserve_raw(&key, &id, 0, &plan.window(1).unwrap(), &raw(1))
        .is_err());
    let next = stores
        .asr_chunks
        .accept_chunk(&key, 0, &validated(saved, &saved_raw))
        .unwrap();
    assert_eq!(next.next_frame, 30 * 16_000);
    // Lost ACK reuses immutable raw and validation, no inference needed.
    assert_eq!(
        stores
            .asr_chunks
            .accept_chunk(&key, 0, &validated(receipt, &bytes))
            .unwrap(),
        next
    );
    assert!(stores
        .asr_chunks
        .finish_manifest(
            &key,
            next.revision,
            &CompleteChainProof::after_verifying_contiguous_prefix(id, next)
        )
        .is_err());
}

#[test]
fn cursor_and_acceptance_commit_atomically_and_final_manifest_is_small() {
    let path = path();
    let stores = SqliteStores::open(&path).unwrap();
    let (_, _, stage, plan) = setup(&stores);
    let id = plan.id().unwrap();
    begin(&stores, &stage, &plan);
    let key = running(&stores, &stage);
    let sql = rusqlite::Connection::open(&path).unwrap();
    let bytes = raw(0);
    let receipt = stores
        .asr_chunks
        .preserve_raw(&key, &id, 0, &plan.window(0).unwrap(), &bytes)
        .unwrap();
    sql.execute_batch("CREATE TRIGGER fail_accept BEFORE UPDATE OF accepted ON asr_chunks BEGIN SELECT RAISE(ABORT,'controlled local failure'); END;").unwrap();
    assert!(stores
        .asr_chunks
        .accept_chunk(&key, 0, &validated(receipt.clone(), &bytes))
        .is_err());
    assert_eq!(
        stores
            .asr_chunks
            .journal(&id)
            .unwrap()
            .unwrap()
            .cursor
            .next_index,
        0
    );
    assert!(stores.asr_chunks.raw_chunk(&id, 0).unwrap().is_some());
    sql.execute_batch("DROP TRIGGER fail_accept").unwrap();
    let mut cursor = stores
        .asr_chunks
        .accept_chunk(&key, 0, &validated(receipt, &bytes))
        .unwrap();
    for index in 1..plan.chunk_count().unwrap() {
        let bytes = raw(index);
        let receipt = stores
            .asr_chunks
            .preserve_raw(
                &key,
                &id,
                cursor.revision,
                &plan.window(index).unwrap(),
                &bytes,
            )
            .unwrap();
        cursor = stores
            .asr_chunks
            .accept_chunk(&key, cursor.revision, &validated(receipt, &bytes))
            .unwrap();
    }
    let proof = CompleteChainProof::after_verifying_contiguous_prefix(id.clone(), cursor.clone());
    let manifest = stores
        .asr_chunks
        .finish_manifest(&key, cursor.revision, &proof)
        .unwrap();
    assert_eq!(manifest.chunk_count, 3);
    assert_eq!(manifest.total_frames, plan.total_frames);
    assert!(serde_json::to_vec(&manifest).unwrap().len() < 512);
    assert_eq!(
        stores
            .asr_chunks
            .finish_manifest(&key, cursor.revision, &proof)
            .unwrap(),
        manifest
    );
    assert_eq!(
        stores
            .checkpoints
            .latest(&plan.parent_task_id)
            .unwrap()
            .unwrap()
            .step,
        DispatchStep::Sent
    );
}

#[test]
fn cancellation_preserves_finished_chunk_and_exact_prefix_but_does_not_finish_course() {
    let stores = SqliteStores::memory().unwrap();
    let (worker, job, stage, plan) = setup(&stores);
    let id = plan.id().unwrap();
    begin(&stores, &stage, &plan);
    let key = running(&stores, &stage);
    let cancelled = stores
        .queue
        .cancel(&job.command.request_id, job.revision)
        .unwrap();
    let current = stores.native_stages.get(&key).unwrap().unwrap();
    stores
        .native_stages
        .request_cancel(&key, current.revision)
        .unwrap();
    let bytes = raw(0);
    let receipt = stores
        .asr_chunks
        .preserve_raw(&key, &id, 0, &plan.window(0).unwrap(), &bytes)
        .unwrap();
    let cursor = stores
        .asr_chunks
        .accept_chunk(&key, 0, &validated(receipt, &bytes))
        .unwrap();
    assert_eq!(cursor.next_index, 1);
    assert!(stores
        .asr_chunks
        .journal(&id)
        .unwrap()
        .unwrap()
        .manifest
        .is_none());
    assert!(stores
        .queue
        .settle_cancel(
            &worker,
            &job.command.request_id,
            job.generation,
            cancelled.revision
        )
        .is_err());
}

#[test]
fn future_window_wrong_receipt_and_raw_corruption_do_not_advance_prefix() {
    let path = path();
    let stores = SqliteStores::open(&path).unwrap();
    let (_, _, stage, plan) = setup(&stores);
    let id = plan.id().unwrap();
    begin(&stores, &stage, &plan);
    let key = running(&stores, &stage);
    assert!(stores
        .asr_chunks
        .preserve_raw(&key, &id, 1, &plan.window(0).unwrap(), &raw(0))
        .is_err());
    let bytes = raw(0);
    let receipt = stores
        .asr_chunks
        .preserve_raw(&key, &id, 0, &plan.window(0).unwrap(), &bytes)
        .unwrap();
    let mut altered = receipt.clone();
    altered.raw_hash = content_hash(b"wrong");
    assert!(stores
        .asr_chunks
        .accept_chunk(
            &key,
            0,
            &ValidatedChunkProof::after_validating_persisted_raw(altered)
        )
        .is_err());
    let sql = rusqlite::Connection::open(&path).unwrap();
    assert!(sql
        .execute("UPDATE asr_chunks SET raw=?1", [b"wrong".as_slice()])
        .is_err());
    sql.execute_batch("DROP TRIGGER asr_chunk_immutable")
        .unwrap();
    sql.execute("UPDATE asr_chunks SET raw=?1", [b"wrong".as_slice()])
        .unwrap();
    assert!(stores.asr_chunks.raw_chunk(&id, 0).is_err());
    assert!(stores
        .asr_chunks
        .accept_chunk(&key, 0, &validated(receipt, &bytes))
        .is_err());
    assert_eq!(
        stores
            .asr_chunks
            .journal(&id)
            .unwrap()
            .unwrap()
            .cursor
            .next_index,
        0
    );
}

#[test]
fn complete_final_file_before_database_ack_is_recovered_with_original_stopped_provenance() {
    use linewise_core::native_stage::NativeStopProof;
    let path = path();
    let stores = SqliteStores::open(&path).unwrap();
    let (_, job, stage, plan) = setup(&stores);
    let journal = begin(&stores, &stage, &plan);
    let old = running(&stores, &stage);
    let id = plan.id().unwrap();
    let bytes = raw(0);
    let output = path.with_extension("chunk-0000.raw.json");
    let source_key = old.clone();
    let saved_bytes = bytes.clone();
    // A controlled local invocation actually writes/fsyncs and returns. The
    // production adapter additionally validates canonical file+strict sidecar.
    let exit = std::thread::spawn(move || {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(output)
            .unwrap();
        file.write_all(&saved_bytes).unwrap();
        file.sync_all().unwrap();
        source_key
    })
    .join()
    .unwrap();
    let proof = NativeStopProof::after_actual_exit(exit);
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute_batch("CREATE TRIGGER fail_chunk BEFORE INSERT ON asr_chunks BEGIN SELECT RAISE(ABORT,'controlled raw ACK failure'); END;").unwrap();
    assert!(stores
        .asr_chunks
        .preserve_raw(&old, &id, 0, &plan.window(0).unwrap(), &bytes)
        .is_err());
    assert!(stores.asr_chunks.raw_chunk(&id, 0).unwrap().is_none());
    // Neither Running nor recovery's Interrupted can pretend old work stopped.
    assert!(stores
        .asr_chunks
        .preserve_recovered_raw(&old, &old, &id, 0, &plan.window(0).unwrap(), &bytes)
        .is_err());
    let current = stores.native_stages.get(&old).unwrap().unwrap();
    stores
        .native_stages
        .acknowledge_stop(&old, current.revision, &proof)
        .unwrap();
    sql.execute_batch("DROP TRIGGER fail_chunk").unwrap();
    drop(stores);

    let stores = SqliteStores::open(&path).unwrap();
    let lease = stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "reopened".into(),
        ))
        .unwrap();
    let interrupted = stores.queue.recover(&lease).unwrap().remove(0);
    assert!(stores.native_stages.recover(&lease).unwrap().is_empty());
    let resumed = stores
        .queue
        .resume(&lease, &job.command.request_id, interrupted.revision)
        .unwrap();
    let new = stores
        .native_stages
        .permit(
            &lease,
            &job.command.request_id,
            resumed.generation,
            &stage.request,
            "session-2",
            "attempt-2/output.json",
        )
        .unwrap();
    assert_eq!(
        stores
            .asr_chunks
            .journal_for_task(&plan.parent_task_id)
            .unwrap()
            .unwrap(),
        journal
    );
    let actual = std::fs::read(path.with_extension("chunk-0000.raw.json")).unwrap();
    let receipt = stores
        .asr_chunks
        .preserve_recovered_raw(&new.key, &old, &id, 0, &plan.window(0).unwrap(), &actual)
        .unwrap();
    assert_eq!(receipt.execution, old);
    assert_eq!(
        stores
            .asr_chunks
            .preserve_recovered_raw(&new.key, &old, &id, 0, &plan.window(0).unwrap(), &actual)
            .unwrap(),
        receipt
    );
    let next = stores
        .asr_chunks
        .accept_chunk(&new.key, 0, &validated(receipt, &actual))
        .unwrap();
    assert_eq!(next.next_index, 1);
    assert!(stores
        .asr_chunks
        .preserve_raw(&old, &id, next.revision, &plan.window(1).unwrap(), &raw(1))
        .is_err());
    // A resumed runner may bind despite retained prior-attempt chunk evidence.
    let _ = running(&stores, &new);
}

#[test]
fn interrupted_source_and_missing_process_binding_cannot_adopt_or_create_raw() {
    let stores = SqliteStores::memory().unwrap();
    let (_, _, stage, plan) = setup(&stores);
    let id = plan.id().unwrap();
    begin(&stores, &stage, &plan);
    let unbound = stores
        .native_stages
        .mark_running(&stage.key, stage.revision)
        .unwrap();
    assert!(stores
        .asr_chunks
        .preserve_raw(&unbound.key, &id, 0, &plan.window(0).unwrap(), &raw(0))
        .is_err());
    let next = stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "new".into(),
        ))
        .unwrap();
    stores.queue.recover(&next).unwrap();
    let old = stores.native_stages.recover(&next).unwrap().remove(0);
    assert_eq!(
        old.state,
        linewise_core::native_stage::NativeStageState::Interrupted
    );
    assert!(stores
        .asr_chunks
        .preserve_recovered_raw(
            &old.key,
            &old.key,
            &id,
            0,
            &plan.window(0).unwrap(),
            &raw(0)
        )
        .is_err());
    assert!(stores.asr_chunks.raw_chunk(&id, 0).unwrap().is_none());
}
