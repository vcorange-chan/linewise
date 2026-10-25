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
