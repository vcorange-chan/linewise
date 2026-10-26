use linewise_core::{
    cachekey::content_hash,
    file_command::{CapturedFile, FileInputManifest},
    ports::IdemBegin,
};
use linewise_storage::SqliteStores;
const KEY: &str = "019a0000-0000-7000-8000-000000000154";
fn database() -> std::path::PathBuf {
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = std::env::var_os("LINEWISE_STORAGE_TEST_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/processing-context-storage")
        });
    std::fs::create_dir_all(&root).unwrap();
    root.join(format!(
        "{}-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}

#[test]
fn context_and_business_begin_roll_back_together_and_generic_begin_cannot_bypass() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection.execute_batch("CREATE TRIGGER reject_context BEFORE INSERT ON processing_commands BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    assert!(stores
        .idempotency
        .begin_processing(KEY, "fp", "service-P1", None, 100)
        .is_err());
    let count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM idempotency_keys WHERE key=?1",
            [KEY],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
    connection
        .execute_batch("DROP TRIGGER reject_context")
        .unwrap();
    assert_eq!(
        stores
            .idempotency
            .begin_processing(KEY, "fp", "service-P1", None, 100)
            .unwrap(),
        IdemBegin::Fresh
    );
    assert!(stores.idempotency.begin(KEY, "fp", 101).is_err());
    assert!(stores
        .idempotency
        .begin_processing(KEY, "fp", "service-P2", None, 101)
        .is_err());
    assert_eq!(
        stores
            .idempotency
            .begin_processing(KEY, "fp", "service-P1", None, 200_000_000)
            .unwrap(),
        IdemBegin::InProgress
    );
}

#[test]
fn processing_file_and_business_completion_share_one_transaction() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let envelope = content_hash(b"sealed-file-envelope");
    stores
        .idempotency
        .begin_file_command(KEY, &envelope, 100)
        .unwrap();
    let mut manifest = FileInputManifest {
        sealed: true,
        ..Default::default()
    };
    manifest.inputs.insert(
        "source".into(),
        Some(CapturedFile {
            path: "owned/source".into(),
            sha256: content_hash(b"same"),
            size: 4,
        }),
    );
    stores
        .idempotency
        .save_file_inputs(KEY, &envelope, None, &manifest)
        .unwrap();
    assert_eq!(
        stores
            .idempotency
            .begin_processing(KEY, "fp", "service-P1", Some(&envelope), 100)
            .unwrap(),
        IdemBegin::Fresh
    );
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection.execute_batch("CREATE TRIGGER reject_processing_completion BEFORE UPDATE OF result ON processing_commands BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    assert!(stores.idempotency.finish(KEY, "fp", b"result").is_err());
    let completed:i64=connection.query_row("SELECT (SELECT COUNT(*) FROM idempotency_keys WHERE result IS NOT NULL)+(SELECT COUNT(*) FROM file_commands WHERE result IS NOT NULL)+(SELECT COUNT(*) FROM processing_commands WHERE result IS NOT NULL)",[],|r|r.get(0)).unwrap();
    assert_eq!(completed, 0);
    connection
        .execute_batch("DROP TRIGGER reject_processing_completion")
        .unwrap();
    stores.idempotency.finish(KEY, "fp", b"result").unwrap();
    assert!(stores
        .idempotency
        .finish(KEY, "fp", b"replacement")
        .is_err());
    assert_eq!(
        stores
            .idempotency
            .begin_processing(KEY, "fp", "service-P1", Some(&envelope), 200_000_000)
            .unwrap(),
        IdemBegin::Replayed(b"result".to_vec())
    );
    assert!(stores
        .idempotency
        .begin_processing(KEY, "fp", "service-P2", Some(&envelope), 200_000_000)
        .is_err());
}

#[test]
fn two_connections_racing_different_uuids_cannot_accept_the_same_pending_business() {
    let path = database();
    drop(SqliteStores::open(&path).unwrap());
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let threads = [KEY, "019a0000-0000-7000-8000-000000000155"]
        .into_iter()
        .map(|key| {
            let path = path.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let stores = SqliteStores::open(path).unwrap();
                barrier.wait();
                stores
                    .idempotency
                    .begin_processing(key, "same-fp", "service-P1", None, 100)
            })
        })
        .collect::<Vec<_>>();
    let results = threads
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(r, Ok(IdemBegin::Fresh)))
            .count(),
        1
    );
    assert_eq!(results.iter().filter(|r| r.is_err()).count(), 1);
    let connection = rusqlite::Connection::open(path).unwrap();
    let counts:(i64,i64)=connection.query_row("SELECT (SELECT COUNT(*) FROM idempotency_keys),(SELECT COUNT(*) FROM processing_commands)",[],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
    assert_eq!(counts, (1, 1));
}

#[test]
fn an_existing_sealed_file_binding_proves_context_but_a_fresh_legacy_capture_does_not() {
    let stores = SqliteStores::open(database()).unwrap();
    let envelope = content_hash(b"existing-sealed-service-envelope");
    stores
        .idempotency
        .begin_file_command(KEY, &envelope, 100)
        .unwrap();
    let mut manifest = FileInputManifest {
        sealed: true,
        ..Default::default()
    };
    manifest.inputs.insert(
        "source".into(),
        Some(CapturedFile {
            path: "owned/source".into(),
            sha256: content_hash(b"same"),
            size: 4,
        }),
    );
    stores
        .idempotency
        .save_file_inputs(KEY, &envelope, None, &manifest)
        .unwrap();
    // This is the pre-0013 file protocol: its original service envelope already
    // bound this business fingerprint while the request was accepted and sealed.
    stores
        .idempotency
        .begin_file_business(KEY, &envelope, "fp", 100)
        .unwrap();
    assert_eq!(
        stores
            .idempotency
            .begin_processing(KEY, "fp", "service-P1", Some(&envelope), 101)
            .unwrap(),
        IdemBegin::InProgress
    );
    assert!(stores
        .idempotency
        .begin_processing(KEY, "fp", "service-P2", Some(&envelope), 102)
        .is_err());
    assert!(stores
        .idempotency
        .begin_processing(
            KEY,
            "fp",
            "service-P1",
            Some(&content_hash(b"different-envelope")),
            103
        )
        .is_err());
}

#[test]
fn legacy_sealed_completions_never_adopt_the_callers_current_service() {
    for missing_file_result in [false, true] {
        let path = database();
        let stores = SqliteStores::open(&path).unwrap();
        let envelope = content_hash(b"old-sealed-envelope-with-no-processing-context");
        stores
            .idempotency
            .begin_file_command(KEY, &envelope, 100)
            .unwrap();
        let mut manifest = FileInputManifest {
            sealed: true,
            ..Default::default()
        };
        manifest.inputs.insert(
            "source".into(),
            Some(CapturedFile {
                path: "old/owned/source".into(),
                sha256: content_hash(b"old"),
                size: 3,
            }),
        );
        stores
            .idempotency
            .save_file_inputs(KEY, &envelope, None, &manifest)
            .unwrap();
        stores
            .idempotency
            .begin_file_business(KEY, &envelope, "old-fp", 100)
            .unwrap();
        stores
            .idempotency
            .finish(KEY, "old-fp", b"old-completion")
            .unwrap();
        let connection = rusqlite::Connection::open(&path).unwrap();
        if missing_file_result {
            // Exercise the later completed-idempotency branch as well as the
            // early file receipt branch; neither proves the current provider.
            connection
                .execute(
                    "UPDATE file_commands SET result=NULL WHERE request_id=?1",
                    [KEY],
                )
                .unwrap();
        }
        assert_eq!(
            stores
                .idempotency
                .begin_processing(
                    KEY,
                    "old-fp",
                    "new-service-P2",
                    Some(&envelope),
                    200_000_000
                )
                .unwrap(),
            IdemBegin::Replayed(b"old-completion".to_vec())
        );
        let context: Option<String> = connection
            .query_row(
                "SELECT context_hash FROM processing_commands WHERE request_id=?1",
                [KEY],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            context.is_none(),
            "an old completed file envelope does not identify today's service"
        );
        assert_eq!(
            stores
                .idempotency
                .begin_processing(
                    KEY,
                    "old-fp",
                    "new-service-P3",
                    Some(&envelope),
                    200_000_001
                )
                .unwrap(),
            IdemBegin::Replayed(b"old-completion".to_vec())
        );
    }
}
