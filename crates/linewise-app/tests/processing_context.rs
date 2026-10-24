use async_trait::async_trait;
use linewise_app::{
    contract::{CommandResult, ProcessSubtitleRequest, SentenceGrouping},
    executor,
    preparation::PrepareCourseRequest,
    App,
};
use linewise_core::{cachekey::content_hash, SubtitleFormat};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use serde_json::Value;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

struct Provider {
    id: &'static str,
    calls: AtomicUsize,
    unknown_group: bool,
    unknown_rewrite: bool,
    unknown_translation: bool,
}
impl Provider {
    fn new(id: &'static str) -> Self {
        Self {
            id,
            calls: AtomicUsize::new(0),
            unknown_group: false,
            unknown_rewrite: false,
            unknown_translation: false,
        }
    }
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}
#[async_trait]
impl RawProvider for Provider {
    fn identity(&self) -> &str {
        self.id
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let input: Value = serde_json::from_slice(bytes).unwrap();
        if (input["operation"] == "group_fragments" && self.unknown_group)
            || (input["operation"] == "rewrite_sentence" && self.unknown_rewrite)
            || (input["operation"] == "translate" && self.unknown_translation)
        {
            return Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            });
        }
        let response = match input["operation"].as_str().unwrap() {
            "group_fragments" => serde_json::json!({"groups":[[0]]}),
            "rewrite_sentence" => serde_json::json!({
                "schema_version":2,
                "ops":[{"op":"keep","src_span":{"start":0,"end":input["sentence"]["raw_text"].as_str().unwrap().chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}]
            }),
            "translate" => serde_json::json!({"translation":"你好。"}),
            operation => panic!("unexpected fixture operation: {operation}"),
        };
        Ok(serde_json::to_vec(&response).unwrap())
    }
}
const KEY: &str = "019a0000-0000-7000-8000-000000000151";
fn request() -> ProcessSubtitleRequest {
    ProcessSubtitleRequest {
        idempotency_key: KEY.into(),
        source: b"1\n00:00:00,000 --> 00:00:01,000\nHello.\n".to_vec(),
        format: SubtitleFormat::Srt,
        language: "en".into(),
        media_duration_ms: None,
    }
}
fn db() -> std::path::PathBuf {
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/processing-context");
    std::fs::create_dir_all(&path).unwrap();
    path.join(format!(
        "{}-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}
fn legacy_fingerprint(input: &ProcessSubtitleRequest) -> String {
    #[derive(serde::Serialize)]
    struct Input<'a> {
        processing_version: u32,
        request: &'a ProcessSubtitleRequest,
    }
    let mut input = input.clone();
    input.idempotency_key.clear();
    content_hash(
        &serde_json::to_vec(&Input {
            processing_version: 1,
            request: &input,
        })
        .unwrap(),
    )
}

#[test]
fn changing_service_cannot_dispatch_pending_uuid_after_restart_or_ttl() {
    futures::executor::block_on(async {
        let path = db();
        let first = Arc::new(Provider {
            unknown_group: true,
            ..Provider::new("service-P1")
        });
        let second = Arc::new(Provider::new("service-P2"));
        let mut app = App::new(SqliteStores::open(&path).unwrap(), first.clone());
        assert!(app.process_subtitle(request(), 100).await.is_err());
        app.replace_provider(second.clone());
        assert!(app.process_subtitle(request(), 101).await.is_err());
        assert_eq!(first.calls(), 1);
        assert_eq!(second.calls(), 0);
        drop(app);
        let mut app = App::new(SqliteStores::open(&path).unwrap(), second.clone());
        assert!(app.process_subtitle(request(), 200_000_000).await.is_err());
        app.replace_provider(first.clone());
        assert!(app.process_subtitle(request(), 200_000_001).await.is_err());
        assert_eq!(first.calls(), 1);
        assert_eq!(second.calls(), 0);
    });
}

#[test]
fn completed_context_is_immutable_and_same_context_replays_long_after_ttl() {
    futures::executor::block_on(async {
        let path = db();
        let first = Arc::new(Provider::new("service-P1"));
        let second = Arc::new(Provider::new("service-P2"));
        let mut app = App::new(SqliteStores::open(&path).unwrap(), first.clone());
        let result = app.process_subtitle(request(), 100).await.unwrap();
        drop(app);
        let mut app = App::new(SqliteStores::open(&path).unwrap(), second.clone());
        assert!(app.process_subtitle(request(), 200_000_000).await.is_err());
        assert_eq!(second.calls(), 0);
        app.replace_provider(first.clone());
        assert_eq!(
            app.process_subtitle(request(), 200_000_001).await.unwrap(),
            result
        );
        assert_eq!(first.calls(), 1);
    });
}

#[test]
fn a_new_uuid_does_not_bypass_pending_business_but_distinct_input_can_start() {
    futures::executor::block_on(async {
        let first = Arc::new(Provider {
            unknown_group: true,
            ..Provider::new("service-P1")
        });
        let second = Arc::new(Provider::new("service-P2"));
        let mut app = App::new(SqliteStores::memory().unwrap(), first.clone());
        assert!(app.process_subtitle(request(), 100).await.is_err());
        app.replace_provider(second.clone());
        let mut input = request();
        input.idempotency_key = "019a0000-0000-7000-8000-000000000152".into();
        assert!(app
            .process_subtitle(input.clone(), 200_000_000)
            .await
            .is_err());
        assert_eq!(second.calls(), 0);
        input.source = b"1\n00:00:00,000 --> 00:00:01,000\nDifferent content.\n".to_vec();
        app.process_subtitle(input, 200_000_001).await.unwrap();
        assert_eq!(second.calls(), 1);
    });
}

#[test]
fn legacy_completion_replays_without_claiming_current_service_as_original() {
    futures::executor::block_on(async {
        let path = db();
        let stores = SqliteStores::open(&path).unwrap();
        let input = request();
        let fingerprint = legacy_fingerprint(&input);
        let result = CommandResult {
            material_id: content_hash(&input.source),
            sentence_count: 1,
        };
        stores.idempotency.begin(KEY, &fingerprint, 0).unwrap();
        stores
            .idempotency
            .finish(KEY, &fingerprint, &serde_json::to_vec(&result).unwrap())
            .unwrap();
        let provider = Arc::new(Provider::new("new-service-with-no-old-proof"));
        let mut app = App::new(stores, provider.clone());
        assert_eq!(
            app.process_subtitle(input.clone(), 200_000_000)
                .await
                .unwrap(),
            result
        );
        assert_eq!(provider.calls(), 0);
        let connection = rusqlite::Connection::open(&path).unwrap();
        let context: Option<String> = connection
            .query_row(
                "SELECT context_hash FROM processing_commands WHERE request_id=?1",
                [KEY],
                |r| r.get(0),
            )
            .unwrap();
        assert!(context.is_none());
        let mut changed = input;
        changed.language = "zh".into();
        assert!(app.process_subtitle(changed, 200_000_001).await.is_err());
    });
}

#[test]
fn legacy_pending_without_service_proof_stops_before_any_new_dispatch() {
    futures::executor::block_on(async {
        let stores = SqliteStores::memory().unwrap();
        let input = request();
        let fingerprint = legacy_fingerprint(&input);
        stores.idempotency.begin(KEY, &fingerprint, 0).unwrap();
        let old = Provider {
            unknown_group: true,
            ..Provider::new("old-service")
        };
        let bytes = br#"{"operation":"group_fragments","cues":[{"text":"Hello."}]}"#;
        assert!(executor::execute::<SentenceGrouping>(
            &*stores.checkpoints,
            &old,
            "legacy-unknown-task",
            bytes
        )
        .await
        .is_err());
        let new = Arc::new(Provider::new("new-service"));
        let mut app = App::new(stores, new.clone());
        assert!(app.process_subtitle(input, 200_000_000).await.is_err());
        assert_eq!(old.calls(), 1);
        assert_eq!(new.calls(), 0);
    });
}

#[test]
fn preparation_uses_the_same_context_guard_without_changing_its_existing_fingerprint() {
    futures::executor::block_on(async {
        let first = Arc::new(Provider {
            unknown_translation: true,
            ..Provider::new("service-P1")
        });
        let second = Arc::new(Provider::new("service-P2"));
        let mut app = App::new(SqliteStores::memory().unwrap(), first.clone());
        let material = app.process_subtitle(request(), 100).await.unwrap();
        let input = PrepareCourseRequest {
            text_batch_recipe: None,
            request_id: "019a0000-0000-7000-8000-000000000153".into(),
            material_id: material.material_id,
            target_language: "zh".into(),
            batch_review: None,
        };
        let course = app.prepare_course(input.clone(), 101).await.unwrap();
        assert!(course.sentences[0].translation.is_none());
        assert!(course.sentences[0]
            .fallback_reason
            .as_deref()
            .unwrap()
            .contains("本句翻译未完成"));
        app.replace_provider(second.clone());
        assert!(app.prepare_course(input, 102).await.is_err());
        assert_eq!(first.calls(), 3);
        assert_eq!(second.calls(), 0);
    });
}

#[test]
fn optional_unknown_rewrite_completes_original_and_cold_replay_never_resends_it() {
    futures::executor::block_on(async {
        let path = db();
        let first = Arc::new(Provider {
            unknown_rewrite: true,
            ..Provider::new("service-P1")
        });
        let mut app = App::new(SqliteStores::open(&path).unwrap(), first.clone());
        let material = app.process_subtitle(request(), 100).await.unwrap();
        let input = PrepareCourseRequest {
            text_batch_recipe: None,
            request_id: "019a0000-0000-7000-8000-000000000154".into(),
            material_id: material.material_id,
            target_language: "zh".into(),
            batch_review: None,
        };
        let course = app.prepare_course(input.clone(), 101).await.unwrap();
        assert_eq!(course.sentences[0].raw_text, "Hello.");
        assert_eq!(course.sentences[0].clean_text, "Hello.");
        assert!(course.sentences[0].fallback_reason.is_some());
        assert_eq!(course.sentences[0].translation.as_deref(), Some("你好。"));
        assert_eq!(first.calls(), 3);
        drop(app);
        let mut app = App::new(SqliteStores::open(&path).unwrap(), first.clone());
        let reopened = app.prepare_course(input.clone(), 102).await.unwrap();
        assert_eq!(
            serde_json::to_value(reopened).unwrap(),
            serde_json::to_value(course).unwrap()
        );
        assert_eq!(first.calls(), 3);
        let second = Arc::new(Provider::new("service-P2"));
        app.replace_provider(second.clone());
        assert!(app.prepare_course(input, 103).await.is_err());
        assert_eq!(first.calls(), 3);
        assert_eq!(second.calls(), 0);
    });
}

struct LocalAsr(AtomicUsize);
#[async_trait]
impl RawProvider for LocalAsr {
    fn identity(&self) -> &str {
        "fixed-local-asr-fixture"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::to_vec(&linewise_core::Subtitle {
            lang: "en".into(),
            cues: vec![linewise_core::SubtitleCue {
                id: 0,
                start_ms: 0,
                end_ms: 1000,
                end_estimated: false,
                text: "Hello.".into(),
                words: vec![],
            }],
        })
        .unwrap())
    }
}

#[test]
fn audio_grouping_cannot_switch_semantic_service_after_asr_raw_was_saved() {
    futures::executor::block_on(async {
        let first = Arc::new(Provider {
            unknown_group: true,
            ..Provider::new("service-P1")
        });
        let second = Arc::new(Provider::new("service-P2"));
        let asr = Arc::new(LocalAsr(AtomicUsize::new(0)));
        let mut app = App::new(SqliteStores::memory().unwrap(), first.clone());
        let input = linewise_app::audio_import::ProcessAudioRequest {
            idempotency_key: KEY.into(),
            audio_path: "snapshot.wav".into(),
            source_hash: content_hash(b"pcm"),
            origin_hash: None,
            language: "en".into(),
            media_duration_ms: 1000,
        };
        assert!(app
            .process_audio(input.clone(), asr.clone(), 100)
            .await
            .is_err());
        app.replace_provider(second.clone());
        assert!(app.process_audio(input, asr.clone(), 101).await.is_err());
        assert_eq!(asr.0.load(Ordering::SeqCst), 1);
        assert_eq!(first.calls(), 1);
        assert_eq!(second.calls(), 0);
    });
}

#[test]
fn text_entry_keeps_its_existing_provider_fingerprint_and_completion_immutable() {
    futures::executor::block_on(async {
        let first = Arc::new(Provider {
            unknown_group: true,
            ..Provider::new("service-P1")
        });
        let second = Arc::new(Provider::new("service-P2"));
        let mut app = App::new(SqliteStores::memory().unwrap(), first.clone());
        let input = linewise_app::text_import::ProcessTextRequest {
            idempotency_key: KEY.into(),
            source: b"Hello.".to_vec(),
            language: "en".into(),
            audio_path: Some("snapshot.wav".into()),
            audio_hash: Some(content_hash(b"pcm")),
            audio_duration_ms: Some(1000),
        };
        let alignment = Arc::new(LocalAsr(AtomicUsize::new(0)));
        let reading = app
            .process_text(input.clone(), Some(alignment.clone()), 100)
            .await
            .unwrap();
        app.replace_provider(second.clone());
        assert!(app
            .process_text(input.clone(), Some(alignment.clone()), 101)
            .await
            .is_err());
        app.replace_provider(first.clone());
        assert_eq!(
            app.process_text(input, Some(alignment.clone()), 200_000_000)
                .await
                .unwrap(),
            reading
        );
        assert_eq!(first.calls(), 1);
        assert_eq!(second.calls(), 0);
        assert_eq!(alignment.0.load(Ordering::SeqCst), 0);
    });
}
