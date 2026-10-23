use async_trait::async_trait;
use linewise_app::{
    text_import::{ProcessTextRequest, TextAlignmentResponse, TextAlignmentStatus},
    App,
};
use linewise_core::{
    cachekey::content_hash, execution::ReadingReason, Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
struct Response {
    calls: AtomicUsize,
    bytes: Vec<u8>,
}
#[async_trait]
impl RawProvider for Response {
    fn identity(&self) -> &str {
        "text-contract"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.bytes.clone())
    }
}
fn response(value: serde_json::Value) -> Arc<Response> {
    Arc::new(Response {
        calls: AtomicUsize::new(0),
        bytes: serde_json::to_vec(&value).unwrap(),
    })
}
fn request(text: &str) -> ProcessTextRequest {
    ProcessTextRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000000071".into(),
        source: text.as_bytes().to_vec(),
        language: "en".into(),
        audio_path: Some("private.wav".into()),
        audio_hash: Some(content_hash(b"audio")),
        audio_duration_ms: Some(1500),
    }
}
fn aligned() -> serde_json::Value {
    let subtitle = Subtitle {
        lang: "en".into(),
        cues: vec![
            SubtitleCue {
                id: 0,
                start_ms: 100,
                end_ms: 500,
                end_estimated: false,
                text: "Hello.".into(),
                words: vec![WordSpan {
                    start_ms: 100,
                    end_ms: 500,
                    text: "Hello".into(),
                    confidence: Some(0.9),
                }],
            },
            SubtitleCue {
                id: 1,
                start_ms: 600,
                end_ms: 1000,
                end_estimated: false,
                text: " World.".into(),
                words: vec![WordSpan {
                    start_ms: 600,
                    end_ms: 1000,
                    text: "World".into(),
                    confidence: Some(0.9),
                }],
            },
        ],
    };
    serde_json::to_value(TextAlignmentResponse {
        acoustic_boundaries: None,
        status: TextAlignmentStatus::Aligned,
        subtitle: Some(subtitle),
        reason: None,
    })
    .unwrap()
}
#[test]
fn no_audio_and_android_without_alignment_save_actual_reading_drafts_without_model_calls() {
    for audio in [false, true] {
        let stores = SqliteStores::memory().unwrap();
        let materials = stores.materials.clone();
        let provider = response(serde_json::json!({}));
        let mut app = App::new(stores, provider.clone());
        let source = "  中文原稿🙂。\nKeep exact spaces.  ";
        let mut input = request(source);
        if !audio {
            input.audio_path = None;
            input.audio_hash = None;
            input.audio_duration_ms = None;
        }
        let result = futures::executor::block_on(app.process_text(input, None, 100)).unwrap();
        let reading = materials.get_reading(&result.material_id).unwrap().unwrap();
        assert_eq!(reading.raw_text, source);
        assert_eq!(reading.sentences.concat(), source);
        assert_eq!(
            reading.reason,
            if audio {
                ReadingReason::AlignmentUnavailable
            } else {
                ReadingReason::MissingAudio
            }
        );
        assert!(app.material(&result.material_id).unwrap().is_none());
        assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    }
}
#[test]
fn rewritten_semantic_slices_and_unavailable_or_forged_alignment_become_reading_drafts() {
    let cases = [
        (
            serde_json::json!({"sentences":["rewritten"]}),
            aligned(),
            ReadingReason::SegmentationFailed,
        ),
        (
            serde_json::json!({"sentences":["Hello."," World."]}),
            serde_json::json!({"status":"unsupported","subtitle":null,"reason":"android_runtime_not_installed"}),
            ReadingReason::AlignmentUnavailable,
        ),
        (
            serde_json::json!({"sentences":["Hello."," World."]}),
            {
                let mut value = aligned();
                value["subtitle"]["cues"][0]["text"] = "ASR replacement".into();
                value
            },
            ReadingReason::AlignmentFailed,
        ),
    ];
    for (semantic, alignment, reason) in cases {
        let stores = SqliteStores::memory().unwrap();
        let materials = stores.materials.clone();
        let provider = response(semantic);
        let aligner = response(alignment);
        let mut app = App::new(stores, provider);
        let result = futures::executor::block_on(app.process_text(
            request("Hello. World."),
            Some(aligner.clone()),
            100,
        ))
        .unwrap();
        let reading = materials.get_reading(&result.material_id).unwrap().unwrap();
        assert_eq!(reading.raw_text, "Hello. World.");
        assert_eq!(reading.reason, reason);
        assert!(app.material(&result.material_id).unwrap().is_none());
        if reason == ReadingReason::SegmentationFailed {
            assert_eq!(aligner.calls.load(Ordering::SeqCst), 0);
        }
    }
}
#[test]
fn aligned_text_uses_common_store_and_never_groups_the_confirmed_sentences_twice() {
    let stores = SqliteStores::memory().unwrap();
    let provider = response(serde_json::json!({"sentences":["Hello."," World."]}));
    let aligner = response(aligned());
    let mut app = App::new(stores, provider.clone());
    let input = request("Hello. World.");
    let result =
        futures::executor::block_on(app.process_text(input.clone(), Some(aligner.clone()), 100))
            .unwrap();
    let material = app.material(&result.material_id).unwrap().unwrap();
    assert_eq!(
        material
            .raw
            .cues
            .iter()
            .map(|c| c.text.as_str())
            .collect::<String>(),
        "Hello. World."
    );
    assert_eq!(material.sentences.len(), 2);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    assert_eq!(aligner.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        futures::executor::block_on(app.process_text(input, Some(aligner.clone()), 101)).unwrap(),
        result
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    assert_eq!(aligner.calls.load(Ordering::SeqCst), 1);
}

struct AlignmentTransportFailure(bool);
#[async_trait]
impl RawProvider for AlignmentTransportFailure {
    fn identity(&self) -> &str {
        "declared-native-transport-failure-v1"
    }
    fn capability(&self) -> linewise_providers::transport::DispatchCapability {
        linewise_providers::transport::DispatchCapability::LocalReadOnly
    }
    async fn send(&self, task: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        if self.0 {
            Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            })
        } else {
            Err(ProviderError::NotSent {
                cause: linewise_providers::NotSentCause::InvalidInput {
                    detail: "controlled native storage unavailable".into(),
                },
            })
        }
    }
}
#[test]
fn native_alignment_transport_errors_never_publish_reading_while_legacy_policy_is_unchanged() {
    use linewise_app::text_import::AlignmentFailurePolicy;
    for ambiguous in [false, true] {
        for strict in [false, true] {
            let stores = SqliteStores::memory().unwrap();
            let materials = stores.materials.clone();
            let mut app = App::new(
                stores,
                response(serde_json::json!({"sentences":["Hello."]})),
            );
            let req = request("Hello.");
            let outcome = futures::executor::block_on(app.process_text_with_alignment_policy(
                req.clone(),
                Some(Arc::new(AlignmentTransportFailure(ambiguous))),
                100,
                if strict {
                    AlignmentFailurePolicy::PreserveNativeFailure
                } else {
                    AlignmentFailurePolicy::ReadingFallback
                },
                |_, _| Ok(()),
            ));
            if strict {
                assert!(outcome.is_err());
                assert!(materials
                    .get_reading(&content_hash(&req.source))
                    .unwrap()
                    .is_none());
            } else {
                let result = outcome.unwrap();
                assert!(app.course(&result.material_id).unwrap().reading_only);
            }
        }
    }
}

#[test]
fn legacy_text_fingerprint_and_completion_bytes_are_frozen() {
    let stores = SqliteStores::memory().unwrap();
    let idempotency = stores.idempotency.clone();
    let provider = response(serde_json::json!({"sentences":["Hello."," World."]}));
    let aligner = response(aligned());
    let mut app = App::new(stores, provider.clone());
    let input = request("Hello. World.");
    let source_hash = content_hash(&input.source);
    let audio_hash = input.audio_hash.as_ref().unwrap();
    let identity=format!("{{\"version\":1,\"source_hash\":\"{source_hash}\",\"language\":\"en\",\"audio_hash\":\"{audio_hash}\",\"audio_duration_ms\":1500,\"audio_present\":true,\"segment_provider\":\"text-contract\",\"alignment_provider\":\"text-contract\"}}");
    let fingerprint = content_hash(identity.as_bytes());
    let result =
        futures::executor::block_on(app.process_text(input.clone(), Some(aligner), 100)).unwrap();
    assert_eq!(
        app.material(&result.material_id)
            .unwrap()
            .unwrap()
            .processing_fingerprint,
        fingerprint
    );
    let replay = idempotency
        .begin_processing(
            &input.idempotency_key,
            &fingerprint,
            "text-contract",
            None,
            101,
        )
        .unwrap();
    let expected =
        format!("{{\"material_id\":\"{source_hash}\",\"sentence_count\":2}}").into_bytes();
    assert_eq!(replay, linewise_core::ports::IdemBegin::Replayed(expected));
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
}
