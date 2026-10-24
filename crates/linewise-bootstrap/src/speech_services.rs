//! Optional speech configuration alongside the unchanged four chat routes.
//! Composition only: provider modules own wire protocols, endpoints, model
//! capabilities and authentication. Building this runtime never resolves a
//! secret, opens a socket, probes an account or chooses an automatic fallback.
use linewise_providers::{
    cloud_asr::{cloud_asr_presets, cloud_asr_provider, CloudAsrConfig},
    config::{ProviderConfig, SecretResolver},
    realtime_asr::{realtime_asr_presets, validate_config, RealtimeAsrConfig, RealtimeAsrKind},
    transport::RawProvider,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

const INVALID_PROFILE: &str = "settings.invalid_profile";
const INVALID_CREDENTIAL: &str = "settings.invalid_credential";
const MISSING_ROUTE: &str = "settings.missing_route_profile";
const FILE_TIMEOUT_MS: u64 = 3_600_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeechSettings {
    pub schema_version: u32,
    pub profiles: Vec<SpeechProfile>,
    pub routes: SpeechRoutes,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeechProfile {
    pub id: String,
    pub provider_id: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    pub credential_refs: BTreeMap<String, String>,
    #[serde(default)]
    pub options: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeechRoutes {
    pub file_asr: FileAsrRoute,
    pub dictation_asr: DictationAsrRoute,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FileAsrRoute {
    Cloud { profile_id: String },
    LocalWhisper,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DictationAsrRoute {
    Cloud { profile_id: String },
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SpeechCredentialField {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SpeechOptionField {
    pub id: String,
    pub label: String,
    pub default_value: Value,
}

/// Offline implemented capabilities, not an account/model availability probe.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SpeechServicePreset {
    pub id: String,
    pub label: String,
    pub file_models: Vec<String>,
    /// Historical file-via-streaming settings remain readable, but are not
    /// advertised for new file-route selection.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub legacy_file_models: Vec<String>,
    pub realtime_models: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_labels: BTreeMap<String, String>,
    pub credential_fields: Vec<SpeechCredentialField>,
    pub option_fields: Vec<SpeechOptionField>,
    pub file_endpoint: Option<String>,
    pub realtime_endpoint: Option<String>,
}

// This is a consumer of provider-owned offline data, not user configuration.
// Provider metadata may include additional transport/notice fields.
#[derive(Deserialize)]
struct RealtimePreset {
    provider_id: String,
    provider: RealtimeAsrKind,
    label: String,
    endpoint: String,
    model: String,
    #[serde(default)]
    model_label: Option<String>,
    sample_rate_hz: u32,
    credential_fields: Vec<String>,
}

fn realtime_presets() -> Result<Vec<RealtimePreset>, String> {
    realtime_asr_presets()
        .into_iter()
        .map(|value| serde_json::from_value(value).map_err(|_| INVALID_PROFILE.to_owned()))
        .collect()
}

/// Keep declared providers visible while an unfinished adapter has no usable
/// models. Empty capabilities must not be advertised as an implemented route.
pub fn speech_service_presets() -> Result<Vec<SpeechServicePreset>, String> {
    let mut presets: Vec<_> = [
        ("openai", "OpenAI Whisper"),
        ("doubao", "豆包语音"),
        ("doubao_file", "豆包录音文件识别（极速版）"),
        ("elevenlabs", "ElevenLabs"),
    ]
    .into_iter()
    .map(|(id, label)| SpeechServicePreset {
        id: id.into(),
        label: label.into(),
        file_models: Vec::new(),
        legacy_file_models: Vec::new(),
        realtime_models: Vec::new(),
        model_labels: BTreeMap::new(),
        credential_fields: Vec::new(),
        option_fields: Vec::new(),
        file_endpoint: None,
        realtime_endpoint: None,
    })
    .collect();
    for declared in cloud_asr_presets() {
        let preset = presets
            .iter_mut()
            .find(|preset| preset.id == declared.provider_id)
            .ok_or(INVALID_PROFILE)?;
        preset.label = declared.label.to_string();
        let model = declared.model.to_string();
        if let Some(label) = declared.model_label {
            preset.model_labels.insert(model.clone(), label.to_owned());
        }
        if declared.provider == linewise_providers::cloud_asr::CloudAsrKind::DoubaoStreamingFile {
            if !preset.legacy_file_models.contains(&model) {
                preset.legacy_file_models.push(model);
            }
        } else if !preset.file_models.contains(&model) {
            preset.file_models.push(model);
        }
        preset.file_endpoint = Some(declared.endpoint.to_string());
        // The current file factory takes one abstract credential reference.
        // Header/wire authentication remains private to each provider adapter.
        if preset.credential_fields.is_empty() {
            preset.credential_fields.push(SpeechCredentialField {
                id: "api_key".into(),
                label: "API 密钥".into(),
            });
        }
    }
    for declared in realtime_presets()? {
        let preset = presets
            .iter_mut()
            .find(|preset| preset.id == declared.provider_id)
            .ok_or(INVALID_PROFILE)?;
        if preset.file_models.is_empty() {
            preset.label = declared.label;
        }
        if let Some(label) = declared.model_label {
            preset.model_labels.insert(declared.model.clone(), label);
        }
        if !preset.realtime_models.contains(&declared.model) {
            preset.realtime_models.push(declared.model);
        }
        preset.realtime_endpoint = Some(declared.endpoint);
        for role in declared.credential_fields {
            if !preset
                .credential_fields
                .iter()
                .any(|field| field.id == role)
            {
                preset.credential_fields.push(SpeechCredentialField {
                    id: role,
                    label: "API 密钥".into(),
                });
            }
        }
    }
    Ok(presets)
}

/// Extract the optional speech domain BEFORE the legacy strict chat parser.
/// An absent field remains absent; loading an old document is not a migration.
pub fn split_runtime_config(
    mut value: Value,
) -> Result<(ProviderConfig, Option<SpeechSettings>), String> {
    let object = value
        .as_object_mut()
        .ok_or("settings.invalid_configuration")?;
    let speech = object
        .remove("speech")
        .map(|value| serde_json::from_value::<SpeechSettings>(value).map_err(|_| INVALID_PROFILE))
        .transpose()?;
    let chat: ProviderConfig =
        serde_json::from_value(value).map_err(|_| "settings.invalid_configuration")?;
    chat.validate()?;
    if let Some(speech) = &speech {
        speech.validate()?;
    }
    Ok((chat, speech))
}

impl SpeechSettings {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != 1 {
            return Err(INVALID_PROFILE.into());
        }
        let catalog = speech_service_presets()?;
        let mut ids = std::collections::BTreeSet::new();
        for profile in &self.profiles {
            if profile.id.trim().is_empty()
                || profile.model.trim().is_empty()
                || !ids.insert(profile.id.as_str())
            {
                return Err(INVALID_PROFILE.into());
            }
            let preset = catalog
                .iter()
                .find(|preset| preset.id == profile.provider_id)
                .ok_or(INVALID_PROFILE)?;
            if !preset.file_models.contains(&profile.model)
                && !preset.realtime_models.contains(&profile.model)
            {
                return Err(INVALID_PROFILE.into());
            }
            if profile.credential_refs.len() != preset.credential_fields.len()
                || preset.credential_fields.iter().any(|field| {
                    profile.credential_refs.get(&field.id).is_none_or(|value| {
                        value.trim().is_empty() || value.chars().any(char::is_control)
                    })
                })
            {
                return Err(INVALID_CREDENTIAL.into());
            }
            // No current adapter consumes optional per-profile arguments.
            // Never accept and silently ignore a caller-supplied wire option.
            if !profile.options.is_empty() {
                return Err(INVALID_PROFILE.into());
            }
        }
        if let FileAsrRoute::Cloud { profile_id } = &self.routes.file_asr {
            let profile = self.profile(profile_id)?;
            let preset = catalog
                .iter()
                .find(|preset| preset.id == profile.provider_id)
                .ok_or(INVALID_PROFILE)?;
            if !preset.file_models.contains(&profile.model)
                && !preset.legacy_file_models.contains(&profile.model)
            {
                return Err(INVALID_PROFILE.into());
            }
        }
        if let DictationAsrRoute::Cloud { profile_id } = &self.routes.dictation_asr {
            let profile = self.profile(profile_id)?;
            let preset = catalog
                .iter()
                .find(|preset| preset.id == profile.provider_id)
                .ok_or(INVALID_PROFILE)?;
            if !preset.realtime_models.contains(&profile.model) {
                return Err(INVALID_PROFILE.into());
            }
        }
        Ok(())
    }

    fn profile(&self, id: &str) -> Result<&SpeechProfile, String> {
        self.profiles
            .iter()
            .find(|profile| profile.id == id)
            .ok_or_else(|| MISSING_ROUTE.into())
    }
}

// One provider-catalog mapping for both runtime composition and the explicit
// settings check. Constructing either config is local and never resolves keys.
pub(crate) fn file_config(profile: &SpeechProfile) -> Option<CloudAsrConfig> {
    let preset = cloud_asr_presets().into_iter().find(|preset| {
        preset.provider_id == profile.provider_id && preset.model == profile.model
    })?;
    Some(CloudAsrConfig {
        provider: preset.provider,
        endpoint: profile
            .endpoint
            .clone()
            .unwrap_or_else(|| preset.endpoint.to_owned()),
        model: profile.model.clone(),
        credential_ref: profile.credential_refs.get("api_key")?.clone(),
        timeout_ms: FILE_TIMEOUT_MS,
    })
}

pub(crate) fn realtime_config(
    profile: &SpeechProfile,
) -> Result<Option<RealtimeAsrConfig>, String> {
    let Some(preset) = realtime_presets()?
        .into_iter()
        .find(|preset| preset.provider_id == profile.provider_id && preset.model == profile.model)
    else {
        return Ok(None);
    };
    let config = RealtimeAsrConfig {
        provider: preset.provider,
        endpoint: profile.endpoint.clone().unwrap_or(preset.endpoint),
        model: profile.model.clone(),
        credential_ref: profile
            .credential_refs
            .get("api_key")
            .ok_or(INVALID_CREDENTIAL)?
            .clone(),
        resource_id: None,
        sample_rate_hz: preset.sample_rate_hz,
    };
    validate_config(&config).map_err(|_| INVALID_PROFILE.to_owned())?;
    Ok(Some(config))
}

#[derive(Clone)]
pub struct SpeechRuntime {
    pub settings: Option<SpeechSettings>,
    pub file_provider: Option<Arc<dyn RawProvider>>,
    /// References and endpoint/model metadata only; no copied key material.
    pub realtime_config: Option<RealtimeAsrConfig>,
    pub secrets: Arc<dyn SecretResolver>,
}

impl SpeechRuntime {
    pub fn build(
        settings: Option<SpeechSettings>,
        secrets: Arc<dyn SecretResolver>,
    ) -> Result<Self, String> {
        let mut file_providers = BTreeMap::new();
        let mut realtime_configs = BTreeMap::new();
        if let Some(settings) = &settings {
            settings.validate()?;
            for profile in &settings.profiles {
                if let Some(config) = file_config(profile) {
                    // Provider construction performs only its local validation.
                    let provider = cloud_asr_provider(config, secrets.clone())
                        .map_err(|_| INVALID_PROFILE.to_owned())?;
                    file_providers.insert(profile.id.clone(), provider);
                }
                if let Some(config) = realtime_config(profile)? {
                    realtime_configs.insert(profile.id.clone(), config);
                }
            }
        }
        let file_provider = match settings.as_ref().map(|settings| &settings.routes.file_asr) {
            Some(FileAsrRoute::Cloud { profile_id }) => {
                Some(file_providers.remove(profile_id).ok_or(INVALID_PROFILE)?)
            }
            _ => None,
        };
        let realtime_config = match settings
            .as_ref()
            .map(|settings| &settings.routes.dictation_asr)
        {
            Some(DictationAsrRoute::Cloud { profile_id }) => {
                Some(realtime_configs.remove(profile_id).ok_or(INVALID_PROFILE)?)
            }
            _ => None,
        };
        Ok(Self {
            settings,
            file_provider,
            realtime_config,
            secrets,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use linewise_providers::{config::Secret, ProviderError};
    use serde_json::json;

    struct NoResolve;
    impl SecretResolver for NoResolve {
        fn resolve(&self, _: &str) -> Result<Secret, ProviderError> {
            panic!("Configuring or reading capabilities must not access a credential")
        }
    }

    fn settings() -> SpeechSettings {
        let catalog = speech_service_presets().unwrap();
        let file = catalog.iter().find(|preset| preset.id == "openai").unwrap();
        let live = catalog
            .iter()
            .find(|preset| preset.id == "elevenlabs")
            .unwrap();
        serde_json::from_value(json!({
            "schema_version":1,
            "profiles":[
                {"id":"file","provider_id":file.id,"model":file.file_models[0],
                 "credential_refs":{"api_key":"file-version"},"options":{}},
                {"id":"live","provider_id":live.id,"model":live.realtime_models[0],
                 "credential_refs":{"api_key":"live-version"},"options":{}}
            ],
            "routes":{"file_asr":{"kind":"cloud","profile_id":"file"},
                      "dictation_asr":{"kind":"cloud","profile_id":"live"}}
        }))
        .unwrap()
    }

    #[test]
    fn legacy_chat_and_optional_speech_are_split_without_changing_chat_dto() {
        let original = json!({"profiles":[],"routes":{}});
        let (chat, speech) = split_runtime_config(original.clone()).unwrap();
        assert!(speech.is_none());
        assert_eq!(
            serde_json::to_value(&chat).unwrap()["profiles"],
            original["profiles"]
        );
        let value = json!({"profiles":[],"routes":{},"speech":settings()});
        let (with_speech, speech) = split_runtime_config(value).unwrap();
        assert_eq!(chat, with_speech);
        assert_eq!(speech.unwrap(), settings());
        assert!(split_runtime_config(json!({"profiles":[],"routes":{},"unknown":1})).is_err());
    }

    #[test]
    fn strict_speech_shapes_reject_extra_fields_and_unimplemented_local_streaming() {
        for location in ["settings", "profile", "route"] {
            let mut value = serde_json::to_value(settings()).unwrap();
            let object = match location {
                "settings" => value.as_object_mut().unwrap(),
                "profile" => value["profiles"][0].as_object_mut().unwrap(),
                _ => value["routes"]["file_asr"].as_object_mut().unwrap(),
            };
            object.insert("unexpected".into(), json!(true));
            assert!(serde_json::from_value::<SpeechSettings>(value).is_err());
        }
        let mut value = serde_json::to_value(settings()).unwrap();
        value["routes"]["dictation_asr"] = json!({"kind":"local_streaming"});
        assert!(serde_json::from_value::<SpeechSettings>(value).is_err());
    }

    #[test]
    fn offline_catalog_exposes_only_actual_adapters_and_build_does_not_resolve_secrets() {
        let catalog = speech_service_presets().unwrap();
        assert_eq!(catalog.len(), 4);
        for preset in &catalog {
            let file_models: Vec<_> = cloud_asr_presets()
                .into_iter()
                .filter(|item| {
                    item.provider_id == preset.id
                        && item.provider
                            != linewise_providers::cloud_asr::CloudAsrKind::DoubaoStreamingFile
                })
                .map(|item| item.model.to_string())
                .collect();
            assert_eq!(preset.file_models, file_models);
            let realtime_models: Vec<_> = realtime_asr_presets()
                .into_iter()
                .filter(|item| item["provider_id"] == preset.id)
                .map(|item| item["model"].as_str().unwrap().to_owned())
                .collect();
            assert_eq!(preset.realtime_models, realtime_models);
        }
        let runtime = SpeechRuntime::build(Some(settings()), Arc::new(NoResolve)).unwrap();
        assert!(runtime.file_provider.is_some());
        assert_eq!(
            runtime.realtime_config.unwrap().credential_ref,
            "live-version"
        );
        assert!(runtime.settings.is_some());
    }

    #[test]
    fn route_and_credential_failures_use_public_codes_without_input_echo() {
        let mut value = settings();
        value.routes.file_asr = FileAsrRoute::Cloud {
            profile_id: "absent".into(),
        };
        assert_eq!(value.validate().unwrap_err(), MISSING_ROUTE);
        let mut value = settings();
        value.routes.file_asr = FileAsrRoute::Cloud {
            profile_id: "live".into(),
        };
        assert_eq!(value.validate().unwrap_err(), INVALID_PROFILE);
        let mut value = settings();
        value.profiles[0]
            .credential_refs
            .insert("unexpected".into(), "do-not-echo".into());
        assert_eq!(value.validate().unwrap_err(), INVALID_CREDENTIAL);
        let mut value = settings();
        value.profiles[0]
            .credential_refs
            .insert("api_key".into(), String::new());
        assert_eq!(value.validate().unwrap_err(), INVALID_CREDENTIAL);
    }

    #[test]
    fn unused_profiles_are_validated_and_no_wire_options_are_silently_ignored() {
        let mut value = settings();
        value.profiles[0]
            .options
            .insert("ignored".into(), json!(true));
        assert_eq!(value.validate().unwrap_err(), INVALID_PROFILE);
        let mut value = settings();
        value.profiles[0].endpoint = Some("not a URL".into());
        value.routes.file_asr = FileAsrRoute::LocalWhisper;
        assert_eq!(
            SpeechRuntime::build(Some(value), Arc::new(NoResolve))
                .err()
                .unwrap(),
            INVALID_PROFILE
        );
    }

    #[test]
    fn absent_or_explicit_local_file_selection_does_not_create_a_cloud_runtime() {
        let runtime = SpeechRuntime::build(None, Arc::new(NoResolve)).unwrap();
        assert!(runtime.settings.is_none());
        assert!(runtime.file_provider.is_none());
        assert!(runtime.realtime_config.is_none());
        let local = SpeechSettings {
            schema_version: 1,
            profiles: Vec::new(),
            routes: SpeechRoutes {
                file_asr: FileAsrRoute::LocalWhisper,
                dictation_asr: DictationAsrRoute::Disabled,
            },
        };
        let runtime = SpeechRuntime::build(Some(local), Arc::new(NoResolve)).unwrap();
        assert!(runtime.file_provider.is_none());
        assert!(runtime.realtime_config.is_none());
    }
    #[test]
    fn doubao_one_profile_serves_both_routes_without_changing_file_identity() {
        let settings: SpeechSettings = serde_json::from_value(json!({
            "schema_version":1,
            "profiles":[{"id":"shared","provider_id":"doubao","model":"bigmodel",
                "credential_refs":{"api_key":"saved-version"},"options":{}}],
            "routes":{"file_asr":{"kind":"cloud","profile_id":"shared"},
                "dictation_asr":{"kind":"cloud","profile_id":"shared"}}
        }))
        .unwrap();
        let runtime = SpeechRuntime::build(Some(settings.clone()), Arc::new(NoResolve)).unwrap();
        let live = runtime.realtime_config.unwrap();
        assert_eq!(live.provider, RealtimeAsrKind::Doubao);
        assert_eq!(live.model, "bigmodel");
        assert_eq!(live.credential_ref, "saved-version");
        assert_eq!(live.resource_id, None);
        assert!(live.endpoint.ends_with("/sauc/bigmodel_async"));
        let file_identity = runtime.file_provider.unwrap().identity().to_owned();
        let mut file_only = settings.clone();
        file_only.routes.dictation_asr = DictationAsrRoute::Disabled;
        assert_eq!(
            SpeechRuntime::build(Some(file_only), Arc::new(NoResolve))
                .unwrap()
                .file_provider
                .unwrap()
                .identity(),
            file_identity
        );
        assert_eq!(
            serde_json::to_value(&settings).unwrap()["profiles"][0]["model"],
            "bigmodel"
        );
        let catalog = speech_service_presets().unwrap();
        assert_eq!(
            catalog
                .iter()
                .map(|preset| (preset.id.as_str(), preset.label.as_str()))
                .collect::<Vec<_>>(),
            [
                ("openai", "OpenAI"),
                ("doubao", "豆包语音"),
                ("doubao_file", "豆包录音文件识别（极速版）"),
                ("elevenlabs", "ElevenLabs")
            ]
        );
        let doubao = catalog.iter().find(|item| item.id == "doubao").unwrap();
        assert_eq!(doubao.label, "豆包语音");
        assert_eq!(doubao.model_labels["bigmodel"], "豆包流式语音识别模型 2.0");
        for (provider, model) in [
            ("openai", "whisper-1"),
            ("elevenlabs", "scribe_v1"),
            ("elevenlabs", "scribe_v2"),
            ("elevenlabs", "scribe_v2_realtime"),
        ] {
            assert!(!catalog
                .iter()
                .find(|item| item.id == provider)
                .unwrap()
                .model_labels[model]
                .is_empty());
        }
        let mut invalid = settings;
        invalid.profiles[0]
            .options
            .insert("resource_id".into(), json!("volc.seedasr.sauc.concurrent"));
        assert_eq!(invalid.validate().unwrap_err(), INVALID_PROFILE);
    }
}

#[cfg(test)]
mod file_only_flash_routes {
    use super::*;
    #[test]
    fn file_and_microphone_catalogs_are_independent_and_legacy_file_routes_keep_their_identity() {
        let catalog = speech_service_presets().unwrap();
        let file = catalog
            .iter()
            .find(|preset| preset.id == "doubao_file")
            .unwrap();
        let live = catalog.iter().find(|preset| preset.id == "doubao").unwrap();
        assert_eq!(file.file_models, vec!["bigmodel"]);
        assert!(file.realtime_models.is_empty());
        assert!(file
            .file_endpoint
            .as_deref()
            .unwrap()
            .ends_with("/recognize/flash"));
        assert!(live.file_models.is_empty());
        assert_eq!(live.legacy_file_models, vec!["bigmodel"]);
        assert_eq!(live.realtime_models, vec!["bigmodel"]);
        let profile = SpeechProfile {
            id: "file".into(),
            provider_id: "doubao_file".into(),
            model: "bigmodel".into(),
            endpoint: None,
            credential_refs: BTreeMap::from([("api_key".into(), "saved-version".into())]),
            options: BTreeMap::new(),
        };
        let config = file_config(&profile).unwrap();
        assert_eq!(
            config.provider,
            linewise_providers::cloud_asr::CloudAsrKind::DoubaoFileFlash
        );
        assert!(realtime_config(&profile).unwrap().is_none());
    }
}
