use linewise_app::workspace::{RatingRequest, SetLearningSettingsRequest};
use linewise_bootstrap::{assemble, WiringSpec};
use linewise_core::{
    execution::Material, fsrs::Rating, learning::LearningSettings, Subtitle, SubtitleCue,
};
use linewise_providers::transport::UnconfiguredProvider;
use linewise_storage::SqliteStores;
use std::sync::Arc;

fn settings(id: u16, retention: f32) -> SetLearningSettingsRequest {
    SetLearningSettingsRequest {
        request_id: format!("019a0000-0000-7000-8000-{id:012}"),
        desired_retention: retention,
        now_ms: 100,
    }
}
#[test]
fn retention_changes_future_intervals_and_atomic_preferences_survive_replay_and_restart() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/learning-settings")
        .join(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
                .to_string(),
        );
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("state.sqlite");
    let stores = SqliteStores::open(&path).unwrap();
    let learning = stores.learning.clone();
    let raw = Subtitle {
        lang: "en".into(),
        cues: (0..2)
            .map(|id| SubtitleCue {
                id,
                start_ms: id * 2000,
                end_ms: (id + 1) * 2000,
                end_estimated: false,
                text: "hello world".into(),
                words: vec![],
            })
            .collect(),
    };
    let material = Material {
        material_id: "c".into(),
        source_hash: "s".into(),
        processing_fingerprint: "p".into(),
        sentences: linewise_core::segment_cues(&raw.cues, &[vec![0], vec![1]]).unwrap(),
        raw: raw.clone(),
        linear: raw,
    };
    let ids = material.sentence_ids();
    stores.materials.put(&material).unwrap();
    let app = assemble(WiringSpec {
        stores,
        provider: Arc::new(UnconfiguredProvider),
    });
    assert_eq!(app.learning_settings().unwrap().desired_retention(), 0.9);
    let rating = |index: usize, id| RatingRequest {
        request_id: format!("019a0000-0000-7000-8000-{id:012}"),
        material_id: "c".into(),
        sentence_id: ids[index].clone(),
        rating: Rating::Easy,
        utc_offset_minutes: 0,
        now_ms: 100,
    };
    let original = app.rate(rating(0, 201)).unwrap();
    let old_card = learning.card(&ids[0]).unwrap();
    let high = settings(202, 0.97);
    app.set_learning_settings(high.clone()).unwrap();
    let high_rating = rating(1, 203);
    let reviewed = app.rate(high_rating.clone()).unwrap();
    assert!(reviewed.due_at < original.due_at);
    assert_eq!(learning.card(&ids[0]).unwrap(), old_card);
    app.set_learning_settings(settings(204, 0.85)).unwrap();
    assert_eq!(
        app.set_learning_settings(high).unwrap().desired_retention(),
        0.97
    );
    assert_eq!(app.learning_settings().unwrap().desired_retention(), 0.85);
    let connection = rusqlite::Connection::open(&path).unwrap();
    let json: String = connection
        .query_row(
            "SELECT json FROM practice_events WHERE event_id=?1",
            [&high_rating.request_id],
            |r| r.get(0),
        )
        .unwrap();
    let event: linewise_core::practice::PracticeEvent = serde_json::from_str(&json).unwrap();
    let payload: serde_json::Value = serde_json::from_str(&event.payload).unwrap();
    assert_eq!(
        payload["fsrs_params"]["desired_retention"]
            .as_f64()
            .unwrap() as f32,
        0.97
    );
    let failing = settings(205, 0.95);
    connection.execute_batch(&format!("CREATE TRIGGER fail_settings BEFORE UPDATE ON idempotency_keys WHEN NEW.key='{}' BEGIN SELECT RAISE(ABORT,'settings rollback'); END;",failing.request_id)).unwrap();
    assert!(app.set_learning_settings(failing.clone()).is_err());
    assert_eq!(app.learning_settings().unwrap().desired_retention(), 0.85);
    connection
        .execute_batch("DROP TRIGGER fail_settings")
        .unwrap();
    app.set_learning_settings(failing).unwrap();
    assert!(app.set_learning_settings(settings(205, 0.7)).is_err());
    for value in [0.0, 1.0, -0.5, f32::NAN, f32::INFINITY] {
        assert!(app.set_learning_settings(settings(206, value)).is_err());
    }
    drop(connection);
    drop(learning);
    drop(app);
    let restarted = assemble(WiringSpec {
        stores: SqliteStores::open(&path).unwrap(),
        provider: Arc::new(UnconfiguredProvider),
    });
    assert_eq!(
        restarted.learning_settings().unwrap().desired_retention(),
        0.95
    );
    assert_eq!(restarted.rate(high_rating).unwrap().due_at, reviewed.due_at);
    assert!(
        serde_json::from_str::<LearningSettings>(r#"{"desired_retention":0.9,"stability":1}"#)
            .is_err()
    );
    let query: serde_json::Value = serde_json::from_str(
        &restarted
            .workspace_command(r#"{"learning_settings":{}}"#)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(query["desired_retention"].as_f64().unwrap() as f32, 0.95);
    assert_eq!(query.as_object().unwrap().len(), 2);
}
