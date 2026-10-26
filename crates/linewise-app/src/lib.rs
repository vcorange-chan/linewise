//! 端侧 driver：调用 core 单源算法与注入端口。无具体存储/provider 实现。
#![forbid(unsafe_code)]
pub mod audio_import;
mod batch_review;
pub mod cancellation;
pub mod contract;
pub mod course_batch_publication;
pub mod course_deletion;
pub mod executor;
pub mod file_commands;
mod grouping;
mod local_provider;
pub mod offline_audio;
pub mod playback;
pub mod preparation;
pub mod processing_progress;
pub mod review;
mod sentence_boundary_course;
pub mod sentence_structure;
pub mod study;
mod text_batch;
pub use text_batch::{
    PreparedTranscriptBatch, SemanticAudioAlignment, SemanticPrimaryTranscript,
    TranscriptBatchInput,
};
pub mod manual_playback_bounds;
pub mod text_import;
pub mod text_recovery;
pub mod timing_confirmation;
pub mod timing_course;
pub mod workspace;

pub use local_provider::local_request_identity_candidates;

use contract::{AppEvent, CommandResult, Event, ProcessSubtitleRequest, SentenceGrouping};
use linewise_core::{
    cachekey::content_hash,
    decode_bytes,
    execution::{valid_request_id, Material},
    linearize,
    parse::resolve_lrc_tail,
    parse_cues,
    ports::{IdemBegin, StorageError, StoreBundle},
    resegment, segment_cues, Stage, Subtitle, SubtitleFormat,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use std::sync::Arc;

#[derive(Debug)]
pub enum AppError {
    Storage(StorageError),
    Provider(ProviderError),
    ProviderDetailed(linewise_providers::transport::ProviderFailure),
    Invalid(String),
    /// A hash-verified, persisted response cannot be decoded. Optional cleanup
    /// may reject this candidate; storage/identity failures stay separate.
    ResponseFormat(String),
    Ambiguous(String),
    TextStageFailure {
        task_id: String,
        cue_grouping_version: u32,
        cause: Box<AppError>,
    },
    Cancelled,
}
impl From<StorageError> for AppError {
    fn from(e: StorageError) -> Self {
        Self::Storage(e)
    }
}
impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for AppError {}

pub use grouping::AudioBatchWindowIssue;
/// Batch callers atomically publish diagnostics in their existing analyses.
pub struct BuiltAudioBatchMaterial {
    pub material: Material,
    pub window_issues: Vec<AudioBatchWindowIssue>,
}
pub struct App {
    processing_progress: processing_progress::ProgressSlot,
    file_context: file_commands::FileContextSlot,
    stores: StoreBundle,
    provider: Arc<dyn RawProvider>,
    source_provider: Arc<dyn RawProvider>,
    source_file_speech: Option<Arc<dyn RawProvider>>,
    file_speech: Option<Arc<dyn RawProvider>>,
    file_speech_versions: std::collections::BTreeMap<String, Arc<dyn RawProvider>>,
    service_identity: String,
    events: Arc<contract::EventLog>,
    cancellation: cancellation::CancellationToken,
    playback:
        Arc<std::sync::Mutex<std::collections::BTreeMap<String, crate::playback::PlaybackSession>>>,
}
impl App {
    pub fn supports_source_text_batch(&self, include_translation: bool) -> bool {
        self.provider
            .supports_source_text_batch(include_translation)
    }
    pub fn text_batch_capability(
        &self,
        include_translation: bool,
    ) -> Option<linewise_core::text_batch::TextBatchCapability> {
        self.provider.text_batch_capability(include_translation)
    }
    /// 唯一构造调用点在共享 bootstrap；初始化零请求、零预检。
    pub fn new(stores: StoreBundle, provider: Arc<dyn RawProvider>) -> Self {
        let cancellation = cancellation::CancellationToken::default();
        let service_identity = provider.identity().to_owned();
        let source_provider = provider.clone();
        let provider = cancellation::guard_provider(provider, cancellation.clone());
        Self {
            processing_progress: Arc::default(),
            file_context: Arc::default(),
            stores,
            provider,
            source_provider,
            source_file_speech: None,
            file_speech: None,
            file_speech_versions: Default::default(),
            service_identity,
            events: Arc::default(),
            cancellation,
            playback: Arc::default(),
        }
    }
    pub fn replace_provider(&mut self, provider: Arc<dyn RawProvider>) {
        self.replace_services(provider, None);
    }
    /// Publish text and file-speech together. The absent-speech identity stays
    /// byte-identical for historical jobs; cloud jobs bind both chosen services.
    pub fn replace_services(
        &mut self,
        provider: Arc<dyn RawProvider>,
        file_speech: Option<Arc<dyn RawProvider>>,
    ) {
        self.service_identity = match &file_speech {
            Some(speech) => {
                let mut identity = provider.identity().as_bytes().to_vec();
                identity.push(0);
                identity.extend_from_slice(speech.identity().as_bytes());
                format!(
                    "services-v1:{}:{}",
                    speech.identity(),
                    content_hash(&identity)
                )
            }
            None => provider.identity().to_owned(),
        };
        self.source_provider = provider.clone();
        self.source_file_speech = file_speech.clone();
        self.provider = cancellation::guard_provider(provider, self.cancellation.clone());
        self.file_speech_versions.clear();
        if let Some(speech) = &file_speech {
            for version in speech.historical_response_versions() {
                self.file_speech_versions.insert(
                    version.identity().to_owned(),
                    cancellation::guard_provider(version, self.cancellation.clone()),
                );
            }
            self.file_speech_versions.insert(
                speech.identity().to_owned(),
                cancellation::guard_provider(speech.clone(), self.cancellation.clone()),
            );
        }
        self.file_speech = file_speech
            .map(|speech| cancellation::guard_provider(speech, self.cancellation.clone()));
    }
    pub fn cue_grouping_version(&self) -> u32 {
        self.provider.cue_grouping_version()
    }
    pub fn configured_file_speech(&self) -> Option<Arc<dyn RawProvider>> {
        self.file_speech.clone()
    }
    /// Execution looks up the admitted identity; it never selects a new route.
    pub fn file_speech_by_identity(&self, identity: &str) -> Option<Arc<dyn RawProvider>> {
        self.file_speech_versions.get(identity).cloned()
    }
    /// Only adapter-declared versions of the current configuration appear here.
    /// Admission snapshots this table; public commands cannot add identities.
    pub fn file_speech_service_versions(&self) -> std::collections::BTreeMap<String, String> {
        self.file_speech_versions
            .keys()
            .map(|identity| (identity.clone(), self.speech_service_identity(identity)))
            .collect()
    }
    fn speech_service_identity(&self, speech: &str) -> String {
        let mut identity = self.provider.identity().as_bytes().to_vec();
        identity.push(0);
        identity.extend_from_slice(speech.as_bytes());
        format!("services-v1:{speech}:{}", content_hash(&identity))
    }
    /// A claimed historical cloud job uses the original response recipe through
    /// the entire file envelope / business receipt chain. All business state is
    /// shared with this App; current route selection is never mutated.
    pub fn file_speech_execution_context(&self, speech: &str) -> Option<Self> {
        let file_speech = self.file_speech_by_identity(speech)?;
        Some(Self {
            processing_progress: self.processing_progress.clone(),
            file_context: self.file_context.clone(),
            stores: StoreBundle {
                checkpoints: self.stores.checkpoints.clone(),
                materials: self.stores.materials.clone(),
                idempotency: self.stores.idempotency.clone(),
                learning: self.stores.learning.clone(),
                queue: self.stores.queue.clone(),
                native_stages: self.stores.native_stages.clone(),
                asr_chunks: self.stores.asr_chunks.clone(),
            },
            provider: self.provider.clone(),
            source_provider: self.source_provider.clone(),
            source_file_speech: self.source_file_speech.clone(),
            file_speech: Some(file_speech),
            file_speech_versions: self.file_speech_versions.clone(),
            service_identity: self.speech_service_identity(speech),
            events: self.events.clone(),
            cancellation: self.cancellation.clone(),
            playback: self.playback.clone(),
        })
    }
    /// Snapshot configured execution ports under the short runtime lock. Durable
    /// stores, events and playback remain shared; command/progress/cancellation
    /// scopes are private so a long provider call never blocks learning or
    /// poisons another UI operation after cancellation. Provider guards are
    /// rebuilt from their original ports, not nested around a cancelled scope.
    pub fn processing_execution_context(&self) -> Self {
        let mut context = Self::new(
            StoreBundle {
                checkpoints: self.stores.checkpoints.clone(),
                materials: self.stores.materials.clone(),
                idempotency: self.stores.idempotency.clone(),
                learning: self.stores.learning.clone(),
                queue: self.stores.queue.clone(),
                native_stages: self.stores.native_stages.clone(),
                asr_chunks: self.stores.asr_chunks.clone(),
            },
            self.source_provider.clone(),
        );
        context.replace_services(
            self.source_provider.clone(),
            self.source_file_speech.clone(),
        );
        context.events = self.events.clone();
        context.playback = self.playback.clone();
        context
    }
    /// Fork only an already admitted execution scope. Unlike a fresh UI command,
    /// a bounded parallel leaf must preserve resolved checkpoint aliases, frozen
    /// providers and the parent's actual cancellation/progress lifetime.
    pub fn fork_current_text_execution_context(&self) -> Self {
        Self {
            processing_progress: self.processing_progress.clone(),
            file_context: self.file_context.clone(),
            stores: StoreBundle {
                checkpoints: self.stores.checkpoints.clone(),
                materials: self.stores.materials.clone(),
                idempotency: self.stores.idempotency.clone(),
                learning: self.stores.learning.clone(),
                queue: self.stores.queue.clone(),
                native_stages: self.stores.native_stages.clone(),
                asr_chunks: self.stores.asr_chunks.clone(),
            },
            provider: self.provider.clone(),
            source_provider: self.source_provider.clone(),
            source_file_speech: self.source_file_speech.clone(),
            file_speech: self.file_speech.clone(),
            file_speech_versions: self.file_speech_versions.clone(),
            service_identity: self.service_identity.clone(),
            events: self.events.clone(),
            cancellation: self.cancellation.clone(),
            playback: self.playback.clone(),
        }
    }
    /// Independent admission/status access; never waits for a processing App lock.
    pub fn processing_queue_repo(&self) -> Arc<dyn linewise_core::ports::ProcessingQueueRepo> {
        self.stores.queue.clone()
    }
    /// Trusted local composition roots share the same durable native/chunk
    /// repositories; no platform implementation or public mutation API here.
    pub fn material_repo(&self) -> Arc<dyn linewise_core::ports::MaterialRepo> {
        self.stores.materials.clone()
    }
    pub fn native_stage_repo(&self) -> Arc<dyn linewise_core::ports::NativeStageRepo> {
        self.stores.native_stages.clone()
    }
    pub fn asr_chunk_repo(&self) -> Arc<dyn linewise_core::ports::AsrChunkRepo> {
        self.stores.asr_chunks.clone()
    }
    fn emit(&mut self, event: Event) -> Result<(), AppError> {
        if let Event::TaskStageChanged { stage, .. } = &event {
            self.persist_processing_stage(*stage)?;
        }
        self.events.emit(event);
        Ok(())
    }
    pub fn events_since(&self, seq: u64) -> Vec<AppEvent> {
        self.events.since(seq)
    }
    pub fn event_log(&self) -> Arc<contract::EventLog> {
        self.events.clone()
    }
    pub fn material(&self, id: &str) -> Result<Option<Material>, AppError> {
        Ok(self.stores.materials.get(id)?)
    }

    /// 第一条实际链：UTF 字幕→派生线性轨→录制分组→无损切句→二切→SQLite。
    /// TXT 无可靠音频时保存阅读稿，绝不生成猜测时间戳。
    pub async fn process_subtitle(
        &mut self,
        request: ProcessSubtitleRequest,
        now_ms: i64,
    ) -> Result<CommandResult, AppError> {
        self.process_subtitle_with_completion(request, now_ms, |_, _| Ok(()))
            .await
    }

    /// The shared file/queue entry may finish local media before publishing its
    /// completion receipt. A replay repairs that local tail without new models.
    pub async fn process_subtitle_with_completion<F>(
        &mut self,
        request: ProcessSubtitleRequest,
        now_ms: i64,
        mut complete: F,
    ) -> Result<CommandResult, AppError>
    where
        F: FnMut(&App, &CommandResult) -> Result<(), AppError>,
    {
        self.check_cancelled()?;
        if request.format == SubtitleFormat::Txt {
            return self
                .process_text(
                    text_import::ProcessTextRequest {
                        idempotency_key: request.idempotency_key,
                        source: request.source,
                        language: request.language,
                        audio_path: None,
                        audio_hash: None,
                        audio_duration_ms: None,
                    },
                    None,
                    now_ms,
                )
                .await;
        }
        if !valid_request_id(&request.idempotency_key) {
            return Err(AppError::Invalid("request UUID v7 required".into()));
        }
        if request.source.len() > 16 * 1024 * 1024 || request.language.is_empty() {
            return Err(AppError::Invalid(
                "invalid subtitle size or language".into(),
            ));
        }
        let mut identity = request.clone();
        identity.idempotency_key.clear();
        #[derive(serde::Serialize)]
        struct ProcessingInput<'a> {
            processing_version: u32,
            request: &'a ProcessSubtitleRequest,
        }
        let fingerprint_for = |version| {
            serde_json::to_vec(&ProcessingInput {
                processing_version: version,
                request: &identity,
            })
            .map(|bytes| content_hash(&bytes))
            .map_err(|e| AppError::Invalid(e.to_string()))
        };
        let vtt = request.format == SubtitleFormat::Vtt;
        let mut fingerprint = fingerprint_for(if vtt { 2 } else { 1 })?;
        let source_hash = content_hash(&request.source);
        let mut legacy_vtt = false;
        let begun = match self.begin_import(
            &request.idempotency_key,
            &fingerprint,
            &source_hash,
            linewise_core::processing_queue::ProcessingOperation::Subtitle,
            now_ms,
            &mut complete,
        ) {
            // A conflicting v2 begin commits nothing. Only the identical old
            // source/options/service binding can accept v1. Keep its original
            // semantic request bytes/task IDs, including unknown dispatches.
            Err(AppError::Storage(StorageError::Conflict(_))) if vtt => {
                fingerprint = fingerprint_for(1)?;
                legacy_vtt = true;
                self.begin_import(
                    &request.idempotency_key,
                    &fingerprint,
                    &source_hash,
                    linewise_core::processing_queue::ProcessingOperation::Subtitle,
                    now_ms,
                    &mut complete,
                )?
            }
            result => result?,
        };
        if let Some(result) = begun {
            return Ok(result);
        }
        let (text, _) = decode_bytes(&request.source);
        let raw = Subtitle {
            cues: if legacy_vtt {
                linewise_core::parse::parse_vtt_legacy_v1(&text)
            } else {
                parse_cues(request.format, &text)
            },
            lang: request.language,
        };
        if raw.cues.is_empty() {
            return Err(AppError::Invalid("no subtitle cues".into()));
        }
        let mut derived = raw.clone();
        if request.format == SubtitleFormat::Lrc {
            resolve_lrc_tail(&mut derived.cues, request.media_duration_ms)
                .map_err(|e| AppError::Invalid(e.into()))?;
        }
        let result = self
            .group_and_store(&source_hash, &fingerprint, raw, derived)
            .await?;
        complete(self, &result)?;
        self.finish(&request.idempotency_key, &fingerprint, &result)?;
        Ok(result)
    }
    /// 字幕与ASR的共同入口，UUID重放与材料内容去重独立进行。
    fn begin_import<F>(
        &mut self,
        key: &str,
        fingerprint: &str,
        source_hash: &str,
        operation: linewise_core::processing_queue::ProcessingOperation,
        now_ms: i64,
        complete: &mut F,
    ) -> Result<Option<CommandResult>, AppError>
    where
        F: FnMut(&App, &CommandResult) -> Result<(), AppError>,
    {
        self.check_cancelled()?;
        if let IdemBegin::Replayed(bytes) =
            self.begin_import_command(key, fingerprint, operation, now_ms)?
        {
            let result =
                serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()))?;
            complete(self, &result)?;
            return Ok(Some(result));
        }
        self.emit(Event::ImportStarted)?;
        if let Some(existing) = self.stores.materials.get(source_hash)? {
            if existing.processing_fingerprint != fingerprint {
                return Err(AppError::Invalid(
                    "processing options differ; explicit reprocessing required".into(),
                ));
            }
            let result = CommandResult {
                material_id: source_hash.into(),
                sentence_count: existing.sentences.len(),
            };
            complete(self, &result)?;
            self.finish(key, fingerprint, &result)?;
            return Ok(Some(result));
        }
        Ok(None)
    }
    /// 同一份线性化、受限分组、无损二切和事务保存；ASR不另写业务链。
    async fn group_and_store(
        &mut self,
        source_hash: &str,
        fingerprint: &str,
        raw: Subtitle,
        derived: Subtitle,
    ) -> Result<CommandResult, AppError> {
        self.group_and_store_with_timing(source_hash, fingerprint, raw, derived, vec![])
            .await
    }
    async fn group_and_store_with_timing(
        &mut self,
        source_hash: &str,
        fingerprint: &str,
        raw: Subtitle,
        derived: Subtitle,
        degraded_ranges: Vec<std::ops::Range<u64>>,
    ) -> Result<CommandResult, AppError> {
        let material = self
            .build_audio_batch_material(source_hash, fingerprint, raw, derived, degraded_ranges)
            .await?;
        self.store_built_material(material)
    }
    /// Existing semantic grouping and evidence-based resegmentation without
    /// publishing an intermediate course. Batch append performs the one commit.
    pub async fn build_audio_batch_material(
        &mut self,
        source_hash: &str,
        fingerprint: &str,
        raw: Subtitle,
        derived: Subtitle,
        degraded_ranges: Vec<std::ops::Range<u64>>,
    ) -> Result<Material, AppError> {
        Ok(self
            .build_audio_batch_material_with_issues(
                source_hash,
                fingerprint,
                raw,
                derived,
                degraded_ranges,
            )
            .await?
            .material)
    }
    pub async fn build_audio_batch_material_with_issues(
        &mut self,
        source_hash: &str,
        fingerprint: &str,
        raw: Subtitle,
        derived: Subtitle,
        degraded_ranges: Vec<std::ops::Range<u64>>,
    ) -> Result<BuiltAudioBatchMaterial, AppError> {
        self.build_audio_batch_material_with_issues_and_policy(
            source_hash,
            fingerprint,
            raw,
            derived,
            degraded_ranges,
            None,
        )
        .await
    }
    pub async fn build_audio_batch_material_with_issues_and_policy(
        &mut self,
        source_hash: &str,
        fingerprint: &str,
        raw: Subtitle,
        mut derived: Subtitle,
        degraded_ranges: Vec<std::ops::Range<u64>>,
        sentence_policy: Option<linewise_core::offline_sentences::SentenceUnitPolicy>,
    ) -> Result<BuiltAudioBatchMaterial, AppError> {
        self.check_cancelled()?;
        if raw.cues.is_empty() {
            return Err(AppError::Invalid("no subtitle cues".into()));
        }
        for cue in &mut derived.cues {
            if degraded_ranges
                .iter()
                .any(|range| cue.start_ms < range.end && range.start < cue.end_ms)
            {
                cue.words.clear();
            }
        }
        let linear = linearize(&derived)
            .map_err(|e| AppError::Invalid(format!("subtitle validation: {e:?}")))?;
        self.emit(Event::TaskStageChanged {
            stage: Stage::Segment,
            percent: 0,
        })?;
        let events = self.event_log();
        let grouping = grouping::group_cues(
            self.stores.checkpoints.as_ref(),
            self.provider.as_ref(),
            &linear,
            &self.cancellation_token(),
            |percent| {
                events.emit(Event::TaskStageChanged {
                    stage: Stage::Segment,
                    percent,
                })
            },
        )
        .await?;
        // executor已持久化完整wire原件；取消只阻止下一工序，不丢弃已收到的响应。
        self.check_cancelled()?;
        self.build_audio_grouped_material(
            source_hash,
            fingerprint,
            (raw, linear),
            grouping,
            degraded_ranges,
            sentence_policy,
        )
    }
    fn build_audio_grouped_material(
        &mut self,
        source_hash: &str,
        fingerprint: &str,
        tracks: (Subtitle, Subtitle),
        grouping: grouping::CueGrouping,
        degraded_ranges: Vec<std::ops::Range<u64>>,
        sentence_policy: Option<linewise_core::offline_sentences::SentenceUnitPolicy>,
    ) -> Result<BuiltAudioBatchMaterial, AppError> {
        let (raw, linear) = tracks;
        let window_issues = grouping.window_issues.clone();
        let (linear, grouping, policy) = match sentence_policy {
            Some(linewise_core::offline_sentences::SentenceUnitPolicy::SentenceFirstV1) => {
                if linear.lang.split('-').next() == Some("en") {
                    let (refined, degraded_sentences) =
                        offline_audio::english_grouped_sentence_plan(&linear, &grouping)?;
                    let groups = (0..refined.cues.len()).map(|index| vec![index]).collect();
                    (
                        refined,
                        grouping::CueGrouping {
                            groups,
                            uncertain_boundaries: vec![],
                            coarse_ranges: vec![],
                            window_issues: vec![],
                        },
                        offline_audio::SentenceStoragePolicy::PreserveGroupedSentencesV1 {
                            report_segment: true,
                            degraded_sentences,
                            degraded_ranges,
                        },
                    )
                } else {
                    let degraded_sentences = grouping
                        .groups
                        .iter()
                        .enumerate()
                        .filter_map(|(index, group)| {
                            let (&first, &last) = group.first().zip(group.last())?;
                            (grouping
                                .uncertain_boundaries
                                .iter()
                                .any(|&cut| first < cut && cut <= last)
                                || grouping
                                    .coarse_ranges
                                    .iter()
                                    .any(|range| first < range.end && range.start <= last))
                            .then_some(index)
                        })
                        .collect();
                    (
                        linear,
                        grouping,
                        offline_audio::SentenceStoragePolicy::PreserveGroupedSentencesV1 {
                            report_segment: true,
                            degraded_sentences,
                            degraded_ranges,
                        },
                    )
                }
            }
            None => (
                linear,
                grouping,
                offline_audio::SentenceStoragePolicy::LegacyResegment {
                    report_segment: true,
                    degraded_ranges,
                },
            ),
        };
        let material = self.build_grouping_with_quality(
            source_hash,
            fingerprint,
            raw,
            linear,
            grouping,
            policy,
        )?;
        Ok(BuiltAudioBatchMaterial {
            material,
            window_issues,
        })
    }
    /// TXT has already completed Segment and Refill. Its shared storage tail
    /// starts at Resegment, without reporting Segment backwards again.
    fn store_aligned(
        &mut self,
        source_hash: &str,
        fingerprint: &str,
        raw: Subtitle,
        linear: Subtitle,
        grouping: SentenceGrouping,
    ) -> Result<CommandResult, AppError> {
        self.store_confirmed_grouping(
            source_hash,
            fingerprint,
            raw,
            linear,
            grouping,
            offline_audio::SentenceStoragePolicy::LegacyResegment {
                report_segment: false,
                degraded_ranges: vec![],
            },
        )
    }
    fn store_confirmed_grouping(
        &mut self,
        source_hash: &str,
        fingerprint: &str,
        raw: Subtitle,
        linear: Subtitle,
        grouping: SentenceGrouping,
        policy: offline_audio::SentenceStoragePolicy,
    ) -> Result<CommandResult, AppError> {
        self.store_grouping_with_quality(
            source_hash,
            fingerprint,
            raw,
            linear,
            grouping::CueGrouping {
                groups: grouping.groups,
                uncertain_boundaries: vec![],
                coarse_ranges: vec![],
                window_issues: vec![],
            },
            policy,
        )
    }
    fn store_grouping_with_quality(
        &mut self,
        source_hash: &str,
        fingerprint: &str,
        raw: Subtitle,
        linear: Subtitle,
        grouping: grouping::CueGrouping,
        policy: offline_audio::SentenceStoragePolicy,
    ) -> Result<CommandResult, AppError> {
        let material = self.build_grouping_with_quality(
            source_hash,
            fingerprint,
            raw,
            linear,
            grouping,
            policy,
        )?;
        self.store_built_material(material)
    }
    fn build_grouping_with_quality(
        &mut self,
        source_hash: &str,
        fingerprint: &str,
        raw: Subtitle,
        linear: Subtitle,
        grouping: grouping::CueGrouping,
        policy: offline_audio::SentenceStoragePolicy,
    ) -> Result<Material, AppError> {
        linewise_core::validate::validate_subtitle(&linear)
            .map_err(|e| AppError::Invalid(format!("subtitle validation: {e:?}")))?;
        let sentences = segment_cues(&linear.cues, &grouping.groups)
            .map_err(|e| AppError::Invalid(e.to_string()))?;
        if policy.report_segment() {
            self.emit(Event::TaskStageChanged {
                stage: Stage::Segment,
                percent: 100,
            })?;
        }
        self.emit(Event::TaskStageChanged {
            stage: Stage::Resegment,
            percent: 0,
        })?;
        let sentences = match policy {
            offline_audio::SentenceStoragePolicy::LegacyResegment {
                ref degraded_ranges,
                ..
            } if grouping.uncertain_boundaries.is_empty()
                && grouping.coarse_ranges.is_empty()
                && degraded_ranges.is_empty() =>
            {
                resegment(&linear.cues, &sentences).map_err(|e| AppError::Invalid(e.to_string()))?
            }
            offline_audio::SentenceStoragePolicy::LegacyResegment {
                degraded_ranges, ..
            } => {
                let mut retained = Vec::new();
                for sentence in sentences {
                    if grouping.uncertain_boundaries.iter().any(|&boundary| {
                        (sentence.first_cue_index as usize) < boundary
                            && boundary <= sentence.last_cue_index as usize
                    }) || grouping.coarse_ranges.iter().any(|range| {
                        (sentence.first_cue_index as usize) < range.end
                            && range.start <= sentence.last_cue_index as usize
                    }) || degraded_ranges
                        .iter()
                        .any(|range| sentence.start_ms < range.end && range.start < sentence.end_ms)
                    {
                        let mut coarse = sentence;
                        coarse.fidelity = linewise_core::SplitFidelity::Degraded;
                        coarse.words.clear();
                        retained.push(coarse);
                    } else {
                        retained.extend(
                            resegment(&linear.cues, &[sentence])
                                .map_err(|e| AppError::Invalid(e.to_string()))?,
                        );
                    }
                }
                for (id, sentence) in retained.iter_mut().enumerate() {
                    sentence.id = id as u64;
                }
                retained
            }
            offline_audio::SentenceStoragePolicy::PreserveEnglishSentencesV1 {
                degraded_sentences,
                degraded_ranges,
                ..
            }
            | offline_audio::SentenceStoragePolicy::PreserveGroupedSentencesV1 {
                degraded_sentences,
                degraded_ranges,
                ..
            } => {
                let mut sentences = sentences;
                for index in degraded_sentences {
                    let sentence = sentences.get_mut(index).ok_or_else(|| {
                        AppError::Invalid("offline coarse block identity changed".into())
                    })?;
                    sentence.fidelity = linewise_core::SplitFidelity::Degraded;
                    sentence.words.clear();
                }
                for sentence in &mut sentences {
                    if degraded_ranges
                        .iter()
                        .any(|range| sentence.start_ms < range.end && range.start < sentence.end_ms)
                    {
                        sentence.fidelity = linewise_core::SplitFidelity::Degraded;
                        sentence.words.clear();
                    }
                }
                sentences
            }
        };
        self.emit(Event::TaskStageChanged {
            stage: Stage::Resegment,
            percent: 100,
        })?;
        Ok(Material {
            material_id: source_hash.into(),
            source_hash: source_hash.into(),
            processing_fingerprint: fingerprint.into(),
            raw,
            linear,
            sentences,
        })
    }
    fn store_built_material(&self, material: Material) -> Result<CommandResult, AppError> {
        self.check_cancelled()?;
        let result = CommandResult {
            material_id: material.material_id.clone(),
            sentence_count: material.sentences.len(),
        };
        self.stores.materials.put(&material)?;
        Ok(result)
    }
    fn finish(&mut self, key: &str, hash: &str, result: &CommandResult) -> Result<(), AppError> {
        self.check_cancelled()?;
        let bytes = serde_json::to_vec(result).map_err(|e| AppError::Invalid(e.to_string()))?;
        self.stores.idempotency.finish(key, hash, &bytes)?;
        self.emit(Event::MaterialReady {
            material_id: result.material_id.clone(),
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod speech_recipe_context_tests {
    use super::*;
    use linewise_providers::{
        cloud_asr::{cloud_asr_provider, CloudAsrConfig, CloudAsrKind},
        config::MemorySecrets,
        transport::UnconfiguredProvider,
    };
    #[test]
    fn historical_cloud_word_recipes_replay_saved_originals_without_new_asr() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct Fixture {
            id: String,
            raw: Vec<u8>,
            unknown: bool,
            calls: Arc<AtomicUsize>,
            decoder: Arc<dyn RawProvider>,
        }
        #[async_trait::async_trait]
        impl linewise_providers::transport::RawProvider for Fixture {
            fn identity(&self) -> &str {
                &self.id
            }
            async fn send(
                &self,
                _: &str,
                _: &[u8],
            ) -> Result<Vec<u8>, linewise_providers::ProviderError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                if self.unknown {
                    Err(linewise_providers::ProviderError::Ambiguous {
                        task_ref: "fixture transport unknown".into(),
                    })
                } else {
                    Ok(self.raw.clone())
                }
            }
            fn decode_response_for(&self, request: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
                self.decoder.decode_response_for(request, raw)
            }
        }
        futures::executor::block_on(async {
            for kind in [
                CloudAsrKind::OpenAiWhisper,
                CloudAsrKind::ElevenLabs,
                CloudAsrKind::DoubaoFileFlash,
                CloudAsrKind::DoubaoStreamingFile,
            ] {
                for unknown in [false, true] {
                    let current = cloud_asr_provider(
                        CloudAsrConfig {
                            provider: kind,
                            endpoint: if kind == CloudAsrKind::DoubaoStreamingFile {
                                "ws://127.0.0.1:1/never-send"
                            } else {
                                "https://example.invalid/never-send"
                            }
                            .into(),
                            model: match kind {
                                CloudAsrKind::OpenAiWhisper => "whisper-1",
                                CloudAsrKind::ElevenLabs => "scribe_v2",
                                _ => "bigmodel",
                            }
                            .into(),
                            credential_ref: "missing-test-reference".into(),
                            timeout_ms: 1000,
                        },
                        Arc::new(MemorySecrets::default()),
                    )
                    .unwrap();
                    let old = current
                        .historical_response_versions()
                        .into_iter()
                        .next()
                        .unwrap();
                    let payload = serde_json::json!({"result":{"utterances":[{"definite":true,"start_time":0,"end_time":1000,"text":"left um right","words":[
                        {"text":"left","start_time":100,"end_time":300},{"text":"um","start_time":400,"end_time":400},{"text":"right","start_time":500,"end_time":800}]}]}});
                    let raw = match kind {
                        CloudAsrKind::OpenAiWhisper => serde_json::to_vec(&serde_json::json!({"language":"english","segments":[{"start":0,"end":1,"text":"left um right"}],"words":[
                            {"word":"left","start":0.1,"end":0.3},{"word":"um","start":0.4,"end":0.4},{"word":"right","start":0.5,"end":0.8}]})).unwrap(),
                        CloudAsrKind::ElevenLabs => serde_json::to_vec(&serde_json::json!({"language_code":"en","text":"left um right","words":[
                            {"text":"left ","type":"word","start":0.1,"end":0.3},{"text":"um ","type":"word","start":0.4,"end":0.4},{"text":"right","type":"word","start":0.5,"end":0.8}]})).unwrap(),
                        CloudAsrKind::DoubaoFileFlash => serde_json::to_vec(&payload).unwrap(),
                        CloudAsrKind::DoubaoStreamingFile => {
                            let bytes = serde_json::to_vec(&payload).unwrap();
                            let mut frame = vec![0x11, 0x93, 0x10, 0];
                            frame.extend_from_slice(&(-1_i32).to_be_bytes());
                            frame.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
                            frame.extend(bytes); frame
                        }
                    };
                    let stores = linewise_storage::SqliteStores::memory().unwrap();
                    let calls = Arc::new(AtomicUsize::new(0));
                    let seed = Fixture {
                        id: old.identity().into(),
                        raw: raw.clone(),
                        unknown,
                        calls: calls.clone(),
                        decoder: old.clone(),
                    };
                    let request = br#"{"operation":"transcribe_audio","audio_path":"unavailable.wav","source_hash":"0000000000000000000000000000000000000000000000000000000000000000","language":"en"}"#;
                    let first = crate::executor::execute::<serde_json::Value>(
                        &*stores.checkpoints,
                        &seed,
                        "legacy-word-request",
                        request,
                    )
                    .await;
                    assert_eq!(first.is_ok(), !unknown);
                    let before = stores.checkpoints.trace("legacy-word-request").unwrap();
                    let mut app = App::new(stores, Arc::new(UnconfiguredProvider));
                    let old_id = old.identity().to_owned();
                    app.replace_services(Arc::new(UnconfiguredProvider), Some(current));
                    let context = app.file_speech_execution_context(&old_id).unwrap();
                    let legacy = context.configured_file_speech().unwrap();
                    // No source file or credentials exist. A transport entry
                    // would fail instead of producing a successful saved decode.
                    let replay = crate::executor::execute::<linewise_core::Subtitle>(
                        &*context.stores.checkpoints,
                        &*legacy,
                        "legacy-word-request",
                        request,
                    )
                    .await;
                    if unknown {
                        assert!(matches!(replay, Err(AppError::Ambiguous(_))));
                    } else {
                        let subtitle = replay.unwrap();
                        assert_eq!(subtitle.cues[0].text.trim(), "left um right");
                        assert!(
                            subtitle.cues[0].words.is_empty(),
                            "historical decoder is not upgraded to partial words"
                        );
                        assert_eq!(
                            context
                                .stores
                                .checkpoints
                                .raw_response("legacy-word-request")
                                .unwrap(),
                            Some(raw)
                        );
                    }
                    assert_eq!(
                        context
                            .stores
                            .checkpoints
                            .trace("legacy-word-request")
                            .unwrap(),
                        before
                    );
                    assert_eq!(
                        calls.load(Ordering::SeqCst),
                        1,
                        "only initial synthetic fixture entry happened"
                    );
                }
            }
        });
    }
    #[test]
    fn historical_speech_context_shares_every_store_and_runtime_scope_without_changing_route() {
        let text = Arc::new(UnconfiguredProvider);
        let mut app = App::new(
            linewise_storage::SqliteStores::memory().unwrap(),
            text.clone(),
        );
        let speech = cloud_asr_provider(
            CloudAsrConfig {
                provider: CloudAsrKind::DoubaoStreamingFile,
                endpoint: "ws://127.0.0.1:1/stream".into(),
                model: "bigmodel".into(),
                credential_ref: "same-reference".into(),
                timeout_ms: 1000,
            },
            Arc::new(MemorySecrets::default()),
        )
        .unwrap();
        let current = speech.identity().to_owned();
        let old = speech.historical_response_versions()[0]
            .identity()
            .to_owned();
        app.replace_services(text, Some(speech));
        let identity = app.processing_provider_identity().to_owned();
        let context = app.file_speech_execution_context(&old).unwrap();
        assert_eq!(context.configured_file_speech().unwrap().identity(), old);
        assert_ne!(context.processing_provider_identity(), identity);
        assert_eq!(app.configured_file_speech().unwrap().identity(), current);
        assert_eq!(app.processing_provider_identity(), identity);
        assert!(Arc::ptr_eq(
            &app.processing_progress,
            &context.processing_progress
        ));
        assert!(Arc::ptr_eq(&app.file_context, &context.file_context));
        assert!(Arc::ptr_eq(&app.events, &context.events));
        assert!(Arc::ptr_eq(&app.playback, &context.playback));
        assert!(Arc::ptr_eq(
            &app.stores.checkpoints,
            &context.stores.checkpoints
        ));
        assert!(Arc::ptr_eq(
            &app.stores.materials,
            &context.stores.materials
        ));
        assert!(Arc::ptr_eq(
            &app.stores.idempotency,
            &context.stores.idempotency
        ));
        assert!(Arc::ptr_eq(&app.stores.learning, &context.stores.learning));
        assert!(Arc::ptr_eq(&app.stores.queue, &context.stores.queue));
        assert!(Arc::ptr_eq(
            &app.stores.native_stages,
            &context.stores.native_stages
        ));
        assert!(Arc::ptr_eq(
            &app.stores.asr_chunks,
            &context.stores.asr_chunks
        ));
        context.cancellation_token().cancel();
        assert!(matches!(app.check_cancelled(), Err(AppError::Cancelled)));
        app.cancellation_token().reset();
        assert!(context.check_cancelled().is_ok());
        let guard = app
            .enter_file_command("019a0000-0000-7000-8000-000000009001", &"0".repeat(64))
            .unwrap();
        assert!(context
            .enter_file_command("019a0000-0000-7000-8000-000000009002", &"1".repeat(64))
            .is_err());
        drop(guard);
        assert_eq!(
            app.configured_file_speech()
                .unwrap()
                .historical_response_versions()
                .len(),
            2
        );
        assert!(app
            .file_speech_execution_context("untrusted-identity")
            .is_none());
        drop(context);
        assert_eq!(app.processing_provider_identity(), identity);
        assert_eq!(app.configured_file_speech().unwrap().identity(), current);
    }
}

#[cfg(test)]
mod detached_processing_context_tests {
    use super::*;
    use linewise_providers::transport::UnconfiguredProvider;
    #[test]
    fn current_text_fork_keeps_resolved_ports_and_parent_cancellation() {
        let app = App::new(
            linewise_storage::SqliteStores::memory().unwrap(),
            Arc::new(UnconfiguredProvider),
        );
        let fork = app.fork_current_text_execution_context();
        assert!(Arc::ptr_eq(&app.provider, &fork.provider));
        assert!(Arc::ptr_eq(
            &app.stores.checkpoints,
            &fork.stores.checkpoints
        ));
        assert!(Arc::ptr_eq(
            &app.processing_progress,
            &fork.processing_progress
        ));
        assert!(Arc::ptr_eq(&app.file_context, &fork.file_context));
        assert_eq!(app.service_identity, fork.service_identity);
        app.cancellation_token().cancel();
        assert!(matches!(fork.check_cancelled(), Err(AppError::Cancelled)));
    }
    #[test]
    fn execution_snapshot_shares_durable_state_but_not_task_scopes() {
        let app = App::new(
            linewise_storage::SqliteStores::memory().unwrap(),
            Arc::new(UnconfiguredProvider),
        );
        let context = app.processing_execution_context();
        assert!(Arc::ptr_eq(
            &app.stores.materials,
            &context.stores.materials
        ));
        assert!(Arc::ptr_eq(&app.events, &context.events));
        assert!(Arc::ptr_eq(&app.playback, &context.playback));
        assert!(!Arc::ptr_eq(
            &app.processing_progress,
            &context.processing_progress
        ));
        assert!(!Arc::ptr_eq(&app.file_context, &context.file_context));
        context.cancellation_token().cancel();
        assert!(matches!(
            context.check_cancelled(),
            Err(AppError::Cancelled)
        ));
        assert!(app.check_cancelled().is_ok());
        let fresh = app.processing_execution_context();
        assert!(fresh.check_cancelled().is_ok());
        app.cancellation_token().cancel();
        assert!(fresh.check_cancelled().is_ok());
        assert!(!matches!(
            futures::executor::block_on(fresh.provider.send("no-network", b"{}")),
            Err(ProviderError::Cancelled)
        ));
        let _ui = app
            .enter_file_command("019a0000-0000-7000-8000-000000009003", &"0".repeat(64))
            .unwrap();
        let _worker = fresh
            .enter_file_command("019a0000-0000-7000-8000-000000009004", &"1".repeat(64))
            .unwrap();
    }
}
