use linewise_core::{
    cachekey::content_hash,
    file_command::{CapturedFile, FileInputManifest},
    ports::IdemBegin,
};
use linewise_storage::SqliteStores;

fn database() -> std::path::PathBuf {
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = std::env::var_os("LINEWISE_STORAGE_TEST_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/file-receipt-tests")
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
const KEY: &str = "019a0000-0000-7000-8000-000000000120";
#[test]
fn pending_identity_survives_ttl_and_cannot_be_replaced_by_another_uuid() {
    let stores = SqliteStores::open(database()).unwrap();
    let other = "019a0000-0000-7000-8000-000000000121";
    assert_eq!(
        stores.idempotency.begin(KEY, "pending", 0).unwrap(),
        IdemBegin::Fresh
    );
    assert_eq!(
        stores
            .idempotency
            .begin(KEY, "pending", 200_000_000)
            .unwrap(),
        IdemBegin::InProgress
    );
    assert!(stores
        .idempotency
        .begin(other, "pending", 200_000_000)
        .is_err());
    let envelope = content_hash(b"later file envelope");
    stores
        .idempotency
        .begin_file_command(KEY, &envelope, 200_000_000)
        .unwrap();
    let mut inputs = FileInputManifest::default();
    inputs.inputs.insert(
        "source".into(),
        Some(CapturedFile {
            path: "new-owned-path".into(),
            sha256: content_hash(b"same data"),
            size: 9,
        }),
    );
    inputs.sealed = true;
    stores
        .idempotency
        .save_file_inputs(KEY, &envelope, None, &inputs)
        .unwrap();
    // Capturing new bytes cannot prove how the legacy task was dispatched.
    assert!(stores
        .idempotency
        .begin_file_business(KEY, &envelope, "pending", 200_000_001)
        .is_err());
    assert_eq!(
        stores
            .idempotency
            .begin(KEY, "pending", 200_000_001)
            .unwrap(),
        IdemBegin::InProgress
    );
    let mut appended = inputs.clone();
    appended.inputs.insert("later".into(), None);
    assert!(stores
        .idempotency
        .save_file_inputs(KEY, &envelope, Some(&inputs), &appended)
        .is_err());
}
#[test]
fn proven_legacy_completion_is_replayed_before_short_ttl_cleanup() {
    let stores = SqliteStores::open(database()).unwrap();
    stores.idempotency.begin(KEY, "legacy", 0).unwrap();
    stores
        .idempotency
        .finish(KEY, "legacy", b"old-completion")
        .unwrap();
    let envelope = content_hash(b"legacy file envelope");
    assert!(stores
        .idempotency
        .begin_file_command(KEY, &envelope, 200_000_000)
        .unwrap()
        .result
        .is_none());
    let mut inputs = FileInputManifest::default();
    inputs.inputs.insert(
        "source".into(),
        Some(CapturedFile {
            path: "owned/source".into(),
            sha256: content_hash(b"x"),
            size: 1,
        }),
    );
    inputs.sealed = true;
    stores
        .idempotency
        .save_file_inputs(KEY, &envelope, None, &inputs)
        .unwrap();
    assert_eq!(
        stores
            .idempotency
            .begin_file_business(KEY, &envelope, "legacy", 200_000_000)
            .unwrap(),
        IdemBegin::Replayed(b"old-completion".to_vec())
    );
    assert_eq!(
        stores
            .idempotency
            .begin_file_command(KEY, &envelope, 200_000_001)
            .unwrap()
            .result,
        Some(b"old-completion".to_vec())
    );
}
#[test]
fn accepted_inputs_are_immutable_and_completion_receipt_is_atomic_and_survives_ttl() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let envelope = content_hash(b"file-request");
    let first = stores
        .idempotency
        .begin_file_command(KEY, &envelope, 100)
        .unwrap();
    assert!(first.result.is_none() && first.manifest.is_none());
    let mut inputs = FileInputManifest::default();
    inputs.inputs.insert(
        "source".into(),
        Some(CapturedFile {
            path: "owned/source.wav".into(),
            sha256: content_hash(b"source"),
            size: 6,
        }),
    );
    stores
        .idempotency
        .save_file_inputs(KEY, &envelope, None, &inputs)
        .unwrap();
    assert!(stores
        .idempotency
        .save_file_inputs(KEY, &envelope, None, &inputs)
        .is_err());
    let mut changed = inputs.clone();
    changed
        .inputs
        .get_mut("source")
        .unwrap()
        .as_mut()
        .unwrap()
        .sha256 = content_hash(b"replacement");
    assert!(stores
        .idempotency
        .save_file_inputs(KEY, &envelope, Some(&inputs), &changed)
        .is_err());
    assert!(stores
        .idempotency
        .begin_file_command(KEY, &content_hash(b"other"), 100)
        .is_err());
    assert!(stores
        .idempotency
        .begin(KEY, "inner-verified", 100)
        .is_err());
    assert!(stores
        .idempotency
        .begin_file_business(KEY, &envelope, "inner-verified", 100)
        .is_err());
    let old = inputs.clone();
    inputs.sealed = true;
    stores
        .idempotency
        .save_file_inputs(KEY, &envelope, Some(&old), &inputs)
        .unwrap();
    assert_eq!(
        stores
            .idempotency
            .begin_file_business(KEY, &envelope, "inner-verified", 100)
            .unwrap(),
        IdemBegin::Fresh
    );
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection.execute_batch("CREATE TRIGGER fail_receipt BEFORE UPDATE OF result ON file_commands WHEN NEW.result IS NOT NULL BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    assert!(stores
        .idempotency
        .finish(KEY, "inner-verified", b"result")
        .is_err());
    assert_eq!(
        stores
            .idempotency
            .begin_file_business(KEY, &envelope, "inner-verified", 101)
            .unwrap(),
        IdemBegin::InProgress
    );
    assert!(stores
        .idempotency
        .begin_file_command(KEY, &envelope, 101)
        .unwrap()
        .result
        .is_none());
    connection
        .execute_batch("DROP TRIGGER fail_receipt")
        .unwrap();
    stores
        .idempotency
        .finish(KEY, "inner-verified", b"result")
        .unwrap();
    drop(stores);
    let reopened = SqliteStores::open(&path).unwrap();
    let receipt = reopened
        .idempotency
        .begin_file_command(KEY, &envelope, 200_000_000)
        .unwrap();
    assert_eq!(receipt.manifest, Some(inputs));
    assert_eq!(receipt.result, Some(b"result".to_vec()));
    assert_eq!(
        reopened
            .idempotency
            .begin(KEY, "inner-verified", 200_000_000)
            .unwrap(),
        IdemBegin::Replayed(b"result".to_vec())
    );
    assert!(reopened
        .idempotency
        .begin(KEY, "changed-inner", 200_000_000)
        .is_err());
}
#[test]
fn a_legacy_result_cannot_be_guessed_and_a_tampered_manifest_is_rejected() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    stores
        .idempotency
        .begin(KEY, "legacy-business-input", 0)
        .unwrap();
    stores
        .idempotency
        .finish(KEY, "legacy-business-input", b"legacy-result")
        .unwrap();
    let envelope = content_hash(b"file-request");
    assert!(stores
        .idempotency
        .begin_file_command(KEY, &envelope, 1)
        .unwrap()
        .result
        .is_none());
    assert!(stores.idempotency.begin(KEY, "different-input", 1).is_err());
    assert!(stores
        .idempotency
        .begin_file_command(KEY, &envelope, 1)
        .unwrap()
        .result
        .is_none());
    assert_eq!(
        stores
            .idempotency
            .begin(KEY, "legacy-business-input", 1)
            .unwrap(),
        IdemBegin::Replayed(b"legacy-result".to_vec())
    );
    assert!(stores
        .idempotency
        .begin_file_command(KEY, &envelope, 1)
        .unwrap()
        .result
        .is_none());
    let mut inputs = FileInputManifest::default();
    inputs.inputs.insert(
        "source".into(),
        Some(CapturedFile {
            path: "owned/source".into(),
            sha256: content_hash(b"x"),
            size: 1,
        }),
    );
    inputs.sealed = true;
    stores
        .idempotency
        .save_file_inputs(KEY, &envelope, None, &inputs)
        .unwrap();
    assert_eq!(
        stores
            .idempotency
            .begin_file_business(KEY, &envelope, "legacy-business-input", 1)
            .unwrap(),
        IdemBegin::Replayed(b"legacy-result".to_vec())
    );
    assert_eq!(
        stores
            .idempotency
            .begin_file_command(KEY, &envelope, 1)
            .unwrap()
            .result,
        Some(b"legacy-result".to_vec())
    );
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection
        .execute(
            "UPDATE file_commands SET manifest=?1 WHERE request_id=?2",
            rusqlite::params![b"changed".as_slice(), KEY],
        )
        .unwrap();
    assert!(stores
        .idempotency
        .begin_file_command(KEY, &envelope, 2)
        .is_err());
}
