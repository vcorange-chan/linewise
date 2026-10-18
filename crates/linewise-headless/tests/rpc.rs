use linewise_app::contract::ProcessSubtitleRequest;
use linewise_core::{cachekey::content_hash, SubtitleFormat};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn run(root: &Path, db: &str, fixture: &str) -> Vec<Value> {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_linewise-headless"))
        .args([
            "--db",
            root.join(db).to_str().unwrap(),
            "--script",
            root.join("ops.jsonl").to_str().unwrap(),
            "--replay",
            root.join(fixture).to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn rpc_runs_real_sqlite_chain_with_independent_expected_events_and_restart_replay() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/rpc-tests/{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let source = b"1\n00:00:00,000 --> 00:00:02,000\nhello world".to_vec();
    let id = content_hash(&source);
    let request = ProcessSubtitleRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000000001".into(),
        source,
        format: SubtitleFormat::Srt,
        language: "en".into(),
        media_duration_ms: None,
    };
    let commands = [
        json!({"jsonrpc":"2.0","id":1,"method":"process_subtitle","params":request}),
        json!({"jsonrpc":"2.0","id":2,"method":"events_since","params":{"seq":0}}),
        json!({"jsonrpc":"2.0","id":3,"method":"get_material","params":{"material_id":id}}),
        json!({"jsonrpc":"2.0","id":4,"method":"workspace_command","params":{"set_study_limits":{"request_id":"019a0000-0000-7000-8000-000000000050","new_per_day":1,"review_per_day":2,"now_ms":100}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"workspace_command","params":{"review_queue_summary":{"now_ms":100,"utc_offset_minutes":600}}}),
    ];
    std::fs::write(
        root.join("ops.jsonl"),
        commands
            .iter()
            .map(|v| format!("{v}\n"))
            .collect::<String>(),
    )
    .unwrap();
    std::fs::write(root.join("replay.json"), br#"[{"groups":[[0]]}]"#).unwrap();
    std::fs::write(root.join("empty.json"), b"[]").unwrap();
    let a = run(&root, "a.sqlite", "replay.json");
    let b = run(&root, "b.sqlite", "replay.json");
    assert_eq!(
        a, b,
        "same script, state and replay produce identical core results"
    );
    assert_eq!(a[0]["result"], json!({"material_id":id,"sentence_count":1}));
    assert_eq!(
        a[1]["result"],
        json!([
            {"seq":1,"event":{"kind":"import_started"}},
            {"seq":2,"event":{"kind":"task_stage_changed","stage":"segment","percent":0}},
            {"seq":3,"event":{"kind":"task_stage_changed","stage":"segment","percent":100}},
            {"seq":4,"event":{"kind":"task_stage_changed","stage":"resegment","percent":0}},
            {"seq":5,"event":{"kind":"task_stage_changed","stage":"resegment","percent":100}},
            {"seq":6,"event":{"kind":"material_ready","material_id":id}}
        ])
    );
    assert_eq!(a[2]["result"]["sentences"][0]["raw_text"], "hello world");
    assert_eq!(
        a[3]["result"]["study_limits"],
        json!({"new_per_day":1,"review_per_day":2})
    );
    assert_eq!(a[4]["result"]["remaining_new"], 1);
    assert_eq!(a[4]["result"]["remaining_reviews"], 2);
    assert_eq!(a[4]["result"]["entries"], json!([]));
    let resumed = run(&root, "a.sqlite", "empty.json");
    assert_eq!(resumed[0], a[0]);
    assert_eq!(resumed[1]["result"], json!([])); // no duplicate business events or provider call
    assert_eq!(resumed[2], a[2]);
    assert_eq!(resumed[3], a[3]);
    assert_eq!(resumed[4], a[4]);
}

#[test]
fn service_metadata_uses_shared_catalog_without_dispatching_processing_or_echoing_secrets() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/rpc-tests/catalog-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let commands = [
        json!({"jsonrpc":"2.0","id":1,"method":"service_presets","params":{}}),
        json!({"jsonrpc":"2.0","id":2,"method":"discover_service_models","params":{
            "chat_endpoint":"https://open.bigmodel.cn/api/paas/v4/chat/completions",
            "credential_ref":"OMP_CATALOG_REFERENCE_DOES_NOT_REQUIRE_KEY"
        }}),
        json!({"jsonrpc":"2.0","id":3,"method":"workspace_command","params":{"queue_snapshot":{}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"events_since","params":{"seq":0}}),
        json!({"jsonrpc":"2.0","id":5,"method":"discover_service_models","params":{
            "chat_endpoint":"https://open.bigmodel.cn/api/paas/v4/chat/completions",
            "credential_ref":"unused",
            "api_key":"synthetic-never-print"
        }}),
    ];
    std::fs::write(
        root.join("ops.jsonl"),
        commands
            .iter()
            .map(|v| format!("{v}\n"))
            .collect::<String>(),
    )
    .unwrap();
    std::fs::write(root.join("empty.json"), b"[]").unwrap();
    let replies = run(&root, "catalog.sqlite", "empty.json");
    assert_eq!(replies.len(), 5);
    assert_eq!(
        replies[0]["result"],
        serde_json::to_value(linewise_providers::catalog::service_presets()).unwrap()
    );
    assert_eq!(replies[1]["result"]["source"], "official_reference");
    assert_eq!(replies[1]["result"]["models"][0]["id"], "glm-5.3");
    assert_eq!(replies[2]["result"]["jobs"], json!([]));
    assert_eq!(replies[2]["result"]["queue_depth"], 0);
    assert_eq!(replies[3]["result"], json!([]));
    assert!(replies[4].get("error").is_some());
    assert!(!serde_json::to_string(&replies)
        .unwrap()
        .contains("synthetic-never-print"));
}
