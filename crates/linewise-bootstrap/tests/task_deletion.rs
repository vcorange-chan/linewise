#![cfg(all(windows, feature = "factory-media", feature = "factory-sqlite"))]
//! Actual private filesystem/SQLite cleanup across runtime restart; no model.
use linewise_bootstrap::{
    assemble, defaults, processing_runtime::ProcessingRuntime, task_deletion,
};
use linewise_core::{
    cachekey::content_hash,
    file_command::{CapturedFile, FileInputManifest},
    processing_queue::{NewProcessingJob, ProcessingOperation},
};
use linewise_providers::transport::UnconfiguredProvider;
use linewise_storage::SqliteStores;
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    os::windows::fs::OpenOptionsExt,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[test]
fn locked_temporary_file_does_not_undo_delete_and_runtime_restart_finishes_cleanup() {
    let root = std::env::temp_dir().join(format!(
        "linewise-delete-restart-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    let database = root.join("state.sqlite");
    let stores = SqliteStores::open(&database).unwrap();
    let id = "019a0000-0000-7000-8000-000000001970";
    let envelope = content_hash(b"private captured media");
    let receipt = stores
        .idempotency
        .begin_file_command(id, &envelope, 100)
        .unwrap();
    let directory = PathBuf::from(receipt.directory);
    fs::create_dir_all(&directory).unwrap();
    let media = directory.join("source.wav");
    let bytes = b"captured temporary media";
    fs::write(&media, bytes).unwrap();
    let external = root.join("user-original.wav");
    fs::write(&external, b"external original is preserved").unwrap();
    let manifest = FileInputManifest {
        version: 1,
        sealed: true,
        inputs: BTreeMap::from([(
            "media".into(),
            Some(CapturedFile {
                path: media.to_string_lossy().into(),
                sha256: content_hash(bytes),
                size: bytes.len() as u64,
            }),
        )]),
    };
    stores
        .idempotency
        .save_file_inputs(id, &envelope, None, &manifest)
        .unwrap();
    let payload = serde_json::to_vec(&serde_json::json!({"private":"queue body"})).unwrap();
    stores
        .queue
        .enqueue(
            &NewProcessingJob {
                request_id: id.into(),
                operation: ProcessingOperation::Subtitle,
                payload_hash: content_hash(&payload),
                payload,
                service_identity: "private cleanup fixture".into(),
                file_envelope: Some(envelope),
                created_at_ms: 100,
            },
            None,
        )
        .unwrap();
    let stopped = stores.queue.cancel(id, 0).unwrap();
    let held = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&media)
        .unwrap();
    let result = task_deletion::delete(stores.queue.as_ref(), id, stopped.revision).unwrap();
    assert!(result.deleted);
    assert_eq!(result.cleanup_pending, 1);
    assert!(stores.queue.get(id).unwrap().is_none());
    assert!(stores.queue.is_deleted(id).unwrap());
    assert_eq!(stores.queue.pending_purge_cleanup().unwrap().len(), 1);
    assert!(media.is_file());
    drop(held);
    drop(stores);
    let mut runtime = ProcessingRuntime::start(
        assemble(defaults::sqlite(&database, Arc::new(UnconfiguredProvider)).unwrap()),
        "cleanup-cold-restart".into(),
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while media.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !media.exists(),
        "startup must retry the durable exact-file cleanup"
    );
    assert!(runtime.handle().get(id).unwrap().is_none());
    assert!(runtime.handle().overview().unwrap().jobs.is_empty());
    assert_eq!(
        fs::read(&external).unwrap(),
        b"external original is preserved"
    );
    runtime.shutdown().unwrap();
    let reopened = SqliteStores::open(&database).unwrap();
    assert!(reopened.queue.pending_purge_cleanup().unwrap().is_empty());
    assert!(reopened.queue.is_deleted(id).unwrap());
}
