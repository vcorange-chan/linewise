#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
use async_trait::async_trait;
use linewise_app::file_commands::FileCommandReader;
use linewise_bootstrap::{
    alignment::{import_text, TextFileRequest},
    assemble, defaults,
    local_transcript::{import_local_transcript, LocalTranscriptRequest},
    speech::{self, AudioFileRequest},
};
use linewise_core::{Subtitle, SubtitleCue};
use linewise_media::process::ProcessControl;
use linewise_providers::{
    transport::{RawProvider, UnconfiguredProvider},
    NotSentCause, ProviderError,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

struct InterruptedAsr {
    marker: Option<PathBuf>,
}
#[async_trait]
impl RawProvider for InterruptedAsr {
    fn identity(&self) -> &str {
        "interrupted-file-asr-fixture"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let marker = self
            .marker
            .as_ref()
            .expect("unknown dispatch must never be sent again");
        std::fs::write(marker, b"send entered without a response").unwrap();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}
#[test]
fn file_import_child() {
    let Some(root) = std::env::var_os("LINEWISE_FILE_IMPORT_CHILD") else {
        return;
    };
    let root = PathBuf::from(root);
    let mut app = assemble(
        defaults::sqlite(
            root.join("state.sqlite"),
            Arc::new(Groups(AtomicUsize::new(0))),
        )
        .unwrap(),
    );
    let request = AudioFileRequest {
        sentence_policy: None,
        preparation: None,
        idempotency_key: "019a0000-0000-7000-8000-000000000134".into(),
        pcm_path: root.join("source.wav"),
        language: "en".into(),
    };
    let _ = futures::executor::block_on(speech::process_audio(
        &mut app,
        request,
        Arc::new(InterruptedAsr {
            marker: Some(root.join("sent.marker")),
        }),
        100,
    ));
}
#[test]
fn killed_import_keeps_accepted_file_and_unknown_dispatch_after_source_is_removed() {
    let root = root();
    let source = root.join("source.wav");
    let original = wav(&source);
    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut child = Child(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "file_import_child", "--nocapture"])
            .env("LINEWISE_FILE_IMPORT_CHILD", &root)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let start = std::time::Instant::now();
    while !root.join("sent.marker").exists() {
        assert!(
            child.0.try_wait().unwrap().is_none(),
            "child exited before dispatch"
        );
        assert!(
            start.elapsed() < std::time::Duration::from_secs(15),
            "child dispatch timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    child.0.kill().unwrap();
    child.0.wait().unwrap();
    std::fs::remove_file(&source).unwrap();
    let connection = rusqlite::Connection::open(root.join("state.sqlite")).unwrap();
    let manifest: Vec<u8> = connection
        .query_row("SELECT manifest FROM file_commands", [], |r| r.get(0))
        .unwrap();
    let manifest: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
    assert_eq!(manifest["sealed"], true);
    let owned = manifest["inputs"]["source"]["path"].as_str().unwrap();
    assert_eq!(std::fs::read(owned).unwrap(), original);
    let mut app = assemble(
        defaults::sqlite(
            root.join("state.sqlite"),
            Arc::new(Groups(AtomicUsize::new(0))),
        )
        .unwrap(),
    );
    let request = AudioFileRequest {
        sentence_policy: None,
        preparation: None,
        idempotency_key: "019a0000-0000-7000-8000-000000000134".into(),
        pcm_path: source,
        language: "en".into(),
    };
    let error = futures::executor::block_on(speech::process_audio(
        &mut app,
        request,
        Arc::new(InterruptedAsr { marker: None }),
        200,
    ))
    .unwrap_err();
    assert!(
        error.contains("Ambiguous"),
        "must reach and preserve original unknown dispatch, got {error}"
    );
    assert_eq!(std::fs::read(owned).unwrap(), original);
}
fn root() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/file-recovery")
        .join(format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    std::fs::create_dir_all(&root).unwrap();
    root
}
fn wav(path: &Path) -> Vec<u8> {
    let mut bytes = vec![];
    let frames = 11025u32;
    let size = frames * 2;
    bytes.extend(b"RIFF");
    bytes.extend((36 + size).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(22050u32.to_le_bytes());
    bytes.extend(44100u32.to_le_bytes());
    bytes.extend(2u16.to_le_bytes());
    bytes.extend(16u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(size.to_le_bytes());
    bytes.resize(44 + size as usize, 0);
    std::fs::write(path, &bytes).unwrap();
    bytes
}
struct Groups(AtomicUsize);
#[async_trait]
impl RawProvider for Groups {
    fn identity(&self) -> &str {
        "file-recovery-group-fixture"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(br#"{"groups":[[0]]}"#.to_vec())
    }
}
struct Asr {
    calls: AtomicUsize,
    fail: bool,
}

#[test]
fn independent_reader_retains_the_frozen_envelope_format() {
    let stores = linewise_storage::SqliteStores::open(root().join("state.sqlite")).unwrap();
    let reader = FileCommandReader::from_store(stores.idempotency);
    let request = AudioFileRequest {
        sentence_policy: None,
        preparation: None,
        idempotency_key: "019a0000-0000-7000-8000-000000000135".into(),
        pcm_path: "relative-source.wav".into(),
        language: "en".into(),
    };
    let _accepted = linewise_bootstrap::file_commands::accept_with_reader(
        reader.clone(),
        "file-recovery-group-fixture",
        &request.idempotency_key,
        "process_pcm_audio",
        &request,
        &"file-recovery-asr-fixture",
        100,
    )
    .unwrap();
    // Fixed pre-extraction canonical JSON v1 digest, independent of the new
    // delegating implementation and the temporary test directory.
    let receipt = reader
        .accept(
            &request.idempotency_key,
            "1d6edb4876ba3d0eda7dbd84f83b909ea62bfb106aa89e6b4692c66355679532",
            101,
        )
        .unwrap();
    assert!(receipt.manifest.is_none());
    assert!(receipt.result.is_none());
}

#[test]
fn independent_reader_seals_before_app_exists_and_worker_uses_original_request_after_source_removal(
) {
    futures::executor::block_on(async {
        let root = root();
        let db = root.join("independent.sqlite");
        let source = root.join("原始🧭.wav");
        let original = wav(&source);
        let request = AudioFileRequest {
            sentence_policy: None,
            preparation: None,
            idempotency_key: "019a0000-0000-7000-8000-000000000136".into(),
            pcm_path: source.clone(),
            language: "en".into(),
        };
        let groups = Arc::new(Groups(AtomicUsize::new(0)));
        let asr = Arc::new(Asr {
            calls: AtomicUsize::new(0),
            fail: false,
        });
        let stores = linewise_storage::SqliteStores::open(&db).unwrap();
        let reader = FileCommandReader::from_store(stores.idempotency.clone());
        let mut accepted = linewise_bootstrap::file_commands::accept_with_reader(
            reader.clone(),
            groups.identity(),
            &request.idempotency_key,
            "process_pcm_audio",
            &request,
            &asr.identity(),
            100,
        )
        .unwrap();
        let owned = accepted
            .capture("source", Some(&source), None, &ProcessControl::default())
            .unwrap()
            .unwrap();
        let proof = accepted.seal().unwrap();
        assert_eq!(proof.key(), request.idempotency_key);
        let receipt = reader.accept(proof.key(), proof.envelope(), 101).unwrap();
        assert!(receipt.manifest.unwrap().sealed);
        assert_eq!(accepted.seal().unwrap(), proof);
        drop((accepted, reader, stores));
        std::fs::remove_file(&source).unwrap();
        assert_eq!(std::fs::read(&owned).unwrap(), original);
        assert_eq!(asr.calls.load(Ordering::SeqCst), 0);

        let mut changed = assemble(defaults::sqlite(&db, Arc::new(UnconfiguredProvider)).unwrap());
        assert!(
            speech::process_audio(&mut changed, request.clone(), asr.clone(), 102)
                .await
                .unwrap_err()
                .contains("different file command")
        );
        assert_eq!(asr.calls.load(Ordering::SeqCst), 0);
        drop(changed);
        let mut app = assemble(defaults::sqlite(&db, groups.clone()).unwrap());
        let result = speech::process_audio(&mut app, request.clone(), asr.clone(), 103)
            .await
            .unwrap();
        assert_eq!(request.pcm_path, source);
        assert_eq!(std::fs::read(&owned).unwrap(), original);
        assert_eq!(
            speech::process_audio(&mut app, request, asr.clone(), 200_000_000)
                .await
                .unwrap(),
            result
        );
        assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
        assert_eq!(groups.0.load(Ordering::SeqCst), 1);
    });
}
#[async_trait]
impl RawProvider for Asr {
    fn identity(&self) -> &str {
        "file-recovery-asr-fixture"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fail {
            return Err(ProviderError::NotSent {
                cause: NotSentCause::InvalidInput {
                    detail: "explicit fixture refusal".into(),
                },
            });
        }
        Ok(serde_json::to_vec(&Subtitle {
            lang: "en".into(),
            cues: vec![SubtitleCue {
                id: 1,
                start_ms: 0,
                end_ms: 500,
                end_estimated: false,
                text: "hello world".into(),
                words: vec![],
            }],
        })
        .unwrap())
    }
}
#[test]
fn completed_txt_replays_without_source_and_rejects_changed_provider_identity() {
    futures::executor::block_on(async {
        let root = root();
        let db = root.join("data.sqlite");
        let source = root.join("原稿🧭.txt");
        let text = "Keep original e\u{301}.\n原文保持不变。";
        std::fs::write(&source, text).unwrap();
        let request = TextFileRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000130".into(),
            source_path: source.clone(),
            language: "en".into(),
            audio_path: None,
        };
        let mut app = assemble(defaults::sqlite(&db, Arc::new(UnconfiguredProvider)).unwrap());
        let first = import_text(&mut app, request.clone(), None, 100)
            .await
            .unwrap();
        std::fs::remove_file(&source).unwrap();
        drop(app);
        let mut app = assemble(defaults::sqlite(&db, Arc::new(UnconfiguredProvider)).unwrap());
        assert_eq!(
            import_text(&mut app, request.clone(), None, 200_000_000)
                .await
                .unwrap(),
            first
        );
        assert_eq!(
            app.course(&first.material_id)
                .unwrap()
                .sentences
                .iter()
                .map(|s| s.raw_text.as_str())
                .collect::<String>(),
            text
        );
        app.replace_provider(Arc::new(Groups(AtomicUsize::new(0))));
        assert!(import_text(&mut app, request, None, 200_000_001)
            .await
            .unwrap_err()
            .contains("different file command"));
    });
}
#[test]
fn completed_pcm_and_local_original_replay_without_any_original_or_model_file() {
    futures::executor::block_on(async {
        let root = root();
        let db = root.join("data.sqlite");
        let pcm = root.join("source.wav");
        wav(&pcm);
        let groups = Arc::new(Groups(AtomicUsize::new(0)));
        let asr = Arc::new(Asr {
            calls: AtomicUsize::new(0),
            fail: false,
        });
        let mut app = assemble(defaults::sqlite(&db, groups.clone()).unwrap());
        let request = AudioFileRequest {
            sentence_policy: None,
            preparation: None,
            idempotency_key: "019a0000-0000-7000-8000-000000000131".into(),
            pcm_path: pcm.clone(),
            language: "en".into(),
        };
        let first = speech::process_audio(&mut app, request.clone(), asr.clone(), 100)
            .await
            .unwrap();
        std::fs::remove_file(&pcm).unwrap();
        drop(app);
        let mut app = assemble(defaults::sqlite(&db, groups.clone()).unwrap());
        assert_eq!(
            speech::process_audio(&mut app, request, asr.clone(), 200)
                .await
                .unwrap(),
            first
        );
        assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
        assert_eq!(groups.0.load(Ordering::SeqCst), 1);
        let other_db = root.join("original.sqlite");
        let original = root.join("original.wav");
        wav(&original);
        let response = root.join("response.json");
        let model = root.join("identity.fixture");
        std::fs::write(&model, b"explicit model identity fixture, not inference").unwrap();
        std::fs::write(&response,br#"{"language":"en","segments":[{"start":0.0,"end":0.5,"text":"hello world","words":[{"start":0.0,"end":0.2,"word":"hello","probability":1.0},{"start":0.2,"end":0.5,"word":"world","probability":1.0}]}]}"#).unwrap();
        let request = LocalTranscriptRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000132".into(),
            pcm_path: original.clone(),
            source_path: None,
            language: "en".into(),
            raw_response_path: response.clone(),
            model_path: model.clone(),
        };
        let mut app = assemble(defaults::sqlite(&other_db, groups.clone()).unwrap());
        let result = import_local_transcript(&mut app, request.clone(), 300)
            .await
            .unwrap();
        drop(app);
        for path in [original, response, model] {
            std::fs::remove_file(path).unwrap();
        }
        let mut app = assemble(defaults::sqlite(&other_db, groups.clone()).unwrap());
        assert_eq!(
            import_local_transcript(&mut app, request, 400)
                .await
                .unwrap(),
            result
        );
        assert_eq!(groups.0.load(Ordering::SeqCst), 2);
    });
}
#[test]
fn accepted_owned_input_tampering_stops_retry_before_another_provider_call() {
    futures::executor::block_on(async {
        let root = root();
        let db = root.join("data.sqlite");
        let pcm = root.join("source.wav");
        wav(&pcm);
        let asr = Arc::new(Asr {
            calls: AtomicUsize::new(0),
            fail: true,
        });
        let groups = Arc::new(Groups(AtomicUsize::new(0)));
        let mut app = assemble(defaults::sqlite(&db, groups.clone()).unwrap());
        let request = AudioFileRequest {
            sentence_policy: None,
            preparation: None,
            idempotency_key: "019a0000-0000-7000-8000-000000000133".into(),
            pcm_path: pcm.clone(),
            language: "en".into(),
        };
        assert!(
            speech::process_audio(&mut app, request.clone(), asr.clone(), 100)
                .await
                .is_err()
        );
        let connection = rusqlite::Connection::open(&db).unwrap();
        let manifest: Vec<u8> = connection
            .query_row(
                "SELECT manifest FROM file_commands WHERE request_id=?1",
                [&request.idempotency_key],
                |r| r.get(0),
            )
            .unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
        std::fs::write(
            manifest["inputs"]["source"]["path"].as_str().unwrap(),
            b"tampered owned source",
        )
        .unwrap();
        std::fs::remove_file(&pcm).unwrap();
        assert!(speech::process_audio(&mut app, request, asr.clone(), 200)
            .await
            .unwrap_err()
            .contains("changed"));
        assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
        assert_eq!(groups.0.load(Ordering::SeqCst), 0);
    });
}
