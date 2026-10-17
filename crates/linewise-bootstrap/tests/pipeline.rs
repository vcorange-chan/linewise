use async_trait::async_trait;
use linewise_app::contract::{Event, ProcessSubtitleRequest};
use linewise_bootstrap::{assemble, WiringSpec};
use linewise_core::SubtitleFormat;
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

struct CountingProvider(AtomicUsize);
#[async_trait]
impl RawProvider for CountingProvider {
    fn identity(&self) -> &str {
        "test-model-v1"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(br#"{"groups":[[0]]}"#.to_vec())
    }
}
fn request(key: &str) -> ProcessSubtitleRequest {
    ProcessSubtitleRequest { idempotency_key: key.into(),
        source: b"1\n00:00:00,000 --> 00:00:02,000\nlong sentence\n\n2\n00:00:00,500 --> 00:00:01,500\ndifferent text".to_vec(),
        format: SubtitleFormat::Srt, language: "en".into(), media_duration_ms: None }
}

#[test]
fn assembled_business_path_has_no_startup_requests_and_deduplicates_both_identities() {
    futures::executor::block_on(async {
        let provider = Arc::new(CountingProvider(AtomicUsize::new(0)));
        let mut app = assemble(WiringSpec {
            stores: SqliteStores::memory().unwrap(),
            provider: provider.clone(),
        });
        assert_eq!(provider.0.load(Ordering::SeqCst), 0);
        assert!(app.events_since(0).is_empty());
        let req = request("019a0000-0000-7000-8000-000000000001");
        let result = app.process_subtitle(req.clone(), 100).await.unwrap();
        assert_eq!(provider.0.load(Ordering::SeqCst), 1);
        assert_eq!(result.sentence_count, 1);
        assert_eq!(app.events_since(0)[0].event, Event::ImportStarted);
        let material = app.material(&result.material_id).unwrap().unwrap();
        assert_eq!(material.raw.cues.len(), 2);
        assert_eq!(
            material.linear.cues[0].text,
            "long sentence\ndifferent text"
        );
        assert_eq!(
            material.sentences[0].raw_text,
            "long sentence\ndifferent text"
        );
        let events = app.events_since(0);
        assert_eq!(
            app.process_subtitle(req.clone(), 101).await.unwrap(),
            result
        );
        assert_eq!(app.events_since(0), events); // replay emits no duplicate business events
        let mut different_uuid = req.clone();
        different_uuid.idempotency_key = "019a0000-0000-7000-8000-000000000002".into();
        assert_eq!(
            app.process_subtitle(different_uuid, 102).await.unwrap(),
            result
        );
        assert_eq!(provider.0.load(Ordering::SeqCst), 1); // business content dedup separate from UUID
        let mut conflict = req;
        conflict.source.push(b'!');
        assert!(app.process_subtitle(conflict, 103).await.is_err());
        assert_eq!(provider.0.load(Ordering::SeqCst), 1);
    });
}

#[test]
fn first_call_cannot_use_content_hash_as_request_uuid() {
    let provider = Arc::new(CountingProvider(AtomicUsize::new(0)));
    let mut app = assemble(WiringSpec {
        stores: SqliteStores::memory().unwrap(),
        provider: provider.clone(),
    });
    assert!(
        futures::executor::block_on(app.process_subtitle(request(&"a".repeat(64)), 0)).is_err()
    );
    assert_eq!(provider.0.load(Ordering::SeqCst), 0);
}
