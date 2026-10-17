use async_trait::async_trait;
use linewise_app::{contract::ProcessSubtitleRequest, text_import::ProcessTextRequest, App};
use linewise_core::{execution::ReadingReason, segmentation::SplitFidelity, SubtitleFormat};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

struct ExactSlices(AtomicUsize);
#[async_trait]
impl RawProvider for ExactSlices {
    fn identity(&self) -> &str {
        "bounded-import-semantic-fixture"
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        assert!(bytes.len() <= 32 * 1024);
        let request: Value = serde_json::from_slice(bytes).unwrap();
        Ok(if request["mode"] == "grouping_seam" {
            serde_json::to_vec(&json!({"decision":"keep"})).unwrap()
        } else {
            let sentences = request["text"]
                .as_str()
                .unwrap()
                .split_inclusive("\r\n\r\n")
                .collect::<Vec<_>>();
            serde_json::to_vec(&json!({"sentences":sentences})).unwrap()
        })
    }
}
struct UnsupportedAlignment(AtomicUsize);
#[async_trait]
impl RawProvider for UnsupportedAlignment {
    fn identity(&self) -> &str {
        "bounded-import-unsupported-alignment-fixture"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(
            br#"{"status":"unsupported","subtitle":null,"reason":"explicit-test-fixture"}"#
                .to_vec(),
        )
    }
}
fn text_request(body: &str) -> ProcessTextRequest {
    ProcessTextRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000000098".into(),
        source: body.as_bytes().to_vec(),
        language: "en".into(),
        audio_path: Some("test-only-pcm.wav".into()),
        audio_hash: Some("a".repeat(64)),
        audio_duration_ms: Some(120_000),
    }
}

#[test]
fn actual_app_text_entry_stores_all_bounded_slices_as_an_exact_reading_draft() {
    futures::executor::block_on(async {
        let stores = SqliteStores::memory().unwrap();
        let materials = stores.materials.clone();
        let semantic = Arc::new(ExactSlices(AtomicUsize::new(0)));
        let alignment = Arc::new(UnsupportedAlignment(AtomicUsize::new(0)));
        let mut app = App::new(stores, semantic.clone());
        let body = "  Keep 原文🙂👨‍👩‍👧‍👦e\u{301}.\r\n\r\n".repeat(800);
        let input = text_request(&body);
        let result = app
            .process_text(input.clone(), Some(alignment.clone()), 100)
            .await
            .unwrap();
        assert!(semantic.0.load(Ordering::SeqCst) > 1);
        assert_eq!(alignment.0.load(Ordering::SeqCst), 1);
        let calls = semantic.0.load(Ordering::SeqCst);
        let reading = materials.get_reading(&result.material_id).unwrap().unwrap();
        assert_eq!(reading.raw_text, body);
        assert_eq!(reading.sentences.concat(), body);
        assert_eq!(reading.reason, ReadingReason::AlignmentUnavailable);
        assert!(app
            .course(&result.material_id)
            .unwrap()
            .sentences
            .iter()
            .all(|s| s.start_ms.is_none() && s.end_ms.is_none()));
        assert_eq!(
            app.process_text(input, Some(alignment.clone()), 101)
                .await
                .unwrap(),
            result
        );
        assert_eq!(semantic.0.load(Ordering::SeqCst), calls);
        assert_eq!(alignment.0.load(Ordering::SeqCst), 1);
    });
}

#[test]
fn unbounded_single_grapheme_becomes_reading_without_dispatch_or_normalization() {
    futures::executor::block_on(async {
        let stores = SqliteStores::memory().unwrap();
        let materials = stores.materials.clone();
        let semantic = Arc::new(ExactSlices(AtomicUsize::new(0)));
        let alignment = Arc::new(UnsupportedAlignment(AtomicUsize::new(0)));
        let mut app = App::new(stores, semantic.clone());
        let body = format!("a{}", "\u{301}".repeat(5000));
        let result = app
            .process_text(text_request(&body), Some(alignment.clone()), 100)
            .await
            .unwrap();
        let reading = materials.get_reading(&result.material_id).unwrap().unwrap();
        assert_eq!(reading.raw_text, body);
        assert_eq!(reading.sentences.concat(), body);
        assert_eq!(reading.reason, ReadingReason::SegmentationFailed);
        assert_eq!(semantic.0.load(Ordering::SeqCst), 0);
        assert_eq!(alignment.0.load(Ordering::SeqCst), 0);
    });
}

#[test]
fn giant_single_subtitle_cue_preserves_text_and_explicitly_degrades_without_made_up_word_times() {
    futures::executor::block_on(async {
        let semantic = Arc::new(ExactSlices(AtomicUsize::new(0)));
        let mut app = App::new(SqliteStores::memory().unwrap(), semantic.clone());
        let body = "👨‍👩‍👧‍👦e\u{301}".repeat(2000);
        let result = app
            .process_subtitle(
                ProcessSubtitleRequest {
                    idempotency_key: "019a0000-0000-7000-8000-000000000097".into(),
                    source: format!("1\n00:00:00,000 --> 00:00:01,000\n{body}\n").into_bytes(),
                    format: SubtitleFormat::Srt,
                    language: "en".into(),
                    media_duration_ms: None,
                },
                100,
            )
            .await
            .unwrap();
        let material = app.material(&result.material_id).unwrap().unwrap();
        assert_eq!(material.raw.cues[0].text, body);
        assert_eq!(material.sentences.len(), 1);
        assert_eq!(material.sentences[0].raw_text, body);
        assert_eq!(material.sentences[0].fidelity, SplitFidelity::Degraded);
        assert!(material.sentences[0].words.is_empty());
        assert_eq!(semantic.0.load(Ordering::SeqCst), 0);
    });
}
