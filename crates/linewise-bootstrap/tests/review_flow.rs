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
fn explicit_adoption_does_not_upgrade_grounding_and_practice_freezes_selected_baseline() {
    let stores = SqliteStores::memory().unwrap();
    let repo = stores.materials.clone();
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
    assert!(app
        .review_sentence(review(
            &id,
            "019a0000-0000-7000-8000-000000000034",
            ReviewAction::AdoptUngrounded
        ))
        .is_err());
    assert_eq!(app.course("c").unwrap().sentences[0].clean_text, raw);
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
