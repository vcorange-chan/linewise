#![cfg(feature = "factory-media")]
use async_trait::async_trait;
use linewise_app::contract::Event;
use linewise_bootstrap::{
    assemble,
    speech::{self, AudioFileRequest, WhisperConfig},
    WiringSpec,
};
use linewise_core::Stage;
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
struct Grouping(AtomicUsize);
#[async_trait]
impl RawProvider for Grouping {
    fn identity(&self) -> &str {
        "fixture-grouping-v1"
    }
    async fn send(&self, _: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let input: serde_json::Value = serde_json::from_slice(request).unwrap();
        let groups: Vec<Vec<usize>> = (0..input["cues"].as_array().unwrap().len())
            .map(|i| vec![i])
            .collect();
        Ok(serde_json::to_vec(&serde_json::json!({"groups":groups})).unwrap())
    }
}
#[test]
fn speech_factory_never_checks_or_loads_missing_runtime_at_initialization() {
    let provider = speech::whisper_provider(WhisperConfig {
        executable: "missing-whisper.exe".into(),
        ffmpeg: "missing-ffmpeg.exe".into(),
        ffprobe_path: None,
        model_dir: "missing-models".into(),
        model: "small".into(),
        job_root: "missing-jobs".into(),
    })
    .unwrap();
    assert!(provider.identity().starts_with("local-whisper-python-v1:"));
}
#[test]
#[ignore = "requires installed desktop Whisper small model and explicit PCM fixture"]
fn actual_whisper_enters_shared_app_and_sqlite_then_replays_without_runtime() {
    let fixture: PathBuf = std::env::var_os("LINEWISE_SPEECH_FIXTURE")
        .expect("set PCM fixture")
        .into();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/speech-pipeline-tests/{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let config = WhisperConfig {
        executable: std::env::var_os("LINEWISE_WHISPER")
            .expect("set whisper executable")
            .into(),
        ffmpeg: std::env::var_os("LINEWISE_FFMPEG")
            .expect("set ffmpeg executable")
            .into(),
        ffprobe_path: None,
        model_dir: std::env::var_os("LINEWISE_WHISPER_MODELS")
            .expect("set model directory")
            .into(),
        model: "small".into(),
        job_root: root.join("jobs"),
    };
    let asr = speech::whisper_provider(config.clone()).unwrap();
    let grouping = Arc::new(Grouping(AtomicUsize::new(0)));
    let db = root.join("app.sqlite");
    let stores = SqliteStores::open(&db).unwrap();
    let mut app = assemble(WiringSpec {
        stores,
        provider: grouping.clone(),
    });
    let log = app.event_log();
    let request = AudioFileRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000000041".into(),
        pcm_path: fixture.clone(),
        language: "en".into(),
    };
    let result =
        futures::executor::block_on(speech::process_audio(&mut app, request.clone(), asr, 100))
            .unwrap();
    let material = app.material(&result.material_id).unwrap().unwrap();
    let text = material
        .raw
        .cues
        .iter()
        .map(|c| c.text.as_str())
        .collect::<String>()
        .to_lowercase();
    assert!(text.contains("hello"));
    assert!(material.sentences.iter().any(|s| !s.words.is_empty()));
    assert_eq!(grouping.0.load(Ordering::SeqCst), 1);
    assert!(log.since(0).iter().any(|e| e.event
        == Event::TaskStageChanged {
            stage: Stage::Asr,
            percent: 100
        }));
    // 真实Whisper原件在数据库，不把序列化Subtitle冒充识别输出。
    let connection = rusqlite::Connection::open(&db).unwrap();
    let originals: Vec<Vec<u8>> = connection
        .prepare("SELECT bytes FROM raw_responses")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(originals
        .iter()
        .any(|raw| serde_json::from_slice::<serde_json::Value>(raw)
            .unwrap()
            .get("segments")
            .is_some()));
    drop(connection);
    drop(app);
    let mut restarted = assemble(WiringSpec {
        stores: SqliteStores::open(&db).unwrap(),
        provider: grouping.clone(),
    });
    // 相同配置identity，删除无关runtime路径会改变identity，因此用拒绝调用包装保持身份。
    struct NoInference(String);
    #[async_trait]
    impl RawProvider for NoInference {
        fn identity(&self) -> &str {
            &self.0
        }
        async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
            panic!("UUID replay must not infer");
        }
    }
    let identity = speech::whisper_provider(config)
        .unwrap()
        .identity()
        .to_string();
    let replay = futures::executor::block_on(speech::process_audio(
        &mut restarted,
        request,
        Arc::new(NoInference(identity)),
        101,
    ))
    .unwrap();
    assert_eq!(replay, result);
    assert!(restarted.events_since(0).is_empty());
    assert_eq!(grouping.0.load(Ordering::SeqCst), 1);
    println!(
        "actual Whisper + shared app + SQLite verified: {} sentences",
        result.sentence_count
    );
}
