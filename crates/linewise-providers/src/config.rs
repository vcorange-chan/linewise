//! 可保存的配置只有 credential_ref；密钥由组合根注入，禁止混入配置/Debug。
use crate::{NotSentCause, ProviderError};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt, sync::RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    GroupFragments,
    RewriteSentence,
    VerifyEquivalence,
    ReviewBatch,
    Translate,
}
impl Operation {
    pub fn parse(value: &str) -> Result<Self, ProviderError> {
        match value {
            "group_fragments" => Ok(Self::GroupFragments),
            "rewrite_sentence" => Ok(Self::RewriteSentence),
            "verify_equivalence" => Ok(Self::VerifyEquivalence),
            "review_batch" => Ok(Self::ReviewBatch),
            "translate" => Ok(Self::Translate),
            _ => Err(invalid("unsupported processing operation")),
        }
    }
}

/// 完整端点 URL 允许用户接入兼容网关，不在每个业务入口散落服务商判断。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatProfile {
    pub id: String,
    pub endpoint: String,
    pub model: String,
    pub credential_ref: String,
    pub timeout_ms: u64,
    /// Explicit wire dialect; absent preserves the historical request and identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_options: Option<ChatRequestOptions>,
    /// Account transport limit. Absent retains the historical limit of four.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrency: Option<u16>,
}

impl ChatProfile {
    /// Only the new versioned batch-review role overrides a supported dialect.
    /// Historical equivalence requests retain their configured wire options.
    pub fn effective_request_options(&self, operation: Operation) -> Option<ChatRequestOptions> {
        match (&self.request_options, operation) {
            (Some(ChatRequestOptions::Deepseek { .. }), Operation::ReviewBatch) => {
                Some(ChatRequestOptions::Deepseek {
                    thinking: DeepSeekThinking::Enabled,
                })
            }
            _ => self.request_options.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "dialect", rename_all = "snake_case", deny_unknown_fields)]
pub enum ChatRequestOptions {
    Deepseek { thinking: DeepSeekThinking },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeepSeekThinking {
    Disabled,
    Enabled,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperationRoutes {
    pub group_fragments: Option<String>,
    pub rewrite_sentence: Option<String>,
    pub verify_equivalence: Option<String>,
    pub translate: Option<String>,
}
impl OperationRoutes {
    pub fn profile_id(&self, operation: Operation) -> Option<&str> {
        match operation {
            Operation::GroupFragments => &self.group_fragments,
            Operation::RewriteSentence => &self.rewrite_sentence,
            Operation::VerifyEquivalence | Operation::ReviewBatch => &self.verify_equivalence,
            Operation::Translate => &self.translate,
        }
        .as_deref()
    }
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderConfig {
    pub profiles: Vec<ChatProfile>,
    pub routes: OperationRoutes,
}
impl ProviderConfig {
    /// 纯结构校验，不取密钥、不连接服务；空配置可启动。
    pub fn validate(&self) -> Result<(), String> {
        let mut ids = std::collections::BTreeSet::new();
        for profile in &self.profiles {
            if profile.id.trim().is_empty()
                || profile.model.trim().is_empty()
                || profile.credential_ref.trim().is_empty()
                || profile.timeout_ms == 0
                || profile.timeout_ms > 3_600_000
                || profile
                    .max_concurrency
                    .is_some_and(|limit| !(1..=4).contains(&limit))
            {
                return Err("settings.invalid_profile".into());
            }
            if !ids.insert(&profile.id) {
                return Err("settings.duplicate_profile".into());
            }
        }
        for operation in [
            Operation::GroupFragments,
            Operation::RewriteSentence,
            Operation::VerifyEquivalence,
            Operation::Translate,
        ] {
            if let Some(id) = self.routes.profile_id(operation) {
                if !ids.contains(&id.to_string()) {
                    return Err("settings.missing_route_profile".into());
                }
            }
        }
        if let (Ok(rewrite), Ok(verify)) = (
            self.profile(Operation::RewriteSentence),
            self.profile(Operation::VerifyEquivalence),
        ) {
            if rewrite.endpoint.trim_end_matches('/') == verify.endpoint.trim_end_matches('/')
                && rewrite.model == verify.model
            {
                return Err("settings.independent_model_required".into());
            }
        }
        Ok(())
    }
    pub fn profile(&self, operation: Operation) -> Result<&ChatProfile, ProviderError> {
        let id = self
            .routes
            .profile_id(operation)
            .ok_or_else(|| invalid("processing operation is not configured"))?;
        self.profiles
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| invalid("configured provider profile is missing"))
    }
}

pub trait SecretResolver: Send + Sync {
    fn resolve(&self, credential_ref: &str) -> Result<Secret, ProviderError>;
}
pub struct Secret(String);
impl Secret {
    pub fn new(value: String) -> Result<Self, ProviderError> {
        if value.trim().is_empty() || value.chars().any(|c| c.is_control()) {
            return Err(invalid(
                "credential is empty or contains control characters",
            ));
        }
        Ok(Self(value))
    }
    #[cfg(any(feature = "http", feature = "realtime"))]
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}
impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret([REDACTED])")
    }
}

/// 原生壳先经系统安全存储读取再注入；此对象不提供序列化。
#[derive(Default)]
pub struct MemorySecrets(RwLock<BTreeMap<String, String>>);
impl fmt::Debug for MemorySecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MemorySecrets([REDACTED])")
    }
}
impl MemorySecrets {
    pub fn insert(&self, credential_ref: String, value: String) -> Result<(), ProviderError> {
        let secret = Secret::new(value)?;
        self.0
            .write()
            .map_err(|_| invalid("credential store is unavailable"))?
            .insert(credential_ref, secret.0);
        Ok(())
    }
    pub fn remove(&self, credential_ref: &str) -> Result<(), ProviderError> {
        self.0
            .write()
            .map_err(|_| invalid("credential store is unavailable"))?
            .remove(credential_ref);
        Ok(())
    }
}
impl SecretResolver for MemorySecrets {
    fn resolve(&self, credential_ref: &str) -> Result<Secret, ProviderError> {
        let value = self
            .0
            .read()
            .map_err(|_| invalid("credential store is unavailable"))?
            .get(credential_ref)
            .cloned()
            .ok_or_else(|| invalid("credential is missing; open settings"))?;
        // The private map accepts writes only through insert, which validates
        // once. Resolving an unchanged credential must not rescan it per call.
        Ok(Secret(value))
    }
}
/// Headless 显式选择的环境变量凭据源；不读取 .env，不写明文配置。
#[derive(Debug, Default)]
pub struct EnvSecrets;
impl SecretResolver for EnvSecrets {
    fn resolve(&self, credential_ref: &str) -> Result<Secret, ProviderError> {
        if credential_ref.is_empty()
            || !credential_ref
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Err(invalid(
                "credential reference must name an environment variable",
            ));
        }
        Secret::new(
            std::env::var(credential_ref)
                .map_err(|_| invalid("credential environment variable is missing"))?,
        )
    }
}
pub(crate) fn invalid(detail: &str) -> ProviderError {
    ProviderError::NotSent {
        cause: NotSentCause::InvalidInput {
            detail: detail.into(),
        },
    }
}
