//! 音频制课只增加ASR取证步骤；切句与材料存储复用字幕链。
use crate::{
    contract::{CommandResult, Event},
    offline_audio::{OfflineAudioExecution, OfflineAudioMode},
    App, AppError,
};
use linewise_core::{
    cachekey::content_hash, execution::valid_request_id, ports::IdemBegin, Stage, Subtitle,
};
use linewise_providers::transport::RawProvider;
use serde::{Deserialize, Serialize};
use std::{ops::Range, sync::Arc};

/// 文件hash/长度由本地媒体组合根计算；不是UI猜测的时长/文件名去重。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessAudioRequest {
    pub idempotency_key: String,
    pub audio_path: String,
    pub source_hash: String,
    /// 原视频/压缩音频身份；source_hash始终是实际ASR读取的PCM摘要。
    #[serde(default)]
    pub origin_hash: Option<String>,
    pub language: String,
    pub media_duration_ms: u64,
}
/// adapter输入单源；path只用于本地运行时，不发送给云LLM。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalAsrRequest {
    pub operation: String,
    pub audio_path: String,
    pub source_hash: String,
    pub language: String,
}
const CONFIGURED_TEXT_AUDIO_POLICY: &str = "audio-configured-text-services-v2";

/// Only the outer business identity includes the selected text registry.
/// The original local-ASR request and its provider identity stay independent.
pub fn configured_text_audio_processing_identity(asr: &str, text: &str) -> String {
    let mut identity = CONFIGURED_TEXT_AUDIO_POLICY.as_bytes().to_vec();
    identity.push(0);
    identity.extend_from_slice(asr.as_bytes());
    identity.push(0);
    identity.extend_from_slice(text.as_bytes());
    format!("{CONFIGURED_TEXT_AUDIO_POLICY}:{}", content_hash(&identity))
}

/// Trusted local decoder metadata stays outside the core subtitle wire schema.
/// Original provider bytes are already durable before this private projection.
#[derive(Deserialize)]
struct LocalAsrProjection {
    #[serde(flatten)]
    subtitle: Subtitle,
    #[serde(default)]
    timing_degradations: Vec<LocalTimingDegradation>,
}
#[derive(Deserialize)]
struct LocalTimingDegradation {
    cue_id: u64,
    code: String,
}
impl LocalAsrProjection {
    /// Derived playback projection only. Saved provider bytes/request identities
    /// stay unchanged; a bounded tail is coarse evidence, never precise words.
    fn within_recorded_duration(
        mut self,
        requested_language: &str,
        duration_ms: u64,
    ) -> Result<(Subtitle, Vec<Range<u64>>), AppError> {
        if duration_ms == 0 {
            return Err(AppError::Invalid(
                "speech response or recorded duration is empty".into(),
            ));
        }
        if self.subtitle.lang.is_empty()
            || requested_language.is_empty()
            || self.subtitle.lang.split('-').next() != requested_language.split('-').next()
        {
            return Err(AppError::Invalid(
                "speech language does not match requested language".into(),
            ));
        }
        linewise_core::validate_subtitle(&self.subtitle)
            .map_err(|_| AppError::Invalid("invalid recorded speech timeline".into()))?;
        let mut clipped = Vec::new();
        for cue in &mut self.subtitle.cues {
            if cue.start_ms >= duration_ms {
                return Err(AppError::Invalid(format!(
                    "speech cue outside recorded audio: cue_id={} start_ms={} end_ms={} duration_ms={duration_ms}",
                    cue.id, cue.start_ms, cue.end_ms,
                )));
            }
            if cue.end_ms > duration_ms {
                cue.end_ms = duration_ms;
                cue.end_estimated = true;
                cue.words.clear();
                clipped.push(cue.start_ms..cue.end_ms);
            }
        }
        let mut degraded = self.degraded_ranges()?;
        degraded.extend(clipped);
        degraded.sort_by_key(|range| (range.start, range.end));
        degraded.dedup();
        linewise_core::validate_subtitle(&self.subtitle)
            .map_err(|_| AppError::Invalid("invalid bounded speech timeline".into()))?;
        Ok((self.subtitle, degraded))
    }
    fn degraded_ranges(&self) -> Result<Vec<Range<u64>>, AppError> {
        self.timing_degradations
            .iter()
            .map(|item| {
                if !matches!(item.code.as_str(), "asr.zero_width_segment_retained" | "asr.segment_timing_coarse_window") {
                    return Err(AppError::Invalid(
                        "unrecognized local timing degradation".into(),
                    ));
                }
                let cue = self
                    .subtitle
                    .cues
                    .iter()
                    .find(|cue| cue.id == item.cue_id)
                    .ok_or_else(|| {
                        AppError::Invalid(
                            "local timing degradation references an absent cue".into(),
                        )
                    })?;
                Ok(cue.start_ms..cue.end_ms)
            })
            .collect()
    }
}

enum AudioTextExecution {
    Legacy,
    Offline(OfflineAudioExecution),
    ConfiguredTextServices,
    ConfirmedOriginalGrouping,
}

/// The historical configured-local-audio fingerprint, with identical JSON field
/// order and omissions. Recovery may add choices, never reinterpret this identity.
pub fn configured_text_audio_fingerprint(
    request: &ProcessAudioRequest,
    asr: &str,
    text: &str,
) -> Result<String, AppError> {
    recorded_audio_fingerprint(request, asr, Some(text))
}
fn recorded_audio_fingerprint(
    request: &ProcessAudioRequest,
    asr: &str,
    text: Option<&str>,
) -> Result<String, AppError> {
    #[derive(Serialize)]
    struct Identity<'a> {
        processing_version: u32,
        source_hash: &'a str,
        language: &'a str,
        duration_ms: u64,
        asr_identity: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        audio_hash: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        configured_text_services: Option<&'a str>,
    }
    serde_json::to_vec(&Identity {
        processing_version: 1,
        source_hash: request
            .origin_hash
            .as_deref()
            .unwrap_or(&request.source_hash),
        language: &request.language,
        duration_ms: request.media_duration_ms,
        asr_identity: asr,
        audio_hash: request
            .origin_hash
            .as_ref()
            .map(|_| request.source_hash.as_str()),
        configured_text_services: text,
    })
    .map(|bytes| content_hash(&bytes))
    .map_err(|e| AppError::Invalid(e.to_string()))
}
impl App {
    pub fn begin_configured_recorded_audio_recovery(
        &mut self,
        request: &ProcessAudioRequest,
        asr_identity: &str,
        now_ms: i64,
    ) -> Result<(String, Option<CommandResult>), AppError> {
        self.begin_configured_recorded_audio_recovery_with_sentence_policy(
            request,
            asr_identity,
            None,
            now_ms,
        )
    }
    pub fn begin_configured_recorded_audio_recovery_with_sentence_policy(
        &mut self,
        request: &ProcessAudioRequest,
        asr_identity: &str,
        sentence_policy: Option<linewise_core::offline_sentences::SentenceUnitPolicy>,
        now_ms: i64,
    ) -> Result<(String, Option<CommandResult>), AppError> {
        self.begin_configured_recorded_audio_recovery_with_preparation(
            request,
            asr_identity,
            sentence_policy,
            None,
            now_ms,
        )
    }
    pub fn begin_configured_recorded_audio_recovery_with_preparation(
        &mut self,
        request: &ProcessAudioRequest,
        asr_identity: &str,
        sentence_policy: Option<linewise_core::offline_sentences::SentenceUnitPolicy>,
        preparation: Option<&linewise_core::course_batches::CoursePreparationSpec>,
        now_ms: i64,
    ) -> Result<(String, Option<CommandResult>), AppError> {
        self.begin_configured_recorded_audio_recovery_with_preparation_and_variant(
            request,
            asr_identity,
            sentence_policy,
            preparation,
            None,
            now_ms,
        )
    }
    /// V5 may select local alignment without changing the ASR provider or its
    /// durable raw request. This variant affects only the outer business cache.
    pub fn begin_configured_recorded_audio_recovery_with_preparation_and_variant(
        &mut self,
        request: &ProcessAudioRequest,
        asr_identity: &str,
        sentence_policy: Option<linewise_core::offline_sentences::SentenceUnitPolicy>,
        preparation: Option<&linewise_core::course_batches::CoursePreparationSpec>,
        processing_variant: Option<&str>,
        now_ms: i64,
    ) -> Result<(String, Option<CommandResult>), AppError> {
        self.check_cancelled()?;
        let configured = self.active_processing_job()?.is_none_or(|job| {
            job.command
                .service_identity
                .starts_with(CONFIGURED_TEXT_AUDIO_POLICY)
        });
        let fingerprint = recorded_audio_fingerprint(
            request,
            asr_identity,
            configured.then_some(self.provider.identity()),
        )?;
        let fingerprint = match sentence_policy {
            None => fingerprint,
            Some(policy) => content_hash(
                &serde_json::to_vec(&("recorded-audio-sentence-policy-v1", policy, &fingerprint))
                    .map_err(|error| AppError::Invalid(error.to_string()))?,
            ),
        };
        let fingerprint = if let Some(spec) = preparation.filter(|s| s.text_batch_recipe.is_some())
        {
            content_hash(
                &serde_json::to_vec(&("recorded-audio-batched-preparation-v1", spec, &fingerprint))
                    .map_err(|error| AppError::Invalid(error.to_string()))?,
            )
        } else {
            fingerprint
        };
        let fingerprint = match processing_variant {
            None => fingerprint,
            Some(variant) => content_hash(
                &serde_json::to_vec(&("recorded-semantic-alignment-v5", variant, &fingerprint))
                    .map_err(|error| AppError::Invalid(error.to_string()))?,
            ),
        };
        let result = if configured {
            self.begin_import_command_with_service_identity(
                &request.idempotency_key,
                &fingerprint,
                &configured_text_audio_processing_identity(asr_identity, self.provider.identity()),
                now_ms,
            )?
        } else {
            self.begin_import_command(
                &request.idempotency_key,
                &fingerprint,
                linewise_core::processing_queue::ProcessingOperation::AudioPcm,
                now_ms,
            )?
        };
        let replay = match result {
            IdemBegin::Replayed(bytes) => {
                Some(serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()))?)
            }
            IdemBegin::Fresh | IdemBegin::InProgress => None,
        };
        if replay.is_none() {
            if let Some(job) = self.active_processing_job()? {
                if self
                    .stores
                    .queue
                    .text_failure_resolutions(&job.command.request_id)?
                    .is_empty()
                {
                    self.emit(Event::TaskStageChanged {
                        stage: Stage::Asr,
                        percent: 0,
                    })?;
                    if let Some(sink) = self.processing_progress_sink() {
                        use linewise_core::course_batches::*;
                        sink.report(MeasuredStageProgress {
                            stage: CourseBatchStage::Asr,
                            status: StageActivity::Running,
                            basis: ProgressBasis::WholeSource,
                            unit: ProgressUnit::AudioMs,
                            completed: 0,
                            total: Some(request.media_duration_ms),
                            batch: None,
                        });
                    }
                }
            }
        }
        Ok((fingerprint, replay))
    }
    /// Only decode an already saved and hash-checked original. No missing
    /// evidence may dispatch a new ASR/model, including after a user downgrade.
    pub async fn replay_saved_audio_batch(
        &self,
        request: LocalAsrRequest,
        asr: Arc<dyn RawProvider>,
        duration_ms: u64,
    ) -> Result<RecordedAudioBatch, AppError> {
        self.check_cancelled()?;
        self.audio_batch_transcriber(asr, None)
            .replay_saved(request, duration_ms)
            .await
    }
    pub async fn process_audio(
        &mut self,
        request: ProcessAudioRequest,
        asr: Arc<dyn RawProvider>,
        now_ms: i64,
    ) -> Result<CommandResult, AppError> {
        self.process_audio_with_completion(request, asr, now_ms, |_, _| Ok(()))
            .await
    }
    /// Complete the local media tail before publishing the business receipt.
    /// A failed tail preserves the material and recorded provider responses.
    pub async fn process_audio_with_completion<F>(
        &mut self,
        request: ProcessAudioRequest,
        asr: Arc<dyn RawProvider>,
        now_ms: i64,
        complete: F,
    ) -> Result<CommandResult, AppError>
    where
        F: FnOnce(&App, &CommandResult) -> Result<(), AppError>,
    {
        self.process_audio_for_operation(
            request,
            asr,
            linewise_core::processing_queue::ProcessingOperation::AudioPcm,
            AudioTextExecution::Legacy,
            now_ms,
            complete,
        )
        .await
    }
    /// Import an already recorded response without depending on a configured
    /// file-ASR service. Fingerprints and provider task bytes remain unchanged.
    pub async fn process_saved_transcript(
        &mut self,
        request: ProcessAudioRequest,
        response: Arc<dyn RawProvider>,
        now_ms: i64,
    ) -> Result<CommandResult, AppError> {
        self.process_audio_for_operation(
            request,
            response,
            linewise_core::processing_queue::ProcessingOperation::LocalTranscript,
            AudioTextExecution::Legacy,
            now_ms,
            |_, _| Ok(()),
        )
        .await
    }
    /// Explicit local-only sentence finalization. The trusted composition root
    /// supplies the native ASR adapter; this method never selects a service.
    pub async fn process_audio_offline(
        &mut self,
        request: ProcessAudioRequest,
        asr: Arc<dyn RawProvider>,
        mode: OfflineAudioMode,
        now_ms: i64,
    ) -> Result<CommandResult, AppError> {
        self.process_audio_offline_with_completion(request, asr, mode, now_ms, |_, _| Ok(()))
            .await
    }
    /// Same ASR evidence, material, media tail and command receipt as the
    /// existing audio chain, with an explicit versioned local sentence policy.
    pub async fn process_audio_offline_with_completion<F>(
        &mut self,
        request: ProcessAudioRequest,
        asr: Arc<dyn RawProvider>,
        mode: OfflineAudioMode,
        now_ms: i64,
        complete: F,
    ) -> Result<CommandResult, AppError>
    where
        F: FnOnce(&App, &CommandResult) -> Result<(), AppError>,
    {
        self.process_audio_for_operation(
            request,
            asr,
            linewise_core::processing_queue::ProcessingOperation::AudioPcm,
            AudioTextExecution::Offline(OfflineAudioExecution {
                mode,
                alignment: None,
            }),
            now_ms,
            complete,
        )
        .await
    }
    /// Local CTC is available only for missing sentence timing. Its identity
    /// belongs to this processing context, never to the original ASR adapter.
    pub async fn process_audio_offline_with_alignment(
        &mut self,
        request: ProcessAudioRequest,
        asr: Arc<dyn RawProvider>,
        execution: OfflineAudioExecution,
        now_ms: i64,
    ) -> Result<CommandResult, AppError> {
        self.process_audio_offline_with_alignment_and_completion(
            request,
            asr,
            execution,
            now_ms,
            |_, _| Ok(()),
        )
        .await
    }
    pub async fn process_audio_offline_with_alignment_and_completion<F>(
        &mut self,
        request: ProcessAudioRequest,
        asr: Arc<dyn RawProvider>,
        execution: OfflineAudioExecution,
        now_ms: i64,
        complete: F,
    ) -> Result<CommandResult, AppError>
    where
        F: FnOnce(&App, &CommandResult) -> Result<(), AppError>,
    {
        self.process_audio_for_operation(
            request,
            asr,
            linewise_core::processing_queue::ProcessingOperation::AudioPcm,
            AudioTextExecution::Offline(execution),
            now_ms,
            complete,
        )
        .await
    }
    /// A trusted local ASR followed by the existing configured text pipeline.
    /// No speech route is selected here, and no provider request is fabricated.
    pub async fn process_audio_with_configured_text_services(
        &mut self,
        request: ProcessAudioRequest,
        asr: Arc<dyn RawProvider>,
        now_ms: i64,
    ) -> Result<CommandResult, AppError> {
        self.process_audio_with_configured_text_services_and_completion(
            request,
            asr,
            now_ms,
            |_, _| Ok(()),
        )
        .await
    }

    pub async fn process_audio_with_configured_text_services_and_completion<F>(
        &mut self,
        request: ProcessAudioRequest,
        asr: Arc<dyn RawProvider>,
        now_ms: i64,
        complete: F,
    ) -> Result<CommandResult, AppError>
    where
        F: FnOnce(&App, &CommandResult) -> Result<(), AppError>,
    {
        self.process_audio_for_operation(
            request,
            asr,
            linewise_core::processing_queue::ProcessingOperation::AudioPcm,
            AudioTextExecution::ConfiguredTextServices,
            now_ms,
            complete,
        )
        .await
    }

    /// Execution helper for a confirmed recovery decision. The trusted queue
    /// composition root must first validate and persist that decision against
    /// the original job/failure revision; ordinary processing never selects it.
    /// This is not an automatic fallback or permission to retry unknown work.
    pub async fn process_audio_with_confirmed_original_grouping<F>(
        &mut self,
        request: ProcessAudioRequest,
        asr: Arc<dyn RawProvider>,
        now_ms: i64,
        complete: F,
    ) -> Result<CommandResult, AppError>
    where
        F: FnOnce(&App, &CommandResult) -> Result<(), AppError>,
    {
        self.process_audio_for_operation(
            request,
            asr,
            linewise_core::processing_queue::ProcessingOperation::AudioPcm,
            AudioTextExecution::ConfirmedOriginalGrouping,
            now_ms,
            complete,
        )
        .await
    }
    async fn process_audio_for_operation<F>(
        &mut self,
        request: ProcessAudioRequest,
        asr: Arc<dyn RawProvider>,
        operation: linewise_core::processing_queue::ProcessingOperation,
        execution: AudioTextExecution,
        now_ms: i64,
        complete: F,
    ) -> Result<CommandResult, AppError>
    where
        F: FnOnce(&App, &CommandResult) -> Result<(), AppError>,
    {
        self.check_cancelled()?;
        let asr = crate::cancellation::guard_provider_with_progress(
            asr,
            self.cancellation_token(),
            self.processing_progress_sink(),
        );
        if !valid_request_id(&request.idempotency_key) {
            return Err(AppError::Invalid("request UUID v7 required".into()));
        }
        if request.audio_path.is_empty()
            || request.language.is_empty()
            || request.source_hash.len() != 64
            || !request.source_hash.bytes().all(|b| b.is_ascii_hexdigit())
            || request.origin_hash.as_ref().is_some_and(|hash| {
                hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit())
            })
            || request.media_duration_ms == 0
            || request.media_duration_ms > 14_400_000
        {
            return Err(AppError::Invalid(
                "invalid local audio identity, language or duration".into(),
            ));
        }
        if matches!(
            &execution,
            AudioTextExecution::ConfiguredTextServices
                | AudioTextExecution::ConfirmedOriginalGrouping
        ) && asr.capability() != linewise_providers::transport::DispatchCapability::LocalReadOnly
        {
            return Err(AppError::Invalid(
                "configured local audio requires a trusted local ASR adapter".into(),
            ));
        }
        let offline = match &execution {
            AudioTextExecution::Offline(offline) => Some(offline),
            _ => None,
        };
        if let Some(execution) = &offline {
            execution.mode.validate_language(&request.language)?;
            if asr.capability() != linewise_providers::transport::DispatchCapability::LocalReadOnly
            {
                return Err(AppError::Invalid(
                    "offline audio requires a trusted local ASR adapter".into(),
                ));
            }
            if execution.alignment.as_ref().is_some_and(|provider| {
                provider.capability()
                    != linewise_providers::transport::DispatchCapability::LocalReadOnly
            }) {
                return Err(AppError::Invalid(
                    "offline audio requires a trusted local alignment adapter".into(),
                ));
            }
        }
        #[derive(Serialize)]
        struct Input<'a> {
            processing_version: u32,
            source_hash: &'a str,
            language: &'a str,
            duration_ms: u64,
            asr_identity: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            audio_hash: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            offline_sentence_recipe: Option<&'static str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            offline_alignment_identity: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            configured_text_services: Option<&'a str>,
        }
        let material_hash = request
            .origin_hash
            .as_deref()
            .unwrap_or(&request.source_hash);
        let identity = serde_json::to_vec(&Input {
            processing_version: 1,
            source_hash: material_hash,
            language: &request.language,
            duration_ms: request.media_duration_ms,
            asr_identity: asr.identity(),
            audio_hash: request
                .origin_hash
                .as_ref()
                .map(|_| request.source_hash.as_str()),
            offline_sentence_recipe: offline.as_ref().map(|execution| execution.mode.recipe()),
            offline_alignment_identity: offline.as_ref().and_then(|execution| {
                execution
                    .alignment
                    .as_ref()
                    .map(|provider| provider.identity())
            }),
            configured_text_services: matches!(
                &execution,
                AudioTextExecution::ConfiguredTextServices
                    | AudioTextExecution::ConfirmedOriginalGrouping
            )
            .then_some(self.provider.identity()),
        })
        .map_err(|e| AppError::Invalid(e.to_string()))?;
        let fingerprint = content_hash(&identity);
        let begin = match &execution {
            AudioTextExecution::Offline(execution) => self
                .begin_import_command_with_service_identity(
                    &request.idempotency_key,
                    &fingerprint,
                    &execution.mode.processing_identity_with_alignment(
                        asr.identity(),
                        execution
                            .alignment
                            .as_ref()
                            .map(|provider| provider.identity()),
                    ),
                    now_ms,
                )?,
            AudioTextExecution::ConfiguredTextServices
            | AudioTextExecution::ConfirmedOriginalGrouping => self
                .begin_import_command_with_service_identity(
                    &request.idempotency_key,
                    &fingerprint,
                    &configured_text_audio_processing_identity(
                        asr.identity(),
                        self.provider.identity(),
                    ),
                    now_ms,
                )?,
            AudioTextExecution::Legacy => self.begin_import_command(
                &request.idempotency_key,
                &fingerprint,
                operation,
                now_ms,
            )?,
        };
        if let IdemBegin::Replayed(bytes) = begin {
            return serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()));
        }
        self.emit(Event::ImportStarted)?;
        if let Some(existing) = self.material(material_hash)? {
            if existing.processing_fingerprint != fingerprint {
                return Err(AppError::Invalid(
                    "processing options differ; explicit reprocessing required".into(),
                ));
            }
            let result = CommandResult {
                material_id: material_hash.into(),
                sentence_count: existing.sentences.len(),
            };
            complete(self, &result)?;
            self.finish(&request.idempotency_key, &fingerprint, &result)?;
            return Ok(result);
        }
        self.emit(Event::TaskStageChanged {
            stage: Stage::Asr,
            percent: 0,
        })?;
        let bytes = serde_json::to_vec(&LocalAsrRequest {
            operation: "transcribe_audio".into(),
            audio_path: request.audio_path.clone(),
            source_hash: request.source_hash.clone(),
            language: request.language.clone(),
        })
        .map_err(|e| AppError::Invalid(e.to_string()))?;
        if matches!(execution, AudioTextExecution::ConfirmedOriginalGrouping) {
            let mut recorded = false;
            for (task, hash) in
                crate::local_provider::local_request_identity_candidates(asr.identity(), &bytes)?
            {
                if let Some(checkpoint) = self.stores.checkpoints.latest(&task)? {
                    if checkpoint.request_hash != hash {
                        return Err(AppError::Invalid(
                            "saved ASR request identity changed".into(),
                        ));
                    }
                    recorded = checkpoint.step.rank()
                        >= linewise_core::DispatchStep::ResponsePersisted.rank();
                    break;
                }
            }
            if !recorded {
                return Err(AppError::Invalid(
                    "confirmed original recovery requires saved ASR evidence".into(),
                ));
            }
        } // decoder只在executor完成原始响应事务与摘要校验后执行。
        self.check_cancelled()?;
        let projection: LocalAsrProjection =
            crate::local_provider::execute_local(&*self.stores.checkpoints, &*asr, &bytes).await?;
        self.check_cancelled()?;
        let (mut raw, degraded_ranges) =
            projection.within_recorded_duration(&request.language, request.media_duration_ms)?;
        raw.lang = request.language.clone();
        if raw.cues.is_empty() {
            return Err(AppError::Invalid("asr.no_transcript".into()));
        }
        if let Some(sink) = self.processing_progress_sink() {
            use linewise_core::course_batches::*;
            sink.report_committed(MeasuredStageProgress {
                stage: CourseBatchStage::Asr,
                status: StageActivity::Completed,
                basis: ProgressBasis::WholeSource,
                unit: ProgressUnit::AudioMs,
                completed: request.media_duration_ms,
                total: Some(request.media_duration_ms),
                batch: None,
            });
        }
        self.emit(Event::TaskStageChanged {
            stage: Stage::Asr,
            percent: 100,
        })?;
        let result = match execution {
            AudioTextExecution::Offline(execution) => {
                self.store_offline_audio(
                    material_hash,
                    &fingerprint,
                    raw,
                    &request,
                    execution,
                    degraded_ranges,
                )
                .await?
            }
            AudioTextExecution::Legacy => {
                self.group_and_store_with_timing(
                    material_hash,
                    &fingerprint,
                    raw.clone(),
                    raw,
                    degraded_ranges,
                )
                .await?
            }
            AudioTextExecution::ConfiguredTextServices => {
                self.group_and_store_with_timing(
                    material_hash,
                    &fingerprint,
                    raw.clone(),
                    raw,
                    degraded_ranges,
                )
                .await?
            }
            AudioTextExecution::ConfirmedOriginalGrouping => {
                // Only the trusted recovery composition root may select this
                // after validating the user's persisted downgrade decision.
                // No semantic call, new ASR or replacement provider is allowed.
                self.store_retained_audio_grouping(
                    material_hash,
                    &fingerprint,
                    raw,
                    degraded_ranges,
                )?
            }
        };
        complete(self, &result)?;
        self.finish(&request.idempotency_key, &fingerprint, &result)?;
        Ok(result)
    }
}

/// A trusted executor handle, detached from mutable UI/App state. Every call
/// still goes through the same durable raw-response/checkpoint protocol.
#[derive(Clone)]
pub struct AudioBatchTranscriber {
    journal: Arc<dyn linewise_core::ports::CheckpointRepo>,
    provider: Arc<dyn RawProvider>,
    cancellation: crate::cancellation::CancellationToken,
    recorded_duration_projection: bool,
}
pub struct RecordedAudioBatch {
    pub subtitle: Subtitle,
    pub degraded_ranges: Vec<Range<u64>>,
    pub evidence: linewise_core::course_batch_publication::CourseBatchRawEvidence,
}
impl AudioBatchTranscriber {
    /// Only a caller selected from a frozen source-aware business recipe may
    /// opt into coarse edge-word recovery. Historical callers keep old decode.
    pub fn with_recorded_duration_projection(mut self) -> Self {
        self.recorded_duration_projection = true;
        self
    }
    pub fn with_progress(
        &self,
        progress: Option<Arc<dyn linewise_core::course_batches::StageProgressSink>>,
    ) -> Self {
        Self {
            journal: self.journal.clone(),
            provider: crate::cancellation::guard_provider_with_progress(
                self.provider.clone(),
                self.cancellation.clone(),
                progress,
            ),
            cancellation: self.cancellation.clone(),
            recorded_duration_projection: self.recorded_duration_projection,
        }
    }
    /// Restore an already delivered cloud slice without granting fresh ASR.
    /// This is the same saved-original gate as App::replay_saved_audio_batch.
    pub async fn replay_saved(
        &self,
        request: LocalAsrRequest,
        duration_ms: u64,
    ) -> Result<RecordedAudioBatch, AppError> {
        if self.cancellation.is_cancelled() {
            return Err(AppError::Cancelled);
        }
        let bytes = serde_json::to_vec(&request).map_err(|e| AppError::Invalid(e.to_string()))?;
        let mut recorded = false;
        for (task, hash) in crate::local_provider::local_request_identity_candidates(
            self.provider.identity(),
            &bytes,
        )? {
            if let Some(checkpoint) = self.journal.latest(&task)? {
                if checkpoint.request_hash != hash {
                    return Err(AppError::Invalid(
                        "saved ASR request identity changed".into(),
                    ));
                }
                recorded =
                    checkpoint.step.rank() >= linewise_core::DispatchStep::ResponsePersisted.rank();
                break;
            }
        }
        if !recorded {
            return Err(AppError::Invalid(
                "recovery requires saved ASR evidence".into(),
            ));
        }
        self.transcribe(request, duration_ms).await
    }
    pub async fn transcribe(
        &self,
        request: LocalAsrRequest,
        duration_ms: u64,
    ) -> Result<RecordedAudioBatch, AppError> {
        let bytes =
            serde_json::to_vec(&request).map_err(|error| AppError::Invalid(error.to_string()))?;
        let projection: LocalAsrProjection = if self.recorded_duration_projection {
            crate::local_provider::execute_local_with_recorded_duration(
                self.journal.as_ref(),
                self.provider.as_ref(),
                &bytes,
                duration_ms,
            )
            .await?
        } else {
            crate::local_provider::execute_local(
                self.journal.as_ref(),
                self.provider.as_ref(),
                &bytes,
            )
            .await?
        };
        let (mut subtitle, degraded_ranges) =
            projection.within_recorded_duration(&request.language, duration_ms)?;
        subtitle.lang = request.language;
        let candidates = crate::local_provider::local_request_identity_candidates(
            self.provider.identity(),
            &bytes,
        )?;
        for (task_id, request_hash) in candidates {
            if let Some(checkpoint) = self.journal.latest(&task_id)? {
                if checkpoint.request_hash == request_hash {
                    if let Some(response_hash) = checkpoint.response_hash {
                        return Ok(RecordedAudioBatch {
                            subtitle,
                            degraded_ranges,
                            evidence:
                                linewise_core::course_batch_publication::CourseBatchRawEvidence {
                                    task_id,
                                    request_hash,
                                    response_hash,
                                },
                        });
                    }
                }
            }
        }
        Err(AppError::Invalid(
            "batch speech original-response evidence missing".into(),
        ))
    }
}
impl App {
    /// Trusted shared bootstrap reads only accepted native ASR evidence. This
    /// does not grant native inference or alter the original dispatch journal.
    pub fn accepted_asr_chunks(&self) -> Arc<dyn linewise_core::ports::AsrChunkRepo> {
        self.stores.asr_chunks.clone()
    }
    pub fn audio_batch_transcriber(
        &self,
        asr: Arc<dyn RawProvider>,
        progress: Option<Arc<dyn linewise_core::course_batches::StageProgressSink>>,
    ) -> AudioBatchTranscriber {
        AudioBatchTranscriber {
            journal: self.stores.checkpoints.clone(),
            provider: crate::cancellation::guard_provider_with_progress(
                asr,
                self.cancellation_token(),
                progress,
            ),
            cancellation: self.cancellation_token(),
            recorded_duration_projection: false,
        }
    }
    pub fn begin_audio_batch_import(
        &mut self,
        key: &str,
        fingerprint: &str,
        now_ms: i64,
    ) -> Result<Option<CommandResult>, AppError> {
        match self.begin_import_command(
            key,
            fingerprint,
            linewise_core::processing_queue::ProcessingOperation::AudioSource,
            now_ms,
        )? {
            IdemBegin::Replayed(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|error| AppError::Invalid(error.to_string())),
            IdemBegin::Fresh | IdemBegin::InProgress => {
                self.emit(Event::ImportStarted)?;
                self.emit(Event::TaskStageChanged {
                    stage: Stage::Asr,
                    percent: 0,
                })?;
                Ok(None)
            }
        }
    }
    pub fn finish_audio_batch_import(
        &mut self,
        key: &str,
        fingerprint: &str,
        result: &CommandResult,
    ) -> Result<(), AppError> {
        self.finish(key, fingerprint, result)
    }
}
