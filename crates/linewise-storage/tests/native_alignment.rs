//! Real SQLite identity/raw/upgrade controls; no native runtime or model.
use linewise_core::{
    cachekey::content_hash,
    native_stage::{
        NativeAlignmentBinding, NativeFileRef, NativeStageArtifact, NativeStageOperation,
        NativeStageRequest,
    },
    processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
};
use linewise_storage::SqliteStores;
fn path() -> std::path::PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "native-align-{}-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}
fn file(path: &str, bytes: &[u8]) -> NativeFileRef {
    NativeFileRef {
        path: path.into(),
        sha256: content_hash(bytes),
        byte_len: bytes.len() as u64,
    }
}
#[test]
fn model_binding_is_exact_immutable_and_survives_sqlite_reopen_without_model_files() {
    let db = path();
    let stores = SqliteStores::open(&db).unwrap();
    let id = "019a0000-0000-7000-8000-000000001801";
    let envelope = content_hash(b"original-envelope");
    let binding = NativeAlignmentBinding {
        evaluation: None,
        acoustic: None,
        model: file("private/model.onnx", b"model"),
        recipe_hash: content_hash(b"ORT+CTC+resampler-v1"),
    };
    assert!(stores
        .native_stages
        .bind_alignment_model(id, &envelope, &binding)
        .is_err());
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute(
        "INSERT INTO file_commands(request_id,envelope_hash,created_at) VALUES(?1,?2,0)",
        rusqlite::params![id, envelope],
    )
    .unwrap();
    assert!(stores
        .native_stages
        .bind_alignment_model(id, &content_hash(b"wrong"), &binding)
        .is_err());
    assert_eq!(
        stores
            .native_stages
            .bind_alignment_model(id, &envelope, &binding)
            .unwrap(),
        binding
    );
    assert_eq!(
        stores
            .native_stages
            .bind_alignment_model(id, &envelope, &binding)
            .unwrap(),
        binding
    );
    for changed in [
        NativeAlignmentBinding {
            evaluation: None,
            acoustic: None,
            model: file("private/model.onnx", b"changed"),
            ..binding.clone()
        },
        NativeAlignmentBinding {
            evaluation: None,
            acoustic: None,
            recipe_hash: content_hash(b"new algorithm"),
            ..binding.clone()
        },
    ] {
        assert!(stores
            .native_stages
            .bind_alignment_model(id, &envelope, &changed)
            .is_err());
    }
    drop(stores);
    let reopened = SqliteStores::open(&db).unwrap();
    assert_eq!(
        reopened.native_stages.alignment_model(id).unwrap(),
        Some(binding)
    );
    conn.execute(
        "UPDATE native_alignment_models SET binding_hash=?1",
        [content_hash(b"tamper")],
    )
    .unwrap();
    assert!(reopened.native_stages.alignment_model(id).is_err());
}
#[test]
fn align_operation_binds_original_text_and_requires_matching_json_raw_before_storage_accepts_it() {
    let stores = SqliteStores::open(path()).unwrap();
    let payload = br#"{"version":1,"command":{"native_text_file":{}}}"#.to_vec();
    let cmd = NewProcessingJob {
        request_id: "019a0000-0000-7000-8000-000000001802".into(),
        operation: ProcessingOperation::TextFile,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: "fixture".into(),
        file_envelope: None,
        created_at_ms: 1,
    };
    stores.queue.enqueue(&cmd, None).unwrap();
    assert!(stores.queue.overview().unwrap().jobs[0].requires_native_runtime);
    let worker = stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "controlled-storage-owner".into(),
        ))
        .unwrap();
    let job = stores.queue.claim_next(&worker).unwrap().unwrap();
    let request = NativeStageRequest::new(
        content_hash(b"align"),
        NativeStageOperation::Align {
            evaluation: None,
            acoustic: None,
            pcm: file("owned/pcm.wav", b"pcm"),
            model: file("model.onnx", b"model"),
            sentences: vec!["Exact original.".into()],
            language: "en".into(),
        },
    )
    .unwrap();
    let mut changed = request.clone();
    if let NativeStageOperation::Align { sentences, .. } = &mut changed.operation {
        sentences[0].push('!');
    }
    assert!(changed.validate().is_err());
    let stage = stores
        .native_stages
        .permit(
            &worker,
            &cmd.request_id,
            job.generation,
            &request,
            "fixture-broker",
            "attempt/output.json",
        )
        .unwrap();
    let running = stores
        .native_stages
        .mark_running(&stage.key, stage.revision)
        .unwrap();
    let raw = br#"{"status":"failed","subtitle":null,"reason":"controlled"}"#;
    let artifact = NativeStageArtifact {
        file: file(&running.output_path, raw),
    };
    assert!(stores
        .native_stages
        .persist_artifact(&running.key, running.revision, &artifact, None)
        .is_err());
    assert!(stores
        .native_stages
        .persist_artifact(&running.key, running.revision, &artifact, Some(b"wrong"))
        .is_err());
    stores
        .native_stages
        .persist_artifact(&running.key, running.revision, &artifact, Some(raw))
        .unwrap();
    assert_eq!(
        stores.native_stages.raw(&running.key).unwrap(),
        Some(raw.to_vec())
    );
    assert!(stores
        .queue
        .complete(
            &worker,
            &cmd.request_id,
            job.generation,
            job.revision,
            b"{}"
        )
        .is_err());
}
#[test]
fn strict_align_wire_rejects_unknown_fields_and_tampered_request_hash() {
    let operation = NativeStageOperation::Align {
        evaluation: None,
        acoustic: None,
        pcm: file("a.wav", b"a"),
        model: file("m.onnx", b"m"),
        sentences: vec!["A.".into()],
        language: "en".into(),
    };
    let mut wire = serde_json::to_value(&operation).unwrap();
    wire["stopped"] = true.into();
    assert!(serde_json::from_value::<NativeStageOperation>(wire).is_err());
    let mut request = NativeStageRequest::new(content_hash(b"align"), operation).unwrap();
    request.request_hash = content_hash(b"wrong");
    assert!(request.validate().is_err());
}

#[test]
fn unavailable_admission_is_explicit_and_cannot_be_upgraded_or_downgraded_under_same_uuid() {
    let db = path();
    let stores = SqliteStores::open(&db).unwrap();
    let id = "019a0000-0000-7000-8000-000000001804";
    let envelope = content_hash(b"unavailable-envelope");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute(
        "INSERT INTO file_commands(request_id,envelope_hash,created_at) VALUES(?1,?2,0)",
        rusqlite::params![id, envelope],
    )
    .unwrap();
    stores
        .native_stages
        .bind_alignment_unavailable(id, &envelope, "alignment_model_unavailable")
        .unwrap();
    assert_eq!(stores.native_stages.alignment_model(id).unwrap(), None);
    assert_eq!(
        stores
            .native_stages
            .alignment_unavailable(id)
            .unwrap()
            .as_deref(),
        Some("alignment_model_unavailable")
    );
    let binding = NativeAlignmentBinding {
        evaluation: None,
        acoustic: None,
        model: file("m.onnx", b"model"),
        recipe_hash: content_hash(b"recipe"),
    };
    assert!(stores
        .native_stages
        .bind_alignment_model(id, &envelope, &binding)
        .is_err());
    assert!(stores
        .native_stages
        .bind_alignment_unavailable(id, &envelope, "missing_audio")
        .is_err());
    assert!(stores
        .native_stages
        .bind_alignment_unavailable(id, &envelope, "private error/path must not be stored")
        .is_err());
    drop(stores);
    let reopened = SqliteStores::open(&db).unwrap();
    assert_eq!(
        reopened
            .native_stages
            .alignment_unavailable(id)
            .unwrap()
            .as_deref(),
        Some("alignment_model_unavailable")
    );
}
