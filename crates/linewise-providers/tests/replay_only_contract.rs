#![cfg(feature = "http")]
use linewise_providers::{
    config::{EnvSecrets, ProviderConfig},
    http::HttpRegistry,
    transport::RawProvider,
};
use std::sync::Arc;
#[test]
fn replay_only_rejects_before_parsing_credentials_or_network() {
    if std::env::var_os("LINEWISE_REPLAY_GUARD_CHILD").is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "replay_only_rejects_before_parsing_credentials_or_network",
            ])
            .env("LINEWISE_REPLAY_GUARD_CHILD", "1")
            .env("LINEWISE_TEXT_REPLAY_ONLY", "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let provider = HttpRegistry::new(ProviderConfig::default(), Arc::new(EnvSecrets)).unwrap();
    let failure =
        futures::executor::block_on(provider.send("", b"not even a request")).unwrap_err();
    assert!(format!("{failure:?}").contains("provider.saved_result_required_no_network"));
}
