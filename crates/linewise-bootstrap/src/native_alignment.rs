//! Native TXT composition shares App text rules and local media completion.
//! Only the platform port performs inference; saved raw decodes without a JVM.
#[path = "native_alignment/acoustic_only.rs"]
mod acoustic_only;
use crate::{
    alignment::{attach_text_media, TextFileRequest},
    native_audio::{deferred_stage_port, file_ref, NativeAudioPlatform},
    native_stage::{NativeDriverError, NativeOutcome, NativeStageDriver},
};
use async_trait::async_trait;
use linewise_app::{
    cancellation::CancellationToken,
    contract::CommandResult,
    text_import::{
        LocalAlignmentRequest, OfflineTextPolicy, ProcessTextRequest, SentenceBoundaryMedia,
    },
    App,
};
use linewise_core::{
    cachekey::content_hash,
    native_stage::{
        NativeAlignmentBinding, NativeAlignmentEvaluation, NativeFileRef, NativeStageOperation,
        NativeStageRequest,
    },
    ports::{NativeStageRepo, ProcessingQueueRepo},
    processing_queue::ProcessingJob,
};
use linewise_media::{process::ProcessControl, wav};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    NotSentCause, ProviderError,
};
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeCtcConfig {
    pub model_path: PathBuf,
    pub job_root: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decode: Option<crate::speech::SourceDecodeConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acoustic: Option<NativeVadConfig>,
    /// Opt-in evidence reporting; absent historical commands remain strict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluation: Option<linewise_core::native_stage::NativeAlignmentEvaluation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeVadConfig {
    pub model_path: PathBuf,
    #[serde(default)]
    pub policy: linewise_core::acoustic_boundary::BoundaryPolicy,
}

/// Import metadata only: never constructs an ORT Session or starts inference.
/// Both transports call this leaf instead of duplicating model validation.
pub fn inspection_command(value: &serde_json::Value) -> Result<Option<String>, String> {
    if value.get("inspect_silero_model").is_some() {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Input {
            path: PathBuf,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Command {
            inspect_silero_model: Input,
        }
        let command: Command = serde_json::from_value(value.clone())
            .map_err(|_| "silero_invalid_inspection_request")?;
        #[cfg(feature = "factory-native-ctc")]
        {
            let inspected = linewise_media::ctc_onnx::inspect_silero_model(
                &command.inspect_silero_model.path,
                None,
            )
            .map_err(|error| error.code().to_owned())?;
            return serde_json::to_string(&inspected)
                .map(Some)
                .map_err(|_| "silero_invalid_inspection_response".into());
        }
        #[cfg(not(feature = "factory-native-ctc"))]
        {
            let _ = command.inspect_silero_model.path;
            return Err("silero_runtime_not_built".into());
        }
    }
    if value.get("inspect_alignment_model").is_none() {
        return Ok(None);
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Input {
        path: PathBuf,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Command {
        inspect_alignment_model: Input,
    }
    let command: Command =
        serde_json::from_value(value.clone()).map_err(|_| "ctc_onnx_invalid_inspection_request")?;
    #[cfg(feature = "factory-native-ctc")]
    {
        let model =
            linewise_media::ctc_onnx::inspect_model(&command.inspect_alignment_model.path, None)
                .map_err(|e| e.code().to_owned())?;
        serde_json::to_string(&serde_json::json!({
            "model_sha256": model.model_sha256,
            "model_bytes": model.model_bytes,
            "recipe_sha256": model.recipe_sha256,
            "language": model.recipe.language,
            "format": model.recipe.format,
        }))
        .map(Some)
        .map_err(|_| "ctc_onnx_invalid_inspection_response".into())
    }
    #[cfg(not(feature = "factory-native-ctc"))]
    {
        let _ = command.inspect_alignment_model.path;
        Err("ctc_onnx_runtime_not_built".into())
    }
}

pub(crate) fn admit_model(
    stages: &dyn NativeStageRepo,
    request_id: &str,
    envelope: &str,
    config: &NativeCtcConfig,
    platform: Option<&dyn NativeAudioPlatform>,
    unavailable: Option<&str>,
    control: &ProcessControl,
) -> Result<Option<NativeAlignmentBinding>, String> {
    if let Some(saved) = stages
        .alignment_model(request_id)
        .map_err(|e| e.to_string())?
    {
        if saved.evaluation != config.evaluation {
            return Err("native alignment evaluation policy changed".into());
        }
        return stages
            .bind_alignment_model(request_id, envelope, &saved)
            .map(Some)
            .map_err(|e| e.to_string());
    }
    if let Some(reason) = stages
        .alignment_unavailable(request_id)
        .map_err(|e| e.to_string())?
    {
        stages
            .bind_alignment_unavailable(request_id, envelope, &reason)
            .map_err(|e| e.to_string())?;
        return Ok(None);
    }
    let absent = |reason: &str| -> Result<Option<NativeAlignmentBinding>, String> {
        if control.is_cancelled() {
            return Err("file acceptance cancelled".into());
        }
        stages
            .bind_alignment_unavailable(request_id, envelope, reason)
            .map_err(|e| e.to_string())?;
        Ok(None)
    };
    if let Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { policy }) = config.evaluation {
        policy.validate().map_err(str::to_owned)?;
        if config.acoustic.is_none() {
            return absent("alignment_model_unavailable");
        }
    }
    if config.evaluation.is_some_and(|evaluation| {
        !platform.is_some_and(|p| p.supports_alignment_evaluation_policy(evaluation))
    }) {
        return absent(
            if matches!(
                config.evaluation,
                Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { .. })
            ) {
                "alignment_runtime_unavailable"
            } else {
                "alignment_evaluation_unavailable"
            },
        );
    }
    if let Some(reason) = unavailable {
        return absent(reason);
    }
    let model = match file_ref(&config.model_path, control) {
        Ok(value) if value.validate() => value,
        _ => return absent("alignment_model_unavailable"),
    };
    let recipe_hash =
        match platform.and_then(|p| p.alignment_recipe_hash_for(config.evaluation).ok()) {
            Some(value) => value,
            None => return absent("alignment_runtime_unavailable"),
        };
    let acoustic_result = config
        .acoustic
        .as_ref()
        .map(|config| {
            if !platform.is_some_and(|platform| platform.supports_acoustic_boundaries()) {
                return Err("native acoustic refinement is unavailable on this platform".into());
            }
            config.policy.validate().map_err(str::to_owned)?;
            let model = file_ref(&config.model_path, control)?;
            Ok::<_, String>(linewise_core::native_stage::NativeAcousticConfig {
                model,
                policy: config.policy,
            })
        })
        .transpose();
    let acoustic = match acoustic_result {
        Ok(value) => value,
        Err(_)
            if matches!(
                config.evaluation,
                Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { .. })
            ) && !control.is_cancelled() =>
        {
            return absent("alignment_model_unavailable");
        }
        Err(error) => return Err(error),
    };
    let binding = NativeAlignmentBinding {
        model,
        recipe_hash,
        acoustic,
        evaluation: config.evaluation,
    };
    stages
        .bind_alignment_model(request_id, envelope, &binding)
        .map(Some)
        .map_err(|e| e.to_string())
}

mod semantic_window;
#[cfg(windows)]
mod verified_inputs;

const OFFLINE_ALIGNMENT_POLICY: &str = "offline-native-ctc-boundaries-v1";

/// Stable configuration identity only. Model/runtime content is bound lazily
/// when an actual sentence boundary needs alignment, never during ASR setup.
pub(crate) fn offline_provider_identity(config: &NativeCtcConfig) -> Result<String, String> {
    if config.model_path.as_os_str().is_empty()
        || config.job_root.as_os_str().is_empty()
        || config.decode.is_some()
        || config.acoustic.is_some()
        || matches!(
            config.evaluation,
            Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { .. })
        )
    {
        return Err(
            "offline CTC requires a model and job root; decoded PCM is already sealed".into(),
        );
    }
    let bytes = serde_json::to_vec(&(OFFLINE_ALIGNMENT_POLICY, config))
        .map_err(|_| "invalid offline alignment configuration")?;
    Ok(format!("local-offline-ctc-v1:{}", content_hash(&bytes)))
}

/// Construction never opens the model, runtime or PCM. A reliable ASR sentence
/// plan can finish even when the optional CTC installation is unavailable.
pub(crate) fn offline_provider(
    app: &App,
    job: &ProcessingJob,
    config: &NativeCtcConfig,
    platform: Option<Arc<dyn NativeAudioPlatform>>,
) -> Result<Arc<dyn RawProvider>, String> {
    Ok(Arc::new(OfflineCtcProvider {
        identity: offline_provider_identity(config)?,
        config: config.clone(),
        job: job.clone(),
        platform,
        stages: app.native_stage_repo(),
        queue: app.processing_queue_repo(),
        cancellation: app.cancellation_token(),
        #[cfg(windows)]
        file_proofs: Arc::new(verified_inputs::JobFileProofs::new(job)),
    }))
}

/// Semantic timing: complete evidence is explicitly part of this provider identity.
/// Historical offline/TXT constructors keep their original evaluation policy.
fn semantic_config(config: &NativeCtcConfig) -> NativeCtcConfig {
    let mut config = config.clone();
    // Historical None keeps its exact V5 identity. Explicit acoustic selection
    // uses the existing complete CTC + Silero original, including low words.
    config.decode = None;
    config.evaluation = Some(if config.acoustic.is_some() {
        NativeAlignmentEvaluation::SentenceBoundariesV2 {
            policy: Default::default(),
        }
    } else {
        NativeAlignmentEvaluation::CompleteWordsV1
    });
    config
}
/// Pure admission identity. No installed path, model or runtime is probed.
pub fn semantic_provider_identity(config: &NativeCtcConfig) -> Result<String, String> {
    let config = semantic_config(config);
    if let Some(acoustic) = &config.acoustic {
        return linewise_core::semantic_audio_identity::semantic_ctc_silero_provider_identity(
            config
                .model_path
                .to_str()
                .ok_or("invalid semantic model path")?,
            config
                .job_root
                .to_str()
                .ok_or("invalid semantic job root")?,
            acoustic
                .model_path
                .to_str()
                .ok_or("invalid semantic acoustic model path")?,
            acoustic.policy,
        )
        .map_err(str::to_owned);
    }
    let base = offline_provider_identity(&config)?;
    Ok(format!(
        "local-semantic-ctc-v5:{}",
        content_hash(base.as_bytes())
    ))
}
pub fn semantic_provider(
    app: &App,
    job: &ProcessingJob,
    config: &NativeCtcConfig,
    platform: Option<Arc<dyn NativeAudioPlatform>>,
) -> Result<Arc<dyn RawProvider>, String> {
    // Native originals carry this admitted job's permit/admission and real exit
    // evidence. Their journal namespace must share that immutable scope. Keep
    // the pure configuration identity above unchanged for course plan identity.
    let configuration = semantic_provider_identity(config)?;
    let admission = serde_json::to_vec(&(
        "semantic-native-admission-recording-v1",
        &job.command.request_id,
        &job.command.file_envelope,
    ))
    .map_err(|_| "invalid semantic recording admission")?;
    Ok(Arc::new(OfflineCtcProvider {
        identity: format!(
            "{configuration}:admission-recording-v1:{}",
            content_hash(&admission)
        ),
        config: semantic_config(config),
        job: job.clone(),
        platform,
        stages: app.native_stage_repo(),
        queue: app.processing_queue_repo(),
        cancellation: app.cancellation_token(),
        #[cfg(windows)]
        file_proofs: Arc::new(verified_inputs::JobFileProofs::new(job)),
    }))
}

struct OfflineCtcProvider {
    identity: String,
    config: NativeCtcConfig,
    job: ProcessingJob,
    platform: Option<Arc<dyn NativeAudioPlatform>>,
    stages: Arc<dyn NativeStageRepo>,
    queue: Arc<dyn ProcessingQueueRepo>,
    cancellation: CancellationToken,
    #[cfg(windows)]
    file_proofs: Arc<verified_inputs::JobFileProofs>,
}
impl OfflineCtcProvider {
    fn delegate(
        &self,
        bytes: &[u8],
        allow_bind: bool,
    ) -> Result<Option<NativeCtcProvider>, ProviderError> {
        let input: LocalAlignmentRequest = serde_json::from_slice(bytes)
            .map_err(|_| not_sent("invalid offline alignment request"))?;
        if !semantic_window::valid_operation(&input)
            || input.audio_path.is_empty()
            || input.source_hash.len() != 64
            || !input.source_hash.bytes().all(|v| v.is_ascii_hexdigit())
        {
            return Err(not_sent("invalid offline alignment request"));
        }
        let control = ProcessControl::from_shared_cancel(self.cancellation.shared_flag());
        let mut binding = self
            .stages
            .alignment_model(&self.job.command.request_id)
            .map_err(|_| not_sent("native alignment admission unavailable"))?;
        if binding.is_none() && !allow_bind {
            return Ok(None);
        }
        if binding
            .as_ref()
            .is_some_and(|value| value.evaluation != self.config.evaluation)
        {
            return Err(not_sent("native alignment evaluation policy changed"));
        }
        let platform = self.platform.clone().ok_or_else(|| {
            if allow_bind {
                not_sent("alignment_runtime_unavailable")
            } else {
                ProviderError::Ambiguous {
                    task_ref: self.job.command.request_id.clone(),
                }
            }
        })?;
        if self
            .config
            .evaluation
            .is_some_and(|evaluation| !platform.supports_alignment_evaluation_policy(evaluation))
        {
            return Err(not_sent("alignment_evaluation_unavailable"));
        }
        if binding.is_none() {
            if self.cancellation.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            // Unlike TXT import, transient absence is never a permanent
            // alignment_unavailable binding or a completed reading response.
            #[cfg(windows)]
            let model = self.file_proofs.model(
                &self.job,
                &self
                    .config
                    .model_path
                    .canonicalize()
                    .map_err(|_| not_sent("alignment_model_unavailable"))?,
                None,
                &control,
            )?;
            #[cfg(not(windows))]
            let model = file_ref(&self.config.model_path, &control).map_err(|_| {
                if self.cancellation.is_cancelled() {
                    ProviderError::Cancelled
                } else {
                    not_sent("alignment_model_unavailable")
                }
            })?;
            let recipe_hash = platform
                .alignment_recipe_hash_for(self.config.evaluation)
                .map_err(|_| not_sent("alignment_runtime_unavailable"))?;
            let envelope = self
                .job
                .command
                .file_envelope
                .as_deref()
                .ok_or_else(|| not_sent("offline alignment file admission missing"))?;
            let candidate = NativeAlignmentBinding {
                model,
                recipe_hash,
                acoustic: self
                    .config
                    .acoustic
                    .as_ref()
                    .map(|config| {
                        #[cfg(windows)]
                        let model = self.file_proofs.model(
                            &self.job,
                            &config
                                .model_path
                                .canonicalize()
                                .map_err(|_| not_sent("alignment_model_unavailable"))?,
                            None,
                            &control,
                        )?;
                        #[cfg(not(windows))]
                        let model = file_ref(&config.model_path, &control)
                            .map_err(|_| not_sent("alignment_model_unavailable"))?;
                        Ok::<_, ProviderError>(linewise_core::native_stage::NativeAcousticConfig {
                            model,
                            policy: config.policy,
                        })
                    })
                    .transpose()?,
                evaluation: self.config.evaluation,
            };
            if !candidate.validate() {
                return Err(not_sent("invalid offline alignment binding"));
            }
            if self.cancellation.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            binding = Some(
                self.stages
                    .bind_alignment_model(&self.job.command.request_id, envelope, &candidate)
                    .map_err(|_| not_sent("offline alignment admission changed"))?,
            );
        }
        let binding = binding.ok_or_else(|| not_sent("offline alignment admission missing"))?;
        let stage_id = semantic_window::stage_id(&input, &binding)?;
        let records = self
            .stages
            .list_for_job(&self.job.command.request_id)
            .map_err(|_| not_sent("native alignment records unavailable"))?;
        // A stopped artifact must remain recoverable with its exact original
        // PCM reference even if installed model/runtime files have disappeared.
        let pcm = if let Some(old) = records
            .iter()
            .rev()
            .find(|record| record.key.stage_id == stage_id)
        {
            let NativeStageOperation::Align { pcm, .. } = &old.request.operation else {
                return Err(not_sent("offline alignment stage changed"));
            };
            pcm.clone()
        } else if input.semantic_window.is_some() {
            #[cfg(windows)]
            {
                let proof = self.file_proofs.pcm(
                    &self.job,
                    Path::new(&input.audio_path),
                    &input.source_hash,
                    &control,
                )?;
                semantic_window::prepare_pcm_pinned(
                    &input,
                    &self.config.job_root,
                    &stage_id,
                    &control,
                    &proof,
                )?
            }
            #[cfg(not(windows))]
            {
                semantic_window::prepare_pcm(&input, &self.config.job_root, &stage_id, &control)?
            }
        } else {
            file_ref(Path::new(&input.audio_path), &control).map_err(|_| {
                if self.cancellation.is_cancelled() {
                    ProviderError::Cancelled
                } else {
                    not_sent("offline alignment PCM unavailable")
                }
            })?
        };
        if input.semantic_window.is_none()
            && (pcm.sha256 != input.source_hash || pcm.path != input.audio_path)
        {
            return Err(not_sent("native alignment PCM identity changed"));
        }
        Ok(Some(NativeCtcProvider {
            identity: self.identity.clone(),
            binding,
            pcm,
            job: self.job.clone(),
            root: self.config.job_root.join("native"),
            broker: format!(
                "offline-ctc-v1:{}",
                content_hash(
                    &serde_json::to_vec(&(
                        &self.job.command.request_id,
                        &self.job.worker,
                        self.job.generation
                    ))
                    .map_err(|_| not_sent("invalid native alignment execution"))?
                )
            ),
            platform,
            stages: self.stages.clone(),
            queue: self.queue.clone(),
            cancellation: self.cancellation.clone(),
            strict_readiness: true,
            #[cfg(windows)]
            file_proofs: Some(self.file_proofs.clone()),
            semantic_input: input.semantic_window.as_ref().map(|_| input.clone()),
        }))
    }
}
#[async_trait]
impl RawProvider for OfflineCtcProvider {
    fn identity(&self) -> &str {
        &self.identity
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn preflight_fresh_local(&self, bytes: &[u8]) -> Result<(), ProviderError> {
        if acoustic_only::input(bytes).is_some() {
            return Ok(());
        }
        let result = match self.delegate(bytes, true) {
            Ok(Some(provider)) => provider.preflight_fresh_local(bytes).await,
            Ok(None) => Err(not_sent("offline alignment admission missing")),
            Err(error) => Err(error),
        };
        match result {
            Err(error) if semantic_window::unavailable(bytes, &error).is_some() => Ok(()),
            other => other,
        }
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        if let Some(input) = acoustic_only::input(bytes) {
            return acoustic_only::run(self, &input);
        }
        let result = match self.delegate(bytes, true) {
            Ok(Some(provider)) => provider.send(task, bytes).await,
            Ok(None) => Err(not_sent("offline alignment admission missing")),
            Err(error) => Err(error),
        };
        match result {
            Err(error) => semantic_window::unavailable(bytes, &error).ok_or(error),
            other => other,
        }
    }
    async fn continue_local_chunks(
        &self,
        task: &str,
        bytes: &[u8],
    ) -> Option<Result<Vec<u8>, ProviderError>> {
        if let Some(input) = acoustic_only::input(bytes) {
            return match acoustic_only::saved(self, &input) {
                Ok(Some(raw)) => Some(Ok(raw)),
                Ok(None) => None,
                Err(error) => Some(Err(error)),
            };
        }
        if let Ok(input) = serde_json::from_slice::<LocalAlignmentRequest>(bytes) {
            if input.semantic_window.is_some() {
                match semantic_window::saved_original(
                    self.stages.as_ref(),
                    &self.job,
                    &input,
                    self.config.evaluation,
                ) {
                    Ok(Some(saved)) => return Some(Ok(saved.raw)),
                    Ok(None) => {}
                    Err(error) => return Some(Err(error)),
                }
            }
        }
        match self.delegate(bytes, false) {
            Ok(Some(provider)) => provider.continue_local_chunks(task, bytes).await,
            Ok(None) => None,
            Err(error) => Some(Err(error)),
        }
    }
    fn decode_response_for(&self, bytes: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        if let Some(input) = acoustic_only::input(bytes) {
            return acoustic_only::decode(self, &input, raw);
        }
        let input: LocalAlignmentRequest =
            serde_json::from_slice(bytes).map_err(|_| "invalid saved offline alignment request")?;
        if input.semantic_window.is_some() {
            if semantic_window::validate_unavailable(&input, raw)? {
                return Ok(raw.to_vec());
            }
            let saved = semantic_window::saved_original(
                self.stages.as_ref(),
                &self.job,
                &input,
                self.config.evaluation,
            )
            .map_err(|_| "semantic_alignment_saved_admission_changed")?
            .ok_or("semantic_alignment_saved_admission_missing")?;
            if saved.raw != raw {
                return Err("semantic_alignment_original_changed".into());
            }
            return semantic_window::decode(&input, raw, &saved.record, &saved.binding);
        }
        crate::native_alignment_report::strict_payload(raw, &input, self.config.evaluation)
    }
}
fn alignment_stage_id() -> String {
    content_hash(b"native-text-align-onnx-v1")
}

struct NativeCtcProvider {
    identity: String,
    binding: NativeAlignmentBinding,
    pcm: NativeFileRef,
    job: ProcessingJob,
    root: PathBuf,
    broker: String,
    platform: Arc<dyn NativeAudioPlatform>,
    stages: Arc<dyn NativeStageRepo>,
    queue: Arc<dyn ProcessingQueueRepo>,
    cancellation: CancellationToken,
    strict_readiness: bool,
    #[cfg(windows)]
    file_proofs: Option<Arc<verified_inputs::JobFileProofs>>,
    semantic_input: Option<LocalAlignmentRequest>,
}
fn not_sent(message: &str) -> ProviderError {
    ProviderError::NotSent {
        cause: NotSentCause::InvalidInput {
            detail: message.into(),
        },
    }
}
impl NativeCtcProvider {
    fn fresh_unavailable(&self, stage_id: &str) -> Result<Option<&'static str>, ProviderError> {
        let records = self
            .stages
            .list_for_job(&self.job.command.request_id)
            .map_err(|_| not_sent("native records unavailable"))?;
        if records.iter().any(|r| {
            (self.semantic_input.is_none() || r.key.stage_id == stage_id)
                && r.state != linewise_core::native_stage::NativeStageState::Stopped
        }) {
            return Err(ProviderError::Ambiguous {
                task_ref: self.job.command.request_id.clone(),
            });
        }
        let current = self
            .queue
            .get(&self.job.command.request_id)
            .map_err(|_| not_sent("native queue unavailable"))?
            .ok_or_else(|| not_sent("native queue missing"))?;
        if current.worker != self.job.worker || current.generation != self.job.generation {
            return Err(not_sent("native worker ownership changed"));
        }
        if self.cancellation.is_cancelled() || current.cancel_requested {
            return Err(ProviderError::Cancelled);
        }
        if !matches!(
            current.state,
            linewise_core::TaskLifecycle::Active | linewise_core::TaskLifecycle::Restoring
        ) {
            return Err(not_sent("native queue is not executing"));
        }
        // This is only a fresh no-dispatch capability observation. It never
        // grants exit evidence for old permits or recovers a missing raw.
        let model_available = std::fs::metadata(&self.binding.model.path)
            .is_ok_and(|m| m.is_file() && m.len() == self.binding.model.byte_len);
        if !model_available {
            return Ok(Some("alignment_model_unavailable"));
        }
        if self.strict_readiness {
            let control = ProcessControl::from_shared_cancel(self.cancellation.shared_flag());
            #[cfg(windows)]
            let held = if let Some(proofs) = &self.file_proofs {
                let model = proofs.model(
                    &self.job,
                    Path::new(&self.binding.model.path),
                    Some(&self.binding.model.sha256),
                    &control,
                )?;
                if model != self.binding.model {
                    return Ok(Some("alignment_model_changed"));
                }
                if let Some(acoustic) = &self.binding.acoustic {
                    let model = proofs.model(
                        &self.job,
                        Path::new(&acoustic.model.path),
                        Some(&acoustic.model.sha256),
                        &control,
                    )?;
                    if model != acoustic.model {
                        return Ok(Some("alignment_model_changed"));
                    }
                }
                Some(model.sha256)
            } else {
                None
            };
            #[cfg(not(windows))]
            let held: Option<String> = None;
            let hash = if let Some(hash) = held {
                hash
            } else {
                linewise_media::checksum::file_sha256(Path::new(&self.binding.model.path), &control)
                    .map_err(|_| {
                        if self.cancellation.is_cancelled() {
                            ProviderError::Cancelled
                        } else {
                            not_sent("alignment_model_unavailable")
                        }
                    })?
            };
            if hash != self.binding.model.sha256 {
                return Ok(Some("alignment_model_changed"));
            }
        }
        if self
            .platform
            .alignment_recipe_hash_for(self.binding.evaluation)
            .ok()
            .as_deref()
            != Some(self.binding.recipe_hash.as_str())
        {
            return Ok(Some("alignment_runtime_unavailable"));
        }
        Ok(None)
    }
    fn request(&self, bytes: &[u8]) -> Result<NativeStageRequest, ProviderError> {
        let input: LocalAlignmentRequest =
            serde_json::from_slice(bytes).map_err(|_| not_sent("invalid alignment request"))?;
        if let Some(expected) = &self.semantic_input {
            if serde_json::to_vec(&input).ok() != serde_json::to_vec(expected).ok() {
                return Err(not_sent("semantic alignment scope changed"));
            }
        } else if input.operation != "align_text"
            || input.semantic_window.is_some()
            || input.source_hash != self.pcm.sha256
            || input.audio_path != self.pcm.path
        {
            return Err(not_sent("native alignment PCM identity changed"));
        }
        NativeStageRequest::new(
            semantic_window::stage_id(&input, &self.binding)?,
            NativeStageOperation::Align {
                pcm: self.pcm.clone(),
                model: self.binding.model.clone(),
                acoustic: self.binding.acoustic.clone(),
                evaluation: self.binding.evaluation,
                sentences: input.sentences,
                language: input.language,
            },
        )
        .map_err(not_sent)
    }
    fn driver(&self) -> Result<NativeStageDriver, ProviderError> {
        NativeStageDriver::new(
            self.stages.clone(),
            self.queue.clone(),
            deferred_stage_port(self.platform.clone()),
            &self.root,
            self.broker.clone(),
        )
        .map_err(|_| not_sent("native alignment storage unavailable"))
    }
    fn recorded_raw(&self, request: &NativeStageRequest) -> Result<Option<Vec<u8>>, ProviderError> {
        let records = self
            .stages
            .list_for_job(&self.job.command.request_id)
            .map_err(|_| not_sent("native records unavailable"))?;
        if let Some(old) = records
            .iter()
            .rev()
            .find(|r| r.key.stage_id == request.stage_id)
        {
            if old.request != *request {
                return Err(not_sent("native alignment request changed"));
            }
            if old.state == linewise_core::native_stage::NativeStageState::Stopped
                && (old.artifact.is_some() || std::path::Path::new(&old.output_path).is_file())
            {
                let result = self
                    .driver()?
                    .run(&self.job, request.clone(), self.cancellation.clone())
                    .map_err(|_| ProviderError::Ambiguous {
                        task_ref: self.job.command.request_id.clone(),
                    })?;
                return Ok(result.raw);
            }
        }
        Ok(None)
    }
}
#[async_trait]
impl RawProvider for NativeCtcProvider {
    fn identity(&self) -> &str {
        &self.identity
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn preflight_fresh_local(&self, bytes: &[u8]) -> Result<(), ProviderError> {
        let request = self.request(bytes)?;
        if let Some(reason) = self.fresh_unavailable(&request.stage_id)? {
            if self.strict_readiness {
                return Err(not_sent(reason));
            }
        }
        Ok(())
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let request = self.request(bytes)?;
        if let Some(raw) = self.recorded_raw(&request)? {
            return Ok(raw);
        }
        if let Some(reason) = self.fresh_unavailable(&request.stage_id)? {
            if self.strict_readiness {
                return Err(not_sent(reason));
            }
            return serde_json::to_vec(
                &serde_json::json!({"status":"unsupported","subtitle":null,"reason":reason}),
            )
            .map_err(|_| not_sent("cannot encode native capability observation"));
        }
        let result = self
            .driver()?
            .run_with_admission(&self.job, request, self.cancellation.clone(), |record| {
                let processes = self
                    .platform
                    .processes()
                    .map_err(|_| NativeDriverError::InvalidRequest)?;
                self.stages
                    .bind_execution_process(&record.key, record.revision, &processes)
                    .map_err(|_| NativeDriverError::Storage)?;
                Ok(())
            })
            .map_err(|error| match error {
                NativeDriverError::Cancelled => ProviderError::Cancelled,
                NativeDriverError::InputChanged | NativeDriverError::InvalidRequest => {
                    not_sent("native alignment input or admission unavailable")
                }
                _ => ProviderError::Ambiguous {
                    task_ref: task.into(),
                },
            })?;
        // Driver already saved exact raw and confirmed actual exit, including
        // any complete late response. App still decides cancellation afterwards.
        if let Some(raw) = result.raw {
            return Ok(raw);
        }
        if result.outcome == NativeOutcome::Cancelled {
            return Err(ProviderError::Cancelled);
        }
        Err(ProviderError::Ambiguous {
            task_ref: task.into(),
        })
    }
    async fn continue_local_chunks(
        &self,
        _: &str,
        bytes: &[u8],
    ) -> Option<Result<Vec<u8>, ProviderError>> {
        // This is only a saved-artifact bridge across executor's Sent/raw ACK
        // gap. No stopped artifact means no new whole alignment dispatch.
        let request = match self.request(bytes) {
            Ok(r) => r,
            Err(e) => return Some(Err(e)),
        };
        match self.recorded_raw(&request) {
            Ok(Some(raw)) => Some(Ok(raw)),
            Ok(None) => None,
            Err(e) => Some(Err(e)),
        }
    }
    fn decode_response_for(&self, bytes: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        let input: LocalAlignmentRequest =
            serde_json::from_slice(bytes).map_err(|_| "invalid saved alignment request")?;
        if input.semantic_window.is_some() {
            let request = self
                .request(bytes)
                .map_err(|_| "semantic_alignment_request_changed")?;
            let records = self
                .stages
                .list_for_job(&self.job.command.request_id)
                .map_err(|_| "semantic_alignment_saved_stage_unavailable")?;
            let record = records
                .iter()
                .rev()
                .find(|record| record.request == request)
                .ok_or("semantic_alignment_saved_stage_missing")?;
            let saved = self
                .stages
                .raw(&record.key)
                .map_err(|_| "semantic_alignment_saved_original_unavailable")?
                .ok_or("semantic_alignment_saved_original_missing")?;
            if saved != raw {
                return Err("semantic_alignment_original_changed".into());
            }
            return semantic_window::decode(&input, &saved, record, &self.binding);
        }
        if matches!(
            self.binding.evaluation,
            Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { .. })
        ) {
            let request = self
                .request(bytes)
                .map_err(|_| "sentence_boundary_v2_request_changed")?;
            let records = self
                .stages
                .list_for_job(&self.job.command.request_id)
                .map_err(|e| e.to_string())?;
            let record = records
                .iter()
                .rev()
                .find(|record| record.request == request);
            let Some(record) = record else {
                // A fresh no-dispatch capability observation is saved by the
                // ordinary local executor, without fabricating a native stage.
                // It cannot stand in for an unknown or completed native call.
                let capability: linewise_media::alignment::AlignmentResponse =
                    serde_json::from_slice(raw)
                        .map_err(|_| "sentence_boundary_v2_saved_stage_missing")?;
                if capability.status == linewise_media::alignment::AlignmentStatus::Unsupported
                    && capability.subtitle.is_none()
                    && matches!(
                        capability.reason.as_deref(),
                        Some(
                            "alignment_model_unavailable"
                                | "alignment_model_changed"
                                | "alignment_runtime_unavailable"
                        )
                    )
                {
                    return Ok(raw.to_vec());
                }
                return Err("sentence_boundary_v2_saved_stage_missing".into());
            };
            let saved = self
                .stages
                .raw(&record.key)
                .map_err(|e| e.to_string())?
                .ok_or("sentence_boundary_v2_saved_original_missing")?;
            if saved != raw {
                return Err("sentence_boundary_v2_original_changed".into());
            }
            return crate::native_sentence_boundary_report::decode_saved(
                &saved,
                &input,
                &self.binding,
                record,
            );
        }
        crate::native_alignment_report::strict_payload(raw, &input, self.binding.evaluation)
    }
}

pub const OFFLINE_TEXT_FILE_OPERATION: &str = "process_offline_native_text_file";

pub(crate) fn offline_text_identity() -> String {
    OfflineTextPolicy::EnglishOfflineSentencesV1.processing_identity()
}

fn offline_text_policy(config: &NativeCtcConfig) -> Result<OfflineTextPolicy, String> {
    match config.evaluation {
        Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { policy }) => {
            policy.validate().map_err(str::to_owned)?;
            Ok(OfflineTextPolicy::EnglishSentenceBoundariesV2 { policy })
        }
        _ => Ok(OfflineTextPolicy::EnglishOfflineSentencesV1),
    }
}

pub(crate) fn offline_text_identity_for(config: &NativeCtcConfig) -> Result<String, String> {
    match offline_text_policy(config)? {
        OfflineTextPolicy::EnglishOfflineSentencesV1 => Ok(offline_text_identity()),
        policy => Ok(policy.processing_identity()),
    }
}

pub(crate) fn offline_text_operation(config: &NativeCtcConfig) -> &'static str {
    if matches!(
        config.evaluation,
        Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { .. })
    ) {
        "process_offline_native_text_file_v2"
    } else {
        OFFLINE_TEXT_FILE_OPERATION
    }
}

pub async fn import_text(
    app: &mut App,
    request: TextFileRequest,
    config: NativeCtcConfig,
    job: &ProcessingJob,
    platform: Arc<dyn NativeAudioPlatform>,
    now: i64,
) -> Result<CommandResult, String> {
    import_text_mode(app, request, config, job, platform, now, false).await
}

pub async fn import_offline_text(
    app: &mut App,
    request: TextFileRequest,
    config: NativeCtcConfig,
    job: &ProcessingJob,
    platform: Arc<dyn NativeAudioPlatform>,
    now: i64,
) -> Result<CommandResult, String> {
    import_text_mode(app, request, config, job, platform, now, true).await
}

async fn import_text_mode(
    app: &mut App,
    request: TextFileRequest,
    config: NativeCtcConfig,
    job: &ProcessingJob,
    platform: Arc<dyn NativeAudioPlatform>,
    now: i64,
    offline: bool,
) -> Result<CommandResult, String> {
    app.check_cancelled().map_err(|e| e.to_string())?;
    if !offline
        && matches!(
            config.evaluation,
            Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { .. })
        )
    {
        return Err("sentence boundaries v2 requires explicit offline text processing".into());
    }
    let policy = offline_text_policy(&config)?;
    let sentence_boundaries_v2 = matches!(
        policy,
        OfflineTextPolicy::EnglishSentenceBoundariesV2 { .. }
    );
    let mut accepted = if offline {
        crate::file_commands::accept_with_reader(
            app.file_command_reader(),
            &offline_text_identity_for(&config)?,
            &request.idempotency_key,
            offline_text_operation(&config),
            &request,
            &config,
            now,
        )?
    } else {
        crate::file_commands::accept(
            app,
            &request.idempotency_key,
            (
                linewise_core::processing_queue::ProcessingOperation::TextFile,
                "process_native_text_file",
            ),
            &request,
            &config,
            now,
        )?
    };
    // Success is published only after media completion, so replay needs no
    // model, source, JVM, runtime recipe or second native invocation.
    if let Some(result) = accepted.result.take() {
        return Ok(result);
    }
    let cancellation = app.cancellation_token();
    let control = ProcessControl::from_shared_cancel(cancellation.shared_flag());
    let text_path = accepted
        .capture(
            "text",
            Some(&request.source_path),
            Some(16 * 1024 * 1024),
            &control,
        )?
        .ok_or("text input missing")?;
    let source_audio = accepted.capture(
        "audio",
        request.audio_path.as_deref().filter(|p| p.is_file()),
        None,
        &control,
    )?;
    let mut source = Vec::new();
    std::fs::File::open(text_path)
        .and_then(|f| f.take(16 * 1024 * 1024 + 1).read_to_end(&mut source))
        .map_err(|_| "text input unreadable")?;
    if source.len() > 16 * 1024 * 1024 {
        return Err("text input exceeds size limit".into());
    }
    let stages = app.native_stage_repo();
    let binding = stages
        .alignment_model(&request.idempotency_key)
        .map_err(|e| e.to_string())?;
    let unavailable = stages
        .alignment_unavailable(&request.idempotency_key)
        .map_err(|e| e.to_string())?;
    if binding.is_none() && unavailable.is_none() {
        return Err("native model admission missing".into());
    }
    if binding
        .as_ref()
        .is_some_and(|binding| binding.evaluation != config.evaluation)
    {
        return Err("native alignment evaluation policy changed".into());
    }
    let broker = format!(
        "native-ctc-v1:{}",
        content_hash(
            &serde_json::to_vec(&(&job.command.request_id, &job.worker, job.generation))
                .map_err(|_| "invalid native worker")?
        )
    );
    let root = config.job_root.join("native");
    let pcm = if let Some(audio) = source_audio.as_ref().filter(|_| {
        binding.is_some()
            && linewise_media::alignment::CtcAlignmentRuntime::supports_language(&request.language)
    }) {
        if platform.uses_host_source_decoder() {
            let decode = config
                .decode
                .clone()
                .unwrap_or(crate::speech::SourceDecodeConfig {
                    ffmpeg: PathBuf::new(),
                    ffprobe: None,
                    job_root: config.job_root.join("decode"),
                });
            let prepared = crate::speech::prepare_source(audio, &decode, &control)?;
            Some(file_ref(&prepared.path, &control)?)
        } else {
            let decode = NativeStageRequest::new(
                content_hash(b"native-text-source-decode-v1"),
                NativeStageOperation::Decode {
                    source: file_ref(audio, &control)?,
                },
            )
            .map_err(str::to_owned)?;
            let driver = NativeStageDriver::new(
                stages.clone(),
                app.processing_queue_repo(),
                deferred_stage_port(platform.clone()),
                &root,
                broker.clone(),
            )
            .map_err(|_| "native decoder unavailable")?;
            let decoded = driver.run_with_admission(job, decode, cancellation.clone(), |record| {
                let processes = platform
                    .processes()
                    .map_err(|_| NativeDriverError::InvalidRequest)?;
                stages
                    .bind_execution_process(&record.key, record.revision, &processes)
                    .map_err(|_| NativeDriverError::Storage)?;
                Ok(())
            });
            match decoded {
                Ok(decoded) => decoded.record.artifact.map(|a| a.file),
                Err(error) => {
                    app.check_cancelled().map_err(|e| e.to_string())?;
                    let unresolved = stages
                        .list_for_job(&request.idempotency_key)
                        .map_err(|e| e.to_string())?
                        .iter()
                        .any(|r| r.state != linewise_core::native_stage::NativeStageState::Stopped);
                    if unresolved
                        || matches!(
                            error,
                            NativeDriverError::Storage
                                | NativeDriverError::OwnershipChanged
                                | NativeDriverError::PreviousStageUnresolved
                                | NativeDriverError::PublishedArtifactNeedsRecovery
                        )
                    {
                        return Err(format!("native text decode: {error:?}"));
                    }
                    None
                }
            }
        }
    } else {
        None
    };
    let alignment: Option<Arc<dyn RawProvider>> = pcm.as_ref().map(|pcm| {
        let identity = format!(
            "local-ctc-onnx-v1:{}",
            content_hash(
                &serde_json::to_vec(binding.as_ref().expect("ready alignment"))
                    .expect("validated alignment binding")
            )
        );
        Arc::new(NativeCtcProvider {
            identity,
            binding: binding
                .clone()
                .expect("PCM is constructed only for ready alignment"),
            pcm: pcm.clone(),
            job: job.clone(),
            root,
            broker,
            platform,
            stages: stages.clone(),
            queue: app.processing_queue_repo(),
            cancellation,
            strict_readiness: false,
            #[cfg(windows)]
            file_proofs: None,
            semantic_input: None,
        }) as Arc<dyn RawProvider>
    });
    let pcm_info = pcm
        .as_ref()
        .map(|p| {
            if sentence_boundaries_v2 && file_ref(Path::new(&p.path), &control)? != *p {
                return Err("decoded alignment PCM changed".to_owned());
            }
            wav::inspect(Path::new(&p.path)).map_err(|e| e.to_string())
        })
        .transpose()?;
    let audio_duration_ms = pcm_info.as_ref().map(|info| {
        if sentence_boundaries_v2 {
            linewise_media::ctc_evaluation::duration_ms(info.frames, info.sample_rate_hz)
        } else {
            info.duration_ms()
        }
    });
    let _binding = accepted.bind(app)?;
    let process_request = ProcessTextRequest {
        idempotency_key: request.idempotency_key,
        source,
        language: request.language,
        audio_path: pcm.as_ref().map(|p| p.path.clone()).or_else(|| {
            source_audio
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
        }),
        audio_hash: pcm.as_ref().map(|p| p.sha256.clone()),
        audio_duration_ms,
    };
    if sentence_boundaries_v2 {
        let media = pcm
            .as_ref()
            .zip(pcm_info.as_ref())
            .map(|(pcm, info)| SentenceBoundaryMedia {
                pcm: linewise_app::playback::AuditionMedia {
                    path: pcm.path.clone(),
                    sha256: pcm.sha256.clone(),
                    sample_rate_hz: info.sample_rate_hz,
                    channels: info.channels,
                    frames: info.frames,
                },
                source_media_path: source_audio
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned()),
            });
        return app
            .process_offline_text_with_policy_and_media(
                process_request,
                alignment,
                policy,
                media,
                now,
            )
            .await
            .map_err(|error| error.to_string());
    }
    let complete = |app: &App, result: &CommandResult| {
        if app.course(&result.material_id)?.reading_only {
            return Ok(());
        }
        let pcm = pcm
            .as_ref()
            .ok_or_else(|| linewise_app::AppError::Invalid("aligned PCM missing".into()))?;
        let source = source_audio
            .as_ref()
            .ok_or_else(|| linewise_app::AppError::Invalid("sealed source audio missing".into()))?;
        attach_text_media(
            app,
            result,
            std::path::Path::new(&pcm.path),
            &pcm.sha256,
            source,
            &config.job_root.join("media"),
        )
        .map_err(linewise_app::AppError::Invalid)?;
        if binding
            .as_ref()
            .is_some_and(|binding| binding.acoustic.is_some())
        {
            attach_acoustic_ranges(app, result, stages.as_ref(), &job.command.request_id)
                .map_err(linewise_app::AppError::Invalid)?;
        }
        Ok(())
    };
    let result = if offline {
        app.process_offline_text_with_completion(process_request, alignment, now, complete)
            .await
    } else {
        app.process_text_with_alignment_policy(
            process_request,
            alignment,
            now,
            linewise_app::text_import::AlignmentFailurePolicy::PreserveNativeFailure,
            complete,
        )
        .await
    };
    result.map_err(|error| error.to_string())
}

fn attach_acoustic_ranges(
    app: &App,
    result: &CommandResult,
    stages: &dyn NativeStageRepo,
    request_id: &str,
) -> Result<(), String> {
    let records = stages.list_for_job(request_id).map_err(|e| e.to_string())?;
    let record = records
        .iter()
        .rev()
        .find(|record| {
            record.state == linewise_core::native_stage::NativeStageState::Stopped
                && matches!(record.request.operation, NativeStageOperation::Align { .. })
                && record.artifact.is_some()
        })
        .ok_or("saved acoustic alignment missing")?;
    let artifact = &record
        .artifact
        .as_ref()
        .ok_or("saved alignment artifact missing")?
        .file;
    let control = ProcessControl::from_shared_cancel(app.cancellation_token().shared_flag());
    if file_ref(std::path::Path::new(&artifact.path), &control)? != *artifact {
        return Err("saved acoustic alignment changed".into());
    }
    let raw = std::fs::read(&artifact.path).map_err(|_| "saved acoustic alignment unreadable")?;
    let NativeStageOperation::Align {
        pcm,
        sentences,
        language,
        evaluation,
        ..
    } = &record.request.operation
    else {
        return Err("saved acoustic stage is not alignment".into());
    };
    let strict = crate::native_alignment_report::strict_payload(
        &raw,
        &LocalAlignmentRequest {
            operation: "align_text".into(),
            semantic_window: None,
            audio_path: pcm.path.clone(),
            source_hash: pcm.sha256.clone(),
            sentences: sentences.clone(),
            language: language.clone(),
        },
        *evaluation,
    )?;
    let response: linewise_media::alignment::AlignmentResponse =
        serde_json::from_slice(&strict).map_err(|_| "saved acoustic alignment invalid")?;
    let material = app
        .material(&result.material_id)
        .map_err(|e| e.to_string())?
        .ok_or("acoustic material missing")?;
    if response.subtitle.as_ref() != Some(&material.raw) {
        return Err("saved acoustic evidence differs from current material".into());
    }
    let boundaries = response
        .acoustic_boundaries
        .ok_or("saved acoustic ranges missing")?;
    let mut assets = app
        .media_assets(&result.material_id)
        .map_err(|e| e.to_string())?
        .ok_or("acoustic audio assets missing")?;
    let duration = assets
        .contract
        .source_pcm_samples
        .saturating_mul(1000)
        .div_ceil(u64::from(assets.contract.sample_rate_hz));
    boundaries.validate(duration).map_err(str::to_owned)?;
    let identity = crate::media::acoustic_media_identity(
        app,
        &result.material_id,
        std::path::Path::new(&assets.raw_audio_path),
        &control,
    )?;
    let NativeStageOperation::Align { pcm, .. } = &record.request.operation else {
        return Err("saved acoustic stage is not alignment".into());
    };
    if identity.pcm_sha256 != pcm.sha256 {
        return Err("saved acoustic PCM differs from attached audio".into());
    }
    assets.acoustic_media_identity = Some(identity);
    assets.acoustic_boundaries = Some(boundaries);
    app.register_media(&assets).map_err(|e| e.to_string())
}
