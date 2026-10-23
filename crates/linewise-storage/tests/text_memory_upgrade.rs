use linewise_core::{
    cachekey::content_hash,
    processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
    TaskLifecycle,
};
use linewise_storage::SqliteStores;

#[test]
fn schema_14_queue_survives_text_memory_version_gate_and_reopen() {
    let path = std::env::temp_dir().join(format!(
        "linewise-text-memory-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let connection = rusqlite::Connection::open(&path).unwrap();
    for sql in [
        include_str!("../migrations/0001.sql"),
        include_str!("../migrations/0002.sql"),
        include_str!("../migrations/0003.sql"),
        include_str!("../migrations/0004.sql"),
        include_str!("../migrations/0005.sql"),
        include_str!("../migrations/0006.sql"),
        include_str!("../migrations/0007.sql"),
        include_str!("../migrations/0008.sql"),
        include_str!("../migrations/0009.sql"),
        include_str!("../migrations/0010.sql"),
        include_str!("../migrations/0011.sql"),
        include_str!("../migrations/0012.sql"),
        include_str!("../migrations/0013.sql"),
        include_str!("../migrations/0014.sql"),
    ] {
        connection.execute_batch(sql).unwrap();
    }
    let payload = br#"{"version":1,"command":{"subtitle":{}}}"#.to_vec();
    let legacy = NewProcessingJob {
        request_id: "019a0000-0000-7000-8000-000000000151".into(),
        operation: ProcessingOperation::Subtitle,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: "upgrade-fixture".into(),
        file_envelope: None,
        created_at_ms: 100,
    };
    connection
        .execute(
            "INSERT INTO processing_jobs(request_id,command,state) VALUES(?1,?2,'queued')",
            rusqlite::params![legacy.request_id, serde_json::to_vec(&legacy).unwrap()],
        )
        .unwrap();
    connection.pragma_update(None, "user_version", 14).unwrap();
    let stores = SqliteStores::open(&path).unwrap();
    assert_eq!(
        connection
            .pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap(),
        22
    );
    let retained = stores.queue.get(&legacy.request_id).unwrap().unwrap();
    assert_eq!(retained.command, legacy);
    assert_eq!(retained.state, TaskLifecycle::Queued);
    let overview = stores.queue.overview().unwrap();
    assert_eq!(overview.jobs[0].operation, ProcessingOperation::Subtitle);
    assert_eq!(overview.jobs[0].created_at_ms, 100);
    let payload = br#"{"version":1,"command":{"text":{}}}"#.to_vec();
    let new = NewProcessingJob {
        request_id: "019a0000-0000-7000-8000-000000000152".into(),
        operation: ProcessingOperation::TextMemory,
        payload_hash: content_hash(&payload),
        payload,
        ..legacy
    };
    let queued = stores.queue.enqueue(&new, None).unwrap();
    let overview = stores.queue.overview().unwrap();
    assert_eq!(overview.queue_depth, 2);
    assert_eq!(overview.jobs[1].operation, ProcessingOperation::TextMemory);
    assert_eq!(overview.jobs[1].created_at_ms, new.created_at_ms);
    assert_eq!(stores.queue.front().unwrap(), Some(retained));
    drop(stores);
    let reopened = SqliteStores::open(&path).unwrap();
    assert_eq!(reopened.queue.get(&new.request_id).unwrap(), Some(queued));
    // Newer schemas remain intact and are never silently downgraded.
    drop(reopened);
    connection.pragma_update(None, "user_version", 23).unwrap();
    assert!(SqliteStores::open(&path).is_err());
    assert_eq!(
        connection
            .pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap(),
        23
    );
}

#[test]
fn overview_does_not_decode_large_history_payloads_and_front_reads_only_fifo_head() {
    let path = std::env::temp_dir().join(format!(
        "linewise-overview-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let stores = SqliteStores::open(&path).unwrap();
    let payload =
        serde_json::to_vec(&serde_json::json!({"source":"x".repeat(4 * 1024 * 1024)})).unwrap();
    let history = NewProcessingJob {
        request_id: "019a0000-0000-7000-8000-000000000153".into(),
        operation: ProcessingOperation::TextMemory,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: "overview-fixture".into(),
        file_envelope: None,
        created_at_ms: 200,
    };
    stores.queue.enqueue(&history, None).unwrap();
    let payload = br#"{"version":1}"#.to_vec();
    let queued = NewProcessingJob {
        request_id: "019a0000-0000-7000-8000-000000000154".into(),
        payload_hash: content_hash(&payload),
        payload,
        created_at_ms: 201,
        ..history.clone()
    };
    let queued = stores.queue.enqueue(&queued, None).unwrap();
    let connection = rusqlite::Connection::open(&path).unwrap();
    // A historical BLOB made deliberately undecodable proves overview/front do
    // not visit it. Ordinary full get must still detect that corrupt command.
    connection
        .execute(
            "UPDATE processing_jobs SET state='completed',result=?1,command=?2 WHERE request_id=?3",
            rusqlite::params![
                b"{}".as_slice(),
                vec![b'x'; 4 * 1024 * 1024],
                history.request_id
            ],
        )
        .unwrap();
    assert!(stores.queue.get(&history.request_id).is_err());
    let overview = stores.queue.overview().unwrap();
    assert_eq!(overview.queue_depth, 1);
    assert_eq!(overview.jobs.len(), 2);
    assert_eq!(overview.jobs[0].state, TaskLifecycle::Completed);
    assert_eq!(overview.jobs[0].operation, ProcessingOperation::TextMemory);
    assert!(serde_json::to_vec(&overview).unwrap().len() < 2048);
    assert_eq!(stores.queue.front().unwrap(), Some(queued));
    // Repository-level owner proofs simulate successive processes here; OS
    // lock retention is verified separately by bootstrap process-kill tests.
    let first = stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "old".into(),
        ))
        .unwrap();
    stores.queue.claim_next(&first).unwrap().unwrap();
    let second = stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "new".into(),
        ))
        .unwrap();
    let recovered = stores.queue.recover(&second).unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(
        recovered[0].command.request_id,
        "019a0000-0000-7000-8000-000000000154"
    );
    assert_eq!(recovered[0].state, TaskLifecycle::Interrupted);
    assert!(stores.queue.get(&history.request_id).is_err());
    // Unlike terminal history, an invalid active command must stop recovery.
    let active = stores
        .queue
        .resume(
            &second,
            &recovered[0].command.request_id,
            recovered[0].revision,
        )
        .unwrap();
    connection
        .execute(
            "UPDATE processing_jobs SET command=?1 WHERE request_id=?2",
            rusqlite::params![b"invalid active job".as_slice(), active.command.request_id],
        )
        .unwrap();
    let third = stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "third".into(),
        ))
        .unwrap();
    assert!(stores.queue.recover(&third).is_err());
}
