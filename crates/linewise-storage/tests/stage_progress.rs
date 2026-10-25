use linewise_core::{
    cachekey::content_hash,
    course_batches::{
        CourseBatchStage, MeasuredStageProgress, ProgressBasis, ProgressUnit, StageActivity,
    },
    ports::{StorageError, StoreBundle},
    processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation, WorkerLease},
    TaskLifecycle,
};
use linewise_storage::SqliteStores;
fn path() -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "linewise-stage-counts-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}
fn command() -> NewProcessingJob {
    let payload = br#"{"input":"immutable"}"#.to_vec();
    NewProcessingJob {
        request_id: "019a0000-0000-7000-8000-000000007981".into(),
        operation: ProcessingOperation::AudioSource,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: "provider-and-recipe".into(),
        file_envelope: None,
        created_at_ms: 100,
    }
}
fn worker(s: &StoreBundle, id: &str) -> WorkerLease {
    s.queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            id.into(),
        ))
        .unwrap()
}
fn measurement(done: u64, total: u64) -> MeasuredStageProgress {
    MeasuredStageProgress {
        stage: CourseBatchStage::Upload,
        status: StageActivity::Running,
        basis: ProgressBasis::WholeSource,
        unit: ProgressUnit::AudioMs,
        completed: done,
        total: Some(total),
        batch: None,
    }
}
#[test]
fn measured_progress_persists_without_changing_request_job_revision_or_business_receipt() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let command = command();
    s.queue.enqueue(&command, None).unwrap();
    let w = worker(&s, "owner");
    let job = s.queue.claim_next(&w).unwrap().unwrap();
    for step in [
        linewise_core::DispatchStep::Dispatched,
        linewise_core::DispatchStep::Sent,
    ] {
        s.checkpoints
            .save(&linewise_core::execution::Checkpoint {
                task_id: "saved-provider".into(),
                request_hash: content_hash(b"provider-request"),
                step,
                response_hash: None,
            })
            .unwrap();
    }
    s.checkpoints
        .save_response(
            &linewise_core::execution::Checkpoint {
                task_id: "saved-provider".into(),
                request_hash: content_hash(b"provider-request"),
                step: linewise_core::DispatchStep::ResponsePersisted,
                response_hash: Some(content_hash(b"original-wire")),
            },
            b"original-wire",
        )
        .unwrap();
    s.idempotency
        .begin("other-immutable-request", "fingerprint", 100)
        .unwrap();
    s.idempotency
        .finish("other-immutable-request", "fingerprint", b"done")
        .unwrap();
    s.queue
        .record_stage_progress(
            &w,
            &command.request_id,
            job.generation,
            &measurement(60_000, 600_000),
        )
        .unwrap();
    assert_eq!(s.queue.get(&command.request_id).unwrap(), Some(job.clone()));
    assert_eq!(
        s.queue.stage_progress(&command.request_id).unwrap()[0].percent,
        Some(10)
    );
    assert_eq!(
        s.queue.overview().unwrap().jobs[0].stage_progress[0]
            .measurement
            .completed,
        60_000
    );
    assert_eq!(
        s.checkpoints.raw_response("saved-provider").unwrap(),
        Some(b"original-wire".to_vec())
    );
    drop(s);
    let cold = SqliteStores::open(&p).unwrap();
    assert_eq!(
        cold.queue.stage_progress(&command.request_id).unwrap()[0].percent,
        Some(10)
    );
    assert_eq!(
        cold.queue
            .get(&command.request_id)
            .unwrap()
            .unwrap()
            .command,
        command
    );
    assert_eq!(
        cold.idempotency
            .begin("other-immutable-request", "fingerprint", 100)
            .unwrap(),
        linewise_core::ports::IdemBegin::Replayed(b"done".to_vec())
    );
}
#[test]
fn cancelled_or_wrong_generation_and_owner_cannot_publish_new_counts() {
    let s = SqliteStores::memory().unwrap();
    let cmd = command();
    s.queue.enqueue(&cmd, None).unwrap();
    let w = worker(&s, "one");
    let job = s.queue.claim_next(&w).unwrap().unwrap();
    let p = measurement(1, 10);
    assert!(matches!(
        s.queue.record_stage_progress(
            &WorkerLease {
                owner_id: "other".into(),
                term: w.term
            },
            &cmd.request_id,
            job.generation,
            &p
        ),
        Err(StorageError::Conflict(_))
    ));
    assert!(s
        .queue
        .record_stage_progress(&w, &cmd.request_id, job.generation + 1, &p)
        .is_err());
    assert!(s.queue.stage_progress(&cmd.request_id).unwrap().is_empty());
    s.queue
        .record_stage_progress(&w, &cmd.request_id, job.generation, &p)
        .unwrap();
    let stopped = s.queue.cancel(&cmd.request_id, job.revision).unwrap();
    assert_eq!(stopped.state, TaskLifecycle::Cancelling);
    assert!(s
        .queue
        .record_stage_progress(&w, &cmd.request_id, job.generation, &measurement(10, 10))
        .is_err());
    assert_eq!(
        s.queue.stage_progress(&cmd.request_id).unwrap()[0].percent,
        Some(10)
    );
}
#[test]
fn independent_stage_rows_and_new_text_input_do_not_move_queue_stage_backwards() {
    let s = SqliteStores::memory().unwrap();
    let cmd = command();
    s.queue.enqueue(&cmd, None).unwrap();
    let w = worker(&s, "owner");
    let job = s.queue.claim_next(&w).unwrap().unwrap();
    let mut text = measurement(9, 10);
    text.stage = CourseBatchStage::Text;
    text.unit = ProgressUnit::Items;
    text.basis = ProgressBasis::ReceivedInput;
    s.queue
        .record_stage_progress(&w, &cmd.request_id, job.generation, &text)
        .unwrap();
    text.total = Some(45);
    s.queue
        .record_stage_progress(&w, &cmd.request_id, job.generation, &text)
        .unwrap();
    s.queue
        .record_stage_progress(&w, &cmd.request_id, job.generation, &measurement(40, 100))
        .unwrap();
    let rows = s.queue.stage_progress(&cmd.request_id).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].percent, Some(20));
    assert_eq!(rows[1].percent, Some(40));
    assert_eq!(s.queue.get(&cmd.request_id).unwrap().unwrap().stage, None);
}
#[test]
fn corrupt_diagnostic_metadata_does_not_hide_jobs_or_turn_into_completion() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let cmd = command();
    s.queue.enqueue(&cmd, None).unwrap();
    let sql = rusqlite::Connection::open(&p).unwrap();
    sql.execute(
        "UPDATE processing_job_metadata SET progress_json='not-json' WHERE request_id=?1",
        [&cmd.request_id],
    )
    .unwrap();
    assert!(s.queue.stage_progress(&cmd.request_id).unwrap().is_empty());
    assert_eq!(s.queue.overview().unwrap().jobs.len(), 1);
    assert_eq!(
        s.queue.get(&cmd.request_id).unwrap().unwrap().state,
        TaskLifecycle::Queued
    );
}
#[test]
fn schema23_upgrade_adds_observations_only_and_future_version_stays_rejected() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let cmd = command();
    let job = s.queue.enqueue(&cmd, None).unwrap();
    drop(s);
    let sql = rusqlite::Connection::open(&p).unwrap();
    sql.execute_batch(
        "DROP TABLE manual_structure_revisions; DROP TABLE processing_text_stream_parts; DROP TABLE course_batch_publications; DROP TABLE course_batch_production; ALTER TABLE processing_job_metadata DROP COLUMN progress_json; PRAGMA user_version=23;",
    )
    .unwrap();
    let upgraded = SqliteStores::open(&p).unwrap();
    assert_eq!(
        sql.pragma_query_value::<u32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        27
    );
    assert_eq!(upgraded.queue.get(&cmd.request_id).unwrap(), Some(job));
    assert!(upgraded
        .queue
        .stage_progress(&cmd.request_id)
        .unwrap()
        .is_empty());
    drop(upgraded);
    sql.pragma_update(None, "user_version", 28).unwrap();
    assert!(SqliteStores::open(&p).is_err());
    assert_eq!(
        sql.pragma_query_value::<u32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        28
    );
}


fn stream_update(sequence:u64,phase:linewise_core::text_stream::TextStreamPhase)->linewise_core::text_stream::TextStreamUpdate {
 use linewise_core::text_stream::{TextStreamSnapshot,TextStreamUpdate};
 TextStreamUpdate { snapshot:TextStreamSnapshot { call_id:"private-stream".into(),sequence,started_at_ms:1000,model:"account-model".into(),stage:CourseBatchStage::Text,batch:None,phase,elapsed_ms:sequence*100,received_bytes:sequence,received_sentences:sequence,error:None },raw:vec![sequence as u8],sentences:vec![serde_json::json!({"source_text":format!("Sentence {sequence}.")})] }
}
#[test]
fn stream_prefix_is_durable_private_and_regular_ticks_preserve_its_snapshot() {
 use linewise_core::text_stream::TextStreamPhase;
 let p=path();let s=SqliteStores::open(&p).unwrap();let c=command();s.queue.enqueue(&c,None).unwrap();let w=worker(&s,"stream-owner");let job=s.queue.claim_next(&w).unwrap().unwrap();
 for sequence in [1,2] {s.queue.record_text_stream(&w,&c.request_id,job.generation,&stream_update(sequence,TextStreamPhase::Writing)).unwrap();}
 s.queue.record_stage_progress(&w,&c.request_id,job.generation,&measurement(1,10)).unwrap();
 let reopened=SqliteStores::open(&p).unwrap();let views=reopened.queue.stage_progress(&c.request_id).unwrap();let stream=views.iter().find_map(|v|v.text_stream.as_ref()).unwrap();assert_eq!(stream.received_sentences,2);
 let unchanged=reopened.queue.get(&c.request_id).unwrap().unwrap();assert_eq!(unchanged.revision,job.revision);assert_eq!(unchanged.command.payload,c.payload);
 let sql=rusqlite::Connection::open(&p).unwrap();let parts:Vec<(Vec<u8>,String)> = sql.prepare("SELECT raw,sentences_json FROM processing_text_stream_parts ORDER BY sequence").unwrap().query_map([],|r|Ok((r.get(0)?,r.get(1)?))).unwrap().map(Result::unwrap).collect();assert_eq!(parts.len(),2);assert_eq!(parts[0].0,vec![1]);assert!(parts[1].1.contains("Sentence 2."));
 assert_eq!(sql.query_row("SELECT count(*) FROM sentences",[],|r|r.get::<_,u64>(0)).unwrap(),0,"stream candidates must not be published course data");
 s.queue.record_text_stream(&w,&c.request_id,job.generation,&stream_update(1,TextStreamPhase::Thinking)).unwrap();assert_eq!(s.queue.stage_progress(&c.request_id).unwrap().iter().find_map(|v|v.text_stream.as_ref()).unwrap().received_sentences,2);
 let wrong=WorkerLease{owner_id:"other".into(),term:w.term};assert!(s.queue.record_text_stream(&wrong,&c.request_id,job.generation,&stream_update(3,TextStreamPhase::Writing)).is_err());
 let stopping=s.queue.cancel(&c.request_id,job.revision).unwrap();let stopped=s.queue.settle_cancel(&w,&c.request_id,job.generation,stopping.revision).unwrap();s.queue.purge(&c.request_id,stopped.revision).unwrap();assert_eq!(sql.query_row("SELECT count(*) FROM processing_text_stream_parts",[],|r|r.get::<_,u64>(0)).unwrap(),0);
}
#[test]
fn stream_journal_accepts_cancellation_exit_evidence_but_rejects_retired_generation() {
 use linewise_core::text_stream::TextStreamPhase;
 let p=path();let s=SqliteStores::open(&p).unwrap();let c=command();s.queue.enqueue(&c,None).unwrap();let w=worker(&s,"stream-owner");let job=s.queue.claim_next(&w).unwrap().unwrap();
 let sql=rusqlite::Connection::open(&p).unwrap();sql.execute("UPDATE processing_jobs SET state='cancelling',cancel_requested=1 WHERE request_id=?1",[&c.request_id]).unwrap();
 s.queue.record_text_stream(&w,&c.request_id,job.generation,&stream_update(1,TextStreamPhase::Writing)).unwrap();let view=s.queue.stage_progress(&c.request_id).unwrap();assert_eq!(view[0].text_stream.as_ref().unwrap().phase,TextStreamPhase::Stopped);
 sql.execute("UPDATE processing_jobs SET state='cancelled' WHERE request_id=?1",[&c.request_id]).unwrap();assert!(s.queue.record_text_stream(&w,&c.request_id,job.generation,&stream_update(2,TextStreamPhase::Writing)).is_err());
}
