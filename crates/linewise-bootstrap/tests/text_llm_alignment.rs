#![cfg(all(feature = "factory-media", feature = "factory-http"))]
use linewise_bootstrap::{
    alignment::{self, CtcAlignmentConfig, TextFileRequest},
    assemble, WiringSpec,
};
use linewise_providers::{
    config::{ChatProfile, MemorySecrets, OperationRoutes, ProviderConfig},
    http::HttpRegistry,
};
use linewise_storage::SqliteStores;
use std::{path::PathBuf, sync::Arc};

#[test]
#[ignore = "requires already installed Ollama model, TorchAudio CTC weights and explicit PCM fixture; never downloads"]
fn actual_installed_llm_and_ctc_keep_txt_through_sqlite_and_restart() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/actual-llm-ctc")
        .join(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
                .to_string(),
        );
    std::fs::create_dir_all(&root).unwrap();
    let text = " Hello. This is a local audio test. We keep every word on the same timeline.";
    let source = root.join("original.txt");
    std::fs::write(&source, text).unwrap();
    let secrets = Arc::new(MemorySecrets::default());
    secrets
        .insert("local-only".into(), "local-ollama-no-credential".into())
        .unwrap();
    let provider = Arc::new(
        HttpRegistry::new(
            ProviderConfig {
                profiles: vec![ChatProfile {
                    id: "installed-local".into(),
                    endpoint: "http://127.0.0.1:11434/v1/chat/completions".into(),
                    model: std::env::var("LINEWISE_OLLAMA_MODEL")
                        .expect("set already installed model; this test does not pull"),
                    credential_ref: "local-only".into(),
                    timeout_ms: 600_000,
                    request_options: None,
                    max_concurrency: None,
                }],
                routes: OperationRoutes {
                    group_fragments: Some("installed-local".into()),
                    ..Default::default()
                },
            },
            secrets,
        )
        .unwrap(),
    );
    let config = CtcAlignmentConfig {
        python_executable: std::env::var_os("LINEWISE_CTC_PYTHON")
            .expect("set Python")
            .into(),
        model_path: std::env::var_os("LINEWISE_CTC_MODEL")
            .expect("set model")
            .into(),
        job_root: root.join("jobs"),
        decode: None,
    };
    let input = TextFileRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000000089".into(),
        source_path: source,
        language: "en".into(),
        audio_path: Some(
            std::env::var_os("LINEWISE_SPEECH_FIXTURE")
                .expect("set PCM")
                .into(),
        ),
    };
    let db = root.join("app.sqlite");
    let mut app = assemble(WiringSpec {
        stores: SqliteStores::open(&db).unwrap(),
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
        .expect("real LLM must preserve TXT and CTC must supply timing");
    assert_eq!(
        material
            .raw
            .cues
            .iter()
            .map(|c| c.text.as_str())
            .collect::<String>(),
        text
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
    let connection = rusqlite::Connection::open(&db).unwrap();
    let count: i64 = connection
        .query_row("SELECT COUNT(*) FROM raw_responses", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        count, 2,
        "both real HTTP wire and real CTC response are retained"
    );
    drop(connection);
    drop(app);
    let mut restarted = assemble(WiringSpec {
        stores: SqliteStores::open(&db).unwrap(),
        provider,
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
    println!("actual installed Ollama → semantic TXT → local CTC → SQLite → restart: {} sentences, 15 words",result.sentence_count);
}
