use linewise_app::workspace::{DictationRequest, RatingRequest};
use linewise_bootstrap::{assemble, WiringSpec};
use linewise_core::{
    execution::Material, fsrs::Rating, ports::StoreBundle, scoring::ScoreOutcome, Subtitle,
    SubtitleCue,
};
use linewise_providers::transport::UnconfiguredProvider;
use linewise_storage::SqliteStores;
use std::sync::Arc;

fn seed(stores: &StoreBundle) {
    let raw = Subtitle {
        lang: "en".into(),
        cues: vec![SubtitleCue {
            id: 1,
            start_ms: 0,
            end_ms: 2000,
            end_estimated: false,
            text: "hello world".into(),
            words: vec![],
        }],
    };
    stores
        .materials
        .put(&Material {
            material_id: "course".into(),
            source_hash: "hash".into(),
            processing_fingerprint: "v1".into(),
            sentences: linewise_core::segment_cues(&raw.cues, &[vec![0]]).unwrap(),
            raw: raw.clone(),
            linear: raw,
        })
        .unwrap();
}
#[test]
fn dictation_review_replay_and_restart_preserve_atomic_learning() {
    let root =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/learning-tests");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join(format!(
        "{}.sqlite",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let stores = SqliteStores::open(&path).unwrap();
    seed(&stores);
    let app = assemble(WiringSpec {
        stores,
        provider: Arc::new(UnconfiguredProvider),
    });
    let sentence = app.course("course").unwrap().sentences[0]
        .sentence_id
        .clone();
    let mut request = DictationRequest {
        request_id: "019a0000-0000-7000-8000-000000000001".into(),
        material_id: "course".into(),
        sentence_id: sentence.clone(),
        input: "hello".into(),
        composition_active: true,
        now_ms: 100,
    };
    assert!(matches!(
        app.submit_dictation(request.clone()).unwrap(),
        ScoreOutcome::CompositionActive
    ));
    assert!(app.review_queue(100).unwrap().is_empty());
    request.composition_active = false;
    let result = app.submit_dictation(request.clone()).unwrap();
    assert!(
        matches!(&result,ScoreOutcome::Scored(s) if s.has_wrong() && s.wrong_words()==["world"])
    );
    assert_eq!(app.submit_dictation(request.clone()).unwrap(), result);
    request.input = "changed".into();
    assert!(app.submit_dictation(request).is_err());
    assert_eq!(app.review_queue(100).unwrap().len(), 1);
    let rating = RatingRequest {
        request_id: "019a0000-0000-7000-8000-000000000002".into(),
        material_id: "course".into(),
        sentence_id: sentence.clone(),
        rating: Rating::Good,
        utc_offset_minutes: 0,
        now_ms: 101,
    };
    let entry = app.rate(rating.clone()).unwrap();
    assert!(entry.due_at > 101);
    assert_eq!(app.rate(rating).unwrap().due_at, entry.due_at);
    assert!(app.review_queue(101).unwrap().is_empty());
    drop(app);
    let stores = SqliteStores::open(&path).unwrap();
    assert_eq!(stores.learning.wrong_words(&sentence).unwrap()[0].count, 1);
    assert_eq!(stores.learning.card(&sentence).unwrap().unwrap().reps, 1);
    let app = assemble(WiringSpec {
        stores,
        provider: Arc::new(UnconfiguredProvider),
    });
    assert_eq!(app.review_queue(entry.due_at).unwrap().len(), 1);
    let data = app
        .workspace_command(r#"{"export":{"material_id":"course"}}"#)
        .unwrap();
    assert!(data.contains("hello world"));
    assert!(!data.contains("stability"));
}

#[test]
fn version_one_upgrade_and_failed_learning_transaction_keep_data() {
    let root =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/learning-tests");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join(format!(
        "upgrade-{}.sqlite",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection
        .execute_batch(include_str!("../../linewise-storage/migrations/0001.sql"))
        .unwrap();
    connection.pragma_update(None, "user_version", 1).unwrap();
    drop(connection);
    let stores = SqliteStores::open(&path).unwrap();
    seed(&stores);
    let app = assemble(WiringSpec {
        stores,
        provider: Arc::new(UnconfiguredProvider),
    });
    let sentence = app.course("course").unwrap().sentences[0]
        .sentence_id
        .clone();
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection.execute_batch("CREATE TRIGGER fail_words BEFORE INSERT ON wrong_words BEGIN SELECT RAISE(ABORT,'test rollback'); END;").unwrap();
    let request = DictationRequest {
        request_id: "019a0000-0000-7000-8000-000000000003".into(),
        material_id: "course".into(),
        sentence_id: sentence,
        input: "hello".into(),
        composition_active: false,
        now_ms: 100,
    };
    assert!(app.submit_dictation(request.clone()).is_err());
    for table in [
        "practice_events",
        "learning_results",
        "srs_records",
        "wrong_words",
    ] {
        assert_eq!(
            connection
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r
                    .get::<_, u32>(0))
                .unwrap(),
            0
        );
    }
    connection
        .execute_batch("DROP TRIGGER fail_words;")
        .unwrap();
    assert!(app.submit_dictation(request).is_ok());
}
