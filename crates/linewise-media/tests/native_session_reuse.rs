#![cfg(feature = "ctc-onnx")]
//! Opt-in real short-window reuse checks. Private audio/text are never committed.
use linewise_media::{
    ctc_evaluation::EvaluationPcmBinding,
    ctc_onnx::{CtcCancellation, OnnxCtcConfig, OnnxCtcError, OnnxCtcRuntime},
    vad_onnx::{SileroConfig, SileroRuntime},
};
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
struct CtcFixture {
    runtime: PathBuf,
    model: PathBuf,
    model_sha256: String,
    first: Window,
    second: Window,
}
#[derive(Deserialize)]
struct VadFixture {
    runtime: PathBuf,
    config: SileroConfig,
    audio: PathBuf,
    expected_pcm: EvaluationPcmBinding,
}
fn measured<T>(f: impl FnOnce() -> T) -> (T, f64) {
    let start = Instant::now();
    let result = f();
    (result, start.elapsed().as_secs_f64() * 1000.0)
}
fn emit(name: &str, receipt: serde_json::Value) {
    println!("{}", serde_json::to_string(&receipt).unwrap());
    if let Ok(directory) = std::env::var("LINEWISE_NATIVE_BENCHMARK_OUT") {
        let path = Path::new(&directory).join(name);
        std::fs::write(path, serde_json::to_vec_pretty(&receipt).unwrap()).unwrap();
    }
}

#[test]
#[ignore = "requires LINEWISE_CTC_REUSE_FIXTURE; serial real model, no ASR or API"]
fn actual_ctc_reuse_matches_fresh_sessions_on_two_short_windows() {
    let f: CtcFixture = serde_json::from_slice(
        &std::fs::read(std::env::var("LINEWISE_CTC_REUSE_FIXTURE").unwrap()).unwrap(),
    )
    .unwrap();
    let config = OnnxCtcConfig {
        runtime_library: f.runtime,
        model_path: f.model,
        expected_model_sha256: f.model_sha256.clone(),
        intra_threads: 1,
    };
    let cancel = CtcCancellation::default();
    let (first, first_load) = measured(|| OnnxCtcRuntime::open(&config, &cancel).unwrap());
    let (a, first_run) = measured(|| {
        first
            .align_segments_raw_evaluated(
                &f.first.audio,
                &f.first.sentences,
                &f.first.language,
                &cancel,
            )
            .unwrap()
    });
    let (second, second_load) = measured(|| OnnxCtcRuntime::open(&config, &cancel).unwrap());
    let (b, second_run) = measured(|| {
        second
            .align_segments_raw_evaluated(
                &f.second.audio,
                &f.second.sentences,
                &f.second.language,
                &cancel,
            )
            .unwrap()
    });
    let (mut reused, reuse_load) = measured(|| OnnxCtcRuntime::open(&config, &cancel).unwrap());
    let (reused_a, reuse_a_run) = measured(|| {
        reused
            .align_segments_raw_evaluated_reusing(
                &f.first.audio,
                &f.first.sentences,
                &f.first.language,
                &cancel,
            )
            .unwrap()
    });
    let cancelled = CtcCancellation::default();
    let _ = cancelled.cancel();
    assert!(matches!(
        reused.align_segments_raw_evaluated_reusing(
            &f.second.audio,
            &f.second.sentences,
            &f.second.language,
            &cancelled
        ),
        Err(OnnxCtcError::Cancelled)
    ));
    let (reused_b, reuse_b_run) = measured(|| {
        reused
            .align_segments_raw_evaluated_reusing(
                &f.second.audio,
                &f.second.sentences,
                &f.second.language,
                &CtcCancellation::default(),
            )
            .unwrap()
    });
    assert_eq!(a.strict.raw, reused_a.strict.raw);
    assert_eq!(b.strict.raw, reused_b.strict.raw);
    assert_eq!(
        serde_json::to_value(&a.complete_evaluation).unwrap(),
        serde_json::to_value(&reused_a.complete_evaluation).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&b.complete_evaluation).unwrap(),
        serde_json::to_value(&reused_b.complete_evaluation).unwrap()
    );
    assert_eq!(a.evaluation_failure, reused_a.evaluation_failure);
    assert_eq!(b.evaluation_failure, reused_b.evaluation_failure);
    drop(reused);
    emit(
        "ctc-reuse-timing.json",
        serde_json::json!({"model_sha256":f.model_sha256,
        "fresh_sessions":2,"reused_sessions":1,"outputs_byte_equal":true,"complete_evidence_equal":true,
        "pre_cancelled_call_rejected":true,"new_cancel_token_recovers":true,
        "fresh_load_ms":[first_load,second_load],"fresh_inference_decode_ms":[first_run,second_run],
        "reuse_load_ms":reuse_load,"reuse_inference_decode_ms":[reuse_a_run,reuse_b_run],
        "scope":"Two short CPU CTC windows; first load includes cold ORT initialization, later loads are warm. No full-course speed claim, ASR, API or packaged acceptance."}),
    );
}

#[test]
#[ignore = "requires LINEWISE_VAD_REUSE_FIXTURE; serial real model, no ASR or API"]
fn actual_silero_reuse_resets_state_and_matches_fresh_session() {
    let f: VadFixture = serde_json::from_slice(
        &std::fs::read(std::env::var("LINEWISE_VAD_REUSE_FIXTURE").unwrap()).unwrap(),
    )
    .unwrap();
    let cancel = CtcCancellation::default();
    let (mut runtime, load) =
        measured(|| SileroRuntime::open(&f.runtime, &f.config, &cancel).unwrap());
    let (a, a_run) = measured(|| {
        runtime
            .observe_audio(&f.audio, &f.expected_pcm, &cancel)
            .unwrap()
    });
    let (b, b_run) = measured(|| {
        runtime
            .observe_audio(&f.audio, &f.expected_pcm, &cancel)
            .unwrap()
    });
    assert_eq!(
        a, b,
        "same reused session resets recurrent state for every audio"
    );
    let cancelled = CtcCancellation::default();
    let _ = cancelled.cancel();
    assert!(matches!(
        runtime.observe_audio(&f.audio, &f.expected_pcm, &cancelled),
        Err(OnnxCtcError::Cancelled)
    ));
    let c = runtime
        .observe_audio(&f.audio, &f.expected_pcm, &CtcCancellation::default())
        .unwrap();
    assert_eq!(a, c);
    drop(runtime);
    let (mut fresh, fresh_load) =
        measured(|| SileroRuntime::open(&f.runtime, &f.config, &cancel).unwrap());
    let (d, fresh_run) = measured(|| {
        fresh
            .observe_audio(&f.audio, &f.expected_pcm, &cancel)
            .unwrap()
    });
    assert_eq!(
        a, d,
        "reuse and fresh session preserve all observed sample probabilities"
    );
    drop(fresh);
    emit(
        "silero-reuse-timing.json",
        serde_json::json!({"model_sha256":f.config.model_sha256,
        "pcm_sha256":f.expected_pcm.sha256,"same_session_observations_equal":true,"fresh_session_observation_equal":true,
        "cancel_then_new_token_recovers":true,"reuse_load_ms":load,"reused_observation_ms":[a_run,b_run],
        "fresh_load_ms":fresh_load,"fresh_observation_ms":fresh_run,
        "scope":"One short PCM; no full-course speed or hearing claim. No ASR or API."}),
    );
}
