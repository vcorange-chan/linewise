use serde_json::{json, Value};

#[test]
fn memory_text_legacy_rpc_keeps_audio_identity_without_reading_files_and_replays() {
    let root = std::env::temp_dir().join(format!(
        "linewise-headless-memory-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let source = "Exact 🧭 original e\u{301}.\n原文完整。";
    let request = json!({
        "idempotency_key":"019a0000-0000-7000-8000-000000000901",
        "source": source.as_bytes(), "language":"en",
        "audio_path":root.join("must-not-be-read.wav"),
        "audio_hash":"a".repeat(64), "audio_duration_ms":2000,
    });
    let script = root.join("ops.jsonl");
    let replay = root.join("empty.json");
    std::fs::write(&replay, b"[]").unwrap();
    let rpc = json!({"jsonrpc":"2.0","id":1,"method":"process_text","params":request});
    std::fs::write(&script, format!("{rpc}\n")).unwrap();
    let run = || {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_linewise-headless"))
            .arg("--db")
            .arg(root.join("state.sqlite"))
            .arg("--script")
            .arg(&script)
            .arg("--replay")
            .arg(&replay)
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
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect::<Vec<_>>()
    };
    let first = run();
    assert!(first[0].get("error").is_none(), "{first:?}");
    let material_id = first[0]["result"]["material_id"].as_str().unwrap();
    let query = json!({"jsonrpc":"2.0","id":2,"method":"workspace_command","params":{"course":{"material_id":material_id}}});
    std::fs::write(&script, format!("{rpc}\n{query}\n")).unwrap();
    let replayed = run();
    assert_eq!(replayed[0], first[0]);
    assert_eq!(replayed[1]["result"]["reading_only"], true);
    assert_eq!(
        replayed[1]["result"]["sentences"]
            .as_array()
            .unwrap()
            .iter()
            .map(|sentence| sentence["raw_text"].as_str().unwrap())
            .collect::<String>(),
        source
    );
    assert!(replayed[1]["result"]["sentences"][0]["start_ms"].is_null());
    assert!(!root.join("must-not-be-read.wav").exists());
}
