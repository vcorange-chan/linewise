//! Explicit v2 preparation recipe; no real network/model/user data.
use async_trait::async_trait;
use linewise_app::{
    preparation::{PreparationTranslationRecipe, PrepareCourseRequest},
    App,
};
use linewise_core::{execution::Material, Subtitle, SubtitleCue, WordSpan};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::sync::{Arc, Mutex};
struct ContextProvider {
    seen: Mutex<Vec<serde_json::Value>>,
    fail_review: bool,
}
#[async_trait]
impl RawProvider for ContextProvider {
    fn identity(&self) -> &str {
        "translation-context-provider"
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let input: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        self.seen.lock().unwrap().push(input.clone());
        let reply = match input["operation"].as_str().unwrap() {
            "rewrite_sentence" => {
                let text = input["sentence"]["raw_text"].as_str().unwrap();
                let mut ops = vec![];
                let start = if text.starts_with("um ") {
                    ops.push(serde_json::json!({"op":"delete","src_span":{"start":0,"end":3},"new_text":null,"ts":null,"grounded":null,"reason":"filler"}));
                    3
                } else {
                    0
                };
                ops.push(serde_json::json!({"op":"keep","src_span":{"start":start,"end":text.chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}));
                serde_json::json!({"schema_version":2,"ops":ops})
            }
            "verify_equivalence" => serde_json::json!({"verdict":"pass"}),
            "translate" => {
                assert_eq!(input["translation_recipe"], "neighbor_context_v1");
                assert_eq!(input["context"]["version"], 1);
                for name in ["before", "after"] {
                    assert!(input["context"][name].as_str().unwrap().chars().count() <= 800)
                }
                let text = input["text"].as_str().unwrap();
                let revised = text.starts_with("First")
                    && input["context"]["after"]
                        .as_str()
                        .unwrap()
                        .starts_with("Second");
                if revised && self.fail_review {
                    return Err(ProviderError::Ambiguous {
                        task_ref: task.into(),
                    });
                }
                serde_json::json!({"translation":if revised {"Revised first".into()}else{format!("Initial {text}")}})
            }
            _ => panic!("unexpected operation"),
        };
        Ok(serde_json::to_vec(&reply).unwrap())
    }
}
fn fixture(fail_review: bool) -> (App, Arc<ContextProvider>, PrepareCourseRequest) {
    let stores = SqliteStores::memory().unwrap();
    let texts = [
        "First complete sentence.",
        "um Second complete classroom sentence.",
        "Third complete sentence.",
    ];
    let raw = Subtitle {
        lang: "en".into(),
        cues: texts
            .iter()
            .enumerate()
            .map(|(index, text)| SubtitleCue {
                id: index as u64,
                start_ms: index as u64 * 2000,
                end_ms: index as u64 * 2000 + 1900,
                end_estimated: false,
                text: (*text).into(),
                words: text
                    .split_whitespace()
                    .enumerate()
                    .map(|(i, w)| WordSpan {
                        text: w.into(),
                        start_ms: index as u64 * 2000 + i as u64 * 300 + 50,
                        end_ms: index as u64 * 2000 + i as u64 * 300 + 350,
                        confidence: None,
                    })
                    .collect(),
            })
            .collect(),
    };
    stores
        .materials
        .put(&Material {
            material_id: "context-course".into(),
            source_hash: "source".into(),
            processing_fingerprint: "recipe".into(),
            sentences: linewise_core::segment_cues(&raw.cues, &[vec![0], vec![1], vec![2]])
                .unwrap(),
            raw: raw.clone(),
            linear: raw,
        })
        .unwrap();
    let provider = Arc::new(ContextProvider {
        seen: Mutex::new(vec![]),
        fail_review,
    });
    let app = App::new(stores, provider.clone());
    (
        app,
        provider,
        PrepareCourseRequest {
            text_batch_recipe: None,
            batch_review: None,
            request_id: "019a0000-0000-7000-8000-000000009960".into(),
            material_id: "context-course".into(),
            target_language: "zh-CN".into(),
        },
    )
}
#[test]
fn only_changed_neighbor_context_is_retranslated_and_repeat_or_new_uuid_reuses_final_cache() {
    futures::executor::block_on(async {
        let (mut app, provider, request) = fixture(false);
        let course = app
            .prepare_course_with_recipe(
                request.clone(),
                Some(PreparationTranslationRecipe::NeighborContextV1),
                100,
            )
            .await
            .unwrap();
        assert_eq!(
            course.sentences[1].clean_text, "Second complete classroom sentence.",
            "fallback {:?}",
            course.sentences[1].fallback_reason
        );
        assert_eq!(
            course.sentences[0].translation.as_deref(),
            Some("Revised first")
        );
        assert_eq!(
            course.sentences[1].clean_text,
            "Second complete classroom sentence."
        );
        let calls = provider.seen.lock().unwrap().clone();
        let translated = calls
            .iter()
            .filter(|v| v["operation"] == "translate")
            .collect::<Vec<_>>();
        assert_eq!(translated.len(), 4);
        assert_eq!(
            translated
                .iter()
                .filter(|v| v["text"] == "First complete sentence.")
                .count(),
            2
        );
        assert_eq!(
            translated
                .iter()
                .filter(|v| v["text"] == "Third complete sentence.")
                .count(),
            1
        );
        assert_eq!(
            translated[0]["context"]["after"],
            "um Second complete classroom sentence."
        );
        assert_eq!(
            translated.last().unwrap()["context"]["after"],
            "Second complete classroom sentence."
        );
        app.prepare_course_with_recipe(
            request.clone(),
            Some(PreparationTranslationRecipe::NeighborContextV1),
            101,
        )
        .await
        .unwrap();
        assert_eq!(provider.seen.lock().unwrap().len(), calls.len());
        let mut next = request.clone();
        next.request_id = "019a0000-0000-7000-8000-000000009961".into();
        app.prepare_course_with_recipe(
            next,
            Some(PreparationTranslationRecipe::NeighborContextV1),
            102,
        )
        .await
        .unwrap();
        assert_eq!(provider.seen.lock().unwrap().len(), calls.len());
        assert!(app.prepare_course(request, 103).await.is_err());
    });
}
#[test]
fn failed_context_revision_keeps_initial_translation_and_does_not_resend_on_replay() {
    futures::executor::block_on(async {
        let (mut app, provider, request) = fixture(true);
        let course = app
            .prepare_course_with_recipe(
                request.clone(),
                Some(PreparationTranslationRecipe::NeighborContextV1),
                100,
            )
            .await
            .unwrap();
        assert_eq!(
            course.sentences[0].translation.as_deref(),
            Some("Initial First complete sentence.")
        );
        assert!(course.sentences[0]
            .fallback_reason
            .as_deref()
            .unwrap()
            .contains("译文上下文复核未完成"));
        assert!(course.sentences[2].translation.is_some());
        let count = provider.seen.lock().unwrap().len();
        app.prepare_course_with_recipe(
            request.clone(),
            Some(PreparationTranslationRecipe::NeighborContextV1),
            101,
        )
        .await
        .unwrap();
        assert_eq!(provider.seen.lock().unwrap().len(), count);
        let mut later = request;
        later.request_id = "019a0000-0000-7000-8000-000000009962".into();
        let resumed = app
            .prepare_course_with_recipe(
                later,
                Some(PreparationTranslationRecipe::NeighborContextV1),
                102,
            )
            .await
            .unwrap();
        assert_eq!(
            resumed.sentences[0].translation.as_deref(),
            Some("Initial First complete sentence.")
        );
        assert_eq!(provider.seen.lock().unwrap().len(), count);
    });
}
#[cfg(feature = "factory-media")]
#[test]
fn queue_freezes_outer_recipe_and_old_absent_field_stays_byte_identical_on_reenqueue() {
    use linewise_bootstrap::processing_queue::{ProcessingCommand, QueueIngress};
    use linewise_media::process::ProcessControl;
    let (app, _provider, request) = fixture(false);
    let ingress = QueueIngress::from_app(&app);
    let legacy_value = serde_json::json!({"prepare":{"request":request}});
    let legacy: ProcessingCommand = serde_json::from_value(legacy_value.clone()).unwrap();
    assert_eq!(serde_json::to_value(&legacy).unwrap(), legacy_value);
    let accepted = ingress
        .enqueue(legacy.clone(), 100, &ProcessControl::default())
        .unwrap();
    let same = ingress
        .enqueue(legacy, 101, &ProcessControl::default())
        .unwrap();
    assert_eq!(accepted.command.payload, same.command.payload);
    let mut contextual = legacy_value;
    contextual["prepare"]["translation_recipe"] = serde_json::json!("neighbor_context_v1");
    let changed: ProcessingCommand = serde_json::from_value(contextual.clone()).unwrap();
    assert!(ingress
        .enqueue(changed, 102, &ProcessControl::default())
        .is_err());
    contextual["prepare"]["request"]["request_id"] =
        serde_json::json!("019a0000-0000-7000-8000-000000009963");
    let fresh: ProcessingCommand = serde_json::from_value(contextual).unwrap();
    let admitted = ingress
        .enqueue(fresh, 103, &ProcessControl::default())
        .unwrap();
    let payload: serde_json::Value = serde_json::from_slice(&admitted.command.payload).unwrap();
    assert_eq!(
        payload["command"]["prepare"]["translation_recipe"],
        "neighbor_context_v1"
    );
    assert!(payload["command"]["prepare"]["request"]
        .get("translation_recipe")
        .is_none());
}
