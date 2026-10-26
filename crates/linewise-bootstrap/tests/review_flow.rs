use linewise_app::{
    review::{ReviewAction, ReviewRequest},
    workspace::DictationRequest,
};
use linewise_bootstrap::{assemble, WiringSpec};
use linewise_core::{
    cachekey::content_hash,
    execution::{Material, SentenceAnalysis},
    ports::StoreBundle,
    EditOp, EditOpKind, EditScript, Reason, Span, Subtitle, SubtitleCue,
};
use linewise_providers::transport::UnconfiguredProvider;
use linewise_storage::SqliteStores;
use std::sync::Arc;
fn seed(stores: &StoreBundle, raw_text: &str, script: EditScript) -> String {
    let raw = Subtitle {
        lang: "en".into(),
        cues: vec![SubtitleCue {
            id: 1,
            start_ms: 0,
            end_ms: 2000,
            end_estimated: false,
            text: raw_text.into(),
            words: vec![],
        }],
    };
    let sentences = linewise_core::segment_cues(&raw.cues, &[vec![0]]).unwrap();
    let id = sentences[0].stable_id("c", 0).0;
    stores
        .materials
        .put(&Material {
            material_id: "c".into(),
            source_hash: "s".into(),
            processing_fingerprint: "p".into(),
            sentences,
            raw: raw.clone(),
            linear: raw,
        })
        .unwrap();
    stores
        .materials
        .save_analysis(&SentenceAnalysis {
            word_timing_policy: None,
            sentence_id: id.clone(),
            script: Some(script),
            target_language: "zh".into(),
            translation: "我喜欢我的猫".into(),
            translation_source_hash: Some(content_hash(raw_text.as_bytes())),
            fallback_reason: None,
        })
        .unwrap();
    id
}
fn review(id: &str, request_id: &str, action: ReviewAction) -> ReviewRequest {
    ReviewRequest {
        request_id: request_id.into(),
        material_id: "c".into(),
        sentence_id: id.into(),
        action,
        now_ms: 100,
    }
}
#[test]
fn explicit_review_forks_learned_baselines_atomically_and_survives_restart() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/review-revisions")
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
    let repo = stores.materials.clone();
    let learning = stores.learning.clone();
    let raw = "I like my cat a lot";
    let start = raw.find("cat").unwrap() as u32;
    let keep = |start, end| EditOp {
        op: EditOpKind::Keep,
        src_span: Span { start, end },
        new_text: None,
        ts: None,
        grounded: None,
        reason: None,
    };
    let script = EditScript {
        schema_version: 2,
        ops: vec![
            keep(0, start),
            EditOp {
                op: EditOpKind::Substitute,
                src_span: Span {
                    start,
                    end: start + 3,
                },
                new_text: Some("dog".into()),
                ts: None,
                grounded: Some(false),
                reason: Some(Reason::AsrError),
            },
            keep(start + 3, raw.len() as u32),
        ],
    };
    let id = seed(&stores, raw, script.clone());
    let app = assemble(WiringSpec {
        stores,
        provider: Arc::new(UnconfiguredProvider),
    });
    let original = app.course("c").unwrap();
    assert_eq!(original.sentences[0].clean_text, raw);
    assert!(original.sentences[0].has_ungrounded);
    assert!(original.sentences[0].translation.is_some());
    let adoption = review(
        &id,
        "019a0000-0000-7000-8000-000000000031",
        ReviewAction::AdoptUngrounded,
    );
    let chosen = app.review_sentence(adoption.clone()).unwrap();
    assert_eq!(chosen.sentences[0].clean_text, "I like my dog a lot");
    assert!(chosen.sentences[0].translation.is_none());
    assert!(app.audio_plan("c").unwrap().spans.is_empty());
    assert_eq!(repo.analysis(&id).unwrap().unwrap().script, Some(script));
    assert_eq!(
        app.review_sentence(adoption.clone()).unwrap().sentences[0].clean_text,
        "I like my dog a lot"
    );
    assert!(app
        .review_sentence(ReviewRequest {
            action: ReviewAction::Restore,
            ..adoption
        })
        .is_err());
    app.review_sentence(review(
        &id,
        "019a0000-0000-7000-8000-000000000032",
        ReviewAction::Restore,
    ))
    .unwrap();
    assert_eq!(app.course("c").unwrap().sentences[0].clean_text, raw);
    app.submit_dictation(DictationRequest {
        request_id: "019a0000-0000-7000-8000-000000000033".into(),
        material_id: "c".into(),
        sentence_id: id.clone(),
        input: raw.into(),
        composition_active: false,
        now_ms: 101,
    })
    .unwrap();
    let saved_card = learning.card(&id).unwrap();
    let revision_request = review(
        &id,
        "019a0000-0000-7000-8000-000000000034",
        ReviewAction::AdoptUngrounded,
    );
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection.execute_batch("CREATE TRIGGER fail_revision BEFORE INSERT ON course_revisions BEGIN SELECT RAISE(ABORT,'revision rollback'); END;").unwrap();
    assert!(app.review_sentence(revision_request.clone()).is_err());
    assert_eq!(app.library().unwrap().len(), 1);
    assert_eq!(learning.card(&id).unwrap(), saved_card);
    let orphaned: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sentences WHERE material_id!='c'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(orphaned, 0);
    connection
        .execute_batch("DROP TRIGGER fail_revision")
        .unwrap();
    let revised = app.review_sentence(revision_request.clone()).unwrap();
    assert_ne!(revised.material_id, "c");
    assert_ne!(revised.sentences[0].sentence_id, id);
    assert_eq!(revised.sentences[0].clean_text, "I like my dog a lot");
    assert_eq!(learning.card(&id).unwrap(), saved_card);
    assert!(learning
        .card(&revised.sentences[0].sentence_id)
        .unwrap()
        .is_none());
    assert_eq!(app.library().unwrap().len(), 2);
    let revised_script = repo
        .analysis(&revised.sentences[0].sentence_id)
        .unwrap()
        .unwrap()
        .script
        .unwrap();
    assert!(revised_script
        .ops
        .iter()
        .any(|op| op.grounded == Some(false)));
    assert!(app
        .audio_plan(&revised.material_id)
        .unwrap()
        .spans
        .is_empty());
    assert_eq!(
        serde_json::to_value(app.review_sentence(revision_request.clone()).unwrap()).unwrap(),
        serde_json::to_value(&revised).unwrap()
    );
    assert_eq!(app.course("c").unwrap().sentences[0].clean_text, raw);
    drop(connection);
    drop(repo);
    drop(learning);
    drop(app);
    let restarted = assemble(WiringSpec {
        stores: SqliteStores::open(&path).unwrap(),
        provider: Arc::new(UnconfiguredProvider),
    });
    assert_eq!(
        serde_json::to_value(restarted.review_sentence(revision_request).unwrap()).unwrap(),
        serde_json::to_value(&revised).unwrap()
    );
    assert_eq!(restarted.library().unwrap().len(), 2);
    assert_eq!(restarted.course("c").unwrap().sentences[0].clean_text, raw);
}
#[test]
fn stale_review_snapshot_cannot_overwrite_a_newer_choice_or_commit_a_response() {
    let stores = SqliteStores::memory().unwrap();
    let id = seed(
        &stores,
        "hello world",
        EditScript {
            schema_version: 2,
            ops: vec![EditOp {
                op: EditOpKind::Keep,
                src_span: Span { start: 0, end: 11 },
                new_text: None,
                ts: None,
                grounded: None,
                reason: None,
            }],
        },
    );
    let expected = stores.materials.review_snapshot("c").unwrap().unwrap();
    let chosen = linewise_core::execution::SentenceChoice {
        playback_bounds: None,
        sentence_id: id,
        restored: true,
        adopted_ungrounded: false,
    };
    stores.materials.save_sentence_choice(&chosen).unwrap();
    let request = "019a0000-0000-7000-8000-000000000035";
    stores
        .idempotency
        .begin(request, "stale-review", 100)
        .unwrap();
    assert!(stores
        .materials
        .commit_sentence_review(&linewise_core::execution::SentenceReviewMutation {
            request_id: request.into(),
            fingerprint: "stale-review".into(),
            expected,
            choice: chosen.clone(),
            revision_id: "new-revision".into(),
            original_result: b"must not commit".to_vec(),
            revision_result: vec![],
            now_ms: 100,
        })
        .is_err());
    assert_eq!(
        stores
            .materials
            .sentence_choice(&chosen.sentence_id)
            .unwrap(),
        Some(chosen)
    );
    assert_eq!(
        stores
            .idempotency
            .begin(request, "stale-review", 101)
            .unwrap(),
        linewise_core::ports::IdemBegin::InProgress
    );
    assert_eq!(stores.materials.list().unwrap().len(), 1);
}
#[test]
fn five_component_translation_cache_uses_private_context_and_first_committed_value() {
    let stores = SqliteStores::memory().unwrap();
    let mut key = linewise_core::TranslationCacheKey {
        normalize_algo_version: 1,
        src_lang: "en".into(),
        tgt_lang: "zh".into(),
        sentence_hash: linewise_core::sentence_hash("Hello world"),
        context: Some("local-private".into()),
    };
    assert!(stores.materials.translation(&key).unwrap().is_none());
    assert_eq!(
        stores.materials.save_translation(&key, "你好世界").unwrap(),
        "你好世界"
    );
    assert_eq!(
        stores
            .materials
            .save_translation(&key, "另一个并发结果")
            .unwrap(),
        "你好世界"
    );
    key.context = None;
    assert!(stores.materials.translation(&key).unwrap().is_none());
    key.context = Some("local-private".into());
    key.tgt_lang = "ja".into();
    assert!(stores.materials.translation(&key).unwrap().is_none());
}

#[test]
fn review_replay_projects_current_title_without_storing_display_name_in_business_receipt() {
    use linewise_core::ports::IdemBegin;
    let stores = SqliteStores::memory().unwrap();
    let identity = stores.idempotency.clone();
    let raw = "One sentence.";
    let id = seed(
        &stores,
        raw,
        EditScript {
            schema_version: 2,
            ops: vec![EditOp {
                op: EditOpKind::Keep,
                src_span: Span {
                    start: 0,
                    end: raw.len() as u32,
                },
                new_text: None,
                ts: None,
                grounded: None,
                reason: None,
            }],
        },
    );
    let app = assemble(WiringSpec {
        stores,
        provider: Arc::new(UnconfiguredProvider),
    });
    app.rename_course("c", "第一次命名").unwrap();
    let request = review(
        &id,
        "019a0000-0000-7000-8000-000000000041",
        ReviewAction::Restore,
    );
    let first = app.review_sentence(request.clone()).unwrap();
    assert_eq!(first.display_name, "第一次命名");
    let fingerprint = content_hash(&serde_json::to_vec(&request).unwrap());
    let IdemBegin::Replayed(original) = identity
        .begin(&request.request_id, &fingerprint, request.now_ms)
        .unwrap()
    else {
        panic!("missing review receipt")
    };
    assert!(serde_json::from_slice::<serde_json::Value>(&original)
        .unwrap()
        .get("display_name")
        .is_none());
    app.rename_course("c", "后来的名称 🎧").unwrap();
    let replayed = app.review_sentence(request.clone()).unwrap();
    assert_eq!(replayed.display_name, "后来的名称 🎧");
    assert_eq!(app.course("c").unwrap().display_name, replayed.display_name);
    assert_eq!(
        app.library().unwrap()[0].display_name,
        replayed.display_name
    );
    assert_eq!(
        identity
            .begin(&request.request_id, &fingerprint, request.now_ms)
            .unwrap(),
        IdemBegin::Replayed(original)
    );
}
