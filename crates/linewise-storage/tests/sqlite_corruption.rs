use linewise_core::ports::StorageError;
use linewise_storage::SqliteStores;
use rusqlite::{Connection, ErrorCode, OpenFlags};
use std::path::{Path, PathBuf};

struct PrivateDatabase {
    root: PathBuf,
    path: PathBuf,
}
impl PrivateDatabase {
    fn new(label: &str) -> Self {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "linewise-sqlite-corruption-{}-{}-{}-{label}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("private.sqlite");
        Self { root, path }
    }
}
impl Drop for PrivateDatabase {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).unwrap();
    }
}
fn open_error(path: &Path) -> StorageError {
    match SqliteStores::open(path) {
        Ok(_) => panic!("invalid database unexpectedly opened"),
        Err(error) => error,
    }
}
fn native_schema_error(path: &Path) -> ErrorCode {
    let reader = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    reader
        .query_row("SELECT count(*) FROM sqlite_schema", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap_err()
        .sqlite_error_code()
        .unwrap()
}
fn assert_sqlite_corrupt(error: StorageError) {
    match error {
        StorageError::Corrupt(marker) => assert_eq!(marker, "storage.sqlite_corrupt"),
        other => panic!("expected typed SQLite corruption, got {other:?}"),
    }
}

#[test]
fn a_real_non_database_file_is_rejected_without_replacement_or_private_details() {
    let private = PrivateDatabase::new("notadb");
    let bytes = b"Private original transcript; this file is not a SQLite database.";
    std::fs::write(&private.path, bytes).unwrap();
    assert_eq!(native_schema_error(&private.path), ErrorCode::NotADatabase);
    assert_sqlite_corrupt(open_error(&private.path));
    assert_eq!(std::fs::read(&private.path).unwrap(), bytes);
}

#[test]
fn a_real_sqlite_file_with_a_damaged_schema_page_is_classified_by_its_native_code() {
    let private = PrivateDatabase::new("btree");
    let connection = Connection::open(&private.path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE original(value TEXT); INSERT INTO original VALUES('preserve');",
        )
        .unwrap();
    assert_eq!(
        connection
            .query_row("SELECT value FROM original", [], |row| row
                .get::<_, String>(0))
            .unwrap(),
        "preserve"
    );
    connection.close().unwrap();
    let mut bytes = std::fs::read(&private.path).unwrap();
    assert_eq!(&bytes[..16], b"SQLite format 3\0");
    assert_eq!(bytes[100], 13); // First page: SQLite schema leaf-table B-tree.
    bytes[100] = 0; // An invalid page type, without inventing a provider error.
    std::fs::write(&private.path, &bytes).unwrap();
    assert_eq!(
        native_schema_error(&private.path),
        ErrorCode::DatabaseCorrupt
    );
    assert_sqlite_corrupt(open_error(&private.path));
    assert_eq!(std::fs::read(&private.path).unwrap(), bytes);
}

#[test]
fn an_unopenable_path_remains_an_io_error() {
    let private = PrivateDatabase::new("missing-parent");
    let path = private.root.join("absent").join("state.sqlite");
    assert!(matches!(open_error(&path), StorageError::Io(_)));
    assert!(!path.exists());
}

#[test]
fn a_future_schema_is_rejected_without_claiming_physical_sqlite_corruption() {
    let private = PrivateDatabase::new("future-schema");
    let connection = Connection::open(&private.path).unwrap();
    connection.pragma_update(None, "user_version", 99).unwrap();
    connection.close().unwrap();
    match open_error(&private.path) {
        StorageError::Corrupt(reason) => {
            assert_eq!(reason, "database version newer than supported");
        }
        other => panic!("expected the existing schema gate, got {other:?}"),
    }
    let reader =
        Connection::open_with_flags(&private.path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(
        reader
            .pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))
            .unwrap(),
        99
    );
}
