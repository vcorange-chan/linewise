//! Q9：两端入口共用装配路径，具体实现只由 feature 工厂构造。
#![forbid(unsafe_code)]
#[cfg(feature = "factory-media")]
pub mod alignment;
#[cfg(feature = "factory-media")]
pub mod alignment_audition;
#[cfg(feature = "factory-media")]
pub mod alignment_course;
#[cfg(feature = "factory-media")]
pub mod asr_chunk_stage;
#[cfg(feature = "factory-media")]
pub mod asr_chunks;
#[cfg(feature = "factory-media")]
pub mod chunked_asr_provider;
#[cfg(feature = "factory-media")]
mod course_batch_pipeline;
#[cfg(feature = "factory-media")]
pub mod course_deletion;
#[cfg(feature = "factory-media")]
pub mod environment;
#[cfg(feature = "factory-media")]
pub mod file_commands;
#[cfg(feature = "factory-media")]
mod file_lock;
#[cfg(feature = "factory-media")]
pub mod local_transcript;
#[cfg(feature = "factory-media")]
pub mod media;
#[cfg(feature = "factory-media")]
pub mod model_provisioning;
#[cfg(feature = "factory-media")]
pub mod native_alignment;
#[cfg(feature = "factory-media")]
pub mod native_alignment_report;
#[cfg(feature = "factory-media")]
pub mod native_audio;
#[cfg(feature = "factory-media")]
pub mod native_semantic_audio;
#[cfg(feature = "factory-media")]
mod native_sentence_boundary_report;
#[cfg(feature = "factory-media")]
pub mod native_stage;
#[cfg(feature = "factory-media")]
pub mod processing_api;
#[cfg(feature = "factory-media")]
pub mod processing_queue;
#[cfg(feature = "factory-media")]
pub mod processing_runtime;
#[cfg(feature = "factory-http")]
pub mod service_check;
#[cfg(feature = "factory-media")]
pub mod speech;
#[cfg(feature = "factory-http")]
pub mod speech_services;
#[cfg(all(feature = "factory-http", feature = "factory-media"))]
mod speech_sessions;
#[cfg(feature = "factory-media")]
pub mod subtitle_media;
#[cfg(feature = "factory-media")]
pub mod task_cleanup;
#[cfg(feature = "factory-media")]
pub mod task_deletion;
#[cfg(all(windows, feature = "factory-media"))]
pub mod windows_chunk_factory;
#[cfg(all(windows, feature = "factory-media"))]
pub mod windows_chunk_session;
#[cfg(all(windows, feature = "factory-native-ctc"))]
pub mod windows_ctc_platform;
#[cfg(all(windows, feature = "factory-media"))]
pub mod windows_installation;
use linewise_app::App;
use linewise_core::ports::StoreBundle;
use linewise_providers::transport::RawProvider;
use std::sync::Arc;

pub struct WiringSpec {
    pub stores: StoreBundle,
    pub provider: Arc<dyn RawProvider>,
}
pub fn assemble(spec: WiringSpec) -> App {
    App::new(spec.stores, spec.provider)
}

#[cfg(feature = "factory-http")]
pub fn http_provider(
    config: linewise_providers::config::ProviderConfig,
    secrets: Arc<dyn linewise_providers::config::SecretResolver>,
) -> Result<Arc<dyn RawProvider>, String> {
    Ok(Arc::new(linewise_providers::http::HttpRegistry::new(
        config, secrets,
    )?))
}

#[cfg(feature = "factory-sqlite")]
pub mod defaults {
    use super::*;
    pub fn sqlite(
        path: impl AsRef<std::path::Path>,
        provider: Arc<dyn RawProvider>,
    ) -> Result<WiringSpec, linewise_core::ports::StorageError> {
        Ok(WiringSpec {
            stores: linewise_storage::SqliteStores::open(path)?,
            provider,
        })
    }
}
