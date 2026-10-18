#![cfg(all(windows, feature = "factory-media"))]
use linewise_bootstrap::{
    asr_chunk_stage::{ChunkSessionError, ChunkSessionIo},
    windows_chunk_session::WindowsChunkSessionIo,
};
use linewise_core::{
    asr_chunks::{AsrChunkPlan, AsrContextPolicy},
    cachekey::content_hash,
    native_stage::{
        NativeFileRef, NativeStageKey, NativeStageOperation, NativeStageRecord, NativeStageRequest,
        NativeStageState,
    },
    processing_queue::WorkerLease,
};
use linewise_media::{
    checksum::file_sha256, process::ProcessControl, whisper_session::WhisperChunkConfig,
};
use std::path::PathBuf;

fn fixture() -> (WindowsChunkSessionIo, NativeStageRecord, AsrChunkPlan) {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/windows-chunk-adapter-proof")
        .join(format!(
            "{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let pcm = root.join("source.wav");
    let model = root.join("local.bin");
    let attempt = root.join("attempt");
    std::fs::create_dir(&attempt).unwrap();
    std::fs::write(&model, b"protocol identity fixture, not model").unwrap();
    let data = 32_000u32;
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + data).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(8000u32.to_le_bytes());
    wav.extend(16000u32.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(data.to_le_bytes());
    wav.resize(44 + data as usize, 0);
    std::fs::write(&pcm, wav).unwrap();
    let file = |path: PathBuf| NativeFileRef {
        byte_len: std::fs::metadata(&path).unwrap().len(),
        sha256: file_sha256(&path, &ProcessControl::default()).unwrap(),
        path: path.to_str().unwrap().into(),
    };
    let pcm = file(pcm);
    let model_ref = file(model.clone());
    let request = NativeStageRequest::new(
        content_hash(b"local-asr"),
        NativeStageOperation::Transcribe {
            pcm: pcm.clone(),
            model: model_ref.clone(),
            language: "en".into(),
        },
    )
    .unwrap();
    let key = NativeStageKey {
        request_id: "019a0000-0000-7000-8000-000000000998".into(),
        worker: WorkerLease {
            owner_id: "windows-fixture".into(),
            term: 1,
        },
        generation: 1,
        stage_id: request.stage_id.clone(),
        attempt: 1,
        request_hash: request.request_hash.clone(),
        broker_session: "adapter-fixture".into(),
    };
    let record = NativeStageRecord {
        key: key.clone(),
        request,
        output_path: attempt.join("manifest.json").to_str().unwrap().into(),
        state: NativeStageState::Running,
        revision: 1,
        cancel_requested: false,
        artifact: None,
        stop: None,
    };
    let io = WindowsChunkSessionIo::new(WhisperChunkConfig {
        worker_executable: std::env::var_os("LINEWISE_CHUNK_NATIVE_WORKER")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("C:/linewise-no-runtime/linewise-whisper-worker.exe")),
        model_path: model,
        threads: 1,
        worker_sha256: std::env::var_os("LINEWISE_CHUNK_NATIVE_WORKER")
            .and_then(|path| {
                file_sha256(std::path::Path::new(&path), &ProcessControl::default()).ok()
            })
            .unwrap_or_else(|| content_hash(b"fixture-worker")),
    });
    let plan = AsrChunkPlan {
        version: 1,
        request_id: key.request_id,
        parent_task_id: content_hash(b"parent"),
        parent_request_hash: content_hash(b"parent-request"),
        source_pcm_hash: pcm.sha256,
        model_hash: model_ref.sha256,
        engine_recipe_hash: io.recipe_hash(),
        language: "en".into(),
        sample_rate: 8000,
        channels: 1,
        total_frames: 16000,
        chunk_frames: 240000,
        context_policy: AsrContextPolicy::Independent,
    };
    (io, record, plan)
}
#[test]
fn unknown_key_has_no_stop_receipt_explicit_gate_closes_and_never_reopens() {
    let (io, record, plan) = fixture();
    assert!(io.close(&record.key).is_none());
    assert!(io.prepare(&record, &plan, 0).is_err());
    io.begin_execution(&record).unwrap();
    io.begin_execution(&record).unwrap();
    let proof = io.close(&record.key).unwrap();
    assert_eq!(proof.key(), &record.key);
    assert!(io.prepare(&record, &plan, 0).is_err());
    assert!(io.begin_execution(&record).is_err());
    io.release(&record.key);
    assert!(io.begin_execution(&record).is_err());
    assert_eq!(io.close(&record.key).unwrap().key(), &record.key);
}
#[test]
fn same_key_cannot_change_output_and_pre_prepare_cancel_has_zero_process() {
    let (io, record, plan) = fixture();
    io.begin_execution(&record).unwrap();
    let mut changed = record.clone();
    changed.output_path.push_str("-other");
    assert!(io.begin_execution(&changed).is_err());
    assert!(io.prepare(&changed, &plan, 0).is_err());
    io.request_cancel(&record.key);
    assert_eq!(
        io.prepare(&record, &plan, 0),
        Err(ChunkSessionError::Cancelled)
    );
    assert!(io.close(&record.key).is_some());
    assert!(!std::path::Path::new(&record.output_path)
        .parent()
        .unwrap()
        .join("whisper-chunk-worker.py")
        .exists());
    assert!(io.publish_manifest(&changed, b"other").is_err());
}
#[test]
fn prepare_failure_before_spawn_is_explicitly_drained_then_manifest_is_no_replace() {
    let (io, record, mut plan) = fixture();
    plan.engine_recipe_hash = content_hash(b"wrong recipe");
    io.begin_execution(&record).unwrap();
    assert!(io.prepare(&record, &plan, 0).is_err());
    assert!(io.close(&record.key).is_some());
    io.publish_manifest(&record, b"first immutable manifest")
        .unwrap();
    assert!(io.publish_manifest(&record, b"second").is_err());
    assert_eq!(
        std::fs::read(&record.output_path).unwrap(),
        b"first immutable manifest"
    );
}
#[test]
#[ignore = "requires explicit LINEWISE_CHUNK_NATIVE_WORKER; native suspended process only, no model"]
fn actual_native_prepared_identity_cancel_before_load_and_close_reap_exact_child() {
    let (io, record, plan) = fixture();
    io.begin_execution(&record).unwrap();
    let domain = io.prepare(&record, &plan, 0).unwrap();
    assert_ne!(domain.runner.pid, domain.coordinator.pid);
    assert_eq!(
        linewise_windows_process::observe_incarnation(&domain.runner),
        linewise_windows_process::ProcessObservation::Alive
    );
    io.request_cancel(&record.key);
    assert_eq!(io.load(&record.key), Err(ChunkSessionError::Cancelled));
    io.close(&record.key).unwrap();
    assert!(matches!(
        linewise_windows_process::observe_incarnation(&domain.runner),
        linewise_windows_process::ProcessObservation::Dead(_)
    ));
}
