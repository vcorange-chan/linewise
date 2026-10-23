#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
//! A failed projection remains durable evidence, never a cursor ACK or subtitle.
#[path = "common/asr_fixture.rs"]
mod fixture;
use fixture::{encode, Fixture};
use linewise_bootstrap::asr_chunks::{ChunkCoordinator, ChunkError};
use serde_json::json;

#[test]
fn failed_projection_is_saved_before_rejection_and_reopen_cannot_advance_or_replace_it() {
    let fixture = Fixture::new();
    let coordinator = fixture.coordinator();
    let plan_id = fixture.plan.id().unwrap();
    let mut state = coordinator.restore(&plan_id).unwrap();
    let initial = state.cursor().clone();
    let window = state.next_window().unwrap().unwrap();
    let mut wire = fixture.wire(0);
    wire["response"] = json!({"language":"en","runtime":{"complete":true,"cancelled_after_completion":false},"failed_projection":{
    "version":1,"code":"invalid_segment_evidence","engine_segments":[
        {"index":0,"t0_10ms":0,"t1_10ms":10,"text_bytes_hex":"68656c6c6f"},
        {"index":1,"t0_10ms":700,"t1_10ms":700,"text_bytes_hex":"ffc300"},
        {"index":2,"t0_10ms":-2,"t1_10ms":9000,"text_bytes_hex":"6166746572"}
    ]}});
    let raw = encode(wire);
    assert!(matches!(
        coordinator.preserve_and_accept(&fixture.key, &mut state, &window, &raw),
        Err(ChunkError::Invalid(
            "invalid native failed-projection evidence"
        ))
    ));
    assert_eq!(state.cursor(), &initial);
    assert_eq!(state.next_window().unwrap(), Some(window));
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
    let journal = fixture
        .stores
        .asr_chunks
        .journal(&plan_id)
        .unwrap()
        .unwrap();
    let reader = rusqlite::Connection::open_with_flags(
        &fixture.path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let accepted: i64 = reader
        .query_row(
            "SELECT accepted FROM asr_chunks WHERE plan_id=?1 AND chunk_index=0",
            [&plan_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(accepted, 0);
    drop(reader);
    assert!(journal.manifest.is_none());
    let path = fixture.path.clone();
    let key = fixture.key.clone();
    let replacement = encode(fixture.wire(0));
    drop(fixture);
    let stores = linewise_storage::SqliteStores::open(path).unwrap();
    let coordinator = ChunkCoordinator::new(stores.asr_chunks.clone());
    let mut restored = coordinator.restore(&plan_id).unwrap();
    assert!(matches!(
        coordinator.accept_pending(&key, &mut restored),
        Err(ChunkError::Invalid(
            "invalid native failed-projection evidence"
        ))
    ));
    assert_eq!(restored.cursor(), &initial);
    let pending = restored.next_window().unwrap().unwrap();
    assert!(coordinator
        .preserve_and_accept(&key, &mut restored, &pending, &replacement,)
        .is_err());
    assert_eq!(
        stores.asr_chunks.raw_chunk(&plan_id, 0).unwrap().unwrap().1,
        raw
    );
    assert!(coordinator.finish(&key, &restored).is_err());
}
