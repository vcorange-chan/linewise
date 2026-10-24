//! Shared preparation/SQLite fixtures; no network, model or user data.
use async_trait::async_trait;
use linewise_app::{
    contract::ProcessSubtitleRequest, preparation::PrepareCourseRequest, App, AppError,
};
use linewise_core::SubtitleFormat;
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use serde_json::Value;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy)]
enum Failure {
    Unknown,
    InvalidFormat,
    Empty,
    Oversized,
    Rejected,
    Cancelled,
    None,
}
struct Provider {
    id: &'static str,
    failure: Failure,
    calls: Mutex<Vec<(String, String)>>,
}
impl Provider {
    fn new(id: &'static str, failure: Failure) -> Arc<Self> {
        Arc::new(Self {
            id,
            failure,
            calls: Mutex::new(vec![]),
        })
    }
    fn calls(&self) -> Vec<(String, String)> {
        self.calls.lock().unwrap().clone()
    }
}
#[async_trait]
impl RawProvider for Provider {
    fn identity(&self) -> &str {
        self.id
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let input: Value = serde_json::from_slice(bytes).unwrap();
        let operation = input["operation"].as_str().unwrap();
        let text = input["text"]
            .as_str()
            .or_else(|| input["sentence"]["raw_text"].as_str())
            .unwrap_or("");
        self.calls
            .lock()
            .unwrap()
            .push((operation.into(), text.into()));
        if operation == "translate" && text == "Hello." {
            match self.failure {
                Failure::Unknown => {
                    return Err(ProviderError::Ambiguous {
                        task_ref: task.into(),
                    })
                }
                Failure::InvalidFormat => return Ok(b"not a translation response".to_vec()),
                Failure::Empty => return Ok(br#"{"translation":"  "}"#.to_vec()),
                Failure::Oversized => {
                    return Ok(serde_json::to_vec(&serde_json::json!({
                        "translation": "x".repeat(65537)
                    }))
                    .unwrap())
                }
                Failure::Rejected => {
                    return Err(ProviderError::RejectedPermanent {
                        code: 401,
                        detail: "synthetic test rejection".into(),
                    })
                }
                Failure::Cancelled => return Err(ProviderError::Cancelled),
                Failure::None => {}
            }
        }
        let response = match operation {
            "group_fragments" => serde_json::json!({"groups":[[0],[1]]}),
            "rewrite_sentence" if text == "Hello." => {
                // The later translation warning must not erase this earlier
                // cleanup-format reason when persisted or successfully retried.
                return Ok(b"invalid optional cleanup".to_vec());
            }
            "rewrite_sentence" => serde_json::json!({
                "schema_version":2,
                "ops":[{"op":"keep","src_span":{"start":0,"end":text.chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}]
            }),
            "translate" => serde_json::json!({
                "translation": if text == "Hello." {"你好。"} else {"再见。"}
            }),
            other => panic!("unexpected fixture operation: {other}"),
        };
        Ok(serde_json::to_vec(&response).unwrap())
    }
}
fn database() -> std::path::PathBuf {
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/translation-fallback");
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
async fn prepare_input(app: &mut App) -> PrepareCourseRequest {
    let result = app
        .process_subtitle(
            ProcessSubtitleRequest {
                idempotency_key: "019a0000-0000-7000-8000-000000000191".into(),
                source: b"1\n00:00:00,000 --> 00:00:01,000\nHello.\n\n2\n00:00:02,000 --> 00:00:03,000\nGoodbye.\n".to_vec(),
                format: SubtitleFormat::Srt,
                language: "en".into(),
                media_duration_ms: None,
            },
            100,
        )
        .await
        .unwrap();
    PrepareCourseRequest {
        text_batch_recipe: None,
        request_id: "019a0000-0000-7000-8000-000000000192".into(),
        material_id: result.material_id,
        target_language: "zh".into(),
        batch_review: None,
    }
}

#[test]
fn local_translation_failures_preserve_original_and_other_translations_across_cold_replay() {
    futures::executor::block_on(async {
        for failure in [
            Failure::Unknown,
            Failure::InvalidFormat,
            Failure::Empty,
            Failure::Oversized,
            Failure::Rejected,
        ] {
            let path = database();
            let provider = Provider::new("optional-translation-fixture", failure);
            let mut app = App::new(SqliteStores::open(&path).unwrap(), provider.clone());
            let input = prepare_input(&mut app).await;
            let original = app.course(&input.material_id).unwrap();
            let course = app.prepare_course(input.clone(), 101).await.unwrap();
            assert_eq!(course.sentences.len(), 2);
            for (saved, source) in course.sentences.iter().zip(&original.sentences) {
                assert_eq!(saved.raw_text, source.raw_text);
                assert_eq!(saved.clean_text, source.raw_text);
                assert_eq!(saved.start_ms, source.start_ms);
                assert_eq!(saved.end_ms, source.end_ms);
            }
            assert!(course.sentences[0].translation.is_none());
            let reason = course.sentences[0].fallback_reason.as_deref().unwrap();
            assert!(reason.contains("编辑响应格式未通过"));
            assert!(reason.contains("本句翻译未完成"));
            assert_eq!(course.sentences[1].translation.as_deref(), Some("再见。"));
            assert_eq!(provider.calls().len(), 5);
            let stores = SqliteStores::open(&path).unwrap();
            let analysis = stores
                .materials
                .analysis(&course.sentences[0].sentence_id)
                .unwrap()
                .unwrap();
            assert!(analysis.translation_source_hash.is_none());
            assert!(analysis.translation.is_empty());
            assert!(analysis.script.is_none());
            drop(stores);
            let connection = rusqlite::Connection::open(&path).unwrap();
            let counts: (u64, u64) = connection
                .query_row(
                    "SELECT COUNT(*),SUM(CASE WHEN trim(translation)='' THEN 1 ELSE 0 END) FROM translation_cache_local",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(counts, (1, 0));
            drop(connection);
            drop(app);

            let mut app = App::new(SqliteStores::open(&path).unwrap(), provider.clone());
            let reopened = app.course(&input.material_id).unwrap();
            assert_eq!(
                serde_json::to_value(&reopened).unwrap(),
                serde_json::to_value(&course).unwrap()
            );
            assert_eq!(provider.calls().len(), 5, "reading cannot retry a service");
            let replayed = app.prepare_course(input.clone(), 102).await.unwrap();
            assert_eq!(
                serde_json::to_value(&replayed).unwrap(),
                serde_json::to_value(&course).unwrap()
            );
            assert_eq!(
                provider.calls().len(),
                5,
                "same UUID cannot resend unknown requests"
            );

            // User explicitly repairs/selects a different text-service identity
            // and starts a new preparation. Completed translations are reused.
            let repaired =
                Provider::new("explicitly-reconfigured-translation-fixture", Failure::None);
            app.replace_provider(repaired.clone());
            let mut retry = input;
            retry.request_id = "019a0000-0000-7000-8000-000000000193".into();
            let completed = app.prepare_course(retry, 103).await.unwrap();
            assert_eq!(
                completed.sentences[0].translation.as_deref(),
                Some("你好。")
            );
            let reason = completed.sentences[0].fallback_reason.as_deref().unwrap();
            assert!(reason.contains("编辑响应格式未通过"));
            assert!(!reason.contains("本句翻译未完成"));
            assert_eq!(
                completed.sentences[1].translation.as_deref(),
                Some("再见。")
            );
            assert_eq!(
                repaired.calls(),
                vec![("translate".into(), "Hello.".into())]
            );
            assert_eq!(provider.calls().len(), 5);
        }
    });
}

#[test]
fn translation_cancellation_is_not_optional_failure() {
    futures::executor::block_on(async {
        let provider = Provider::new("cancelled-translation-fixture", Failure::Cancelled);
        let mut app = App::new(SqliteStores::memory().unwrap(), provider.clone());
        let input = prepare_input(&mut app).await;
        assert!(matches!(
            app.prepare_course(input, 101).await,
            Err(AppError::Provider(ProviderError::Cancelled))
        ));
        assert!(!provider
            .calls()
            .iter()
            .any(|(operation, text)| operation == "translate" && text == "Goodbye."));
    });
}

#[test]
fn failure_to_persist_translation_warning_still_stops_preparation() {
    futures::executor::block_on(async {
        let path = database();
        let provider = Provider::new("storage-translation-fixture", Failure::Empty);
        let mut app = App::new(SqliteStores::open(&path).unwrap(), provider.clone());
        let input = prepare_input(&mut app).await;
        let connection = rusqlite::Connection::open(&path).unwrap();
        connection.execute_batch("CREATE TRIGGER reject_analysis BEFORE INSERT ON sentence_analysis BEGIN SELECT RAISE(ABORT,'synthetic analysis write failure'); END;").unwrap();
        drop(connection);
        assert!(matches!(
            app.prepare_course(input, 101).await,
            Err(AppError::Storage(_))
        ));
        assert!(!provider
            .calls()
            .iter()
            .any(|(operation, text)| operation == "translate" && text == "Goodbye."));
    });
}
