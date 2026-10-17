#![cfg(feature = "factory-media")]
use async_trait::async_trait;
use linewise_bootstrap::{
    alignment::{self, CtcAlignmentConfig, TextFileRequest},
    assemble, WiringSpec,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
struct Sentences(AtomicUsize);
#[async_trait]
impl RawProvider for Sentences {
    fn identity(&self) -> &str {
        "text-semantic-fixture-v1"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::to_vec(&serde_json::json!({"sentences":[" Hello."," This is a local audio test."," We keep every word on the same timeline."]})).unwrap())
    }
}
#[test]
fn missing_ctc_runtime_does_not_prevent_factory_initialization() {
    let cancel = linewise_app::cancellation::CancellationToken::default();
    let provider = alignment::ctc_provider(
        CtcAlignmentConfig {
            python_executable: "not-installed-python.exe".into(),
            model_path: "not-installed.pth".into(),
            job_root: "uncreated-ctc-jobs".into(),
            decode: None,
        },
        cancel,
    )
    .unwrap();
    assert!(provider.identity().starts_with("local-ctc-en-v2:"));
}

#[test]
fn unavailable_alignment_imports_original_as_reading_without_a_model_or_timeline() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/text-reading-tests")
        .join(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
                .to_string(),
        );
    std::fs::create_dir_all(&root).unwrap();
    let source = root.join("original.txt");
    let body = "原文  必须保留。\r\nHello, world!\n";
    std::fs::write(&source, body).unwrap();
    let provider = Arc::new(Sentences(AtomicUsize::new(0)));
    let stores = SqliteStores::open(root.join("app.sqlite")).unwrap();
    let materials = stores.materials.clone();
    let mut app = assemble(WiringSpec {
        stores,
        provider: provider.clone(),
    });
    let result = futures::executor::block_on(alignment::import_text(
        &mut app,
        TextFileRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000085".into(),
            source_path: source,
            language: "zh".into(),
            audio_path: Some(root.join("unavailable.mp3")),
        },
        None,
        100,
    ))
    .unwrap();
    let draft = materials.get_reading(&result.material_id).unwrap().unwrap();
    assert_eq!(draft.raw_text, body);
    assert_eq!(
        draft.reason,
        linewise_core::execution::ReadingReason::AlignmentUnavailable
    );
    assert_eq!(provider.0.load(Ordering::SeqCst), 0);
    let course = app.course(&result.material_id).unwrap();
    assert!(course.reading_only);
    assert!(course
        .sentences
        .iter()
        .all(|s| s.start_ms.is_none() && s.end_ms.is_none()));
    assert_eq!(
        course
            .sentences
            .iter()
            .map(|s| s.raw_text.as_str())
            .collect::<String>(),
        body
    );
    // Even configured files do not turn an English-only model into Chinese
    // capability or trigger paid segmentation. These files are never executed.
    let executable = root.join("not-a-runtime.exe");
    let model = root.join("not-a-model.pth");
    let audio = root.join("not-pcm.wav");
    for file in [&executable, &model, &audio] {
        std::fs::write(file, b"capability-gate-fixture").unwrap();
    }
    let replay = futures::executor::block_on(alignment::import_text(
        &mut app,
        TextFileRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000086".into(),
            source_path: root.join("original.txt"),
            language: "zh".into(),
            audio_path: Some(audio),
        },
        Some(CtcAlignmentConfig {
            python_executable: executable,
            model_path: model,
            job_root: root.join("must-not-exist"),
            decode: None,
        }),
        101,
    ))
    .unwrap();
    assert_eq!(replay, result);
    assert!(!root.join("must-not-exist").exists());
    assert_eq!(provider.0.load(Ordering::SeqCst), 0);
}
#[test]
#[ignore = "requires explicit installed TorchAudio 2.7, local CTC weights and PCM fixture"]
fn actual_ctc_preserves_txt_in_shared_app_and_sqlite_then_replays_after_restart() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/text-alignment-tests/{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let body = " Hello. This is a local audio test. We keep every word on the same timeline.";
    let source = root.join("original.txt");
    std::fs::write(&source, body).unwrap();
    let config = CtcAlignmentConfig {
        python_executable: std::env::var_os("LINEWISE_CTC_PYTHON")
            .expect("set installed Python")
            .into(),
        model_path: std::env::var_os("LINEWISE_CTC_MODEL")
            .expect("set local model")
            .into(),
        job_root: root.join("jobs"),
        decode: None,
    };
    let input = TextFileRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000000081".into(),
        source_path: source,
        language: "en".into(),
        audio_path: Some(
            std::env::var_os("LINEWISE_SPEECH_FIXTURE")
                .expect("set PCM fixture")
                .into(),
        ),
    };
    let provider = Arc::new(Sentences(AtomicUsize::new(0)));
    let db = root.join("app.sqlite");
    let stores = SqliteStores::open(&db).unwrap();
    let materials = stores.materials.clone();
    let mut app = assemble(WiringSpec {
        stores,
        provider: provider.clone(),
    });
    let result = futures::executor::block_on(alignment::import_text(
        &mut app,
        input.clone(),
        Some(config.clone()),
        100,
    ))
    .unwrap();
    let material = app
        .material(&result.material_id)
        .unwrap()
        .expect("actual CTC should create timed material");
    assert_eq!(
        material
            .raw
            .cues
            .iter()
            .map(|c| c.text.as_str())
            .collect::<String>(),
        body
    );
    assert_eq!(
        material
            .raw
            .cues
            .iter()
            .map(|c| c.words.len())
            .sum::<usize>(),
        15
    );
    assert_eq!(result.sentence_count, 3);
    assert!(materials
        .get_reading(&result.material_id)
        .unwrap()
        .is_none());
    assert_eq!(provider.0.load(Ordering::SeqCst), 1);
    let connection = rusqlite::Connection::open(&db).unwrap();
    let raw: Vec<Vec<u8>> = connection
        .prepare("SELECT bytes FROM raw_responses")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(raw
        .iter()
        .any(|b| serde_json::from_slice::<serde_json::Value>(b)
            .unwrap()
            .get("status")
            .and_then(|s| s.as_str())
            == Some("aligned")));
    drop(connection);
    drop(materials);
    drop(app);
    let mut restarted = assemble(WiringSpec {
        stores: SqliteStores::open(&db).unwrap(),
        provider: provider.clone(),
    });
    assert_eq!(
        futures::executor::block_on(alignment::import_text(
            &mut restarted,
            input,
            Some(config),
            101
        ))
        .unwrap(),
        result
    );
    assert!(restarted.events_since(0).is_empty());
    assert_eq!(provider.0.load(Ordering::SeqCst), 1);
    println!("actual local CTC → exact TXT → common app → SQLite → restart verified: 3 sentences, 15 words");
}
