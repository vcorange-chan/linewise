//! Isolated private upgrade fixture; historical JSON and scheduling stay byte-identical.
use linewise_core::{cachekey::content_hash, execution::Material, Subtitle, SubtitleCue};
use linewise_storage::SqliteStores;
#[test]
fn schema_26_upgrades_and_reopens_without_rewriting_course_or_learning_and_future_versions_stay_intact(
) {
    let root = std::env::temp_dir().join(format!(
        "linewise-manual-upgrade-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("private.sqlite");
    let source = Subtitle {
        lang: "en".into(),
        cues: vec![SubtitleCue {
            id: 0,
            start_ms: 100,
            end_ms: 2000,
            text: "Historical original.".into(),
            words: vec![],
            end_estimated: false,
        }],
    };
    let material = Material {
        material_id: "preserved-course".into(),
        source_hash: content_hash(b"original"),
        processing_fingerprint: content_hash(b"recipe"),
        sentences: linewise_core::segment_cues(&source.cues, &[vec![0]]).unwrap(),
        raw: source.clone(),
        linear: source,
    };
    let stores = SqliteStores::open(&path).unwrap();
    stores.materials.put(&material).unwrap();
    drop(stores);
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute("INSERT INTO srs_records(sentence_id,stability,difficulty,lapses,reps,last_review_at,due_at,updated_at) VALUES(?1,2,5,0,3,100,2000,100)",[&material.sentence_ids()[0]]).unwrap();
    let before: String = sql
        .query_row(
            "SELECT json FROM materials WHERE material_id=?1",
            [&material.material_id],
            |r| r.get(0),
        )
        .unwrap();
    sql.execute_batch("DROP TABLE manual_structure_revisions; PRAGMA user_version=26;")
        .unwrap();
    let upgraded = SqliteStores::open(&path).unwrap();
    assert_eq!(
        sql.pragma_query_value::<u32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        27
    );
    assert_eq!(
        upgraded.materials.get(&material.material_id).unwrap(),
        Some(material.clone())
    );
    assert_eq!(upgraded.learning.cards().unwrap()[0].reps, 3);
    assert_eq!(upgraded.materials.list().unwrap(), vec![material.clone()]);
    drop(upgraded);
    let reopened = SqliteStores::open(&path).unwrap();
    assert_eq!(
        reopened.materials.get(&material.material_id).unwrap(),
        Some(material.clone())
    );
    assert_eq!(reopened.learning.cards().unwrap()[0].reps, 3);
    drop(reopened);
    let after: String = sql
        .query_row(
            "SELECT json FROM materials WHERE material_id=?1",
            [&material.material_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(after, before);
    sql.pragma_update(None, "user_version", 28).unwrap();
    assert!(SqliteStores::open(&path).is_err());
    assert_eq!(
        sql.pragma_query_value::<u32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        28
    );
    let after: String = sql
        .query_row(
            "SELECT json FROM materials WHERE material_id=?1",
            [&material.material_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(after, before);
    drop(sql);
    std::fs::remove_dir_all(root).unwrap();
}
