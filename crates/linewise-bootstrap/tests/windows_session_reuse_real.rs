#![cfg(all(windows, feature = "factory-native-ctc"))]
//! Real Windows native port check. No task queue/user database/API/ASR mutation.
use linewise_bootstrap::{
    native_audio::NativeAudioPlatform, native_stage::NativeOutcome,
    windows_ctc_platform::WindowsCtcPlatform,
};
use linewise_core::{
    cachekey::content_hash,
    native_stage::{
        NativeAcousticConfig, NativeAlignmentEvaluation, NativeFileRef, NativeStageKey,
        NativeStageOperation, NativeStageRecord, NativeStageRequest, NativeStageState,
    },
    processing_queue::{NewProcessingJob, ProcessingJob, ProcessingOperation, WorkerLease},
    TaskLifecycle,
};
use linewise_media::{checksum::file_sha256, process::ProcessControl, vad_onnx::SileroConfig};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    time::Instant,
};
#[derive(Deserialize)]
struct Window {
    audio: PathBuf,
    sentences: Vec<String>,
    language: String,
}
#[derive(Deserialize)]
struct Fixture {
    runtime: PathBuf,
    model: PathBuf,
    model_sha256: String,
    first: Window,
    second: Window,
}
#[derive(Deserialize)]
struct Vad {
    config: SileroConfig,
}
fn file(path: &Path) -> NativeFileRef {
    NativeFileRef {
        path: path.to_string_lossy().into_owned(),
        sha256: file_sha256(path, &ProcessControl::default()).unwrap(),
        byte_len: std::fs::metadata(path).unwrap().len(),
    }
}
fn permit(f: &Fixture, v: &Vad, w: &Window, seed: &str, folder: &Path) -> NativeStageRecord {
    let request = NativeStageRequest::new(
        content_hash(seed.as_bytes()),
        NativeStageOperation::Align {
            pcm: file(&w.audio),
            model: file(&f.model),
            acoustic: Some(NativeAcousticConfig {
                model: file(&v.config.model_path),
                policy: v.config.policy,
            }),
            sentences: w.sentences.clone(),
            language: w.language.clone(),
            evaluation: Some(NativeAlignmentEvaluation::SentenceBoundariesV2 {
                policy: Default::default(),
            }),
        },
    )
    .unwrap();
    NativeStageRecord {
        key: NativeStageKey {
            request_id: "019a0000-0000-7000-8000-000000001851".into(),
            worker: WorkerLease {
                owner_id: "real-windows-reuse-fixture".into(),
                term: 1,
            },
            generation: 1,
            stage_id: request.stage_id.clone(),
            attempt: 1,
            request_hash: request.request_hash.clone(),
            broker_session: "real-host-model-reuse".into(),
        },
        request,
        output_path: folder
            .join(format!("{seed}.json"))
            .to_string_lossy()
            .into_owned(),
        state: NativeStageState::Running,
        revision: 1,
        cancel_requested: false,
        artifact: None,
        stop: None,
    }
}
#[test]
#[ignore = "requires private CTC/VAD fixtures and LINEWISE_NATIVE_PORT_OUT; actual models serial"]
fn actual_windows_port_reuses_models_keeps_exit_proofs_and_releases_job_weights() {
    let f: Fixture = serde_json::from_slice(
        &std::fs::read(std::env::var("LINEWISE_CTC_REUSE_FIXTURE").unwrap()).unwrap(),
    )
    .unwrap();
    let v: Vad = serde_json::from_slice(
        &std::fs::read(std::env::var("LINEWISE_VAD_REUSE_FIXTURE").unwrap()).unwrap(),
    )
    .unwrap();
    let directory = PathBuf::from(std::env::var("LINEWISE_NATIVE_PORT_OUT").unwrap());
    std::fs::create_dir(&directory).expect("fresh private output directory");
    assert_eq!(file(&f.model).sha256, f.model_sha256);
    assert_eq!(file(&v.config.model_path).sha256, v.config.model_sha256);
    let platform = WindowsCtcPlatform::with_runtime(f.runtime.clone());
    let port = platform.decode_port().unwrap();
    let a = permit(&f, &v, &f.first, "a", &directory);
    let cancelled = permit(&f, &v, &f.second, "cancelled", &directory);
    let b = permit(&f, &v, &f.second, "b", &directory);
    let started = Instant::now();
    let first = port.execute(&a);
    assert_eq!(first.outcome, NativeOutcome::Artifact);
    assert_eq!(first.exit.unwrap().key(), &a.key);
    assert!(Path::new(&a.output_path).is_file());
    assert_eq!(port.wait_for_exit(&a.key).key(), &a.key);
    port.release(&a.key);
    let after_first = platform.alignment_model_metrics();
    assert_eq!(after_first.ctc_model_load_count, 1);
    assert_eq!(after_first.silero_model_load_count, 1);
    assert!(after_first.ctc_resident && after_first.silero_resident);
    port.request_cancel(&cancelled.key);
    let stopped = port.execute(&cancelled);
    assert_eq!(stopped.outcome, NativeOutcome::Cancelled);
    assert!(stopped.artifact.is_none());
    assert_eq!(stopped.exit.unwrap().key(), &cancelled.key);
    assert_eq!(port.wait_for_exit(&cancelled.key).key(), &cancelled.key);
    port.release(&cancelled.key);
    let second = port.execute(&b);
    assert_eq!(second.outcome, NativeOutcome::Artifact);
    assert_eq!(second.exit.unwrap().key(), &b.key);
    assert!(Path::new(&b.output_path).is_file());
    port.release(&b.key);
    let active = platform.alignment_model_metrics();
    assert_eq!(active.ctc_model_load_count, 1);
    assert_eq!(active.silero_model_load_count, 1);
    assert_eq!(active.ctc_runs, 2);
    assert_eq!(active.vad_runs, 2);
    assert!(active.cache_hit >= 2);
    let payload = b"{}".to_vec();
    let job = ProcessingJob {
        command: NewProcessingJob {
            request_id: a.key.request_id.clone(),
            operation: ProcessingOperation::AudioSource,
            payload_hash: content_hash(&payload),
            payload,
            service_identity: "real-host-model-reuse".into(),
            file_envelope: None,
            created_at_ms: 0,
        },
        enqueue_seq: 1,
        state: TaskLifecycle::Active,
        stage: None,
        revision: 1,
        generation: a.key.generation,
        worker: Some(a.key.worker.clone()),
        cancel_requested: false,
        result: None,
        failure: None,
    };
    platform.release_alignment_models(&job);
    let released = platform.alignment_model_metrics();
    assert!(!released.ctc_resident && !released.silero_resident);
    assert_eq!(released.job_releases, 1);
    let receipt = serde_json::json!({"ctc_model_loads":active.ctc_model_load_count,"silero_model_loads":active.silero_model_load_count,"ctc_runs":active.ctc_runs,"vad_runs":active.vad_runs,"cache_hit":active.cache_hit,"ctc_and_silero_released":true,"cancelled_stage_exited":true,"new_stage_after_cancel_succeeded":true,"elapsed_ms":started.elapsed().as_millis(),"metrics":released,"scope":"Actual Windows NativeStagePort + immutable output files on two short PCM windows. Controlled permit fixture, not App queue admission/publication, full course, GUI or hearing acceptance."});
    std::fs::write(
        directory.join("receipt.json"),
        serde_json::to_vec_pretty(&receipt).unwrap(),
    )
    .unwrap();
    println!("{}", serde_json::to_string(&receipt).unwrap());
}
