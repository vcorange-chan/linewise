use linewise_app::{
    study::SetStudyLimitsRequest,
    workspace::{DictationRequest, RatingRequest, SetLearningSettingsRequest},
};
use linewise_bootstrap::{assemble, WiringSpec};
use linewise_core::{
    execution::Material,
    fsrs::{Rating, MS_PER_DAY},
    study::DailyStudyUsage,
    Subtitle, SubtitleCue,
};
use linewise_providers::transport::UnconfiguredProvider;
use linewise_storage::SqliteStores;
use std::sync::Arc;
fn key(id: u16) -> String {
    format!("019a0000-0000-7000-8000-{id:012}")
}

#[test]
fn daily_queue_consumption_is_per_sentence_local_day_and_atomic_with_learning() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/daily-study")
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
        cues: (0..3)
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
        sentences: linewise_core::segment_cues(&raw.cues, &[vec![0], vec![1], vec![2]]).unwrap(),
        raw: raw.clone(),
        linear: raw,
    };
    let ids = material.sentence_ids();
    stores.materials.put(&material).unwrap();
    let app = assemble(WiringSpec {
        stores,
        provider: Arc::new(UnconfiguredProvider),
    });
    let now = 10 * MS_PER_DAY + 13 * 3_600_000;
    for (index, id) in ids.iter().enumerate() {
        app.submit_dictation(DictationRequest {
            request_id: key(400 + index as u16),
            material_id: "c".into(),
            sentence_id: id.clone(),
            input: "hello".into(),
            composition_active: false,
            now_ms: now,
        })
        .unwrap();
    }
    assert_eq!(app.review_queue_summary(now, 600).unwrap().entries.len(), 3);
    app.set_study_limits(SetStudyLimitsRequest {
        request_id: key(410),
        new_per_day: Some(1),
        review_per_day: Some(1),
        now_ms: now,
    })
    .unwrap();
    app.set_learning_settings(SetLearningSettingsRequest {
        request_id: key(411),
        desired_retention: 0.93,
        now_ms: now,
    })
    .unwrap();
    assert_eq!(
        app.learning_settings().unwrap().study_limits().new_per_day,
        Some(1)
    );
    let arranged = app.review_queue_summary(now, 600).unwrap();
    assert_eq!(arranged.entries.len(), 1);
    assert_eq!(arranged.deferred_new, 2);
    let rating = |index: usize, id, now_ms| RatingRequest {
        request_id: key(id),
        material_id: "c".into(),
        sentence_id: ids[index].clone(),
        rating: Rating::Good,
        now_ms,
        utc_offset_minutes: 600,
    };
    let first = rating(0, 420, now);
    app.rate(first.clone()).unwrap();
    app.rate(first).unwrap();
    app.rate(rating(0, 421, now + 1)).unwrap();
    assert_eq!(
        learning.daily_usage(10).unwrap(),
        DailyStudyUsage {
            new_cards: 1,
            review_cards: 0
        }
    );
    let used = app.review_queue_summary(now + 2, 600).unwrap();
    assert!(used.entries.is_empty());
    assert_eq!(used.remaining_new, Some(0));
    assert_eq!(used.deferred_new, 2);
    // Explicit practice remains available beyond the automatic arrangement.
    app.rate(rating(1, 422, now + 3)).unwrap();
    assert_eq!(learning.daily_usage(10).unwrap().new_cards, 2);
    let tomorrow = app.review_queue_summary(now + 3_600_000, 600).unwrap();
    assert_eq!(tomorrow.day_id, 11);
    assert_eq!(tomorrow.completed, DailyStudyUsage::default());
    assert_eq!(tomorrow.entries.len(), 1);
    let later = 20 * MS_PER_DAY + 13 * 3_600_000;
    let due = app.review_queue_summary(later, 600).unwrap();
    assert_eq!(due.entries.iter().filter(|e| !e.is_new).count(), 1);
    assert_eq!(due.entries.iter().filter(|e| e.is_new).count(), 1);
    assert_eq!(due.deferred_reviews, 1);
    app.rate(rating(0, 430, later)).unwrap();
    assert_eq!(learning.daily_usage(20).unwrap().review_cards, 1);
    let failing = rating(2, 431, later + 1);
    let old_card = learning.card(&ids[2]).unwrap();
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection.execute_batch(&format!("CREATE TRIGGER fail_study BEFORE INSERT ON learning_results WHEN NEW.event_id='{}' BEGIN SELECT RAISE(ABORT,'study rollback'); END;",failing.request_id)).unwrap();
    assert!(app.rate(failing.clone()).is_err());
    assert_eq!(
        learning.daily_usage(20).unwrap(),
        DailyStudyUsage {
            new_cards: 0,
            review_cards: 1
        }
    );
    assert_eq!(learning.card(&ids[2]).unwrap(), old_card);
    connection.execute_batch("DROP TRIGGER fail_study").unwrap();
    app.rate(failing.clone()).unwrap();
    app.rate(failing).unwrap();
    assert_eq!(
        learning.daily_usage(20).unwrap(),
        DailyStudyUsage {
            new_cards: 1,
            review_cards: 1
        }
    );
    drop(connection);
    drop(learning);
    drop(app);
    let restarted = assemble(WiringSpec {
        stores: SqliteStores::open(&path).unwrap(),
        provider: Arc::new(UnconfiguredProvider),
    });
    let queue = restarted.review_queue_summary(later + 2, 600).unwrap();
    assert_eq!(
        queue.completed,
        DailyStudyUsage {
            new_cards: 1,
            review_cards: 1
        }
    );
    assert!(queue.entries.is_empty());
    assert_eq!(queue.deferred_reviews, 1);
    assert!(restarted.review_queue_summary(later, 841).is_err());
}

#[test]
fn absent_timezone_keeps_legacy_rating_fingerprint_bytes() {
    let legacy = format!(
        r#"{{"request_id":"{}","material_id":"c","sentence_id":"s","rating":"good","now_ms":100}}"#,
        key(440)
    );
    let decoded: RatingRequest = serde_json::from_str(&legacy).unwrap();
    assert_eq!(decoded.utc_offset_minutes, 0);
    assert_eq!(serde_json::to_string(&decoded).unwrap(), legacy);
}
