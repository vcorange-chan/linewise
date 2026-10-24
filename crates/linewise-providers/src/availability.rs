//! Explicit settings-save checks only. Construction/configuration and normal
//! business calls never invoke this module. One synthetic request, no retry.
use crate::{
    cloud_asr::{cloud_asr_provider, CloudAsrConfig, CloudAsrErrorDetails},
    config::{ChatProfile, Operation, ProviderConfig, SecretResolver},
    realtime_asr::{RealtimeAsrConfig, RealtimeAsrEventKind, RealtimeAsrSession},
    transport::ProviderFailure,
    ProviderError,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

const CHECK_TIMEOUT_MS: u64 = 8_000;
const CHECK_PCM: &[u8] = include_bytes!("../assets/service-check-hello.pcm");
const CHAT_SCOPE: &str = "配置模型的合成JSON对话请求；不评判业务内容质量";
const FILE_SCOPE: &str = "自有合成测试语音的文件识别协议；不评判真实声音识别质量";
const LIVE_SCOPE: &str = "自有合成测试语音的实时协议；不评判麦克风或识别质量";

#[derive(Debug, Clone)]
pub enum AvailabilityTarget {
    Chat(ChatProfile),
    BatchReview(ChatProfile),
    FileSpeech(CloudAsrConfig),
    RealtimeSpeech(RealtimeAsrConfig),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceCheckStatus {
    Available,
    Failed,
    Unverified,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceCheckOutcome {
    pub status: ServiceCheckStatus,
    pub code: String,
    pub message: String,
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

impl ServiceCheckOutcome {
    fn local(status: ServiceCheckStatus, code: &str, message: &str, scope: &str) -> Self {
        Self {
            status,
            code: code.into(),
            message: message.into(),
            scope: scope.into(),
            http_status: None,
            provider_code: None,
            request_id: None,
        }
    }
    fn failed(code: &str, message: &str, scope: &str) -> Self {
        Self::local(ServiceCheckStatus::Failed, code, message, scope)
    }
    fn unverified(code: &str, message: &str, scope: &str) -> Self {
        Self::local(ServiceCheckStatus::Unverified, code, message, scope)
    }
    fn available(message: &str, scope: &str) -> Self {
        Self::local(
            ServiceCheckStatus::Available,
            "service_check.available",
            message,
            scope,
        )
    }
}

/// Must be explicitly requested by the settings-save action. The asynchronous
/// caller stays free while the blocking transport lives on an owned thread.
/// The thread is joined before an outcome is returned, including failures.
pub async fn check(
    target: AvailabilityTarget,
    secrets: Arc<dyn SecretResolver>,
) -> ServiceCheckOutcome {
    let (send, receive) = futures_channel::oneshot::channel();
    let worker = thread::Builder::new()
        .name("linewise-service-check".into())
        .spawn(move || {
            let outcome = match target {
                AvailabilityTarget::Chat(profile) => {
                    check_chat(profile, Operation::Translate, secrets)
                }
                AvailabilityTarget::BatchReview(profile) => {
                    check_chat(profile, Operation::ReviewBatch, secrets)
                }
                AvailabilityTarget::FileSpeech(config) => check_file(config, secrets),
                AvailabilityTarget::RealtimeSpeech(config) => check_live(config, secrets),
            };
            let _ = send.send(outcome);
        });
    let Ok(worker) = worker else {
        return ServiceCheckOutcome::failed(
            "service_check.worker_unavailable",
            "无法启动服务检查。",
            "",
        );
    };
    let mut worker = CheckWorker(Some(worker));
    let outcome = receive.await;
    if worker.0.take().expect("owned check worker").join().is_err() {
        return ServiceCheckOutcome::failed(
            "service_check.worker_failed",
            "服务检查未正常结束。",
            "",
        );
    }
    outcome.unwrap_or_else(|_| {
        ServiceCheckOutcome::failed("service_check.worker_failed", "服务检查未返回结果。", "")
    })
}

// Dropping an in-flight explicit check cannot detach its network worker. Its
// bounded transport finishes and its live session Drop also cancels and joins.
struct CheckWorker(Option<thread::JoinHandle<()>>);
impl Drop for CheckWorker {
    fn drop(&mut self) {
        if let Some(worker) = self.0.take() {
            let _ = worker.join();
        }
    }
}

fn check_chat(
    mut profile: ChatProfile,
    operation: Operation,
    secrets: Arc<dyn SecretResolver>,
) -> ServiceCheckOutcome {
    let validation = ProviderConfig {
        profiles: vec![profile.clone()],
        ..Default::default()
    }
    .validate()
    .and_then(|()| crate::http::validate_endpoint(&profile.endpoint));
    if validation.is_err() {
        return ServiceCheckOutcome::failed(
            "settings.invalid_profile",
            "文字服务配置格式不正确。",
            CHAT_SCOPE,
        );
    }
    profile.timeout_ms = profile.timeout_ms.min(CHECK_TIMEOUT_MS);
    let secret = match secrets.resolve(&profile.credential_ref) {
        Ok(secret) => secret,
        Err(_) => {
            return ServiceCheckOutcome::failed(
                "settings.invalid_credential",
                "无法读取当前文字服务密钥。",
                CHAT_SCOPE,
            )
        }
    };
    let payload = crate::http::chat_payload(
        &profile,
        operation,
        "Return one JSON object only: {\"ok\":true}.",
        "Settings connection check. Return JSON.",
    );
    let raw = match crate::http::send_scheduled(
        &profile,
        profile.max_concurrency.unwrap_or(4),
        secret,
        &payload,
        &uuid::Uuid::new_v4().to_string(),
        &std::sync::atomic::AtomicBool::new(false),
    ) {
        Ok(raw) => raw,
        Err(failure) => return from_provider_failure(failure, CHAT_SCOPE),
    };
    let content = crate::http::decode_chat_response(&raw)
        .ok()
        .and_then(|content| serde_json::from_slice::<Value>(&content).ok());
    if content.is_some_and(|value| value.is_object()) {
        ServiceCheckOutcome::available("配置模型已返回有效JSON对话响应。", CHAT_SCOPE)
    } else {
        ServiceCheckOutcome::failed(
            "service_check.invalid_chat_response",
            "服务已返回消息，但不符合当前JSON对话协议。",
            CHAT_SCOPE,
        )
    }
}

fn check_file(mut config: CloudAsrConfig, secrets: Arc<dyn SecretResolver>) -> ServiceCheckOutcome {
    config.timeout_ms = config.timeout_ms.min(CHECK_TIMEOUT_MS);
    let provider = match cloud_asr_provider(config.clone(), secrets.clone()) {
        Ok(provider) => provider,
        Err(_) => {
            return ServiceCheckOutcome::failed(
                "settings.invalid_profile",
                "文件识别配置格式不正确。",
                FILE_SCOPE,
            )
        }
    };
    let secret = match secrets.resolve(&config.credential_ref) {
        Ok(secret) => secret,
        Err(_) => {
            return ServiceCheckOutcome::failed(
                "settings.invalid_credential",
                "无法读取当前文件识别密钥。",
                FILE_SCOPE,
            )
        }
    };
    let wave = match SyntheticWave::create() {
        Ok(wave) => wave,
        Err(_) => {
            return ServiceCheckOutcome::failed(
                "service_check.local_audio_unavailable",
                "无法创建自有合成测试音频。",
                FILE_SCOPE,
            )
        }
    };
    let request = json!({
        "operation":"transcribe_audio", "audio_path":wave.path,
        "source_hash":wave.hash, "language":"en",
    })
    .to_string()
    .into_bytes();
    let raw = match crate::cloud_asr::send_check_blocking(
        config,
        secret,
        &request,
        &uuid::Uuid::new_v4().to_string(),
    ) {
        Ok(raw) => raw,
        Err(failure) => return from_provider_failure(failure, FILE_SCOPE),
    };
    match provider.decode_response_for(&request, &raw) {
        Ok(_) => ServiceCheckOutcome::available(
            "服务已接收合成文件并返回有效识别响应；未检验识别质量。",
            FILE_SCOPE,
        ),
        Err(code) if code == "asr.empty_response" => ServiceCheckOutcome::unverified(
            "service_check.no_speech",
            "服务已响应，但合成测试语音未产生可检验的识别文字；不代表密钥错误。",
            FILE_SCOPE,
        ),
        Err(code) => match serde_json::from_str::<CloudAsrErrorDetails>(&code) {
            Ok(details) => from_details(details, FILE_SCOPE),
            Err(_) => ServiceCheckOutcome::failed(
                "service_check.invalid_speech_response",
                "服务已返回消息，但文件识别响应不符合当前协议。",
                FILE_SCOPE,
            ),
        },
    }
}

fn check_live(config: RealtimeAsrConfig, secrets: Arc<dyn SecretResolver>) -> ServiceCheckOutcome {
    let session = match RealtimeAsrSession::connect(config, secrets) {
        Ok(session) => session,
        Err(_) => {
            return ServiceCheckOutcome::failed(
                "settings.invalid_profile",
                "实时听写配置格式不正确。",
                LIVE_SCOPE,
            )
        }
    };
    // The same owned TTS control asset as file checks, never user/microphone data.
    let _input = CHECK_PCM
        .chunks(8_000)
        .try_for_each(|chunk| session.append_pcm(chunk.to_vec()))
        .and_then(|()| session.finish_input());
    let deadline = Instant::now() + Duration::from_millis(CHECK_TIMEOUT_MS);
    let mut outcome = loop {
        let events = session.drain_events().unwrap_or_default();
        let terminal = events.into_iter().find_map(|event| match event.event {
            RealtimeAsrEventKind::Completed { .. } => Some(ServiceCheckOutcome::available(
                "服务已接收合成音频并返回最终响应；未检验麦克风或识别质量。",
                LIVE_SCOPE,
            )),
            RealtimeAsrEventKind::Failed {
                code,
                message,
                http_status,
                request_id,
                ..
            } => {
                let status = if matches!(
                    code.as_str(),
                    "insufficient_audio_activity"
                        | "no_speech"
                        | "asr.empty_audio"
                        | "asr.no_transcript"
                ) {
                    ServiceCheckStatus::Unverified
                } else {
                    ServiceCheckStatus::Failed
                };
                Some(ServiceCheckOutcome {
                    status,
                    provider_code: (!code.starts_with("asr.")).then(|| code.clone()),
                    code,
                    message,
                    scope: LIVE_SCOPE.into(),
                    http_status,
                    request_id,
                })
            }
            _ => None,
        });
        if let Some(outcome) = terminal {
            break outcome;
        }
        if Instant::now() >= deadline {
            break ServiceCheckOutcome::unverified(
                "service_check.no_final_response",
                "检查期限内未收到最终识别响应；仅连接成功不能证明服务可用，未重试。",
                LIVE_SCOPE,
            );
        }
        thread::sleep(Duration::from_millis(20));
    };
    let cancelled = session.cancel();
    let joined = session.wait_closed();
    if cancelled.is_err() || joined.is_err() {
        outcome = ServiceCheckOutcome::failed(
            "service_check.shutdown_failed",
            "服务检查连接尚未正常收尾。",
            LIVE_SCOPE,
        );
    }
    outcome
}

fn from_details(details: CloudAsrErrorDetails, scope: &str) -> ServiceCheckOutcome {
    ServiceCheckOutcome {
        status: ServiceCheckStatus::Failed,
        code: "service_check.provider_rejected".into(),
        message: details.message,
        scope: scope.into(),
        http_status: details.http_status,
        provider_code: details.vendor_code,
        request_id: details.request_id,
    }
}

fn from_provider_failure(failure: ProviderFailure, scope: &str) -> ServiceCheckOutcome {
    match failure.error {
        ProviderError::Ambiguous { .. } => {
            let mut outcome = ServiceCheckOutcome::unverified(
                "service_check.result_unknown",
                "服务未返回完整响应，检查结果未知；未重试。",
                scope,
            );
            if let Some(details) = failure.details {
                outcome.message = details.message;
                outcome.http_status = details.http_status;
                outcome.provider_code = details.vendor_code;
                outcome.request_id = details.request_id;
            }
            outcome
        }
        error => {
            if let Some(details) = failure.details {
                return from_details(*details, scope);
            }
            match error {
                ProviderError::NotSent { .. } => ServiceCheckOutcome::failed(
                    "service_check.not_sent",
                    "无法连接或发送检查请求，请检查地址与网络。",
                    scope,
                ),
                _ => ServiceCheckOutcome::failed(
                    "service_check.provider_failed",
                    "服务未完成检查请求。",
                    scope,
                ),
            }
        }
    }
}

struct SyntheticWave {
    directory: PathBuf,
    path: PathBuf,
    hash: String,
}
impl SyntheticWave {
    fn create() -> std::io::Result<Self> {
        let directory =
            std::env::temp_dir().join(format!("omp-service-check-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&directory)?;
        let path = directory.join("synthetic-check-speech.wav");
        let mut wave = b"RIFF".to_vec();
        wave.extend_from_slice(&(CHECK_PCM.len() as u32 + 36).to_le_bytes());
        wave.extend_from_slice(b"WAVEfmt ");
        wave.extend_from_slice(&16u32.to_le_bytes());
        wave.extend_from_slice(&1u16.to_le_bytes());
        wave.extend_from_slice(&1u16.to_le_bytes());
        wave.extend_from_slice(&16_000u32.to_le_bytes());
        wave.extend_from_slice(&32_000u32.to_le_bytes());
        wave.extend_from_slice(&2u16.to_le_bytes());
        wave.extend_from_slice(&16u16.to_le_bytes());
        wave.extend_from_slice(b"data");
        wave.extend_from_slice(&(CHECK_PCM.len() as u32).to_le_bytes());
        wave.extend_from_slice(CHECK_PCM);
        let value = Self {
            directory,
            path,
            hash: format!("{:x}", Sha256::digest(&wave)),
        };
        fs::write(&value.path, wave)?;
        Ok(value)
    }
}
impl Drop for SyntheticWave {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_dir(&self.directory);
    }
}
