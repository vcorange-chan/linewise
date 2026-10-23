//! Pure request-identity regressions; no provider, model, IO or SDK is invoked.
use linewise_app::{audio_import::LocalAsrRequest, local_request_identity_candidates};
use linewise_core::cachekey::content_hash;

fn bytes(path: &str, source: &str) -> Vec<u8> {
    serde_json::to_vec(&LocalAsrRequest {
        operation: "transcribe_audio".into(),
        audio_path: path.into(),
        source_hash: source.into(),
        language: "en".into(),
    })
    .unwrap()
}
#[test]
fn exact_legacy_bytes_and_canonical_logical_bytes_keep_original_hashes() {
    let source = content_hash(b"immutable PCM");
    let request = bytes("D:/old/audio.wav", &source);
    let candidates =
        local_request_identity_candidates("native-whisper-model-v1", &request).unwrap();
    let expected_legacy =
        content_hash(format!("native-whisper-model-v1:{}", content_hash(&request)).as_bytes());
    let logical = format!(
        "{{\"audio_path\":\"linewise-local-v1:sha256:{source}\",\"language\":\"en\",\"operation\":\"transcribe_audio\",\"source_hash\":\"{source}\"}}"
    );
    assert_eq!(
        candidates,
        vec![
            (expected_legacy, content_hash(&request)),
            (
                content_hash(
                    format!(
                        "native-whisper-model-v1:{}",
                        content_hash(logical.as_bytes())
                    )
                    .as_bytes()
                ),
                content_hash(logical.as_bytes())
            ),
        ]
    );
    assert_eq!(request, bytes("D:/old/audio.wav", &source));
}
#[test]
fn relocated_pcm_changes_only_historical_candidate_while_provider_or_input_changes_both() {
    let source = content_hash(b"PCM");
    let first = bytes("D:/old/audio.wav", &source);
    let moved = bytes("D:/new/audio.wav", &source);
    let a = local_request_identity_candidates("native-v1", &first).unwrap();
    let b = local_request_identity_candidates("native-v1", &moved).unwrap();
    assert_ne!(a[0], b[0]);
    assert_eq!(a[1], b[1]);
    let c = local_request_identity_candidates("native-v2", &first).unwrap();
    assert_ne!(a[0].0, c[0].0);
    assert_ne!(a[1].0, c[1].0);
    let d = local_request_identity_candidates(
        "native-v1",
        &bytes("D:/old/audio.wav", &content_hash(b"changed PCM")),
    )
    .unwrap();
    assert_ne!(a[0], d[0]);
    assert_ne!(a[1], d[1]);
}
#[test]
fn malformed_local_input_never_produces_a_reuse_identity() {
    for input in [
        b"{}".as_slice(),
        br#"{"operation":"translate","audio_path":"a","source_hash":"abc"}"#.as_slice(),
    ] {
        assert!(local_request_identity_candidates("native-v1", input).is_err());
    }
}
