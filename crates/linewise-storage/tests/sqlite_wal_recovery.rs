//! Real private WAL/commit/crash regression. No model, provider or user data.
use linewise_core::{cachekey::content_hash, execution::Checkpoint, DispatchStep};
use linewise_storage::SqliteStores;
use rusqlite::Connection;
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

const SOURCE_ID: &str =
    "2026-03-13 10:38:09 737ae4a34738ffa0c3ff7f9bb18df914dd1cad163f28fd6b6e114a344fe6d618";
const COUNT: usize = 40;

fn test_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/sqlite-wal-upgrade-tests")
}

#[test]
fn linked_sqlite_is_the_pinned_wal_reset_fixed_release() {
    let connection = Connection::open_in_memory().unwrap();
    assert_eq!(rusqlite::version_number(), 3_051_003);
    let source: String = connection
        .query_row("SELECT sqlite_source_id()", [], |r| r.get(0))
        .unwrap();
    assert_eq!(source, SOURCE_ID);
}

fn bytes(index: usize) -> Vec<u8> {
    format!("complete original response for private WAL task {index}").into_bytes()
}

#[test]
fn wal_writer_child() {
    let Some(root) = std::env::var_os("LINEWISE_SQLITE_WAL_TEST_ROOT") else {
        return;
    };
    let root = PathBuf::from(root).canonicalize().unwrap();
    let anchor = test_root().canonicalize().unwrap();
    assert!(root.starts_with(anchor));
    assert!(root
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("case-"));
    let database = root.join("private.sqlite");
    let stores = SqliteStores::open(&database).unwrap();
    for index in 0..COUNT {
        let raw = bytes(index);
        let mut checkpoint = Checkpoint {
            task_id: format!("wal-task-{index}"),
            request_hash: content_hash(format!("request-{index}").as_bytes()),
            step: DispatchStep::Dispatched,
            response_hash: None,
        };
        stores.checkpoints.save(&checkpoint).unwrap();
        checkpoint.step = DispatchStep::Sent;
        stores.checkpoints.save(&checkpoint).unwrap();
        checkpoint.step = DispatchStep::ResponsePersisted;
        checkpoint.response_hash = Some(content_hash(&raw));
        stores.checkpoints.save_response(&checkpoint, &raw).unwrap();
    }
    let pending = Connection::open(&database).unwrap();
    pending
        .execute_batch("BEGIN IMMEDIATE; INSERT INTO uncommitted_probe VALUES(1);")
        .unwrap();
    // This is only a driver handshake. The parent independently checks every
    // committed raw/checkpoint after the process exits and the WAL is reopened.
    std::fs::write(
        root.join("ready"),
        format!("{}:{COUNT}", std::process::id()),
    )
    .unwrap();
    loop {
        std::thread::park_timeout(Duration::from_secs(1));
    }
}

#[test]
fn checkpointing_and_abrupt_writer_exit_preserve_atomic_raw_and_checkpoint() {
    let anchor = test_root();
    std::fs::create_dir_all(&anchor).unwrap();
    let root = anchor.join(format!(
        "case-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let database = root.join("private.sqlite");
    drop(SqliteStores::open(&database).unwrap());
    let setup = Connection::open(&database).unwrap();
    setup
        .execute_batch("CREATE TABLE uncommitted_probe(value INTEGER NOT NULL)")
        .unwrap();
    drop(setup);
    let stop = Arc::new(AtomicBool::new(false));
    let observer_stop = stop.clone();
    let observer_path = database.clone();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let checkpointer = std::thread::spawn(move || {
        let connection = Connection::open(observer_path).unwrap();
        connection.busy_timeout(Duration::from_secs(5)).unwrap();
        ready_tx.send(()).unwrap();
        let mut samples = 0;
        while !observer_stop.load(Ordering::Acquire) {
            let _: (i64, i64, i64) = connection
                .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .unwrap();
            samples += 1;
            std::thread::yield_now();
        }
        samples
    });
    ready_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "wal_writer_child", "--nocapture"])
        .env("LINEWISE_SQLITE_WAL_TEST_ROOT", &root)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let reached = loop {
        if root.join("ready").exists() {
            break true;
        }
        if child.try_wait().unwrap().is_some() || Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    if reached {
        assert_eq!(
            std::fs::read_to_string(root.join("ready")).unwrap(),
            format!("{}:{COUNT}", child.id())
        );
    }
    if child.try_wait().unwrap().is_none() {
        child.kill().unwrap();
    }
    let exit = child.wait().unwrap();
    stop.store(true, Ordering::Release);
    let checkpoint_calls = checkpointer.join().unwrap();
    assert!(reached, "private child did not finish the committed prefix");
    assert!(
        !exit.success(),
        "the private writer was meant to exit abruptly"
    );
    assert!(checkpoint_calls > 0);
    verify_after_reopen(&database);
}

fn verify_after_reopen(database: &Path) {
    let connection = Connection::open(database).unwrap();
    let integrity: String = connection
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
    assert!(connection
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .query([])
        .unwrap()
        .next()
        .unwrap()
        .is_none());
    let uncommitted: u64 = connection
        .query_row("SELECT COUNT(*) FROM uncommitted_probe", [], |r| r.get(0))
        .unwrap();
    assert_eq!(uncommitted, 0);
    let stores = SqliteStores::open(database).unwrap();
    for index in 0..COUNT {
        let task = format!("wal-task-{index}");
        assert_eq!(
            stores.checkpoints.raw_response(&task).unwrap(),
            Some(bytes(index))
        );
        let checkpoint = stores.checkpoints.latest(&task).unwrap().unwrap();
        assert_eq!(checkpoint.step, DispatchStep::ResponsePersisted);
        assert_eq!(checkpoint.response_hash, Some(content_hash(&bytes(index))));
    }
}
