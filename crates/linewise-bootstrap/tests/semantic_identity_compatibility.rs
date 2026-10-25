//! Pure identity compatibility only: no model/runtime/files are opened.
#![cfg(feature = "factory-media")]
use linewise_bootstrap::{
    native_alignment::{semantic_provider_identity, NativeCtcConfig},
    speech::SourceDecodeConfig,
};
use linewise_core::{
    cachekey::content_hash,
    native_stage::NativeAlignmentEvaluation,
    semantic_audio_identity::{semantic_audio_processing_identity, semantic_ctc_provider_identity},
};

#[test]
fn restored_native_v5_identity_matches_shared_core_without_native_io() {
    for (model, root) in [
        ("models/english.onnx", "private/alignment"),
        (r"C:\fixture\模型.onnx", r"C:\fixture\jobs"),
    ] {
        for evaluation in [None, Some(NativeAlignmentEvaluation::CompleteWordsV1)] {
            let config = NativeCtcConfig {
                model_path: model.into(),
                job_root: root.into(),
                // V5 normalization ignores this legacy decoder selection.
                decode: Some(SourceDecodeConfig {
                    ffmpeg: "not-opened-ffmpeg.exe".into(),
                    ffprobe: None,
                    job_root: "not-created".into(),
                }),
                acoustic: None,
                evaluation,
            };
            let native = semantic_provider_identity(&config).unwrap();
            assert_eq!(native, semantic_ctc_provider_identity(model, root).unwrap());
            let old = serde_json::to_vec(&("fixture-service", Some(native.clone()))).unwrap();
            assert_eq!(
                semantic_audio_processing_identity("fixture-service", Some(&native)).unwrap(),
                format!("semantic-audio-v5:{}", content_hash(&old)),
            );
        }
    }
}

#[test]
fn ctc_silero_identity_matches_producer_bytes_and_changes_with_acoustic_selection() {
    use linewise_bootstrap::native_alignment::NativeVadConfig;
    use linewise_core::semantic_audio_identity::semantic_ctc_silero_provider_identity;
    let mut config = NativeCtcConfig {
        model_path: "D:/Apps/Linewise/models/linewise-ctc-ls960-v1/english-ls960.onnx".into(),
        job_root: r"D:\Projects\Linewise-artifacts\validation\three-course-20261026-01\workspace/offline-alignment".into(),
        decode: None,
        acoustic: Some(NativeVadConfig {
            model_path: "D:/Apps/Linewise/models/silero-vad-16k/silero_vad.onnx".into(),
            policy: Default::default(),
        }),
        evaluation: None,
    };
    let acoustic = config.acoustic.as_ref().unwrap();
    let shared = semantic_ctc_silero_provider_identity(
        config.model_path.to_str().unwrap(),
        config.job_root.to_str().unwrap(),
        acoustic.model_path.to_str().unwrap(),
        acoustic.policy,
    )
    .unwrap();
    assert_eq!(semantic_provider_identity(&config).unwrap(), shared);
    assert_eq!(shared, "local-semantic-ctc-silero-v1:25e71688d193691301581f51268e2dcefc3d753dba0973e8d9db2927b159ec05");
    // The correction must authorize the producer's existing frozen identity,
    // rather than silently changing the current task's plan/configuration.
    let mut normalized = config.clone();
    normalized.evaluation = Some(NativeAlignmentEvaluation::SentenceBoundariesV2 {
        policy: Default::default(),
    });
    let original_bytes =
        serde_json::to_vec(&("semantic-complete-ctc-silero-v1", normalized)).unwrap();
    assert_eq!(
        shared,
        format!(
            "local-semantic-ctc-silero-v1:{}",
            content_hash(&original_bytes)
        )
    );
    assert_ne!(
        shared,
        semantic_ctc_provider_identity(
            config.model_path.to_str().unwrap(),
            config.job_root.to_str().unwrap()
        )
        .unwrap()
    );
    config.acoustic.as_mut().unwrap().model_path = "different-silero.onnx".into();
    assert_ne!(semantic_provider_identity(&config).unwrap(), shared);
    config.acoustic.as_mut().unwrap().model_path =
        "D:/Apps/Linewise/models/silero-vad-16k/silero_vad.onnx".into();
    config
        .acoustic
        .as_mut()
        .unwrap()
        .policy
        .preferred_padding_ms += 1;
    assert_ne!(semantic_provider_identity(&config).unwrap(), shared);
}
