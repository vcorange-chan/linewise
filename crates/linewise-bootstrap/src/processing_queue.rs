//! Shared durable admission and an OS-exclusive synchronous worker. Transport
//! roots decide how to schedule this worker; provider retries remain in App.
use crate::{
    alignment::{CtcAlignmentConfig, TextFileRequest},
    file_commands::{accept_with_reader, AcceptedFiles},
    local_transcript::LocalTranscriptRequest,
    speech::{AudioFileRequest, WhisperConfig},
};
use linewise_app::{
    contract::ProcessSubtitleRequest,
    file_commands::{FileCommandReader, ProcessingServiceScope},
    offline_audio::{OfflineAudioExecution, OfflineAudioMode},
    preparation::{PreparationTranslationRecipe, PrepareCourseRequest},
    App, AppError,
};
use linewise_core::{
    cachekey::content_hash,
    ports::ProcessingQueueRepo,
    processing_queue::{
        ExclusiveWorkerProof, FailureKind, JobFailure, NewProcessingJob, ProcessingJob,
        ProcessingOperation, QueueSnapshot, WorkerLease,
    },
    TaskLifecycle,
};
use linewise_media::process::ProcessControl;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

/// Only non-secret typed requests are persisted. Runtime credentials stay in
/// the provider registry; a changed registry stops the original job explicitly.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ProcessingCommand {
    NativeAudioSource {
        request: AudioFileRequest,
        config: crate::native_audio::NativeAudioConfig,
    },
    Subtitle {
        request: ProcessSubtitleRequest,
    },
    SubtitleMedia {
        request: ProcessSubtitleRequest,
        config: crate::subtitle_media::SubtitleMediaConfig,
    },
    NativeSubtitleMedia {
        request: ProcessSubtitleRequest,
        config: crate::subtitle_media::SubtitleMediaConfig,
    },
    Text {
        request: linewise_app::text_import::ProcessTextRequest,
    },
    NativeTextFile {
        request: TextFileRequest,
        config: crate::native_alignment::NativeCtcConfig,
    },
    OfflineNativeTextFile {
        request: TextFileRequest,
        config: crate::native_alignment::NativeCtcConfig,
    },
    TextFile {
        request: TextFileRequest,
        config: Option<CtcAlignmentConfig>,
    },
    AudioSource {
        request: AudioFileRequest,
        config: WhisperConfig,
    },
    AudioPcm {
        request: AudioFileRequest,
        config: WhisperConfig,
    },
    LocalTranscript {
        request: LocalTranscriptRequest,
    },
    Prepare {
        request: PrepareCourseRequest,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        translation_recipe: Option<PreparationTranslationRecipe>,
    },
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    version: u32,
    command: ProcessingCommand,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file_speech: Option<FileSpeechBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    course_batch_policy: Option<linewise_core::course_batches::CourseBatchPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recorded_text_batch_recipe: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    semantic_tail_recipe: Option<linewise_core::semantic_audio_identity::SemanticTailRecipe>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    semantic_alignment_fallback_recipe:
        Option<linewise_core::semantic_audio_identity::SemanticAlignmentFallbackRecipe>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    business_batch_window_recipe: Option<linewise_core::course_batches::BusinessBatchWindowRecipe>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_text_budget_recipe: Option<linewise_core::source_text_batch::SourceTextBudgetRecipe>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cloud_asr_scheduling_recipe: Option<linewise_core::course_batches::CloudAsrSchedulingRecipe>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    course_instance_recipe: Option<linewise_core::semantic_audio_identity::CourseInstanceRecipe>,
}
/// Non-secret execution identity captured before admission. Historical payloads
/// without this field keep their explicitly persisted local configuration.
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum FileSpeechBinding {
    Cloud { identity: String },
    LocalWhisper { identity: String },
}
fn referenced_text_recipe(recipe: Option<linewise_core::text_batch::BatchTextRecipe>) -> bool {
    matches!(
        recipe,
        Some(
            linewise_core::text_batch::BatchTextRecipe::ReferencedProcessedTextV6
                | linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV7
                | linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV8
        )
    )
}
fn cloud_asr_schedule_for_admission(
    previous: Option<&Payload>,
    speech: Option<&FileSpeechBinding>,
    policy: Option<linewise_core::course_batches::CourseBatchPolicy>,
    window: Option<linewise_core::course_batches::BusinessBatchWindowRecipe>,
) -> Option<linewise_core::course_batches::CloudAsrSchedulingRecipe> {
    if let Some(previous) = previous {
        return previous.cloud_asr_scheduling_recipe;
    }
    (matches!(speech, Some(FileSpeechBinding::Cloud { .. }))
        && policy.is_some()
        && window.is_some())
    .then_some(
        linewise_core::course_batches::CloudAsrSchedulingRecipe::IndependentSealedDeliveriesV1,
    )
}
impl ProcessingCommand {
    fn course_instance_for_admission(
        &self,
        previous: Option<&Payload>,
    ) -> Option<linewise_core::semantic_audio_identity::CourseInstanceRecipe> {
        if let Some(previous) = previous {
            return previous.course_instance_recipe;
        }
        self.accepts_semantic_tail().then_some(
            linewise_core::semantic_audio_identity::CourseInstanceRecipe::RequestScopedV1,
        )
    }
    fn accepts_semantic_tail(&self) -> bool {
        matches!(
            self,
            Self::AudioSource { .. } | Self::AudioPcm { .. } | Self::NativeAudioSource { .. }
        ) && matches!(
            self.audio_preparation().and_then(|s| s.text_batch_recipe),
            Some(
                linewise_core::text_batch::BatchTextRecipe::SemanticTextFirstV5
                    | linewise_core::text_batch::BatchTextRecipe::ReferencedProcessedTextV6
                    | linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV7
                    | linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV8
            )
        )
    }
    fn semantic_tail_for_admission(
        &self,
        previous: Option<&Payload>,
    ) -> Option<linewise_core::semantic_audio_identity::SemanticTailRecipe> {
        if let Some(previous) = previous {
            return previous.semantic_tail_recipe;
        }
        if !self.accepts_semantic_tail() {
            return None;
        }
        Some(
            if referenced_text_recipe(
                self.audio_preparation()
                    .and_then(|spec| spec.text_batch_recipe),
            ) {
                linewise_core::semantic_audio_identity::SemanticTailRecipe::HoldUnclaimedSuffixV2
            } else {
                linewise_core::semantic_audio_identity::SemanticTailRecipe::HoldLastGroupV1
            },
        )
    }
    fn accepts_business_batch_window(&self) -> bool {
        self.accepts_semantic_tail()
    }
    fn business_batch_window_for_admission(
        &self,
        previous: Option<&Payload>,
    ) -> Option<linewise_core::course_batches::BusinessBatchWindowRecipe> {
        if let Some(previous) = previous {
            return previous.business_batch_window_recipe;
        }
        self.accepts_business_batch_window()
            .then_some(linewise_core::course_batches::BusinessBatchWindowRecipe::TwentyMinutesV1)
    }
    fn source_text_budget_for_admission(
        &self,
        previous: Option<&Payload>,
        window: Option<linewise_core::course_batches::BusinessBatchWindowRecipe>,
    ) -> Option<linewise_core::source_text_batch::SourceTextBudgetRecipe> {
        if let Some(previous) = previous {
            return previous.source_text_budget_recipe;
        }
        (self.accepts_business_batch_window()
            && window
                == Some(linewise_core::course_batches::BusinessBatchWindowRecipe::TwentyMinutesV1))
        .then_some(
            linewise_core::source_text_batch::SourceTextBudgetRecipe::TwentyMinuteJointStreamV1,
        )
    }
    fn semantic_alignment_config(&self) -> Option<&crate::native_alignment::NativeCtcConfig> {
        if !self.accepts_semantic_tail() {
            return None;
        }
        match self {
            Self::AudioSource { config, .. } | Self::AudioPcm { config, .. } => {
                config.offline_alignment.as_ref()
            }
            Self::NativeAudioSource { config, .. } => config.offline_alignment.as_ref(),
            _ => None,
        }
    }
    fn accepts_semantic_alignment_fallback(&self) -> bool {
        self.semantic_alignment_config().is_some_and(|c| {
            !c.model_path.as_os_str().is_empty() && !c.job_root.as_os_str().is_empty()
        })
    }
    fn semantic_alignment_fallback_for_admission(
        &self,
        previous: Option<&Payload>,
    ) -> Option<linewise_core::semantic_audio_identity::SemanticAlignmentFallbackRecipe> {
        if let Some(previous) = previous {
            return previous.semantic_alignment_fallback_recipe;
        }
        self.accepts_semantic_alignment_fallback().then_some(
            linewise_core::semantic_audio_identity::SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsAndWordTargetsV2)
    }
    fn audio_preparation(&self) -> Option<&linewise_core::course_batches::CoursePreparationSpec> {
        match self {
            Self::AudioSource { request, .. }
            | Self::AudioPcm { request, .. }
            | Self::NativeAudioSource { request, .. } => request.preparation.as_ref(),
            _ => None,
        }
    }
    fn audio_sentence_policy(
        &self,
    ) -> Option<linewise_core::offline_sentences::SentenceUnitPolicy> {
        match self {
            Self::AudioSource { request, .. }
            | Self::AudioPcm { request, .. }
            | Self::NativeAudioSource { request, .. } => request.sentence_policy,
            _ => None,
        }
    }
    fn text_batch_selection(
        &self,
    ) -> Option<(bool, Option<linewise_core::text_batch::BatchTextRecipe>)> {
        match self {
            Self::AudioSource { request, .. }
            | Self::AudioPcm { request, .. }
            | Self::NativeAudioSource { request, .. } => request
                .preparation
                .as_ref()
                .map(|s| (!s.target_language.is_empty(), s.text_batch_recipe)),
            Self::Prepare { request, .. } => Some((
                !request.target_language.is_empty(),
                request.text_batch_recipe,
            )),
            _ => None,
        }
    }
    fn set_text_batch_recipe(&mut self, value: Option<linewise_core::text_batch::BatchTextRecipe>) {
        match self {
            Self::AudioSource { request, .. }
            | Self::AudioPcm { request, .. }
            | Self::NativeAudioSource { request, .. } => {
                if let Some(spec) = request.preparation.as_mut() {
                    spec.text_batch_recipe = value;
                }
            }
            Self::Prepare { request, .. } => request.text_batch_recipe = value,
            _ => {}
        }
    }
    fn validate_audio_preparation(&self) -> Result<(), String> {
        if let Some(spec) = self.audio_preparation() {
            spec.validate().map_err(str::to_owned)?;
            if matches!(self, Self::AudioSource { config, .. } | Self::AudioPcm { config, .. }
                if config.audio_text_policy() == crate::speech::AudioTextPolicy::PreserveEnglishSentencesV1)
            {
                return Err("offline original audio mode does not translate; select text services explicitly".into());
            }
        }
        Ok(())
    }
    pub fn request_id(&self) -> &str {
        match self {
            Self::Subtitle { request }
            | Self::SubtitleMedia { request, .. }
            | Self::NativeSubtitleMedia { request, .. } => &request.idempotency_key,
            Self::Text { request } => &request.idempotency_key,
            Self::TextFile { request, .. }
            | Self::NativeTextFile { request, .. }
            | Self::OfflineNativeTextFile { request, .. } => &request.idempotency_key,
            Self::AudioSource { request, .. }
            | Self::AudioPcm { request, .. }
            | Self::NativeAudioSource { request, .. } => &request.idempotency_key,
            Self::LocalTranscript { request } => &request.idempotency_key,
            Self::Prepare { request, .. } => &request.request_id,
        }
    }
    pub fn operation(&self) -> ProcessingOperation {
        match self {
            Self::Subtitle { .. }
            | Self::SubtitleMedia { .. }
            | Self::NativeSubtitleMedia { .. } => ProcessingOperation::Subtitle,
            Self::Text { .. } => ProcessingOperation::TextMemory,
            Self::TextFile { .. }
            | Self::NativeTextFile { .. }
            | Self::OfflineNativeTextFile { .. } => ProcessingOperation::TextFile,
            Self::AudioSource { .. } | Self::NativeAudioSource { .. } => {
                ProcessingOperation::AudioSource
            }
            Self::AudioPcm { .. } => ProcessingOperation::AudioPcm,
            Self::LocalTranscript { .. } => ProcessingOperation::LocalTranscript,
            Self::Prepare { .. } => ProcessingOperation::Prepare,
        }
    }
    /// Display metadata only; never serialized into the command or its identity.
    pub(crate) fn default_display_name(&self) -> Option<String> {
        let path = match self {
            Self::AudioSource { request, .. }
            | Self::AudioPcm { request, .. }
            | Self::NativeAudioSource { request, .. } => Some(request.pcm_path.as_path()),
            Self::TextFile { request, .. }
            | Self::NativeTextFile { request, .. }
            | Self::OfflineNativeTextFile { request, .. } => Some(
                request
                    .audio_path
                    .as_deref()
                    .unwrap_or(&request.source_path),
            ),
            Self::SubtitleMedia { config, .. } | Self::NativeSubtitleMedia { config, .. } => {
                Some(config.source_path.as_path())
            }
            Self::LocalTranscript { request } => {
                Some(request.source_path.as_deref().unwrap_or(&request.pcm_path))
            }
            Self::Subtitle { .. } | Self::Text { .. } | Self::Prepare { .. } => None,
        }?;
        // Windows paths can also arrive through headless on another host.
        let name = path
            .to_string_lossy()
            .rsplit(['/', '\\'])
            .next()?
            .to_owned();
        (!name.trim().is_empty()).then_some(name)
    }
    /// One explicit local-ASR identity for admission, file sealing and
    /// execution. Only ConfiguredTextServices binds the text registry; legacy
    /// and original-sentence identities retain their historical bytes.
    fn audio_identity(&self, text_identity: &str) -> Result<Option<String>, String> {
        let config = match self {
            Self::AudioSource { config, .. } | Self::AudioPcm { config, .. }
                if config.audio_text_policy().requires_local_asr() =>
            {
                config
            }
            _ => return Ok(None),
        };
        let provider = crate::speech::whisper_provider(config.clone())?;
        crate::speech::audio_processing_identity(config, provider.identity(), text_identity)
    }
    /// One local execution identity shared by admission, sealing and execution.
    /// The exact native configuration remains bound in payload and file envelope.
    fn explicit_identity(&self, text_identity: &str) -> Result<Option<String>, String> {
        if let Self::OfflineNativeTextFile { config, .. } = self {
            return crate::native_alignment::offline_text_identity_for(config).map(Some);
        }
        if matches!(self, Self::NativeTextFile { config, .. } if matches!(config.evaluation, Some(linewise_core::native_stage::NativeAlignmentEvaluation::SentenceBoundariesV2 { .. })))
        {
            return Err("sentence boundaries v2 requires explicit offline text processing".into());
        }
        self.audio_identity(text_identity)
    }
    pub(crate) fn for_job(job: &ProcessingJob) -> Result<Self, String> {
        Ok(Self::decode(job)?.command)
    }
    fn decode(job: &ProcessingJob) -> Result<Payload, String> {
        job.command.validate().map_err(str::to_owned)?;
        let payload: Payload =
            serde_json::from_slice(&job.command.payload).map_err(|_| "invalid queue payload")?;
        payload.command.validate_audio_preparation()?;
        if payload.semantic_tail_recipe.is_some() && !payload.command.accepts_semantic_tail() {
            return Err("invalid semantic tail binding".into());
        }
        if payload.semantic_tail_recipe
            == Some(
                linewise_core::semantic_audio_identity::SemanticTailRecipe::HoldUnclaimedSuffixV2,
            )
            && !referenced_text_recipe(
                payload
                    .command
                    .audio_preparation()
                    .and_then(|spec| spec.text_batch_recipe),
            )
        {
            return Err("V2 source tail requires frozen V6 text processing".into());
        }
        if payload.semantic_alignment_fallback_recipe.is_some()
            && !payload.command.accepts_semantic_alignment_fallback()
        {
            return Err("invalid semantic alignment fallback binding".into());
        }
        if payload.course_instance_recipe.is_some() && !payload.command.accepts_semantic_tail() {
            return Err("course instance requires semantic audio preparation".into());
        }
        if payload.business_batch_window_recipe.is_some()
            && !payload.command.accepts_business_batch_window()
        {
            return Err("invalid business batch window binding".into());
        }
        if payload.source_text_budget_recipe.is_some()
            && (!payload.command.accepts_business_batch_window()
                || !linewise_core::source_text_batch::budget_matches_business_window(
                    payload.source_text_budget_recipe,
                    payload.business_batch_window_recipe,
                ))
        {
            return Err("invalid source text budget binding".into());
        }
        if payload.cloud_asr_scheduling_recipe.is_some()
            && (payload.course_batch_policy.is_none()
                || payload.business_batch_window_recipe.is_none()
                || !matches!(payload.file_speech, Some(FileSpeechBinding::Cloud { .. })))
        {
            return Err("independent ASR requires frozen sealed cloud deliveries".into());
        }
        if payload.course_batch_policy.is_some()
            && (!matches!(payload.file_speech, Some(FileSpeechBinding::Cloud { .. }))
                || !matches!(
                    payload.command.operation(),
                    ProcessingOperation::AudioSource | ProcessingOperation::AudioPcm
                ))
        {
            return Err("invalid course batch binding".into());
        }
        let configured_recorded = matches!(
            &payload.command,
            Self::AudioSource { config, .. } | Self::AudioPcm { config, .. }
                if config.audio_text_policy() == crate::speech::AudioTextPolicy::ConfiguredTextServices
        );
        let has_text_recipe = payload
            .command
            .audio_preparation()
            .is_some_and(|spec| spec.text_batch_recipe.is_some());
        if payload
            .recorded_text_batch_recipe
            .as_deref()
            .is_some_and(|recipe| {
                recipe != linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE
                    || (!configured_recorded
                        && payload.command.audio_sentence_policy().is_none()
                        && !has_text_recipe)
            })
        {
            return Err("invalid recorded text batch recipe".into());
        }
        if payload.version != 1
            || payload.command.request_id() != job.command.request_id
            || payload.command.operation() != job.command.operation
        {
            return Err("queue payload identity mismatch".into());
        }
        Ok(payload)
    }
}

/// Clone before a long App operation. Capture and seal all original file roles
/// before acknowledging enqueue; the worker keeps the original request paths.
#[derive(Clone)]
pub struct QueueIngress {
    repo: Arc<dyn ProcessingQueueRepo>,
    native_stages: Arc<dyn linewise_core::ports::NativeStageRepo>,
    files: FileCommandReader,
    service_identity: String,
    text_service_identity: String,
    cue_grouping_version: u32,
    text_batch_without_translation: bool,
    text_batch_with_translation: bool,
    source_text_without_translation: bool,
    source_text_with_translation: bool,
    file_speech_identity: Option<String>,
    course_batch_policy: Option<linewise_core::course_batches::CourseBatchPolicy>,
    file_speech_versions: std::collections::BTreeMap<String, String>,
    native_platform: Option<Arc<dyn crate::native_audio::NativeAudioPlatform>>,
}
pub(crate) struct PreparedAdmission(NewProcessingJob);
impl PreparedAdmission {
    pub(crate) fn command(&self) -> &NewProcessingJob {
        &self.0
    }
}
impl QueueIngress {
    pub(crate) fn cue_grouping_version(&self) -> u32 {
        self.cue_grouping_version
    }
    pub(crate) fn text_identity(&self) -> &str {
        &self.text_service_identity
    }
    pub fn from_app(app: &App) -> Self {
        Self {
            repo: app.processing_queue_repo(),
            native_stages: app.native_stage_repo(),
            files: app.file_command_reader(),
            service_identity: app.processing_provider_identity().to_owned(),
            cue_grouping_version: app.cue_grouping_version(),
            text_batch_without_translation: app.text_batch_capability(false).is_some(),
            text_batch_with_translation: app.text_batch_capability(true).is_some(),
            source_text_without_translation: app.supports_source_text_batch(false),
            source_text_with_translation: app.supports_source_text_batch(true),
            text_service_identity: app
                .processing_identity_for(ProcessingOperation::TextMemory)
                .to_owned(),
            file_speech_identity: app
                .configured_file_speech()
                .map(|provider| provider.identity().to_owned()),
            course_batch_policy: app
                .configured_file_speech()
                .and_then(|provider| provider.course_batch_policy()),
            file_speech_versions: app.file_speech_service_versions(),
            native_platform: None,
        }
    }
    fn freeze_text_batch_recipe(
        &self,
        command: &mut ProcessingCommand,
        previous: Option<&ProcessingCommand>,
    ) -> Result<(), String> {
        let Some((translation, requested)) = command.text_batch_selection() else {
            return Ok(());
        };
        if matches!(command, ProcessingCommand::AudioSource {config,..}|ProcessingCommand::AudioPcm {config,..}
            if config.audio_text_policy()==crate::speech::AudioTextPolicy::PreserveEnglishSentencesV1)
        {
            return Ok(());
        }
        let selected = if let Some(previous) = previous {
            let frozen = previous
                .text_batch_selection()
                .and_then(|(_, recipe)| recipe);
            if requested.is_some() && requested != frozen {
                return Err(
                    "queue request UUID conflicts with its original text batch recipe".into(),
                );
            }
            // Replaying an old None never upgrades. An outbox created before
            // server-side admission may omit the auto-frozen Some on retry.
            frozen
        } else {
            let supported = if translation {
                self.text_batch_with_translation
            } else {
                self.text_batch_without_translation
            };
            if requested.is_some() && !supported {
                return Err(
                    "configured text service does not support the requested batch recipe".into(),
                );
            }
            let source_supported = if translation {
                self.source_text_with_translation
            } else {
                self.source_text_without_translation
            };
            if matches!(
                requested,
                Some(
                    linewise_core::text_batch::BatchTextRecipe::SemanticTextFirstV5
                        | linewise_core::text_batch::BatchTextRecipe::ReferencedProcessedTextV6
                        | linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV7
                        | linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV8
                )
            ) && !source_supported
            {
                return Err(
                    "configured text service does not support semantic source batches".into(),
                );
            }
            requested.or_else(|| {
                supported.then_some(
                    if source_supported
                        && matches!(
                            command,
                            ProcessingCommand::AudioSource { .. }
                                | ProcessingCommand::AudioPcm { .. }
                                | ProcessingCommand::NativeAudioSource { .. }
                        )
                    {
                        linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV8
                    } else {
                        linewise_core::text_batch::BatchTextRecipe::CueGroupsAndTextV4
                    },
                )
            })
        };
        command.set_text_batch_recipe(selected);
        // New automatic V8 admissions opt in; old UUIDs replay their exact recipe.
        let previous_recipe = previous
            .and_then(|old| old.audio_preparation())
            .map(|s| s.translation_recipe);
        if let (Some(frozen), Some(current)) = (previous_recipe, command.audio_preparation()) {
            if current.translation_recipe != frozen
                && !(requested.is_none()
                    && current.translation_recipe
                        == PreparationTranslationRecipe::NeighborContextV1
                    && frozen == PreparationTranslationRecipe::FinalTextBoundedV1)
            {
                return Err(
                    "queue request UUID conflicts with its original translation recipe".into(),
                );
            }
        }
        let translation_recipe = previous_recipe.or_else(|| {
            (previous.is_none() && requested.is_none() && referenced_text_recipe(selected))
                .then_some(PreparationTranslationRecipe::FinalTextBoundedV1)
        });
        if let Some(recipe) = translation_recipe {
            match command {
                ProcessingCommand::AudioSource { request, .. }
                | ProcessingCommand::AudioPcm { request, .. }
                | ProcessingCommand::NativeAudioSource { request, .. } => {
                    if let Some(spec) = request.preparation.as_mut() {
                        spec.translation_recipe = recipe;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    pub fn with_native_platform(
        mut self,
        platform: Arc<dyn crate::native_audio::NativeAudioPlatform>,
    ) -> Self {
        self.native_platform = Some(platform);
        self
    }
    pub(crate) fn refresh_from_app(&self, app: &App) -> Self {
        let mut next = Self::from_app(app);
        next.native_platform = self.native_platform.clone();
        next
    }
    pub fn snapshot(&self) -> Result<QueueSnapshot, String> {
        self.repo
            .snapshot()
            .map_err(|_| "queue snapshot unavailable".into())
    }
    pub fn get(&self, key: &str) -> Result<Option<ProcessingJob>, String> {
        self.repo
            .get(key)
            .map_err(|_| "queue job unavailable".into())
    }
    pub fn cancel(&self, key: &str, revision: u64) -> Result<ProcessingJob, String> {
        self.repo
            .cancel(key, revision)
            .map_err(|_| "queue cancellation conflicted or could not be saved".into())
    }
    pub fn enqueue(
        &self,
        command: ProcessingCommand,
        now_ms: i64,
        control: &ProcessControl,
    ) -> Result<ProcessingJob, String> {
        let default_name = command.default_display_name();
        let prepared = self.prepare_admission(command, now_ms, control)?;
        let admitted = match default_name.as_deref() {
            Some(name) => self
                .repo
                .enqueue_default_named(prepared.command(), None, name, None),
            None => self.repo.enqueue(prepared.command(), None),
        };
        admitted.map_err(|_| "queue admission conflicted or could not be saved".into())
    }
    pub(crate) fn prepare_admission(
        &self,
        mut command: ProcessingCommand,
        now_ms: i64,
        control: &ProcessControl,
    ) -> Result<PreparedAdmission, String> {
        if !linewise_core::execution::valid_request_id(command.request_id()) {
            return Err("request UUID v7 required".into());
        }
        let existing = self.get(command.request_id())?;
        let previous_payload = existing
            .as_ref()
            .and_then(|job| ProcessingCommand::decode(job).ok());
        self.freeze_text_batch_recipe(&mut command, previous_payload.as_ref().map(|p| &p.command))?;
        command.validate_audio_preparation()?;
        let explicit_audio_identity = command.explicit_identity(&self.text_service_identity)?;
        let previous_cloud = previous_payload
            .as_ref()
            .and_then(|payload| {
                match (
                    &payload.file_speech,
                    ProcessingServiceScope::for_operation(command.operation()),
                ) {
                    (
                        Some(FileSpeechBinding::Cloud { identity }),
                        ProcessingServiceScope::FileSpeech,
                    ) => Some(identity),
                    _ => None,
                }
            })
            .filter(|_| explicit_audio_identity.is_none());
        let service_identity = if let Some(identity) = &explicit_audio_identity {
            identity.as_str()
        } else if let Some(identity) = previous_cloud {
            self.file_speech_versions
                .get(identity)
                .ok_or("queue request UUID conflicts with its original command or service")?
                .as_str()
        } else {
            ProcessingServiceScope::for_operation(command.operation())
                .identity(&self.text_service_identity, &self.service_identity)
        };
        if existing
            .as_ref()
            .is_some_and(|old| old.command.service_identity != service_identity)
        {
            return Err("queue request UUID conflicts with its original command or service".into());
        }
        // Legacy admissions keep their original payload bytes. New admissions
        // resolve the route once; processing reads only the saved binding.
        let legacy = explicit_audio_identity.is_none()
            && existing.as_ref().is_some_and(|old| {
                serde_json::from_slice::<Payload>(&old.command.payload)
                    .is_ok_and(|payload| payload.file_speech.is_none())
            });
        let file_speech = if legacy {
            None
        } else if previous_cloud.is_some() {
            previous_payload
                .as_ref()
                .and_then(|payload| payload.file_speech.clone())
        } else {
            self.resolve_file_speech(&command)?
        };
        let business_batch_window_recipe =
            command.business_batch_window_for_admission(previous_payload.as_ref());
        let source_text_budget_recipe = command.source_text_budget_for_admission(
            previous_payload.as_ref(),
            business_batch_window_recipe,
        );
        let payload = serde_json::to_vec(&Payload {
            version: 1,
            course_instance_recipe: command.course_instance_for_admission(previous_payload.as_ref()),
            command: command.clone(),
            file_speech: file_speech.clone(),
            business_batch_window_recipe,
            source_text_budget_recipe,
            cloud_asr_scheduling_recipe: cloud_asr_schedule_for_admission(
                previous_payload.as_ref(), file_speech.as_ref(), self.course_batch_policy,
                business_batch_window_recipe,
            ),
            semantic_alignment_fallback_recipe: command.semantic_alignment_fallback_for_admission(previous_payload.as_ref()),
            semantic_tail_recipe: command.semantic_tail_for_admission(previous_payload.as_ref()),
            recorded_text_batch_recipe: if let Some(previous) = &previous_payload {
                previous.recorded_text_batch_recipe.clone()
            } else if command.audio_sentence_policy().is_some() || command.audio_preparation().is_some_and(|s|s.text_batch_recipe.is_some()) || matches!(&command, ProcessingCommand::AudioSource { config, .. } | ProcessingCommand::AudioPcm { config, .. } if config.audio_text_policy()==crate::speech::AudioTextPolicy::ConfiguredTextServices) {
                Some(linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE.into())
            } else { None },            course_batch_policy: if let Some(previous) = &previous_payload {
                previous.course_batch_policy
            } else if matches!(&file_speech, Some(FileSpeechBinding::Cloud { .. })) {
                self.course_batch_policy
            } else {
                None
            },
        })
        .map_err(|_| "invalid processing command")?;
        let payload_hash = content_hash(&payload);
        // Preserve first admission time on replay. The repository still compares
        // the complete request, input envelope and service identity atomically.
        if let Some(old) = &existing {
            if old.command.payload_hash != payload_hash
                || old.command.payload != payload
                || old.command.operation != command.operation()
                || old.command.service_identity != service_identity
            {
                return Err(
                    "queue request UUID conflicts with its original command or service".into(),
                );
            }
            return Ok(PreparedAdmission(old.command.clone()));
        }
        let mut accepted = self.accept_files(&command, file_speech.as_ref(), now_ms)?;
        if let Some(files) = accepted.as_mut() {
            if files.result.is_none() {
                capture_files(files, &command, control)?;
                if let ProcessingCommand::NativeTextFile { request, config }
                | ProcessingCommand::OfflineNativeTextFile { request, config } = &command
                {
                    let proof = files.seal()?;
                    crate::native_alignment::admit_model(
                        &*self.native_stages,
                        &request.idempotency_key,
                        proof.envelope(),
                        config,
                        self.native_platform.as_deref(),
                        if !linewise_media::alignment::CtcAlignmentRuntime::supports_language(
                            &request.language,
                        ) {
                            Some("language_not_installed")
                        } else if !files.has_captured("audio") {
                            Some("missing_audio")
                        } else {
                            None
                        },
                        control,
                    )?;
                }
            }
        }
        let envelope = accepted
            .as_mut()
            .map(|files| files.seal().map(|proof| proof.envelope().to_owned()))
            .transpose()?;
        let job = NewProcessingJob {
            request_id: command.request_id().into(),
            operation: command.operation(),
            payload,
            payload_hash,
            service_identity: service_identity.to_owned(),
            file_envelope: envelope,
            created_at_ms: now_ms,
        };
        Ok(PreparedAdmission(job))
    }
    fn resolve_file_speech(
        &self,
        command: &ProcessingCommand,
    ) -> Result<Option<FileSpeechBinding>, String> {
        let local_identity = match command {
            ProcessingCommand::AudioSource { config, .. }
            | ProcessingCommand::AudioPcm { config, .. } => {
                if command
                    .audio_identity(&self.text_service_identity)?
                    .is_none()
                {
                    if let Some(identity) = &self.file_speech_identity {
                        return Ok(Some(FileSpeechBinding::Cloud {
                            identity: identity.clone(),
                        }));
                    }
                }
                crate::speech::whisper_provider(config.clone())
                    .map_err(|_| "speech.file_not_configured: select a cloud service or configure local Whisper")?
                    .identity().to_owned()
            }
            ProcessingCommand::NativeAudioSource { config, .. } => {
                if let Some(identity) = &self.file_speech_identity {
                    return Ok(Some(FileSpeechBinding::Cloud {
                        identity: identity.clone(),
                    }));
                }
                if config.model_path.as_os_str().is_empty() {
                    return Err("speech.file_not_configured: select a cloud service or configure local Whisper".into());
                }
                config.asr_admission_identity()?
            }
            _ => return Ok(None),
        };
        Ok(Some(FileSpeechBinding::LocalWhisper {
            identity: local_identity,
        }))
    }
    fn accept_files(
        &self,
        command: &ProcessingCommand,
        file_speech: Option<&FileSpeechBinding>,
        now: i64,
    ) -> Result<Option<AcceptedFiles>, String> {
        let key = command.request_id();
        let reader = self.files.clone();
        let explicit_audio_identity = command.explicit_identity(&self.text_service_identity)?;
        let identity = explicit_audio_identity.as_deref().unwrap_or_else(|| {
            ProcessingServiceScope::for_operation(command.operation())
                .identity(&self.text_service_identity, &self.service_identity)
        });
        let value = match command {
            ProcessingCommand::SubtitleMedia { request, config }
            | ProcessingCommand::NativeSubtitleMedia { request, config } => accept_with_reader(
                reader,
                identity,
                key,
                if matches!(command, ProcessingCommand::NativeSubtitleMedia { .. }) {
                    "process_native_subtitle_media"
                } else {
                    "process_subtitle_media"
                },
                request,
                config,
                now,
            )?,
            ProcessingCommand::NativeTextFile { request, config }
            | ProcessingCommand::OfflineNativeTextFile { request, config } => accept_with_reader(
                reader,
                identity,
                key,
                if matches!(command, ProcessingCommand::OfflineNativeTextFile { .. }) {
                    crate::native_alignment::offline_text_operation(config)
                } else {
                    "process_native_text_file"
                },
                request,
                config,
                now,
            )?,
            ProcessingCommand::TextFile { request, config } => accept_with_reader(
                reader,
                identity,
                key,
                "process_text_file",
                request,
                config,
                now,
            )?,
            ProcessingCommand::NativeAudioSource { request, config } => accept_with_reader(
                reader,
                identity,
                key,
                "process_native_audio_source",
                request,
                config,
                now,
            )?,
            ProcessingCommand::AudioSource { request, config } => accept_with_reader(
                reader,
                identity,
                key,
                "process_source_file",
                request,
                config,
                now,
            )?,
            ProcessingCommand::AudioPcm { request, config } => {
                let asr_identity = match file_speech {
                    Some(
                        FileSpeechBinding::Cloud { identity }
                        | FileSpeechBinding::LocalWhisper { identity },
                    ) => identity.clone(),
                    None => crate::speech::whisper_provider(config.clone())?
                        .identity()
                        .to_owned(),
                };
                accept_with_reader(
                    reader,
                    identity,
                    key,
                    "process_pcm_audio",
                    request,
                    &asr_identity,
                    now,
                )?
            }
            ProcessingCommand::LocalTranscript { request } => accept_with_reader(
                reader,
                identity,
                key,
                "import_local_transcript",
                request,
                &(),
                now,
            )?,
            _ => return Ok(None),
        };
        Ok(Some(value))
    }
}
fn capture_files(
    files: &mut AcceptedFiles,
    command: &ProcessingCommand,
    control: &ProcessControl,
) -> Result<(), String> {
    match command {
        ProcessingCommand::SubtitleMedia { config, .. }
        | ProcessingCommand::NativeSubtitleMedia { config, .. } => {
            files
                .capture("source", Some(&config.source_path), None, control)?
                .ok_or("subtitle media source missing")?;
        }
        ProcessingCommand::TextFile { request, .. }
        | ProcessingCommand::NativeTextFile { request, .. }
        | ProcessingCommand::OfflineNativeTextFile { request, .. } => {
            files
                .capture(
                    "text",
                    Some(&request.source_path),
                    Some(16 * 1024 * 1024),
                    control,
                )?
                .ok_or("text input missing")?;
            let audio = request.audio_path.as_deref().filter(|path| path.is_file());
            files.capture("audio", audio, None, control)?;
        }
        ProcessingCommand::AudioSource { request, .. }
        | ProcessingCommand::AudioPcm { request, .. }
        | ProcessingCommand::NativeAudioSource { request, .. } => {
            let source = files
                .capture("source", Some(&request.pcm_path), None, control)?
                .ok_or("source input missing")?;
            #[cfg(windows)]
            if let ProcessingCommand::AudioSource { config, .. } = command {
                crate::speech::validate_source_decode_configuration(
                    &source,
                    files.captured_hash("source").ok_or("source hash missing")?,
                    &crate::speech::SourceDecodeConfig::from(config),
                    control,
                )?;
            }
            #[cfg(not(windows))]
            let _ = source;
        }
        ProcessingCommand::LocalTranscript { request } => {
            files
                .capture("pcm", Some(&request.pcm_path), None, control)?
                .ok_or("PCM input missing")?;
            files.capture("origin", request.source_path.as_deref(), None, control)?;
            files
                .capture(
                    "response",
                    Some(&request.raw_response_path),
                    Some(16 * 1024 * 1024),
                    control,
                )?
                .ok_or("response input missing")?;
        }
        _ => return Err("command has no file roles".into()),
    }
    Ok(())
}

/// Only fixed internal stages cross the runtime diagnostic boundary.
/// Provider payloads, SQL errors, paths and panic payloads are never included.
#[derive(Clone, Copy, Debug)]
pub(crate) enum WorkerFailure {
    ReadyRead,
    Claim,
    QueueDatabase,
    AppDatabase,
    DatabaseMismatch,
    CancelSettlement,
    CancelMonitor,
    ResultRead,
    JobMissing,
    OwnershipChanged,
    SettlementRead,
    SettlementConflict,
    SettlementWrite,
}
impl WorkerFailure {
    pub(crate) fn diagnostic(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::ReadyRead => (
                "queue ready state unavailable",
                "processing.queue_read_failed",
                "无法读取待处理队列。",
            ),
            Self::Claim => (
                "queue claim could not be saved",
                "processing.queue_claim_failed",
                "无法保存任务的执行归属。",
            ),
            Self::QueueDatabase => (
                "queue database identity unavailable",
                "processing.queue_identity_unavailable",
                "无法确认队列数据库身份。",
            ),
            Self::AppDatabase => (
                "App database identity unavailable",
                "processing.app_identity_unavailable",
                "无法确认业务数据库身份。",
            ),
            Self::DatabaseMismatch => (
                "worker and App belong to different databases",
                "processing.database_mismatch",
                "任务队列与业务数据库不一致。",
            ),
            Self::CancelSettlement => (
                "queue cancellation settlement failed",
                "processing.cancel_settlement_failed",
                "无法保存取消后的任务状态。",
            ),
            Self::CancelMonitor => (
                "queue cancellation state could not be read; work stopped",
                "processing.cancel_monitor_failed",
                "无法读取取消状态，执行已停止。",
            ),
            Self::ResultRead => (
                "queue result unavailable",
                "processing.queue_result_unavailable",
                "无法读取任务结算状态。",
            ),
            Self::JobMissing => (
                "queue job disappeared",
                "processing.queue_job_missing",
                "结算时找不到原任务。",
            ),
            Self::OwnershipChanged => (
                "queue execution ownership changed",
                "processing.queue_ownership_changed",
                "任务的执行归属已变化。",
            ),
            Self::SettlementRead => (
                "queue settlement unavailable",
                "processing.queue_settlement_unavailable",
                "无法核对任务结算状态。",
            ),
            Self::SettlementConflict => (
                "queue settlement conflicted",
                "processing.queue_settlement_conflict",
                "任务状态结算发生冲突。",
            ),
            Self::SettlementWrite => (
                "queue settlement could not be saved",
                "processing.queue_settlement_failed",
                "无法保存任务结算状态，原任务与已保存结果保留。",
            ),
        }
    }
}
impl std::fmt::Display for WorkerFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.diagnostic().0)
    }
}
impl From<WorkerFailure> for String {
    fn from(error: WorkerFailure) -> Self {
        error.to_string()
    }
}

/// Keep this object on the worker thread for its entire life. run_next/resume
/// are synchronous so dropping an abandoned async future cannot release the OS
/// lock while a spawned decoder still runs. No wall clock or TTL steals it.
pub struct ProcessingWorker {
    native_platform: Option<Arc<dyn crate::native_audio::NativeAudioPlatform>>,
    repo: Arc<dyn ProcessingQueueRepo>,
    lease: WorkerLease,
    _lock: Arc<File>,
    shutdown: Option<Arc<std::sync::atomic::AtomicBool>>,
}
impl ProcessingWorker {
    pub(crate) fn set_shutdown_signal(&mut self, signal: Arc<std::sync::atomic::AtomicBool>) {
        self.shutdown = Some(signal);
    }
    pub(crate) fn lock_handle(&self) -> Arc<File> {
        self._lock.clone()
    }
    pub(crate) fn lease(&self) -> WorkerLease {
        self.lease.clone()
    }
    /// Called only by the one owning runtime thread. A persisted resume receipt
    /// is already claimed: do not claim again or increment its generation.
    pub(crate) fn run_ready(
        &mut self,
        app: &mut App,
    ) -> Result<Option<ProcessingJob>, WorkerFailure> {
        if self
            .shutdown
            .as_ref()
            .is_some_and(|s| s.load(std::sync::atomic::Ordering::Acquire))
        {
            return Ok(None);
        }
        self.check_database(app)?;
        let first = self.repo.front().map_err(|_| WorkerFailure::ReadyRead)?;
        match first {
            Some(job)
                if job.worker.as_ref() == Some(&self.lease)
                    && matches!(
                        job.state,
                        TaskLifecycle::Active
                            | TaskLifecycle::Restoring
                            | TaskLifecycle::Cancelling
                    ) =>
            {
                self.execute(app, job).map(Some)
            }
            _ => self.run_next_inner(app),
        }
    }
    pub fn open(ingress: &QueueIngress, owner_id: String) -> Result<Self, String> {
        let path = ingress
            .repo
            .worker_lock_path()
            .map_err(|_| "queue lock location unavailable")?;
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|_| "queue worker lock cannot be opened")?;
        crate::file_lock::try_lock_exclusive(&lock).map_err(|error| {
            if error.kind() == std::io::ErrorKind::WouldBlock {
                "a processing worker already owns this database".to_owned()
            } else {
                format!("processing worker lock unavailable: {error}")
            }
        })?;
        let proof = ExclusiveWorkerProof::after_acquiring_process_lock(owner_id);
        let lease = ingress
            .repo
            .start_worker(&proof)
            .map_err(|_| "queue worker could not be registered")?;
        ingress
            .repo
            .recover(&lease)
            .map_err(|_| "queue recovery could not be saved")?;
        let old_stages = ingress
            .native_stages
            .recover(&lease)
            .map_err(|_| "native stage recovery could not be saved")?;
        #[cfg(windows)]
        for old in old_stages {
            if let Some(processes) = ingress
                .native_stages
                .execution_process(&old.key)
                .map_err(|_| "native process domain unavailable")?
            {
                if let linewise_windows_process::DomainDeathCheck::Proven(proof) =
                    linewise_windows_process::verify_execution_domain_dead(
                        &old.key, &processes, true,
                    )
                {
                    ingress
                        .native_stages
                        .reconcile_process_death(&old.key, old.revision, &lease, &proof)
                        .map_err(|_| "native process death could not be saved")?;
                }
            }
        }
        #[cfg(not(windows))]
        let _ = old_stages;
        Ok(Self {
            native_platform: None,
            repo: ingress.repo.clone(),
            lease,
            _lock: Arc::new(lock),
            shutdown: None,
        })
    }
    pub(crate) fn set_native_platform(
        &mut self,
        ingress: &QueueIngress,
        platform: Arc<dyn crate::native_audio::NativeAudioPlatform>,
    ) -> Result<(), String> {
        for old in ingress
            .native_stages
            .recover(&self.lease)
            .map_err(|_| "native recovery unavailable")?
        {
            if let Some(processes) = ingress
                .native_stages
                .execution_process(&old.key)
                .map_err(|_| "native domain unavailable")?
            {
                if let Some(proof) = platform.prove_old_exit(&old.key, &processes) {
                    ingress
                        .native_stages
                        .reconcile_process_death(&old.key, old.revision, &self.lease, &proof)
                        .map_err(|_| "native process death could not be saved")?;
                }
            }
        }
        self.native_platform = Some(platform);
        Ok(())
    }
    pub fn run_next(&mut self, app: &mut App) -> Result<Option<ProcessingJob>, String> {
        self.run_next_inner(app).map_err(Into::into)
    }
    fn run_next_inner(&mut self, app: &mut App) -> Result<Option<ProcessingJob>, WorkerFailure> {
        self.check_database(app)?;
        let Some(job) = self
            .repo
            .claim_next(&self.lease)
            .map_err(|_| WorkerFailure::Claim)?
        else {
            return Ok(None);
        };
        self.execute(app, job).map(Some)
    }
    pub fn resume(
        &mut self,
        app: &mut App,
        key: &str,
        revision: u64,
    ) -> Result<ProcessingJob, String> {
        self.check_database(app)?;
        let job = self
            .repo
            .resume(&self.lease, key, revision)
            .map_err(|_| "queue resume conflicted or could not be saved")?;
        self.execute(app, job).map_err(Into::into)
    }
    fn check_database(&self, app: &App) -> Result<(), WorkerFailure> {
        let owned = self
            .repo
            .worker_lock_path()
            .map_err(|_| WorkerFailure::QueueDatabase)?;
        let executing = app
            .processing_queue_repo()
            .worker_lock_path()
            .map_err(|_| WorkerFailure::AppDatabase)?;
        if owned != executing {
            return Err(WorkerFailure::DatabaseMismatch);
        }
        Ok(())
    }
    fn execute(
        &mut self,
        app: &mut App,
        job: ProcessingJob,
    ) -> Result<ProcessingJob, WorkerFailure> {
        let key = &job.command.request_id;
        if job.state == TaskLifecycle::Cancelling {
            return self
                .repo
                .settle_cancel(&self.lease, key, job.generation, job.revision)
                .map_err(|_| WorkerFailure::CancelSettlement);
        }
        let payload = match ProcessingCommand::decode(&job) {
            Ok(c) => c,
            Err(_) => return self.manual(&job, "invalid_payload"),
        };
        let recovery_history = match self.repo.text_failure_resolutions(key) {
            Ok(history) => history,
            Err(linewise_core::ports::StorageError::Unsupported) => vec![],
            Err(_) => return Err(WorkerFailure::ResultRead),
        };
        let mut text_recovery_context = if recovery_history.is_empty() {
            None
        } else {
            match app.text_failure_identity_context(&recovery_history) {
                Ok(context) => Some(context),
                Err(_) => return self.manual(&job, "text_failure.selected_service_unavailable"),
            }
        };
        let app = text_recovery_context.as_mut().unwrap_or(app);
        let explicit_audio_identity = match payload
            .command
            .explicit_identity(app.processing_identity_for(ProcessingOperation::TextMemory))
        {
            Ok(identity) => identity,
            Err(_) => return self.manual(&job, "invalid_payload"),
        };
        let offline_text = matches!(
            &payload.command,
            ProcessingCommand::OfflineNativeTextFile { .. }
        );
        if (offline_text && payload.file_speech.is_some())
            || (!offline_text
                && explicit_audio_identity.is_some()
                && !matches!(
                    &payload.file_speech,
                    Some(FileSpeechBinding::LocalWhisper { .. })
                ))
        {
            return self.manual(&job, "invalid_payload");
        }
        let mut historical_context = match (
            &payload.file_speech,
            ProcessingServiceScope::for_operation(payload.command.operation()),
        ) {
            (Some(FileSpeechBinding::Cloud { identity }), ProcessingServiceScope::FileSpeech)
                if explicit_audio_identity.is_none()
                    && app
                        .configured_file_speech()
                        .is_some_and(|provider| provider.identity() != identity) =>
            {
                app.file_speech_execution_context(identity)
            }
            _ => None,
        };
        let app = historical_context.as_mut().unwrap_or(app);
        let expected_identity = explicit_audio_identity
            .as_deref()
            .unwrap_or_else(|| app.processing_identity_for(payload.command.operation()));
        if expected_identity != job.command.service_identity {
            return self.manual(&job, "service_context_changed");
        }
        // Only the one claimed command may reset the shared signal. Enqueue and
        // queries never touch it. Every App cancellation gate synchronously
        // checks durable cancellation; polling only interrupts in-flight IO.
        let repo = self.repo.clone();
        let probe_key = key.clone();
        let generation = job.generation;
        let lease = self.lease.clone();
        let token = app.cancellation_token();
        let shutdown = self.shutdown.clone();
        let _probe=token.reset_and_install_probe(Arc::new(move || {
            shutdown.as_ref().is_some_and(|s|s.load(std::sync::atomic::Ordering::Acquire)) || !matches!(repo.get(&probe_key),Ok(Some(current)) if current.generation==generation && current.worker.as_ref()==Some(&lease) && !current.cancel_requested && matches!(current.state,TaskLifecycle::Active|TaskLifecycle::Restoring))
        }));
        if token.is_cancelled() {
            return self.manual(&job, "operation_cancelled");
        }
        let _progress = match app.enter_processing_progress(&job) {
            Ok(guard) => guard,
            Err(_) => return self.manual(&job, "progress_scope_unavailable"),
        };
        let models =
            crate::native_audio::NativeModelJobScope::new(self.native_platform.clone(), &job);
        let watcher = match CancelWatcher::start(
            self.repo.clone(),
            key.clone(),
            job.generation,
            token,
            self.shutdown.clone(),
        ) {
            Ok(watcher) => watcher,
            Err(_) => return self.manual(&job, "cancellation_monitor_unavailable"),
        };
        let result = futures::executor::block_on(execute_command(
            app,
            payload.command,
            payload.file_speech.as_ref(),
            &job,
            self.native_platform.clone(),
            job.command.created_at_ms,
        ));
        watcher.finish().map_err(|_| WorkerFailure::CancelMonitor)?;
        drop(models);
        self.settle(&job, result)
    }
    fn manual(&self, job: &ProcessingJob, code: &str) -> Result<ProcessingJob, WorkerFailure> {
        self.settle(
            job,
            Err(JobFailure {
                kind: FailureKind::Manual,
                code: code.into(),
                task_id: None,
                details: None,
            }),
        )
    }
    fn settle(
        &self,
        job: &ProcessingJob,
        result: Result<Vec<u8>, JobFailure>,
    ) -> Result<ProcessingJob, WorkerFailure> {
        let key = &job.command.request_id;
        loop {
            let current = self
                .repo
                .get(key)
                .map_err(|_| WorkerFailure::ResultRead)?
                .ok_or(WorkerFailure::JobMissing)?;
            if current.generation != job.generation || current.worker.as_ref() != Some(&self.lease)
            {
                return Err(WorkerFailure::OwnershipChanged);
            }
            if current.state.is_terminal() {
                return Ok(current);
            }
            let saved = if current.state == TaskLifecycle::Cancelling {
                // settle_cancel also checks already committed business facts.
                self.repo
                    .settle_cancel(&self.lease, key, current.generation, current.revision)
            } else {
                match &result {
                    Ok(bytes) => self.repo.complete(
                        &self.lease,
                        key,
                        current.generation,
                        current.revision,
                        bytes,
                    ),
                    Err(failure) => self.repo.fail(
                        &self.lease,
                        key,
                        current.generation,
                        current.revision,
                        failure,
                    ),
                }
            };
            match saved {
                Ok(next) => return Ok(next),
                Err(linewise_core::ports::StorageError::Conflict(_)) => {
                    let refreshed = self
                        .repo
                        .get(key)
                        .map_err(|_| WorkerFailure::SettlementRead)?
                        .ok_or(WorkerFailure::JobMissing)?;
                    if refreshed.revision != current.revision
                        && refreshed.generation == job.generation
                        && refreshed.worker.as_ref() == Some(&self.lease)
                    {
                        continue;
                    }
                    return Err(WorkerFailure::SettlementConflict);
                }
                Err(_) => return Err(WorkerFailure::SettlementWrite),
            }
        }
    }
}

fn cuda_probe_failure_code(detail: &str) -> Option<&'static str> {
    match detail {
        "native.cuda_probe_response_invalid" => Some("native.cuda_probe_response_invalid"),
        "native.cuda_worker_unsupported" => Some("native.cuda_worker_unsupported"),
        "native.cuda_unavailable" => Some("native.cuda_unavailable"),
        "native.cuda_probe_failed" => Some("native.cuda_probe_failed"),
        "native.cuda_probe_timeout" => Some("native.cuda_probe_timeout"),
        "native.cuda_worker_unavailable" => Some("native.cuda_worker_unavailable"),
        "native.cuda_probe_io_failed" => Some("native.cuda_probe_io_failed"),
        _ => None,
    }
}
/// Only locally constructed field/position diagnostics cross the public error
/// boundary. Unknown free-form decoder errors remain with the private raw.
fn response_format_message(message: &str) -> String {
    fn json_position(value: &str) -> bool {
        let parts = value.split_whitespace().collect::<Vec<_>>();
        parts.len() == 3
            && matches!(
                parts[0],
                "category=Syntax" | "category=Data" | "category=Eof" | "category=Io"
            )
            && parts[1]
                .strip_prefix("line=")
                .is_some_and(|n| n.parse::<usize>().is_ok())
            && parts[2]
                .strip_prefix("column=")
                .is_some_and(|n| n.parse::<usize>().is_ok())
    }
    let structured = message
        .strip_prefix("response schema: ")
        .is_some_and(json_position)
        || message
            .strip_prefix("response envelope: response envelope JSON: ")
            .is_some_and(json_position);
    let coverage = message.starts_with("grouping coverage: groups[")
        || message.starts_with("grouping coverage: groups：");
    let envelope = message
        .strip_prefix("response envelope: ")
        .is_some_and(|s| {
            matches!(
                s,
                "saved provider response is not a JSON envelope"
                    | "saved provider response has no choices"
                    | "saved provider response requires exactly one choice"
                    | "saved provider response is incomplete or refused"
                    | "saved provider response has no message"
                    | "saved provider response contains a refusal"
                    | "saved provider response has no text content"
                    | "saved provider response is empty"
            )
        });
    if structured || coverage || envelope {
        message
            .chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .take(2048)
            .collect()
    } else {
        "响应格式或字段校验未通过；原始响应已保存，当前没有可公开的位置详情。".into()
    }
}
/// Only exact program-owned publication guards may become public diagnostics.
/// Never expose arbitrary validation/storage strings, paths or transcript text.
fn batch_publication_diagnostic(error: &AppError) -> Option<(&'static str, &'static str)> {
    use linewise_core::ports::StorageError;
    match error {
        AppError::Storage(StorageError::Corrupt(marker)) => match marker.as_str() {
            "invalid course batch sentence timeline" | "invalid course batch linear timeline" | "invalid course batch cue identity or bounds" => Some(("course_batch.audio_boundary_conflict", "批次声音衔接与保存范围存在冲突；原文、译文和已发布课程保留。")),
            "prepared_course.audio_text_mismatch" => Some(("course_batch.audio_text_mismatch", "处理音轨与当前正文的静音证据不一致；已发布课程保留，本批未发布。")),
            "prepared_course.text_version_mismatch" => Some(("course_batch.text_version_mismatch", "本批译文与当前正文版本不一致；已发布课程保留，本批未发布。")),
            "prepared_course.incompatible_timeline" => Some(("course_batch.incompatible_timeline", "本批处理音轨与保留原声的时间轴不一致；已发布课程保留，本批未发布。")),
            "prepared_course.invalid_candidate" => Some(("course_batch.invalid_candidate", "本批候选的句子或处理结果编号不一致；已发布课程保留，本批未发布。")),
            "prepared_course.invalid_script" => Some(("course_batch.invalid_script", "本批清洗脚本未通过原文校验；已发布课程保留，本批未发布。")),
            "invalid prepared batch media binding" => Some(("course_batch.media_binding_changed", "本批处理音轨与课程绑定不一致；已发布课程保留，本批未发布。")),
            _ => None,
        },
        AppError::Storage(StorageError::Conflict(marker)) => match marker.as_str() {
            "course_batch.prepared_snapshot_changed" => Some(("course_batch.prepared_snapshot_changed", "已发布课程的正文或学习选择已变化；本批未覆盖现有版本。")),
            "course_batch.prepared_media_changed" => Some(("course_batch.prepared_media_changed", "已发布课程的声音版本已变化；本批未覆盖现有版本。")),
            "course batch cannot replace its published prefix" => Some(("course_batch.published_prefix_changed", "本批试图改变已发布课程前缀；已有正文、声音和学习记录保留。")),
            "course batch publication cursor changed" => Some(("course_batch.publication_cursor_changed", "课程发布位置与本批预期不一致；已发布结果保留，本批未发布。")),
            _ => None,
        },
        AppError::Invalid(marker) => match marker.as_str() {
            "appended mute ranges overlap retained prefix" => Some(("course_batch.mute_prefix_overlap", "本批静音范围与已发布前缀重叠；已发布声音保留，本批未发布。")),
            "retained processed prefix media is invalid" => Some(("course_batch.retained_media_invalid", "已发布前缀的处理音轨未通过校验；原件保留，本批未发布。")),
            "unfinished batch course belongs to its original task; continue that task" => Some(("course_batch.original_task_required", "这份旧课程尚未完成且绑定原制课任务；请继续原任务。原任务已删除时，请新建制课任务生成独立课程，已有课程保留。")),
            "semantic final playback range invalid" => Some(("course_batch.playback_range_invalid", "本批最终播放范围无效；已发布课程保留，本批未发布。")),
            _ => None,
        },
        _ => None,
    }
}
fn app_failure(error: AppError) -> JobFailure {
    const INPUT_IN_PROGRESS_CONFLICT: &str =
        "the same input is still in progress; resume its original UUID";
    const INPUT_IN_PROGRESS_CODE: &str = "file_import.input_in_progress";
    if let AppError::TextStageFailure {
        task_id,
        cause,
        cue_grouping_version,
    } = error
    {
        let mut failure = app_failure(*cause);
        failure.task_id = Some(task_id);
        failure.code = if cue_grouping_version == 2 {
            format!("semantic_grouping.v2.{}", failure.code)
        } else {
            format!("semantic_grouping.{}", failure.code)
        };
        return failure;
    }
    if let Some((code, message)) = batch_publication_diagnostic(&error) {
        return JobFailure {
            kind: FailureKind::Manual,
            code: code.into(),
            task_id: None,
            details: Some(linewise_core::processing_queue::ProviderFailureDetails {
                http_status: None,
                ws_message_type: None,
                vendor_code: Some(code.into()),
                message: message.into(),
                request_id: None,
            }),
        };
    }
    let (error, details) = match error {
        // Only known program-owned markers become public diagnostics. Arbitrary
        // validation/storage text may contain a user's path or transcript.
        AppError::Storage(linewise_core::ports::StorageError::Conflict(ref marker))
            if marker == INPUT_IN_PROGRESS_CONFLICT =>
        {
            let details = linewise_core::processing_queue::ProviderFailureDetails {
                http_status: None,
                ws_message_type: None,
                vendor_code: Some(INPUT_IN_PROGRESS_CODE.into()),
                message: "同一素材还有未完成的处理记录，请在进度页查看并处理原任务后重试。".into(),
                request_id: None,
            };
            (error, Some(details))
        }
        AppError::Storage(linewise_core::ports::StorageError::Conflict(ref marker))
            if marker == "course batch parent scope changed or stopped" =>
        {
            let details = linewise_core::processing_queue::ProviderFailureDetails {
                http_status: None,
                ws_message_type: None,
                vendor_code: Some("course_batch.parent_scope_changed".into()),
                message: "课程批次与原任务的处理身份、执行代次或停止状态不一致；已保存结果保留。"
                    .into(),
                request_id: None,
            };
            (error, Some(details))
        }
        AppError::Invalid(ref marker) if marker == "batch candidate snapshot identity changed" => {
            let details = linewise_core::processing_queue::ProviderFailureDetails {
                http_status: None,
                ws_message_type: None,
                vendor_code: Some("course_batch.candidate_identity_changed".into()),
                message: "课程批次的句子与处理结果编号不一致；已保存结果保留。".into(),
                request_id: None,
            };
            (error, Some(details))
        }
        AppError::ResponseFormat(message) => (
            AppError::ResponseFormat(String::new()),
            Some(linewise_core::processing_queue::ProviderFailureDetails {
                http_status: None,
                ws_message_type: None,
                vendor_code: None,
                message: response_format_message(&message),
                request_id: None,
            }),
        ),
        AppError::ProviderDetailed(failure) => (
            AppError::Provider(failure.error),
            failure.details.map(|details| *details),
        ),
        error => (error, None),
    };
    let (kind, code, task_id) = match error {
        AppError::Ambiguous(task) => (FailureKind::Ambiguous, "dispatch_ambiguous", Some(task)),
        AppError::Provider(linewise_providers::ProviderError::Ambiguous { task_ref }) => {
            (FailureKind::Ambiguous, "dispatch_ambiguous", Some(task_ref))
        }
        AppError::Provider(linewise_providers::ProviderError::RateLimited { .. }) => {
            (FailureKind::Retryable, "provider_rate_limited", None)
        }
        AppError::Provider(linewise_providers::ProviderError::NotSent {
            cause: linewise_providers::NotSentCause::InvalidInput { detail },
        }) => (
            FailureKind::Retryable,
            cuda_probe_failure_code(&detail).unwrap_or("provider_not_sent"),
            None,
        ),
        AppError::Provider(linewise_providers::ProviderError::NotSent { .. }) => {
            (FailureKind::Retryable, "provider_not_sent", None)
        }
        AppError::Provider(linewise_providers::ProviderError::Unavailable { .. }) => {
            (FailureKind::Retryable, "provider_unavailable", None)
        }
        AppError::Storage(linewise_core::ports::StorageError::Conflict(marker))
            if marker == INPUT_IN_PROGRESS_CONFLICT =>
        {
            (FailureKind::Manual, INPUT_IN_PROGRESS_CODE, None)
        }
        AppError::Storage(linewise_core::ports::StorageError::Corrupt(marker))
            if marker == "storage.sqlite_corrupt" =>
        {
            (FailureKind::Manual, "storage.database_corrupt", None)
        }
        AppError::Cancelled => (FailureKind::Manual, "operation_cancelled", None),
        AppError::ResponseFormat(_) => (FailureKind::Manual, "semantic_invalid_response", None),
        AppError::Invalid(code) if code == "media.ffmpeg_not_configured" => {
            (FailureKind::Manual, "media.ffmpeg_not_configured", None)
        }
        AppError::Invalid(code) if code == "media.ffprobe_not_configured" => {
            (FailureKind::Manual, "media.ffprobe_not_configured", None)
        }
        AppError::Invalid(code) if code == "media.preparation_failed" => {
            (FailureKind::Manual, "media.preparation_failed", None)
        }
        _ => (FailureKind::Manual, "processing_requires_review", None),
    };
    JobFailure {
        kind,
        code: code.into(),
        task_id,
        details,
    }
}
async fn execute_command(
    app: &mut App,
    command: ProcessingCommand,
    file_speech: Option<&FileSpeechBinding>,
    job: &ProcessingJob,
    native_platform: Option<Arc<dyn crate::native_audio::NativeAudioPlatform>>,
    now: i64,
) -> Result<Vec<u8>, JobFailure> {
    let local_failure = |_: String| JobFailure {
        kind: FailureKind::Manual,
        code: "local_processing_requires_review".into(),
        task_id: None,
        details: None,
    };
    let preparation = command.audio_preparation().cloned();
    let local_gpu = command
        .audio_identity(app.processing_identity_for(ProcessingOperation::TextMemory))
        .map_err(local_failure)?
        .is_some();
    let bytes = match command {
        ProcessingCommand::NativeAudioSource { request, config } => {
            let cloud = cloud_for_job(app, file_speech).map_err(local_failure)?;
            serde_json::to_vec(
                &crate::native_audio::process_source_with_provider_typed(
                    app,
                    request,
                    config,
                    job,
                    native_platform
                        .ok_or_else(|| local_failure("native audio platform unavailable".into()))?,
                    cloud,
                    now,
                )
                .await
                .map_err(app_failure)?,
            )
        }
        ProcessingCommand::SubtitleMedia { request, config } => serde_json::to_vec(
            &crate::subtitle_media::import(app, request, config, job, native_platform, false, now)
                .await
                .map_err(app_failure)?,
        ),
        ProcessingCommand::NativeSubtitleMedia { request, config } => serde_json::to_vec(
            &crate::subtitle_media::import(app, request, config, job, native_platform, true, now)
                .await
                .map_err(app_failure)?,
        ),
        ProcessingCommand::Subtitle { request } => serde_json::to_vec(
            &app.process_subtitle(request, now)
                .await
                .map_err(app_failure)?,
        ),
        ProcessingCommand::Text { request } => serde_json::to_vec(
            &app.process_text(request, None, now)
                .await
                .map_err(app_failure)?,
        ),
        ProcessingCommand::Prepare {
            request,
            translation_recipe,
        } => {
            let course = if request.batch_review.is_some() || request.text_batch_recipe.is_some() {
                let target_language = request.target_language.clone();
                let text_batch_recipe = request.text_batch_recipe;
                let parent = job.clone();
                app.prepare_course_candidate_with_completion(
                    request,
                    translation_recipe,
                    now,
                    move |app, candidate| {
                        Box::pin(async move {
                            crate::media::complete_prepared_candidate(
                                app,
                                candidate,
                                &target_language,
                                text_batch_recipe,
                                &parent,
                            )
                            .await
                        })
                    },
                )
                .await
            } else {
                app.prepare_course_with_recipe_and_completion(
                    request,
                    translation_recipe,
                    now,
                    crate::media::complete_prepared_media,
                )
                .await
            }
            .map_err(app_failure)?;
            serde_json::to_vec(&course)
        }
        ProcessingCommand::NativeTextFile { request, config } => serde_json::to_vec(
            &crate::native_alignment::import_text(
                app,
                request,
                config,
                job,
                native_platform
                    .ok_or_else(|| local_failure("native alignment platform unavailable".into()))?,
                now,
            )
            .await
            .map_err(local_failure)?,
        ),
        ProcessingCommand::OfflineNativeTextFile { request, config } => serde_json::to_vec(
            &crate::native_alignment::import_offline_text(
                app,
                request,
                config,
                job,
                native_platform
                    .ok_or_else(|| local_failure("native alignment platform unavailable".into()))?,
                now,
            )
            .await
            .map_err(local_failure)?,
        ),
        ProcessingCommand::TextFile { request, config } => serde_json::to_vec(
            &crate::alignment::import_text(app, request, config, now)
                .await
                .map_err(local_failure)?,
        ),
        ProcessingCommand::AudioSource { request, config } => {
            let provider =
                speech_for_job(app, job, &config, file_speech, local_gpu).map_err(local_failure)?;
            let alignment = offline_alignment_for_job(app, job, &config, native_platform)
                .map_err(local_failure)?;
            serde_json::to_vec(
                &crate::speech::process_source_file_with_provider_typed(
                    app, request, config, provider, alignment, now,
                )
                .await
                .map_err(app_failure)?,
            )
        }
        ProcessingCommand::AudioPcm { request, config } => {
            let provider =
                speech_for_job(app, job, &config, file_speech, local_gpu).map_err(local_failure)?;
            let semantic_alignment =
                offline_alignment_for_job(app, job, &config, native_platform.clone())
                    .map_err(local_failure)?;
            let result = match config.audio_text_policy() {
                crate::speech::AudioTextPolicy::PreserveEnglishSentencesV1 => {
                    let alignment = offline_alignment_for_job(app, job, &config, native_platform)
                        .map_err(local_failure)?;
                    crate::speech::process_audio_offline_typed(
                        app,
                        request,
                        provider,
                        OfflineAudioExecution {
                            mode: OfflineAudioMode::EnglishSentencesV1,
                            alignment,
                        },
                        now,
                    )
                    .await
                }
                crate::speech::AudioTextPolicy::ConfiguredTextServices => {
                    crate::speech::process_audio_configured_text_typed(
                        app,
                        request,
                        provider,
                        now,
                        semantic_alignment,
                    )
                    .await
                }
                crate::speech::AudioTextPolicy::Legacy => {
                    crate::speech::process_audio_v5_or_legacy_typed(
                        app,
                        request,
                        provider,
                        now,
                        semantic_alignment,
                    )
                    .await
                }
            };
            serde_json::to_vec(&result.map_err(app_failure)?)
        }
        ProcessingCommand::LocalTranscript { request } => serde_json::to_vec(
            &crate::local_transcript::import_local_transcript(app, request, now)
                .await
                .map_err(local_failure)?,
        ),
    }
    .map_err(|_| JobFailure {
        kind: FailureKind::Manual,
        code: "invalid_business_result".into(),
        task_id: None,
        details: None,
    })?;
    let text_history = match app
        .processing_queue_repo()
        .text_failure_resolutions(&job.command.request_id)
    {
        Ok(history) => history,
        Err(linewise_core::ports::StorageError::Unsupported) => vec![],
        Err(error) => return Err(app_failure(AppError::Storage(error))),
    };
    let keep_original = text_history.last().is_some_and(|r| {
        matches!(
            r.request.action,
            linewise_core::text_failure_resolution::TextFailureAction::KeepOriginal {}
        )
    });
    if let Some(spec) = preparation.filter(|_| !keep_original) {
        let result: linewise_app::contract::CommandResult = serde_json::from_slice(&bytes)
            .map_err(|_| local_failure("invalid audio result".into()))?;
        // New batch mode publishes its reviewed text and matching media at each
        // append. EOF settles the parent; it must not review the growing course
        // a second time under a new whole-course request.
        if reviewed_batches_adopted(app, &result, &spec).map_err(app_failure)? {
            return Ok(bytes);
        }
        let mut recovered = if text_history.is_empty() {
            None
        } else {
            Some(
                app.text_failure_execution_context(&text_history, vec![])
                    .map_err(app_failure)?,
            )
        };
        let app = recovered.as_mut().unwrap_or(app);
        crate::media::complete_automatic_preparation(app, &result, &spec, job)
            .await
            .map_err(app_failure)?;
    }
    Ok(bytes)
}

fn reviewed_batches_adopted(
    app: &App,
    result: &linewise_app::contract::CommandResult,
    spec: &linewise_core::course_batches::CoursePreparationSpec,
) -> Result<bool, AppError> {
    if spec.batch_review.is_none() && spec.text_batch_recipe.is_none() {
        return Ok(false);
    }
    let Some(cursor) = app.course_batch_cursor(&result.material_id)? else {
        return Ok(false);
    };
    if cursor.total_batches == 0 || cursor.next_index != cursor.total_batches {
        return Ok(false);
    }
    let material = app
        .material(&result.material_id)?
        .ok_or_else(|| AppError::Invalid("completed batch course missing".into()))?;
    reviewed_cursor_matches(result, &cursor, &material)
}
fn reviewed_cursor_matches(
    result: &linewise_app::contract::CommandResult,
    cursor: &linewise_core::course_batch_publication::CourseBatchCursor,
    material: &linewise_core::execution::Material,
) -> Result<bool, AppError> {
    let hash = content_hash(
        &serde_json::to_vec(material).map_err(|error| AppError::Invalid(error.to_string()))?,
    );
    Ok(cursor.total_batches > 0
        && cursor.next_index == cursor.total_batches
        && cursor.material_id == result.material_id
        && cursor.plan_id == material.processing_fingerprint
        && cursor.sentence_count == material.sentences.len() as u64
        && result.sentence_count == material.sentences.len()
        && cursor.prefix_hash == hash)
}

fn offline_alignment_for_job(
    app: &App,
    job: &ProcessingJob,
    config: &WhisperConfig,
    platform: Option<Arc<dyn crate::native_audio::NativeAudioPlatform>>,
) -> Result<Option<Arc<dyn linewise_providers::transport::RawProvider>>, String> {
    if course_preparation_for_job(job)?.is_some_and(|s| {
        matches!(
            s.text_batch_recipe,
            Some(
                linewise_core::text_batch::BatchTextRecipe::SemanticTextFirstV5
                    | linewise_core::text_batch::BatchTextRecipe::ReferencedProcessedTextV6
                    | linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV7
                    | linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV8
            )
        )
    }) {
        return config
            .offline_alignment
            .as_ref()
            .map(|config| crate::native_alignment::semantic_provider(app, job, config, platform))
            .transpose();
    }
    if config.audio_text_policy() != crate::speech::AudioTextPolicy::PreserveEnglishSentencesV1 {
        return Ok(None);
    }
    config
        .offline_alignment
        .as_ref()
        .map(|config| crate::native_alignment::offline_provider(app, job, config, platform))
        .transpose()
}

fn speech_for_job(
    app: &App,
    job: &ProcessingJob,
    config: &WhisperConfig,
    binding: Option<&FileSpeechBinding>,
    local_gpu: bool,
) -> Result<Arc<dyn linewise_providers::transport::RawProvider>, String> {
    if local_gpu {
        if !matches!(binding, Some(FileSpeechBinding::LocalWhisper { .. })) {
            return Err("offline speech requires its admitted local binding".into());
        }
    } else if let Some(provider) = cloud_for_job(app, binding)? {
        return Ok(provider);
    }
    #[cfg(windows)]
    {
        crate::windows_chunk_factory::provider(app, job, config)
    }
    #[cfg(not(windows))]
    {
        let _ = job;
        crate::speech::whisper_provider_with_cancel(config.clone(), app.cancellation_token())
    }
}

fn cloud_for_job(
    app: &App,
    binding: Option<&FileSpeechBinding>,
) -> Result<Option<Arc<dyn linewise_providers::transport::RawProvider>>, String> {
    match binding {
        Some(FileSpeechBinding::Cloud { identity }) => app
            .file_speech_by_identity(identity)
            .map(Some)
            .ok_or_else(|| "admitted speech service is unavailable".into()),
        Some(FileSpeechBinding::LocalWhisper { .. }) | None => Ok(None),
    }
}

struct WatchState {
    done: bool,
    failed: bool,
}
struct CancelWatcher {
    state: Arc<(Mutex<WatchState>, Condvar)>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl CancelWatcher {
    fn start(
        repo: Arc<dyn ProcessingQueueRepo>,
        key: String,
        generation: u64,
        token: linewise_app::cancellation::CancellationToken,
        shutdown: Option<Arc<std::sync::atomic::AtomicBool>>,
    ) -> Result<Self, String> {
        let state = Arc::new((
            Mutex::new(WatchState {
                done: false,
                failed: false,
            }),
            Condvar::new(),
        ));
        let shared = state.clone();
        let thread = std::thread::Builder::new()
            .name("linewise-queue-cancel".into())
            .spawn(move || {
                let (mutex, wake) = &*shared;
                loop {
                    let guard = mutex.lock().unwrap_or_else(|p| p.into_inner());
                    if guard.done {
                        break;
                    }
                    drop(guard);
                    if shutdown
                        .as_ref()
                        .is_some_and(|signal| signal.load(std::sync::atomic::Ordering::Acquire))
                    {
                        token.cancel();
                    }
                    match repo.get(&key) {
                        Ok(Some(job)) if job.generation == generation => {
                            if job.cancel_requested {
                                token.cancel();
                            }
                        }
                        _ => {
                            token.cancel();
                            mutex.lock().unwrap_or_else(|p| p.into_inner()).failed = true;
                            break;
                        }
                    }
                    let guard = mutex.lock().unwrap_or_else(|p| p.into_inner());
                    if guard.done {
                        break;
                    }
                    drop(
                        wake.wait_timeout(guard, Duration::from_millis(20))
                            .unwrap_or_else(|p| p.into_inner()),
                    );
                }
            })
            .map_err(|_| "queue cancellation monitor cannot start")?;
        Ok(Self {
            state,
            thread: Some(thread),
        })
    }
    fn finish(mut self) -> Result<(), String> {
        self.stop();
        if self
            .state
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .failed
        {
            Err("queue cancellation state could not be read; work stopped".into())
        } else {
            Ok(())
        }
    }
    fn stop(&mut self) {
        self.state.0.lock().unwrap_or_else(|p| p.into_inner()).done = true;
        self.state.1.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
impl Drop for CancelWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod cancellation_races {
    use super::*;
    use linewise_providers::transport::UnconfiguredProvider;

    fn setup() -> (App, QueueIngress, ProcessingWorker, ProcessingJob) {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "linewise-preflight-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let app = crate::assemble(crate::WiringSpec {
            stores: linewise_storage::SqliteStores::open(root.join("state.sqlite")).unwrap(),
            provider: Arc::new(UnconfiguredProvider),
        });
        let ingress = QueueIngress::from_app(&app);
        ingress
            .enqueue(
                ProcessingCommand::Subtitle {
                    request: ProcessSubtitleRequest {
                        idempotency_key: "019a0000-0000-7000-8000-000000000809".into(),
                        source: b"1\n00:00:00,000 --> 00:00:01,000\nMust not dispatch.\n".to_vec(),
                        format: linewise_core::SubtitleFormat::Srt,
                        language: "en".into(),
                        media_duration_ms: None,
                    },
                },
                100,
                &ProcessControl::default(),
            )
            .unwrap();
        let worker = ProcessingWorker::open(&ingress, "preflight-worker".into()).unwrap();
        let claimed = worker.repo.claim_next(&worker.lease).unwrap().unwrap();
        (app, ingress, worker, claimed)
    }
    #[test]
    fn cancellation_before_watcher_start_is_synchronously_settled_without_business_begin() {
        let (mut app, ingress, mut worker, claimed) = setup();
        ingress
            .cancel(&claimed.command.request_id, claimed.revision)
            .unwrap();
        // No cancellation watcher exists yet. The claimed stale snapshot must
        // not admit processing, even though the App's old flag is still false.
        assert!(!app.cancellation_token().is_cancelled());
        let done = worker.execute(&mut app, claimed).unwrap();
        assert_eq!(done.state, TaskLifecycle::Cancelled);
        assert!(app.event_log().since(0).is_empty());
    }
    #[test]
    fn cancelled_preflight_failure_settles_using_current_revision() {
        let (app, ingress, worker, claimed) = setup();
        let _ = app;
        ingress
            .cancel(&claimed.command.request_id, claimed.revision)
            .unwrap();
        let done = worker.manual(&claimed, "service_context_changed").unwrap();
        assert_eq!(done.state, TaskLifecycle::Cancelled);
        assert!(worker.repo.claim_next(&worker.lease).unwrap().is_none());
    }
}

#[cfg(test)]
mod cuda_failure_projection_tests {
    use super::*;
    use linewise_providers::{transport::ProviderFailure, NotSentCause, ProviderError};

    fn invalid(detail: &str) -> AppError {
        AppError::Provider(ProviderError::NotSent {
            cause: NotSentCause::InvalidInput {
                detail: detail.into(),
            },
        })
    }
    #[test]
    fn exact_known_cuda_probe_codes_survive_the_public_queue_projection() {
        for code in [
            "native.cuda_probe_response_invalid",
            "native.cuda_worker_unsupported",
            "native.cuda_unavailable",
            "native.cuda_probe_failed",
            "native.cuda_probe_timeout",
            "native.cuda_worker_unavailable",
            "native.cuda_probe_io_failed",
        ] {
            let projected = app_failure(invalid(code));
            assert_eq!(projected.code, code);
            assert_eq!(projected.kind, FailureKind::Retryable);
            assert!(projected.validate());
        }
    }
    #[test]
    fn arbitrary_details_and_other_error_classes_keep_existing_public_codes() {
        for detail in [
            "native.cuda_future_code",
            "native.cuda_unavailable: private detail",
            "private arbitrary provider detail",
        ] {
            assert_eq!(app_failure(invalid(detail)).code, "provider_not_sent");
        }
        assert_eq!(
            app_failure(AppError::Provider(ProviderError::NotSent {
                cause: NotSentCause::TransportBeforeSend {
                    detail: "native.cuda_unavailable".into()
                },
            }))
            .code,
            "provider_not_sent"
        );
        assert_eq!(
            app_failure(AppError::Invalid("native.cuda_unavailable".into())).code,
            "processing_requires_review"
        );
    }
    #[test]
    fn detailed_error_keeps_existing_diagnostics_while_preserving_known_probe_code() {
        let details = linewise_core::processing_queue::ProviderFailureDetails {
            http_status: None,
            ws_message_type: None,
            vendor_code: None,
            message: "bounded public diagnostic".into(),
            request_id: None,
        };
        let error = AppError::ProviderDetailed(ProviderFailure {
            error: ProviderError::NotSent {
                cause: NotSentCause::InvalidInput {
                    detail: "native.cuda_worker_unsupported".into(),
                },
            },
            details: Some(Box::new(details.clone())),
        });
        let projected = app_failure(error);
        assert_eq!(projected.code, "native.cuda_worker_unsupported");
        assert_eq!(projected.details, Some(details));
    }
}

#[cfg(test)]
mod storage_failure_projection_tests {
    use super::*;
    use linewise_core::ports::StorageError;

    #[test]
    fn exact_publication_guards_have_stable_codes_and_safe_chinese_details() {
        for (error, code) in [
            (
                AppError::Storage(StorageError::Corrupt(
                    "prepared_course.audio_text_mismatch".into(),
                )),
                "course_batch.audio_text_mismatch",
            ),
            (
                AppError::Storage(StorageError::Corrupt(
                    "prepared_course.text_version_mismatch".into(),
                )),
                "course_batch.text_version_mismatch",
            ),
            (
                AppError::Storage(StorageError::Corrupt(
                    "prepared_course.incompatible_timeline".into(),
                )),
                "course_batch.incompatible_timeline",
            ),
            (
                AppError::Storage(StorageError::Corrupt(
                    "prepared_course.invalid_candidate".into(),
                )),
                "course_batch.invalid_candidate",
            ),
            (
                AppError::Storage(StorageError::Corrupt(
                    "prepared_course.invalid_script".into(),
                )),
                "course_batch.invalid_script",
            ),
            (
                AppError::Storage(StorageError::Corrupt(
                    "invalid prepared batch media binding".into(),
                )),
                "course_batch.media_binding_changed",
            ),
            (
                AppError::Storage(StorageError::Conflict(
                    "course_batch.prepared_snapshot_changed".into(),
                )),
                "course_batch.prepared_snapshot_changed",
            ),
            (
                AppError::Storage(StorageError::Conflict(
                    "course_batch.prepared_media_changed".into(),
                )),
                "course_batch.prepared_media_changed",
            ),
            (
                AppError::Storage(StorageError::Conflict(
                    "course batch cannot replace its published prefix".into(),
                )),
                "course_batch.published_prefix_changed",
            ),
            (
                AppError::Storage(StorageError::Conflict(
                    "course batch publication cursor changed".into(),
                )),
                "course_batch.publication_cursor_changed",
            ),
            (
                AppError::Invalid("appended mute ranges overlap retained prefix".into()),
                "course_batch.mute_prefix_overlap",
            ),
            (
                AppError::Invalid("retained processed prefix media is invalid".into()),
                "course_batch.retained_media_invalid",
            ),
            (
                AppError::Invalid("semantic final playback range invalid".into()),
                "course_batch.playback_range_invalid",
            ),
        ] {
            let failure = app_failure(error);
            assert_eq!(failure.kind, FailureKind::Manual);
            assert_eq!(failure.code, code);
            assert!(failure.task_id.is_none());
            let details = failure.details.as_ref().unwrap();
            assert_eq!(details.vendor_code.as_deref(), Some(code));
            assert!(!details.message.is_ascii());
            assert!(
                details.http_status.is_none()
                    && details.ws_message_type.is_none()
                    && details.request_id.is_none()
            );
            assert!(failure.validate());
        }
    }

    #[test]
    fn publication_guard_near_matches_and_wrong_error_types_never_leak() {
        let marker = "prepared_course.audio_text_mismatch";
        for error in [
            AppError::Storage(StorageError::Corrupt(format!(
                "{marker}: private transcript C:/private/file.wav"
            ))),
            AppError::Storage(StorageError::Corrupt(format!("{marker} "))),
            AppError::Storage(StorageError::Conflict(marker.into())),
            AppError::Storage(StorageError::Io(marker.into())),
            AppError::Invalid(marker.into()),
            AppError::Storage(StorageError::Conflict(
                "course_batch.prepared_media_changed: private path".into(),
            )),
        ] {
            let failure = app_failure(error);
            assert_eq!(failure.code, "processing_requires_review");
            assert!(failure.details.is_none());
            let encoded = serde_json::to_string(&failure).unwrap();
            assert!(!encoded.contains(marker) && !encoded.contains("private"));
            assert!(failure.validate());
        }
    }

    #[test]
    fn exact_sqlite_corruption_marker_has_a_stable_manual_public_code() {
        let projected = app_failure(AppError::Storage(StorageError::Corrupt(
            "storage.sqlite_corrupt".into(),
        )));
        assert_eq!(projected.kind, FailureKind::Manual);
        assert_eq!(projected.code, "storage.database_corrupt");
        assert!(projected.task_id.is_none());
        assert!(projected.details.is_none());
        assert!(projected.validate());
    }

    #[test]
    fn exact_input_in_progress_conflict_explains_the_original_task_action() {
        let marker = "the same input is still in progress; resume its original UUID";
        let projected = app_failure(AppError::Storage(StorageError::Conflict(marker.into())));
        assert_eq!(projected.kind, FailureKind::Manual);
        assert_eq!(projected.code, "file_import.input_in_progress");
        assert!(projected.task_id.is_none());
        let details = projected.details.as_ref().unwrap();
        assert_eq!(
            details.vendor_code.as_deref(),
            Some("file_import.input_in_progress")
        );
        assert_eq!(
            details.message,
            "同一素材还有未完成的处理记录，请在进度页查看并处理原任务后重试。"
        );
        assert!(details.http_status.is_none());
        assert!(details.ws_message_type.is_none());
        assert!(details.request_id.is_none());
        assert!(!serde_json::to_string(&projected).unwrap().contains(marker));
        assert!(projected.validate());
    }

    #[test]
    fn unrecognized_conflict_text_and_near_match_markers_never_leak() {
        for marker in [
            "C:/private/user-course.sqlite contains original transcript and credential sk-private-value",
            "the same input is still in progress; resume its original UUID: C:/private/course.mp4",
            "the same input is still in progress; resume its original UUID ",
            "another storage conflict with user material",
        ] {
            let projected = app_failure(AppError::Storage(StorageError::Conflict(marker.into())));
            assert_eq!(projected.kind, FailureKind::Manual);
            assert_eq!(projected.code, "processing_requires_review");
            assert!(projected.task_id.is_none());
            assert!(projected.details.is_none());
            assert!(!serde_json::to_string(&projected).unwrap().contains(marker));
            assert!(projected.validate());
        }
        let io = app_failure(AppError::Storage(StorageError::Io(
            "the same input is still in progress; resume its original UUID".into(),
        )));
        assert_eq!(io.code, "processing_requires_review");
        assert!(io.details.is_none());
    }

    #[test]
    fn known_course_batch_markers_keep_safe_diagnostic_codes() {
        for (error, code) in [
            (
                AppError::Storage(StorageError::Conflict(
                    "course batch parent scope changed or stopped".into(),
                )),
                "course_batch.parent_scope_changed",
            ),
            (
                AppError::Invalid("batch candidate snapshot identity changed".into()),
                "course_batch.candidate_identity_changed",
            ),
        ] {
            let projected = app_failure(error);
            assert_eq!(projected.kind, FailureKind::Manual);
            assert_eq!(projected.code, "processing_requires_review");
            let details = projected.details.as_ref().unwrap();
            assert_eq!(details.vendor_code.as_deref(), Some(code));
            assert!(!details.message.is_empty());
            assert!(projected.validate());
        }
    }

    #[test]
    fn other_corruption_and_arbitrary_text_stay_generic_without_leaking_details() {
        for detail in [
            "database version newer than supported",
            "invalid JSON structure",
            "storage.sqlite_corrupt: C:/private/user-course.sqlite",
            "C:/private/user-course.sqlite contains arbitrary original transcript",
        ] {
            for error in [
                AppError::Storage(StorageError::Corrupt(detail.into())),
                AppError::Storage(StorageError::Io(detail.into())),
                AppError::Invalid(detail.into()),
            ] {
                let projected = app_failure(error);
                assert_eq!(projected.kind, FailureKind::Manual);
                assert_eq!(projected.code, "processing_requires_review");
                assert!(projected.task_id.is_none());
                assert!(projected.details.is_none());
                assert!(projected.validate());
                assert!(!serde_json::to_string(&projected).unwrap().contains(detail));
            }
        }
        assert_eq!(
            app_failure(AppError::Storage(StorageError::Io(
                "storage.sqlite_corrupt".into()
            )))
            .code,
            "processing_requires_review"
        );
    }
}

#[cfg(test)]
mod default_name_tests {
    use super::*;
    #[test]
    fn typed_paths_keep_filename_and_prefer_the_media_over_a_companion_text() {
        let mut request = TextFileRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000991".into(),
            source_path: "C:\\Downloads\\讲义.txt".into(),
            language: "en".into(),
            audio_path: None,
        };
        assert_eq!(
            ProcessingCommand::TextFile {
                request: request.clone(),
                config: None
            }
            .default_display_name()
            .as_deref(),
            Some("讲义.txt")
        );
        request.audio_path = Some("/downloads/Lecture.mp4".into());
        assert_eq!(
            ProcessingCommand::TextFile {
                request,
                config: None
            }
            .default_display_name()
            .as_deref(),
            Some("Lecture.mp4")
        );
    }
    #[test]
    fn local_transcript_default_uses_original_source_filename_instead_of_derived_pcm() {
        let request = LocalTranscriptRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000992".into(),
            pcm_path: "/jobs/hash.pcm.wav".into(),
            source_path: Some("C:\\课程\\Original.mp3".into()),
            language: "en".into(),
            raw_response_path: "/jobs/raw.json".into(),
            model_path: "/model.bin".into(),
        };
        assert_eq!(
            ProcessingCommand::LocalTranscript { request }
                .default_display_name()
                .as_deref(),
            Some("Original.mp3")
        );
    }
}

/// Only the persisted admitted recipe selects a pipeline. An old payload with
/// no field continues its original whole-file path even with a newer adapter.
pub(crate) fn audio_sentence_policy_for_job(
    job: &ProcessingJob,
) -> Result<Option<linewise_core::offline_sentences::SentenceUnitPolicy>, String> {
    Ok(ProcessingCommand::for_job(job)?.audio_sentence_policy())
}
pub(crate) fn course_batch_policy_for_job(
    job: &ProcessingJob,
) -> Result<Option<linewise_core::course_batches::CourseBatchPolicy>, String> {
    Ok(ProcessingCommand::decode(job)?.course_batch_policy)
}

/// New audio imports freeze this selection inside their original request.
/// Historical imports remain unprepared; live settings never fill a default.
pub(crate) fn semantic_tail_recipe_for_job(
    job: &ProcessingJob,
) -> Result<Option<linewise_core::semantic_audio_identity::SemanticTailRecipe>, String> {
    Ok(ProcessingCommand::decode(job)?.semantic_tail_recipe)
}

/// Only frozen V5 native audio may consume this optional alignment selection.
pub(crate) fn native_semantic_alignment_config_for_job(
    job: &ProcessingJob,
) -> Result<Option<crate::native_alignment::NativeCtcConfig>, String> {
    let command = ProcessingCommand::decode(job)?.command;
    Ok(match &command {
        ProcessingCommand::NativeAudioSource { .. } => command.semantic_alignment_config().cloned(),
        _ => None,
    })
}

pub(crate) fn semantic_alignment_fallback_recipe_for_job(
    job: &ProcessingJob,
) -> Result<Option<linewise_core::semantic_audio_identity::SemanticAlignmentFallbackRecipe>, String>
{
    Ok(ProcessingCommand::decode(job)?.semantic_alignment_fallback_recipe)
}

pub(crate) fn cloud_asr_scheduling_recipe_for_job(
    job: &ProcessingJob,
) -> Result<Option<linewise_core::course_batches::CloudAsrSchedulingRecipe>, String> {
    Ok(ProcessingCommand::decode(job)?.cloud_asr_scheduling_recipe)
}

pub(crate) fn business_batch_window_recipe_for_job(
    job: &ProcessingJob,
) -> Result<Option<linewise_core::course_batches::BusinessBatchWindowRecipe>, String> {
    Ok(ProcessingCommand::decode(job)?.business_batch_window_recipe)
}

pub(crate) fn course_instance_recipe_for_job(
    job: &ProcessingJob,
) -> Result<Option<linewise_core::semantic_audio_identity::CourseInstanceRecipe>, String> {
    Ok(ProcessingCommand::decode(job)?.course_instance_recipe)
}

pub(crate) fn source_text_budget_recipe_for_job(
    job: &ProcessingJob,
) -> Result<Option<linewise_core::source_text_batch::SourceTextBudgetRecipe>, String> {
    Ok(ProcessingCommand::decode(job)?.source_text_budget_recipe)
}

pub(crate) fn course_preparation_for_job(
    job: &ProcessingJob,
) -> Result<Option<linewise_core::course_batches::CoursePreparationSpec>, String> {
    Ok(ProcessingCommand::decode(job)?
        .command
        .audio_preparation()
        .cloned())
}

pub(crate) fn text_identity_matches_job(job: &ProcessingJob, text: &str) -> bool {
    let Ok(payload) = ProcessingCommand::decode(job) else {
        return false;
    };
    match payload.command.explicit_identity(text) {
        Ok(Some(identity)) => return identity == job.command.service_identity,
        Err(_) => return false,
        Ok(None) => {}
    }
    if job.command.service_identity == text {
        return true;
    }
    let speech = match payload.file_speech {
        Some(FileSpeechBinding::Cloud { identity }) => identity,
        _ => return false,
    };
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    bytes.extend_from_slice(speech.as_bytes());
    job.command.service_identity == format!("services-v1:{speech}:{}", content_hash(&bytes))
}

pub(crate) fn recorded_text_batch_for_job(job: &ProcessingJob) -> Result<bool, String> {
    Ok(ProcessingCommand::decode(job)?
        .recorded_text_batch_recipe
        .is_some())
}

#[cfg(test)]
mod response_format_projection_tests {
    use super::*;
    #[test]
    fn coverage_detail_and_failed_task_survive_text_stage_projection() {
        let message = "grouping coverage: groups[0][1]：预期索引 1，实际为 18；缺少索引 1..17。";
        let failure = app_failure(AppError::TextStageFailure {
            cue_grouping_version: 1,
            task_id: "saved-original-task".into(),
            cause: Box::new(AppError::ResponseFormat(message.into())),
        });
        assert_eq!(failure.code, "semantic_grouping.semantic_invalid_response");
        assert_eq!(failure.task_id.as_deref(), Some("saved-original-task"));
        let details = failure.details.unwrap();
        assert_eq!(details.message, message);
        assert!(details.http_status.is_none());
        assert!(details.vendor_code.is_none());
        assert!(details.request_id.is_none());
    }
    #[test]
    fn syntax_and_schema_diagnostics_keep_category_line_and_column_without_response_body() {
        for detail in [
            "response schema: category=Syntax line=3 column=17",
            "response schema: category=Data line=1 column=23",
            "response envelope: response envelope JSON: category=Eof line=2 column=4",
        ] {
            let failure = app_failure(AppError::ResponseFormat(detail.into()));
            assert_eq!(failure.details.unwrap().message, detail);
        }
    }
    #[test]
    fn arbitrary_decoder_prose_and_legacy_echoed_values_are_not_published() {
        for detail in [
            "private transcript sk-do-not-show",
            "response schema: invalid type: string \"private transcript\", expected a sequence at line 1 column 40",
            "response envelope: private response body",
        ] {
            let failure = app_failure(AppError::ResponseFormat(detail.into()));
            let rendered = serde_json::to_string(&failure).unwrap();
            assert!(!rendered.contains("private"));
            assert!(!rendered.contains("sk-do-not-show"));
            assert!(failure.details.unwrap().message.contains("原始响应已保存"));
        }
    }
}

#[cfg(all(test, feature = "factory-sqlite"))]
mod reviewed_batch_completion_tests {
    use super::*;
    use linewise_core::{
        course_batch_publication::CourseBatchCursor, execution::Material, Subtitle, SubtitleCue,
    };
    fn fixture() -> (
        linewise_app::contract::CommandResult,
        CourseBatchCursor,
        Material,
    ) {
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![SubtitleCue {
                id: 0,
                start_ms: 0,
                end_ms: 1000,
                end_estimated: false,
                text: "An already reviewed statement.".into(),
                words: vec![],
            }],
        };
        let material = Material {
            material_id: "reviewed-course".into(),
            source_hash: content_hash(b"source"),
            processing_fingerprint: content_hash(b"frozen-reviewed-plan"),
            sentences: linewise_core::segment_cues(&raw.cues, &[vec![0]]).unwrap(),
            raw: raw.clone(),
            linear: raw,
        };
        let result = linewise_app::contract::CommandResult {
            material_id: material.material_id.clone(),
            sentence_count: 1,
        };
        let cursor = CourseBatchCursor {
            parent_request_id: "019a0000-0000-7000-8000-000000009900".into(),
            plan_id: material.processing_fingerprint.clone(),
            material_id: material.material_id.clone(),
            next_index: 2,
            total_batches: 2,
            published_until_ms: 1000,
            source_duration_ms: 1000,
            sentence_count: 1,
            prefix_hash: content_hash(&serde_json::to_vec(&material).unwrap()),
        };
        (result, cursor, material)
    }
    #[test]
    fn only_exact_complete_published_prefix_can_skip_whole_course_review() {
        let (result, cursor, material) = fixture();
        assert!(reviewed_cursor_matches(&result, &cursor, &material).unwrap());
        let mut partial = cursor.clone();
        partial.next_index = 1;
        assert!(!reviewed_cursor_matches(&result, &partial, &material).unwrap());
        let mut changed = material.clone();
        changed.processing_fingerprint = content_hash(b"other plan");
        assert!(!reviewed_cursor_matches(&result, &cursor, &changed).unwrap());
        let mut damaged = cursor.clone();
        damaged.prefix_hash = content_hash(b"other prefix");
        assert!(!reviewed_cursor_matches(&result, &damaged, &material).unwrap());
    }
    #[test]
    fn legacy_and_new_nonbatch_preparation_keep_their_final_candidate_gate() {
        let app = App::new(
            linewise_storage::SqliteStores::memory().unwrap(),
            Arc::new(linewise_providers::transport::UnconfiguredProvider),
        );
        let (result, _, _) = fixture();
        let mut spec = linewise_core::course_batches::CoursePreparationSpec {
            text_batch_recipe: None,
            target_language: "zh".into(),
            translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
            batch_review: None,
        };
        assert!(!reviewed_batches_adopted(&app, &result, &spec).unwrap());
        spec.batch_review = Some(linewise_core::course_batches::BatchReviewSpec {
            mode: linewise_core::course_batches::BatchReviewMode::Disabled,
            thinking_recipe: None,
        });
        assert!(!reviewed_batches_adopted(&app, &result, &spec).unwrap());
    }
}

#[cfg(test)]
mod semantic_alignment_fallback_contract_tests {
    use super::*;
    use linewise_core::semantic_audio_identity::{
        SemanticAlignmentFallbackRecipe, SemanticTailRecipe,
    };
    const ID: &str = "019a0000-0000-7000-8000-000000001501";
    fn command(tag: &str, ctc: bool, recipe: Option<&str>) -> ProcessingCommand {
        let mut request =
            serde_json::json!({"idempotency_key":ID,"pcm_path":"fixture.mp4","language":"en"});
        if let Some(recipe) = recipe {
            request["preparation"] = serde_json::json!({"target_language":"zh","translation_recipe":"neighbor_context_v1","batch_review":{"mode":"disabled"},"text_batch_recipe":recipe});
        }
        let mut config = if tag == "native_audio_source" {
            serde_json::json!({"model_path":"whisper.bin","job_root":"native-jobs"})
        } else {
            serde_json::json!({"executable":"worker.exe","ffmpeg":"ffmpeg.exe","model_dir":"models","model":"whisper.bin","job_root":"jobs","runtime":"whisper_cpp_cuda_v1"})
        };
        if ctc {
            config["offline_alignment"] =
                serde_json::json!({"model_path":"ctc.onnx","job_root":"ctc-jobs"});
        }
        serde_json::from_value(serde_json::json!({tag:{"request":request,"config":config}}))
            .unwrap()
    }
    fn job(command: &ProcessingCommand, policy: Option<serde_json::Value>) -> ProcessingJob {
        let mut payload = serde_json::json!({"version":1,"command":command});
        if let Some(policy) = policy {
            payload["semantic_alignment_fallback_recipe"] = policy;
        }
        let bytes = serde_json::to_vec(&payload).unwrap();
        ProcessingJob {
            command: NewProcessingJob {
                request_id: ID.into(),
                operation: command.operation(),
                payload_hash: content_hash(&bytes),
                payload: bytes,
                service_identity: "fixture-provider".into(),
                file_envelope: None,
                created_at_ms: 100,
            },
            enqueue_seq: 1,
            state: linewise_core::TaskLifecycle::Active,
            stage: None,
            revision: 1,
            generation: 1,
            worker: None,
            cancel_requested: false,
            result: None,
            failure: None,
        }
    }
    #[test]
    fn prefix_tail_v2_freezes_new_v6_only_and_preserves_previous_none_or_v1() {
        for tag in ["audio_source", "audio_pcm", "native_audio_source"] {
            let v6 = command(tag, true, Some("referenced_processed_text_v6"));
            let v5 = command(tag, true, Some("semantic_text_first_v5"));
            assert_eq!(
                v6.semantic_tail_for_admission(None),
                Some(SemanticTailRecipe::HoldUnclaimedSuffixV2)
            );
            assert_eq!(
                v5.semantic_tail_for_admission(None),
                Some(SemanticTailRecipe::HoldLastGroupV1)
            );
            let old = ProcessingCommand::decode(&job(&v6, None)).unwrap();
            assert!(v6.semantic_tail_for_admission(Some(&old)).is_none());
            let mut previous = old;
            previous.semantic_tail_recipe = Some(SemanticTailRecipe::HoldLastGroupV1);
            assert_eq!(
                v6.semantic_tail_for_admission(Some(&previous)),
                Some(SemanticTailRecipe::HoldLastGroupV1)
            );
        }
    }
    #[test]
    fn prefix_tail_v2_typed_gate_rejects_non_v6_or_unknown_and_accepts_three_tags() {
        for tag in ["audio_source", "audio_pcm", "native_audio_source"] {
            for (recipe, expected) in [
                ("referenced_processed_text_v6", true),
                ("endpoint_processed_text_v7", true),
                ("endpoint_processed_text_v8", true),
                ("semantic_text_first_v5", false),
            ] {
                let mut j = job(&command(tag, true, Some(recipe)), None);
                let mut payload: serde_json::Value =
                    serde_json::from_slice(&j.command.payload).unwrap();
                payload["semantic_tail_recipe"] =
                    serde_json::json!(SemanticTailRecipe::HoldUnclaimedSuffixV2);
                j.command.payload = serde_json::to_vec(&payload).unwrap();
                j.command.payload_hash = content_hash(&j.command.payload);
                assert_eq!(semantic_tail_recipe_for_job(&j).is_ok(), expected);
                payload["semantic_tail_recipe"] = serde_json::json!("future_unadmitted_rule");
                j.command.payload = serde_json::to_vec(&payload).unwrap();
                j.command.payload_hash = content_hash(&j.command.payload);
                assert!(semantic_tail_recipe_for_job(&j).is_err());
            }
        }
    }
    #[test]
    fn fallback_freezes_only_new_v5_with_explicit_ctc() {
        for tag in ["audio_source", "audio_pcm", "native_audio_source"] {
            let configured = command(tag, true, Some("semantic_text_first_v5"));
            assert_eq!(
                configured.semantic_alignment_fallback_for_admission(None),
                Some(SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsAndWordTargetsV2)
            );
            assert!(command(tag, false, Some("semantic_text_first_v5"))
                .semantic_alignment_fallback_for_admission(None)
                .is_none());
            assert!(command(tag, true, Some("cue_groups_and_text_v4"))
                .semantic_alignment_fallback_for_admission(None)
                .is_none());
            assert!(command(tag, true, None)
                .semantic_alignment_fallback_for_admission(None)
                .is_none());
        }
        assert!(
            command("native_audio_source", false, Some("semantic_text_first_v5"))
                .semantic_alignment_fallback_for_admission(None)
                .is_none()
        );
    }
    #[test]
    fn fallback_previous_none_and_some_are_replayed_without_upgrade() {
        let command = command("audio_source", true, Some("semantic_text_first_v5"));
        let historical = job(&command, None);
        let previous = ProcessingCommand::decode(&historical).unwrap();
        assert!(command
            .semantic_alignment_fallback_for_admission(Some(&previous))
            .is_none());
        let selected = job(
            &command,
            Some(serde_json::json!(
                SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsV1
            )),
        );
        let previous = ProcessingCommand::decode(&selected).unwrap();
        assert_eq!(
            command.semantic_alignment_fallback_for_admission(Some(&previous)),
            Some(SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsV1)
        );
    }
    #[test]
    fn fallback_decode_rejects_unknown_non_v5_and_missing_ctc() {
        let policy = Some(serde_json::json!(
            SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsV1
        ));
        let valid = command("audio_pcm", true, Some("semantic_text_first_v5"));
        assert_eq!(
            semantic_alignment_fallback_recipe_for_job(&job(&valid, policy.clone())).unwrap(),
            Some(SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsV1)
        );
        assert!(semantic_alignment_fallback_recipe_for_job(&job(
            &valid,
            Some(serde_json::json!("future_rule"))
        ))
        .is_err());
        for invalid in [
            command("audio_source", false, Some("semantic_text_first_v5")),
            command("audio_source", true, Some("cue_groups_and_text_v4")),
            command("native_audio_source", false, Some("semantic_text_first_v5")),
        ] {
            assert!(
                semantic_alignment_fallback_recipe_for_job(&job(&invalid, policy.clone())).is_err()
            );
        }
    }
    #[test]
    fn fallback_none_keeps_previous_envelope_serialization_bytes() {
        #[derive(Serialize)]
        struct PreviousPayload {
            version: u32,
            command: ProcessingCommand,
            #[serde(skip_serializing_if = "Option::is_none")]
            file_speech: Option<FileSpeechBinding>,
            #[serde(skip_serializing_if = "Option::is_none")]
            course_batch_policy: Option<linewise_core::course_batches::CourseBatchPolicy>,
            #[serde(skip_serializing_if = "Option::is_none")]
            recorded_text_batch_recipe: Option<String>,
            #[serde(skip_serializing_if = "Option::is_none")]
            semantic_tail_recipe: Option<SemanticTailRecipe>,
        }
        let old = PreviousPayload {
            version: 1,
            command: command("audio_source", true, Some("semantic_text_first_v5")),
            file_speech: None,
            course_batch_policy: None,
            recorded_text_batch_recipe: None,
            semantic_tail_recipe: Some(SemanticTailRecipe::HoldLastGroupV1),
        };
        let bytes = serde_json::to_vec(&old).unwrap();
        let now: Payload = serde_json::from_slice(&bytes).unwrap();
        assert!(now.semantic_alignment_fallback_recipe.is_none());
        assert!(now.cloud_asr_scheduling_recipe.is_none());
        assert_eq!(serde_json::to_vec(&now).unwrap(), bytes);
    }
    #[test]
    fn independent_cloud_scheduling_new_freeze_and_legacy_identity_are_separate() {
        use linewise_core::course_batches::{
            BusinessBatchWindowRecipe, CloudAsrSchedulingRecipe, CourseBatchPolicy,
        };
        let cloud = FileSpeechBinding::Cloud {
            identity: "original-cloud-identity".into(),
        };
        let local = FileSpeechBinding::LocalWhisper {
            identity: "original-whisper-identity".into(),
        };
        let policy = Some(CourseBatchPolicy::TenMinuteOriginalV1);
        let window = Some(BusinessBatchWindowRecipe::TwentyMinutesV1);
        let selected = Some(CloudAsrSchedulingRecipe::IndependentSealedDeliveriesV1);
        assert_eq!(
            cloud_asr_schedule_for_admission(None, Some(&cloud), policy, window),
            selected
        );
        assert!(cloud_asr_schedule_for_admission(None, Some(&local), policy, window).is_none());
        assert!(cloud_asr_schedule_for_admission(None, Some(&cloud), policy, None).is_none());
        let command = command("audio_source", true, Some("semantic_text_first_v5"));
        let legacy = job(&command, None);
        let previous = ProcessingCommand::decode(&legacy).unwrap();
        assert!(
            cloud_asr_schedule_for_admission(Some(&previous), Some(&cloud), policy, window)
                .is_none()
        );
        let mut value: serde_json::Value = serde_json::from_slice(&legacy.command.payload).unwrap();
        value["file_speech"] = serde_json::to_value(&cloud).unwrap();
        value["course_batch_policy"] = serde_json::to_value(policy).unwrap();
        value["business_batch_window_recipe"] = serde_json::to_value(window).unwrap();
        value["cloud_asr_scheduling_recipe"] = serde_json::to_value(selected).unwrap();
        let mut frozen = legacy.clone();
        frozen.command.payload = serde_json::to_vec(&value).unwrap();
        frozen.command.payload_hash = content_hash(&frozen.command.payload);
        let admitted = ProcessingCommand::decode(&frozen).unwrap();
        assert_eq!(
            cloud_asr_scheduling_recipe_for_job(&frozen).unwrap(),
            selected
        );
        assert_eq!(
            cloud_asr_schedule_for_admission(Some(&admitted), Some(&local), None, None),
            selected
        );
        assert_eq!(
            serde_json::to_vec(&admitted.command).unwrap(),
            serde_json::to_vec(&previous.command).unwrap()
        );
        // The scheduling field never enters command/provider ASR identities.
        assert_eq!(
            frozen.command.service_identity,
            legacy.command.service_identity
        );
        value["cloud_asr_scheduling_recipe"] = serde_json::json!("future_unadmitted_recipe");
        frozen.command.payload = serde_json::to_vec(&value).unwrap();
        frozen.command.payload_hash = content_hash(&frozen.command.payload);
        assert!(cloud_asr_scheduling_recipe_for_job(&frozen).is_err());
    }
    #[test]
    fn native_ctc_selection_is_frozen_and_never_enters_the_asr_identity() {
        let old = command("native_audio_source", false, Some("semantic_text_first_v5"));
        let selected = command("native_audio_source", true, Some("semantic_text_first_v5"));
        let old_job = job(&old, None);
        assert!(native_semantic_alignment_config_for_job(&old_job)
            .unwrap()
            .is_none());
        let selected_job = job(&selected, None);
        let config = native_semantic_alignment_config_for_job(&selected_job)
            .unwrap()
            .unwrap();
        assert_eq!(config.model_path, std::path::PathBuf::from("ctc.onnx"));
        let old_payload = ProcessingCommand::decode(&old_job).unwrap();
        assert!(selected
            .semantic_alignment_fallback_for_admission(Some(&old_payload))
            .is_none());
        let (
            ProcessingCommand::NativeAudioSource { config: a, .. },
            ProcessingCommand::NativeAudioSource { config: b, .. },
        ) = (&old, &selected)
        else {
            unreachable!()
        };
        let original = serde_json::to_vec(
            &serde_json::json!({"model_path":"whisper.bin","job_root":"native-jobs"}),
        )
        .unwrap();
        // Match the original struct's field order, rather than sorted Value order.
        let original = std::str::from_utf8(&original).unwrap();
        assert!(original.contains("whisper.bin"));
        let original_bytes = br#"{"model_path":"whisper.bin","job_root":"native-jobs"}"#;
        assert_eq!(serde_json::to_vec(a).unwrap(), original_bytes);
        assert_eq!(
            a.asr_admission_identity().unwrap(),
            format!("local-native-whisper-v1:{}", content_hash(original_bytes))
        );
        assert_eq!(
            a.asr_admission_identity().unwrap(),
            b.asr_admission_identity().unwrap()
        );
        assert!(native_semantic_alignment_config_for_job(&job(
            &command("native_audio_source", true, Some("cue_groups_and_text_v4")),
            None
        ))
        .unwrap()
        .is_none());
    }

    #[test]
    fn new_course_instance_is_frozen_and_old_payloads_do_not_upgrade() {
        use linewise_core::semantic_audio_identity::CourseInstanceRecipe;
        for tag in ["audio_source", "audio_pcm", "native_audio_source"] {
            let cmd = command(
                tag,
                tag != "native_audio_source",
                Some("endpoint_processed_text_v8"),
            );
            assert_eq!(
                cmd.course_instance_for_admission(None),
                Some(CourseInstanceRecipe::RequestScopedV1)
            );
            let old = job(&cmd, None);
            let previous = ProcessingCommand::decode(&old).unwrap();
            assert!(cmd.course_instance_for_admission(Some(&previous)).is_none());
            let mut value: serde_json::Value =
                serde_json::from_slice(&old.command.payload).unwrap();
            value["course_instance_recipe"] = serde_json::json!("request_scoped_v1");
            let mut selected = old;
            selected.command.payload = serde_json::to_vec(&value).unwrap();
            selected.command.payload_hash = content_hash(&selected.command.payload);
            assert_eq!(
                course_instance_recipe_for_job(&selected).unwrap(),
                Some(CourseInstanceRecipe::RequestScopedV1)
            );
            value["course_instance_recipe"] = serde_json::json!("future_recipe");
            selected.command.payload = serde_json::to_vec(&value).unwrap();
            selected.command.payload_hash = content_hash(&selected.command.payload);
            assert!(ProcessingCommand::decode(&selected).is_err());
        }
    }

    fn with_business_fields(
        mut job: ProcessingJob,
        business: Option<&str>,
        budget: Option<&str>,
    ) -> ProcessingJob {
        let mut value: serde_json::Value = serde_json::from_slice(&job.command.payload).unwrap();
        if let Some(policy) = business {
            value["business_batch_window_recipe"] = serde_json::json!(policy);
        }
        if let Some(policy) = budget {
            value["source_text_budget_recipe"] = serde_json::json!(policy);
        }
        job.command.payload = serde_json::to_vec(&value).unwrap();
        job.command.payload_hash = content_hash(&job.command.payload);
        job
    }
    #[test]
    fn business_window_new_v5_freezes_twenty_and_joint_budget_for_three_audio_tags() {
        use linewise_core::{
            course_batches::BusinessBatchWindowRecipe, source_text_batch::SourceTextBudgetRecipe,
        };
        for tag in ["audio_source", "audio_pcm", "native_audio_source"] {
            let command = command(
                tag,
                tag != "native_audio_source",
                Some("semantic_text_first_v5"),
            );
            let window = command.business_batch_window_for_admission(None);
            assert_eq!(window, Some(BusinessBatchWindowRecipe::TwentyMinutesV1));
            assert_eq!(
                command.source_text_budget_for_admission(None, window),
                Some(SourceTextBudgetRecipe::TwentyMinuteJointStreamV1)
            );
            let j = with_business_fields(
                job(&command, None),
                Some("twenty_minutes_v1"),
                Some("twenty_minute_joint_stream_v1"),
            );
            assert_eq!(business_batch_window_recipe_for_job(&j).unwrap(), window);
            assert_eq!(
                source_text_budget_recipe_for_job(&j).unwrap(),
                Some(SourceTextBudgetRecipe::TwentyMinuteJointStreamV1)
            );
        }
    }
    #[test]
    fn business_window_previous_none_is_preserved_independently_from_new_defaults() {
        use linewise_core::course_batches::BusinessBatchWindowRecipe;
        let command = command("audio_source", true, Some("semantic_text_first_v5"));
        let old = job(&command, None);
        let previous = ProcessingCommand::decode(&old).unwrap();
        assert!(business_batch_window_recipe_for_job(&old)
            .unwrap()
            .is_none());
        assert!(source_text_budget_recipe_for_job(&old).unwrap().is_none());
        assert!(command
            .business_batch_window_for_admission(Some(&previous))
            .is_none());
        assert!(command
            .source_text_budget_for_admission(
                Some(&previous),
                Some(BusinessBatchWindowRecipe::ThirtyMinutesV1)
            )
            .is_none());
        let window_only = with_business_fields(old, Some("thirty_minutes_v1"), None);
        let previous = ProcessingCommand::decode(&window_only).unwrap();
        assert_eq!(
            command.business_batch_window_for_admission(Some(&previous)),
            Some(BusinessBatchWindowRecipe::ThirtyMinutesV1)
        );
        assert!(command
            .source_text_budget_for_admission(
                Some(&previous),
                Some(BusinessBatchWindowRecipe::ThirtyMinutesV1)
            )
            .is_none());
    }
    #[test]
    fn business_window_unknown_values_non_v5_and_budget_without_window_are_rejected() {
        let valid = command("audio_source", true, Some("semantic_text_first_v5"));
        for (window, budget) in [
            (Some("future_window"), None),
            (Some("thirty_minutes_v1"), Some("future_budget")),
            (None, Some("thirty_minute_joint_v1")),
        ] {
            assert!(ProcessingCommand::decode(&with_business_fields(
                job(&valid, None),
                window,
                budget
            ))
            .is_err());
        }
        for old in [
            command("audio_source", true, Some("cue_groups_and_text_v4")),
            command("audio_source", false, None),
        ] {
            assert!(old.business_batch_window_for_admission(None).is_none());
            assert!(ProcessingCommand::decode(&with_business_fields(
                job(&old, None),
                Some("thirty_minutes_v1"),
                Some("thirty_minute_joint_v1")
            ))
            .is_err());
        }
        let subtitle:ProcessingCommand=serde_json::from_value(serde_json::json!({"subtitle":{"request":{"idempotency_key":ID,"source":[],"format":"srt","language":"en","media_duration_ms":null}}})).unwrap();
        assert!(subtitle.business_batch_window_for_admission(None).is_none());
        assert!(ProcessingCommand::decode(&with_business_fields(
            job(&subtitle, None),
            Some("thirty_minutes_v1"),
            Some("thirty_minute_joint_v1")
        ))
        .is_err());
    }
}

#[cfg(test)]
mod final_translation_admission_tests {
    use super::*;
    use linewise_core::text_batch::BatchTextRecipe;
    fn ingress() -> QueueIngress {
        let app = App::new(
            linewise_storage::SqliteStores::memory().unwrap(),
            Arc::new(linewise_providers::transport::UnconfiguredProvider),
        );
        let mut ingress = QueueIngress::from_app(&app);
        ingress.text_batch_with_translation = true;
        ingress.text_batch_without_translation = true;
        ingress.source_text_with_translation = true;
        ingress.source_text_without_translation = true;
        ingress
    }
    fn command(tag: &str, recipe: Option<&str>, translation: &str) -> ProcessingCommand {
        let mut prep = serde_json::json!({"target_language":"zh","translation_recipe":translation,"batch_review":{"mode":"disabled"}});
        if let Some(recipe) = recipe {
            prep["text_batch_recipe"] = serde_json::json!(recipe);
        }
        let config = if tag == "native_audio_source" {
            serde_json::json!({"model_path":"whisper.bin","job_root":"native-jobs"})
        } else {
            serde_json::json!({"executable":"worker.exe","ffmpeg":"ffmpeg.exe","model_dir":"models","model":"whisper.bin","job_root":"jobs","runtime":"whisper_cpp_cuda_v1"})
        };
        serde_json::from_value(serde_json::json!({tag:{"request":{"idempotency_key":"019a0000-0000-7000-8000-000000001701","pcm_path":"fixture.mp4","language":"en","preparation":prep},"config":config}})).unwrap()
    }
    #[test]
    fn final_translation_admission_new_auto_v8_is_reachable_for_all_audio_roots() {
        let ingress = ingress();
        for tag in ["audio_source", "audio_pcm", "native_audio_source"] {
            let mut command = command(tag, None, "neighbor_context_v1");
            ingress
                .freeze_text_batch_recipe(&mut command, None)
                .unwrap();
            let prep = command.audio_preparation().unwrap();
            assert_eq!(
                prep.text_batch_recipe,
                Some(BatchTextRecipe::EndpointProcessedTextV8)
            );
            assert_eq!(
                prep.translation_recipe,
                PreparationTranslationRecipe::FinalTextBoundedV1
            );
        }
    }
    #[test]
    fn final_translation_admission_old_none_and_frozen_neighbor_never_upgrade() {
        let ingress = ingress();
        for old_recipe in [
            None,
            Some("referenced_processed_text_v6"),
            Some("endpoint_processed_text_v7"),
        ] {
            let previous = command("native_audio_source", old_recipe, "neighbor_context_v1");
            let mut retry = command("native_audio_source", None, "neighbor_context_v1");
            ingress
                .freeze_text_batch_recipe(&mut retry, Some(&previous))
                .unwrap();
            assert_eq!(
                serde_json::to_value(&retry).unwrap(),
                serde_json::to_value(&previous).unwrap()
            );
        }
    }
    #[test]
    fn final_translation_admission_v8_cannot_replace_a_frozen_v7_request_uuid() {
        let previous = command(
            "native_audio_source",
            Some("endpoint_processed_text_v7"),
            "final_text_bounded_v1",
        );
        let mut changed = command(
            "native_audio_source",
            Some("endpoint_processed_text_v8"),
            "final_text_bounded_v1",
        );
        assert!(ingress()
            .freeze_text_batch_recipe(&mut changed, Some(&previous))
            .unwrap_err()
            .contains("original text batch recipe"));
    }
    #[test]
    fn final_translation_admission_explicit_v6_neighbor_remains_legacy_opt_out() {
        let ingress = ingress();
        for recipe in [
            "referenced_processed_text_v6",
            "endpoint_processed_text_v7",
            "cue_groups_and_text_v4",
        ] {
            let mut command = command("native_audio_source", Some(recipe), "neighbor_context_v1");
            let original = serde_json::to_value(&command).unwrap();
            ingress
                .freeze_text_batch_recipe(&mut command, None)
                .unwrap();
            assert_eq!(serde_json::to_value(&command).unwrap(), original);
        }
    }
    #[test]
    fn final_translation_admission_retry_refills_only_frozen_final_and_rejects_changes() {
        let ingress = ingress();
        let previous = command(
            "native_audio_source",
            Some("referenced_processed_text_v6"),
            "final_text_bounded_v1",
        );
        let mut old_client_retry = command("native_audio_source", None, "neighbor_context_v1");
        ingress
            .freeze_text_batch_recipe(&mut old_client_retry, Some(&previous))
            .unwrap();
        assert_eq!(
            serde_json::to_value(&old_client_retry).unwrap(),
            serde_json::to_value(&previous).unwrap()
        );
        let mut explicit_downgrade = command(
            "native_audio_source",
            Some("referenced_processed_text_v6"),
            "neighbor_context_v1",
        );
        assert!(ingress
            .freeze_text_batch_recipe(&mut explicit_downgrade, Some(&previous))
            .unwrap_err()
            .contains("translation recipe"));
        let old = command(
            "native_audio_source",
            Some("referenced_processed_text_v6"),
            "neighbor_context_v1",
        );
        let mut upgrade = previous;
        assert!(ingress
            .freeze_text_batch_recipe(&mut upgrade, Some(&old))
            .unwrap_err()
            .contains("translation recipe"));
    }
}

#[cfg(test)]
mod batch_seam_failure_tests {
    use super::*;
    #[test]
    fn timeline_and_save_conflicts_are_not_reported_as_asr_failures() {
        for marker in [
            "invalid course batch sentence timeline",
            "invalid course batch linear timeline",
            "invalid course batch cue identity or bounds",
        ] {
            let f = app_failure(AppError::Storage(
                linewise_core::ports::StorageError::Corrupt(marker.into()),
            ));
            assert_eq!(f.code, "course_batch.audio_boundary_conflict");
        }
        let f = app_failure(AppError::Storage(
            linewise_core::ports::StorageError::Conflict(
                "course_batch.prepared_snapshot_changed".into(),
            ),
        ));
        assert_eq!(f.code, "course_batch.prepared_snapshot_changed");
        let f = app_failure(AppError::Storage(linewise_core::ports::StorageError::Io(
            "private-path-and-key".into(),
        )));
        assert_eq!(f.code, "processing_requires_review");
        assert!(f.details.is_none());
    }
}
