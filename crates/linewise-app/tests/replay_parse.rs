use async_trait::async_trait;
use linewise_app::{contract::SentenceGrouping, executor};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Recorded(AtomicUsize);
#[async_trait]
impl RawProvider for Recorded {
    fn identity(&self) -> &str {
        "malformed-fixture"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(br#"{"groups":"unexpected protocol shape"}"#.to_vec())
    }
}

#[test]
fn parser_failure_keeps_original_response_for_offline_reinterpretation_without_resend() {
    futures::executor::block_on(async {
        let stores = SqliteStores::memory().unwrap();
        let provider = Recorded(AtomicUsize::new(0));
        let first: Result<SentenceGrouping, _> =
            executor::execute(stores.checkpoints.as_ref(), &provider, "t", b"req").await;
        assert!(first.is_err());
        assert_eq!(
            stores.checkpoints.raw_response("t").unwrap().unwrap(),
            br#"{"groups":"unexpected protocol shape"}"#
        );
        assert_eq!(stores.checkpoints.trace("t").unwrap().len(), 3); // intent, sent, raw persisted
        let second: Result<SentenceGrouping, _> =
            executor::execute(stores.checkpoints.as_ref(), &provider, "t", b"req").await;
        assert!(second.is_err());
        // 修解析规则/诊断原件不需要再次付费。这里仅重解释 JSON，不宣称分组合法。
        let inspected: serde_json::Value =
            executor::execute(stores.checkpoints.as_ref(), &provider, "t", b"req")
                .await
                .unwrap();
        assert_eq!(inspected["groups"], "unexpected protocol shape");
        assert_eq!(provider.0.load(Ordering::SeqCst), 1);
    });
}
