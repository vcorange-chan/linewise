use linewise_core::cachekey::content_hash;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn run(root: &Path, operations: &[Value], replay: &str) -> Vec<Value> {
    std::fs::write(
        root.join("operations.jsonl"),
        operations
            .iter()
            .map(|v| format!("{v}\n"))
            .collect::<String>(),
    )
    .unwrap();
    std::fs::write(root.join("replay.json"), replay).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_linewise-headless"))
        .args([
            "--db",
            root.join("data.sqlite").to_str().unwrap(),
            "--script",
            root.join("operations.jsonl").to_str().unwrap(),
            "--replay",
            root.join("replay.json").to_str().unwrap(),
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
        .map(|v| serde_json::from_str(v).unwrap())
        .collect()
}
fn root() -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/rpc-native-tests/{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}
fn pcm(path: &Path) -> Vec<u8> {
    let frames = 11025u32;
    let size = frames * 2;
    let mut bytes = Vec::new();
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
    for i in 0..frames {
        bytes.extend((((i % 100) as i16 - 50) * 400).to_le_bytes());
    }
    std::fs::write(path, &bytes).unwrap();
    bytes
}

#[test]
fn file_text_and_owned_audio_use_native_composition_and_survive_process_restart() {
    let root = root();
    let text = "Original TXT 🧭 e\u{301}.\n原始中文保持完整。";
    let text_path = root.join("原文🧭.txt");
    std::fs::write(&text_path, text).unwrap();
    let source: &[u8] = b"1\n00:00:00,000 --> 00:00:00,500\nhello world";
    let material = content_hash(source);
    let audio_path = root.join("source.wav");
    let audio = pcm(&audio_path);
    let commands = [
        json!({"jsonrpc":"2.0","id":1,"method":"process_text_file","params":{"request":{"idempotency_key":"019a0000-0000-7000-8000-000000000070","source_path":text_path,"language":"en"},"config":null}}),
        json!({"jsonrpc":"2.0","id":2,"method":"process_subtitle","params":{"idempotency_key":"019a0000-0000-7000-8000-000000000071","source":source,"format":"srt","language":"en","media_duration_ms":null}}),
        json!({"jsonrpc":"2.0","id":3,"method":"attach_audio","params":{"request_id":"019a0000-0000-7000-8000-000000000072","material_id":material,"source_path":audio_path,"workspace_dir":root.join("owned")}}),
    ];
    let first = run(&root, &commands, r#"[{"groups":[[0]]}]"#);
    for value in &first {
        assert!(value.get("error").is_none(), "{value}");
    }
    let reading_id = first[0]["result"]["material_id"].as_str().unwrap();
    let reading = run(
        &root,
        &[
            json!({"jsonrpc":"2.0","id":4,"method":"workspace_command","params":{"course":{"material_id":reading_id}}}),
        ],
        "[]",
    );
    assert_eq!(reading[0]["result"]["reading_only"], true);
    assert_eq!(
        reading[0]["result"]["sentences"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["raw_text"].as_str().unwrap())
            .collect::<String>(),
        text
    );
    assert!(reading[0]["result"]["sentences"][0]["start_ms"].is_null());
    let raw_path = PathBuf::from(first[2]["result"]["raw_audio_path"].as_str().unwrap());
    let clean_path = PathBuf::from(first[2]["result"]["clean_audio_path"].as_str().unwrap());
    assert_ne!(raw_path, audio_path);
    assert_eq!(std::fs::read(&raw_path).unwrap(), audio);
    assert_eq!(std::fs::read(&clean_path).unwrap(), audio);
    std::fs::remove_file(&audio_path).unwrap();
    std::fs::remove_file(&text_path).unwrap();
    let replay = run(&root, &commands, "[]");
    assert_eq!(
        replay, first,
        "native command replay must not reopen removed source media or send grouping again"
    );
    assert_eq!(std::fs::read(&raw_path).unwrap(), audio);
}

#[test]
fn native_rpc_rejects_unknown_configuration_and_invalid_requests_without_loading_models() {
    let root = root();
    let request = json!({"idempotency_key":"019a0000-0000-7000-8000-000000000073","source_path":"missing.txt","language":"en"});
    let commands = [
        json!({"jsonrpc":"2.0","id":1,"method":"process_text_file","params":{"request":request,"config":{"python_executable":"missing","model_path":"missing","job_root":"missing","unexpected":true}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"process_audio","params":{"request":{"idempotency_key":"not-uuid","source_path":"missing","language":"en"},"config":{}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"import_local_transcript","params":{"idempotency_key":"not-uuid","pcm_path":"missing","source_path":null,"language":"en","raw_response_path":"missing","model_path":"missing"}}),
        json!({"jsonrpc":"2.0","id":4,"method":"process_text_file","params":{"request":{"idempotency_key":"not-uuid","source_path":"missing","language":"en"},"config":null}}),
        json!({"jsonrpc":"2.0","id":5,"method":"process_audio","params":{"request":{"idempotency_key":"not-uuid","source_path":"missing","language":"en"},"config":{"executable":"missing","ffmpeg":"missing","model_dir":"missing","model":"small","job_root":"missing"}}}),
    ];
    let result = run(&root, &commands, "[]");
    assert!(result[0]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("unknown field"));
    assert!(result[1]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("missing field"));
    assert!(result[2]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("UUID"));
    assert!(result[3]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("UUID"));
    assert!(result[4]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("UUID"));
    assert!(!root.join("missing").exists());
}
