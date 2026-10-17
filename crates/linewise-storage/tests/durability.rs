use linewise_core::{
    cachekey::content_hash,
    execution::Checkpoint,
    ports::{IdemBegin, StoreBundle},
    DispatchStep,
};
use linewise_storage::SqliteStores;
use std::path::PathBuf;

fn path(label: &str) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/storage-tests");
    std::fs::create_dir_all(&root).unwrap();
    root.join(format!(
        "{}-{}-{}.sqlite",
        label,
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ))
}
fn intent() -> Checkpoint {
    Checkpoint {
        task_id: "t".into(),
        request_hash: content_hash(b"request"),
        step: DispatchStep::Dispatched,
        response_hash: None,
    }
}
fn sent(stores: &StoreBundle) -> Checkpoint {
    let mut cp = intent();
    stores.checkpoints.save(&cp).unwrap();
    cp.step = DispatchStep::Sent;
    stores.checkpoints.save(&cp).unwrap();
    cp
}

#[test]
fn response_and_checkpoint_commit_atomically_and_survive_reopen() {
    let path = path("response");
    let stores = SqliteStores::open(&path).unwrap();
    let mut cp = sent(&stores);
    cp.step = DispatchStep::ResponsePersisted;
    cp.response_hash = Some(content_hash(b"raw bytes"));
    // 普通 save 不得假造响应已保存。
    assert!(stores.checkpoints.save(&cp).is_err());
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection.execute_batch("CREATE TRIGGER fail_checkpoint BEFORE INSERT ON checkpoints WHEN NEW.ordinal=2 BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    assert!(stores.checkpoints.save_response(&cp, b"raw bytes").is_err());
    assert!(stores.checkpoints.raw_response("t").unwrap().is_none()); // response insert rolled back
    assert_eq!(
        stores.checkpoints.latest("t").unwrap().unwrap().step,
        DispatchStep::Sent
    );
    connection
        .execute_batch("DROP TRIGGER fail_checkpoint")
        .unwrap();
    stores.checkpoints.save_response(&cp, b"raw bytes").unwrap();
    drop(stores);
    let stores = SqliteStores::open(&path).unwrap();
    assert_eq!(stores.checkpoints.latest("t").unwrap(), Some(cp));
    assert_eq!(
        stores.checkpoints.raw_response("t").unwrap().unwrap(),
        b"raw bytes"
    );
    connection
        .execute(
            "UPDATE raw_responses SET bytes=?1",
            [b"tampered".as_slice()],
        )
        .unwrap();
    assert!(stores.checkpoints.latest("t").is_err());
}

#[test]
fn replay_ttl_does_not_remove_long_term_dispatch_identity() {
    let stores = SqliteStores::memory().unwrap();
    sent(&stores);
    assert_eq!(
        stores.idempotency.begin("key", "input", 0).unwrap(),
        IdemBegin::Fresh
    );
    stores
        .idempotency
        .finish("key", "input", b"result")
        .unwrap();
    assert_eq!(
        stores.idempotency.begin("key", "input", 1).unwrap(),
        IdemBegin::Replayed(b"result".to_vec())
    );
    assert!(stores
        .idempotency
        .begin("key", "different input", 1)
        .is_err());
    assert_eq!(
        stores
            .idempotency
            .begin("key", "input", 86_400_000)
            .unwrap(),
        IdemBegin::Fresh
    );
    assert_eq!(
        stores.checkpoints.latest("t").unwrap().unwrap().step,
        DispatchStep::Sent
    );
}

#[test]
fn newer_database_is_rejected_without_resetting_it() {
    let path = path("newer");
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection.pragma_update(None, "user_version", 99).unwrap();
    assert!(SqliteStores::open(&path).is_err());
    assert_eq!(
        connection
            .pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap(),
        99
    );
}
