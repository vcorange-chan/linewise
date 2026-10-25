//! TXT正文单源保留。语义切片→本地forced alignment；失败真实保存阅读稿。
use crate::{
    contract::{CommandResult, Event, SentenceGrouping},
    App, AppError,
};
use linewise_core::{
    cachekey::content_hash,
    decode_bytes,
    execution::{valid_request_id, ReadingDraft, ReadingReason},
    offline_sentences::{english_sentence_spans, SentenceEnding, ENGLISH_OFFLINE_SENTENCE_RECIPE},
    ports::IdemBegin,
    Stage, Subtitle,
};
use linewise_providers::transport::RawProvider;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessTextRequest {
    pub idempotency_key: String,
    pub source: Vec<u8>,
    pub language: String,
    pub audio_path: Option<String>,
    pub audio_hash: Option<String>,
    pub audio_duration_ms: Option<u64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextSegmentation {
    pub sentences: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalAlignmentRequest {
    pub operation: String,
    pub audio_path: String,
    pub source_hash: String,
    pub language: String,
    pub sentences: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_window: Option<SemanticAlignmentWindow>,
}
/// A single independent Silero pass over the selected source batch. Real ASR
/// word anchors are retained verbatim; no complete CTC report is manufactured.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalAcousticRequest {
    pub operation: String,
    pub anchor_kind: linewise_core::native_stage::NativeAcousticAnchorKind,
    pub audio_path: String,
    pub source_hash: String,
    pub scope: SemanticAlignmentWindow,
    pub subtitle: Subtitle,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalAcousticResponse {
    pub source_hash: String,
    pub scope: SemanticAlignmentWindow,
    pub boundaries: Option<linewise_core::acoustic_boundary::AcousticBoundaries>,
    pub reason: Option<String>,
}
/// A local acoustic execution budget, never a semantic sentence-length gate.
pub const SEMANTIC_ALIGNMENT_MAX_SECONDS: u64 = 60;
/// Frozen source membership and PCM-frame scope for sentence-first local timing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticAlignmentWindow {
    pub source_text_sha256: String,
    pub source_start: usize,
    pub source_end: usize,
    pub start_frame: u64,
    pub end_frame: u64,
    pub sample_rate_hz: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticAlignmentWord {
    pub word_index: usize,
    pub sentence_index: usize,
    pub original: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub confidence: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticAlignmentWindowResponse {
    pub status: TextAlignmentStatus,
    pub reason: Option<String>,
    pub semantic_window: SemanticAlignmentWindow,
    pub sentences: Vec<String>,
    pub duration_ms: u64,
    pub source_offset_ms: u64,
    /// Identity of the sealed complete source, never a cropped-file alias.
    pub pcm_sha256: String,
    pub window_pcm_sha256: Option<String>,
    pub report_sha256: Option<String>,
    pub words: Vec<SemanticAlignmentWord>,
    pub plan: Option<linewise_core::sentence_boundary_v2::SentenceBoundaryPlanV2>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlignmentStatus {
    Aligned,
    Unsupported,
    Failed,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextAlignmentResponse {
    pub status: TextAlignmentStatus,
    pub subtitle: Option<Subtitle>,
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acoustic_boundaries: Option<linewise_core::acoustic_boundary::AcousticBoundaries>,
}
/// Internal caller policy, deliberately absent from all request/fingerprint DTOs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignmentFailurePolicy {
    ReadingFallback,
    PreserveNativeFailure,
}
pub const OFFLINE_TEXT_RECIPE: &str = "offline-text-english-sentences-v1";
pub const OFFLINE_TEXT_BOUNDARIES_RECIPE: &str = "offline-text-english-sentence-boundaries-v2";

#[derive(Debug, Clone)]
pub struct SentenceBoundaryMedia {
    pub pcm: crate::playback::AuditionMedia,
    pub source_media_path: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentenceAlignmentV2Response {
    pub recipe: String,
    pub report_sha256: String,
    pub pcm_sha256: String,
    pub sentences_sha256: String,
    pub language: String,
    pub sentences: Vec<String>,
    pub duration_ms: u64,
    pub plan: linewise_core::sentence_boundary_v2::SentenceBoundaryPlanV2,
}
struct OfflineExecution {
    policy: OfflineTextPolicy,
    media: Option<SentenceBoundaryMedia>,
}

/// Explicit local policy, separate from historical provider-backed text jobs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfflineTextPolicy {
    EnglishOfflineSentencesV1,
    EnglishSentenceBoundariesV2 {
        policy: linewise_core::sentence_boundary_v2::SentenceBoundaryPolicyV2,
    },
}
/// Original byte slices and punctuation evidence, not semantic completeness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineTextPlan {
    pub sentences: Vec<String>,
    pub endings: Vec<SentenceEnding>,
}
impl OfflineTextPolicy {
    pub const fn recipe(self) -> &'static str {
        match self {
            Self::EnglishOfflineSentencesV1 => OFFLINE_TEXT_RECIPE,
            Self::EnglishSentenceBoundariesV2 { .. } => OFFLINE_TEXT_BOUNDARIES_RECIPE,
        }
    }
    /// Same static recipe for queue admission, file reception and completion.
    /// The actual alignment model belongs in the separate input fingerprint.
    pub fn processing_identity(self) -> String {
        let bytes = match self {
            Self::EnglishOfflineSentencesV1 => {
                [self.recipe(), ENGLISH_OFFLINE_SENTENCE_RECIPE].join("\0")
            }
            Self::EnglishSentenceBoundariesV2 { policy } => [
                self.recipe(),
                ENGLISH_OFFLINE_SENTENCE_RECIPE,
                &serde_json::to_string(&policy).expect("fixed sentence boundary policy"),
            ]
            .join("\0"),
        };
        format!("{}:{}", self.recipe(), content_hash(bytes.as_bytes()))
    }
    pub fn sentence_plan(self, raw_text: &str) -> OfflineTextPlan {
        let spans = english_sentence_spans(raw_text);
        OfflineTextPlan {
            sentences: spans
                .iter()
                .map(|span| raw_text[span.start..span.end].to_owned())
                .collect(),
            endings: spans.iter().map(|span| span.ending).collect(),
        }
    }
}

impl App {
    /// Explicit automatic sentence policy, sharing the ordinary text ingress.
    pub async fn process_offline_text_with_policy_and_media(
        &mut self,
        request: ProcessTextRequest,
        alignment: Option<Arc<dyn RawProvider>>,
        policy: OfflineTextPolicy,
        media: Option<SentenceBoundaryMedia>,
        now_ms: i64,
    ) -> Result<CommandResult, AppError> {
        self.process_text_with_execution_policy(
            request,
            alignment,
            now_ms,
            AlignmentFailurePolicy::PreserveNativeFailure,
            Some(OfflineExecution { policy, media }),
            |_, _| Ok(()),
        )
        .await
    }
    /// English original-text/original-audio path. No text provider or translation.
    pub async fn process_offline_text(
        &mut self,
        request: ProcessTextRequest,
        alignment: Option<Arc<dyn RawProvider>>,
        now_ms: i64,
    ) -> Result<CommandResult, AppError> {
        self.process_offline_text_with_completion(request, alignment, now_ms, |_, _| Ok(()))
            .await
    }
    pub async fn process_offline_text_with_completion<F>(
        &mut self,
        request: ProcessTextRequest,
        alignment: Option<Arc<dyn RawProvider>>,
        now_ms: i64,
        complete: F,
    ) -> Result<CommandResult, AppError>
    where
        F: FnOnce(&App, &CommandResult) -> Result<(), AppError>,
    {
        self.process_text_with_execution_policy(
            request,
            alignment,
            now_ms,
            AlignmentFailurePolicy::PreserveNativeFailure,
            Some(OfflineExecution {
                policy: OfflineTextPolicy::EnglishOfflineSentencesV1,
                media: None,
            }),
            complete,
        )
        .await
    }
    pub async fn process_text(
        &mut self,
        request: ProcessTextRequest,
        alignment: Option<Arc<dyn RawProvider>>,
        now_ms: i64,
    ) -> Result<CommandResult, AppError> {
        self.process_text_with_completion(request, alignment, now_ms, |_, _| Ok(()))
            .await
    }

    /// The file composition root completes local media ownership before the
    /// import/queue business result becomes authoritative. Original model raw
    /// and a timed material may already be durable when this local tail fails.
    /// A retry reuses that material and invokes this hook before finish again.
    pub async fn process_text_with_completion<F>(
        &mut self,
        request: ProcessTextRequest,
        alignment: Option<Arc<dyn RawProvider>>,
        now_ms: i64,
        complete: F,
    ) -> Result<CommandResult, AppError>
    where
        F: FnOnce(&App, &CommandResult) -> Result<(), AppError>,
    {
        self.process_text_with_alignment_policy(
            request,
            alignment,
            now_ms,
            AlignmentFailurePolicy::ReadingFallback,
            complete,
        )
        .await
    }

    /// Native execution failures cannot be converted into successful reading
    /// receipts. Only a durably saved structured failed/unsupported response
    /// may take the ordinary reading branch under this policy.
    pub async fn process_text_with_alignment_policy<F>(
        &mut self,
        request: ProcessTextRequest,
        alignment: Option<Arc<dyn RawProvider>>,
        now_ms: i64,
        policy: AlignmentFailurePolicy,
        complete: F,
    ) -> Result<CommandResult, AppError>
    where
        F: FnOnce(&App, &CommandResult) -> Result<(), AppError>,
    {
        self.process_text_with_execution_policy(request, alignment, now_ms, policy, None, complete)
            .await
    }
    async fn process_text_with_execution_policy<F>(
        &mut self,
        request: ProcessTextRequest,
        alignment: Option<Arc<dyn RawProvider>>,
        now_ms: i64,
        policy: AlignmentFailurePolicy,
        offline: Option<OfflineExecution>,
        complete: F,
    ) -> Result<CommandResult, AppError>
    where
        F: FnOnce(&App, &CommandResult) -> Result<(), AppError>,
    {
        let media = offline
            .as_ref()
            .and_then(|execution| execution.media.clone());
        let offline = offline.map(|execution| execution.policy);
        if let Some(OfflineTextPolicy::EnglishSentenceBoundariesV2 { policy }) = offline {
            policy
                .validate()
                .map_err(|error| AppError::Invalid(error.into()))?;
        }
        self.check_cancelled()?;
        let alignment = alignment.map(|provider| {
            crate::cancellation::guard_provider(provider, self.cancellation_token())
        });
        if !valid_request_id(&request.idempotency_key)
            || request.source.is_empty()
            || request.source.len() > 16 * 1024 * 1024
            || request.language.is_empty()
        {
            return Err(AppError::Invalid(
                "valid UUID, text and language required".into(),
            ));
        }
        if offline.is_some()
            && !request
                .language
                .split('-')
                .next()
                .is_some_and(|tag| tag.eq_ignore_ascii_case("en"))
        {
            return Err(AppError::Invalid(
                "english offline sentences require an English language tag".into(),
            ));
        }
        let source_hash = content_hash(&request.source);
        let (raw_text, _) = decode_bytes(&request.source);
        if raw_text.trim().is_empty() {
            return Err(AppError::Invalid("text draft is empty".into()));
        }
        #[derive(Serialize)]
        struct Identity<'a> {
            version: u32,
            source_hash: &'a str,
            language: &'a str,
            audio_hash: &'a Option<String>,
            audio_duration_ms: Option<u64>,
            audio_present: bool,
            segment_provider: &'a str,
            alignment_provider: Option<&'a str>,
        }
        let identity = if let Some(offline) = offline {
            #[derive(Serialize)]
            struct OfflineIdentity<'a> {
                recipe: &'static str,
                local_sentence_recipe: &'static str,
                source_hash: &'a str,
                language: &'a str,
                audio_hash: &'a Option<String>,
                audio_duration_ms: Option<u64>,
                audio_present: bool,
                alignment_provider: Option<&'a str>,
                #[serde(skip_serializing_if = "Option::is_none")]
                sentence_boundary_policy:
                    Option<linewise_core::sentence_boundary_v2::SentenceBoundaryPolicyV2>,
            }
            serde_json::to_vec(&OfflineIdentity {
                recipe: offline.recipe(),
                local_sentence_recipe: ENGLISH_OFFLINE_SENTENCE_RECIPE,
                source_hash: &source_hash,
                language: &request.language,
                audio_hash: &request.audio_hash,
                audio_duration_ms: request.audio_duration_ms,
                audio_present: request.audio_path.is_some(),
                alignment_provider: alignment.as_ref().map(|provider| provider.identity()),
                sentence_boundary_policy: match offline {
                    OfflineTextPolicy::EnglishSentenceBoundariesV2 { policy } => Some(policy),
                    _ => None,
                },
            })
            .map_err(|error| AppError::Invalid(error.to_string()))?
        } else {
            serde_json::to_vec(&Identity {
                version: 1,
                source_hash: &source_hash,
                language: &request.language,
                audio_hash: &request.audio_hash,
                audio_duration_ms: request.audio_duration_ms,
                audio_present: request.audio_path.is_some(),
                segment_provider: self.provider.identity(),
                alignment_provider: alignment.as_ref().map(|p| p.identity()),
            })
            .map_err(|e| AppError::Invalid(e.to_string()))?
        };
        let fingerprint = content_hash(&identity);
        // Do not use begin_import's already-material shortcut: it finishes the
        // receipt before a caller's remaining local stage can run.
        let begin = if let Some(offline) = offline {
            self.begin_import_command_with_service_identity(
                &request.idempotency_key,
                &fingerprint,
                &offline.processing_identity(),
                now_ms,
            )?
        } else {
            self.begin_import_command(
                &request.idempotency_key,
                &fingerprint,
                linewise_core::processing_queue::ProcessingOperation::TextMemory,
                now_ms,
            )?
        };
        if let IdemBegin::Replayed(bytes) = begin {
            let result =
                serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()))?;
            complete(self, &result)?;
            return Ok(result);
        }
        if let Some(policy @ OfflineTextPolicy::EnglishSentenceBoundariesV2 { .. }) = offline {
            return self
                .process_sentence_boundaries_v2(
                    crate::sentence_boundary_course::NativeTextExecution {
                        request,
                        source_hash,
                        fingerprint,
                        raw_text,
                        alignment,
                        media,
                        policy,
                    },
                )
                .await;
        }
        self.emit(Event::ImportStarted)?;
        if let Some(existing) = self.stores.materials.get(&source_hash)? {
            if existing.processing_fingerprint != fingerprint {
                return Err(AppError::Invalid(
                    "processing options differ; explicit reprocessing required".into(),
                ));
            }
            let result = CommandResult {
                material_id: source_hash.clone(),
                sentence_count: existing.sentences.len(),
            };
            complete(self, &result)?;
            self.finish(&request.idempotency_key, &fingerprint, &result)?;
            return Ok(result);
        }
        if let Some(draft) = self.stores.materials.get_reading(&source_hash)? {
            if draft.processing_fingerprint == fingerprint {
                let result = CommandResult {
                    material_id: draft.material_id,
                    sentence_count: draft.sentences.len(),
                };
                self.finish(&request.idempotency_key, &fingerprint, &result)?;
                return Ok(result);
            }
            if offline.is_some() {
                return Err(AppError::Invalid(
                    "processing options differ; explicit reprocessing required".into(),
                ));
            }
        }
        let offline_plan = offline.map(|policy| policy.sentence_plan(&raw_text));
        let fallback_sentences = offline_plan
            .as_ref()
            .map(|plan| plan.sentences.clone())
            .unwrap_or_else(|| vec![raw_text.clone()]);
        // 无音频/无本地runtime时不为注定不能对齐的稿件额外派发付费划句。
        if request.audio_path.is_none() {
            return self.save_reading(
                &request,
                &source_hash,
                &fingerprint,
                &raw_text,
                fallback_sentences.clone(),
                ReadingReason::MissingAudio,
            );
        }
        let Some(alignment) = alignment else {
            return self.save_reading(
                &request,
                &source_hash,
                &fingerprint,
                &raw_text,
                fallback_sentences.clone(),
                ReadingReason::AlignmentUnavailable,
            );
        };
        if request
            .audio_hash
            .as_ref()
            .is_none_or(|h| h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()))
            || request
                .audio_duration_ms
                .is_none_or(|ms| ms == 0 || ms > 14_400_000)
        {
            return self.save_reading(
                &request,
                &source_hash,
                &fingerprint,
                &raw_text,
                fallback_sentences.clone(),
                ReadingReason::AlignmentUnavailable,
            );
        }
        self.emit(Event::TaskStageChanged {
            stage: Stage::Segment,
            percent: 0,
        })?;
        let events = self.event_log();
        let grouped = if let Some(plan) = &offline_plan {
            Ok(crate::grouping::TextGrouping {
                sentences: plan.sentences.clone(),
                uncertain_seams: false,
            })
        } else {
            crate::grouping::segment_text(
                &*self.stores.checkpoints,
                &*self.provider,
                &raw_text,
                &request.language,
                &self.cancellation_token(),
                |percent| {
                    events.emit(Event::TaskStageChanged {
                        stage: Stage::Segment,
                        percent,
                    })
                },
            )
            .await
        };
        self.check_cancelled()?;
        let sentences = match grouped {
            Ok(grouped) if grouped.uncertain_seams => {
                return self.save_reading(
                    &request,
                    &source_hash,
                    &fingerprint,
                    &raw_text,
                    grouped.sentences,
                    ReadingReason::SegmentationFailed,
                );
            }
            Ok(grouped)
                if !grouped.sentences.is_empty()
                    && grouped.sentences.iter().all(|s| !s.is_empty())
                    && grouped.sentences.concat() == raw_text =>
            {
                grouped.sentences
            }
            Err(AppError::Storage(error)) => return Err(AppError::Storage(error)),
            _ => {
                return self.save_reading(
                    &request,
                    &source_hash,
                    &fingerprint,
                    &raw_text,
                    fallback_sentences.clone(),
                    ReadingReason::SegmentationFailed,
                )
            }
        };
        self.emit(Event::TaskStageChanged {
            stage: Stage::Segment,
            percent: 100,
        })?;
        self.emit(Event::TaskStageChanged {
            stage: Stage::Refill,
            percent: 0,
        })?;
        let bytes = serde_json::to_vec(&LocalAlignmentRequest {
            operation: "align_text".into(),
            audio_path: request.audio_path.clone().unwrap_or_default(),
            source_hash: request.audio_hash.clone().unwrap_or_default(),
            language: request.language.clone(),
            sentences: sentences.clone(),
            semantic_window: None,
        })
        .map_err(|e| AppError::Invalid(e.to_string()))?;
        self.check_cancelled()?;
        let aligned: Result<TextAlignmentResponse, _> =
            crate::local_provider::execute_local(&*self.stores.checkpoints, &*alignment, &bytes)
                .await;
        self.check_cancelled()?;
        let reply = match aligned {
            Ok(reply) => reply,
            Err(AppError::Storage(error)) => return Err(AppError::Storage(error)),
            Err(error) if policy == AlignmentFailurePolicy::PreserveNativeFailure => {
                return Err(error)
            }
            Err(AppError::Provider(linewise_providers::ProviderError::NotSent { .. })) => {
                return self.save_reading(
                    &request,
                    &source_hash,
                    &fingerprint,
                    &raw_text,
                    sentences,
                    ReadingReason::AlignmentUnavailable,
                )
            }
            Err(_) => {
                return self.save_reading(
                    &request,
                    &source_hash,
                    &fingerprint,
                    &raw_text,
                    sentences,
                    ReadingReason::AlignmentFailed,
                )
            }
        };
        if reply.status != TextAlignmentStatus::Aligned {
            let reason = if reply.status == TextAlignmentStatus::Unsupported {
                ReadingReason::AlignmentUnavailable
            } else {
                ReadingReason::AlignmentFailed
            };
            return self.save_reading(
                &request,
                &source_hash,
                &fingerprint,
                &raw_text,
                sentences,
                reason,
            );
        }
        let Some(raw) = reply.subtitle else {
            return self.save_reading(
                &request,
                &source_hash,
                &fingerprint,
                &raw_text,
                sentences,
                ReadingReason::AlignmentFailed,
            );
        };
        let valid = raw.lang == request.language
            && raw.cues.len() == sentences.len()
            && raw.cues.iter().zip(&sentences).all(|(cue, text)| {
                cue.text == *text
                    && !cue.words.is_empty()
                    && !cue.end_estimated
                    && Some(cue.end_ms) <= request.audio_duration_ms
            })
            && raw.cues.windows(2).all(|c| c[0].end_ms <= c[1].start_ms)
            && linewise_core::validate_subtitle(&raw).is_ok();
        if !valid {
            return self.save_reading(
                &request,
                &source_hash,
                &fingerprint,
                &raw_text,
                sentences,
                ReadingReason::AlignmentFailed,
            );
        }
        self.emit(Event::TaskStageChanged {
            stage: Stage::Refill,
            percent: 100,
        })?;
        let groups = (0..raw.cues.len()).map(|i| vec![i]).collect();
        let result = if let Some(plan) = offline_plan {
            let degraded_sentences = plan
                .endings
                .iter()
                .enumerate()
                .filter_map(|(index, ending)| {
                    (*ending == SentenceEnding::UnpunctuatedTail).then_some(index)
                })
                .collect();
            self.store_confirmed_grouping(
                &source_hash,
                &fingerprint,
                raw.clone(),
                raw,
                SentenceGrouping { groups },
                crate::offline_audio::SentenceStoragePolicy::PreserveEnglishSentencesV1 {
                    report_segment: false,
                    degraded_sentences,
                    degraded_ranges: vec![],
                },
            )?
        } else {
            self.store_aligned(
                &source_hash,
                &fingerprint,
                raw.clone(),
                raw,
                SentenceGrouping { groups },
            )?
        };
        complete(self, &result)?;
        self.finish(&request.idempotency_key, &fingerprint, &result)?;
        Ok(result)
    }
    fn save_reading(
        &mut self,
        request: &ProcessTextRequest,
        source_hash: &str,
        fingerprint: &str,
        raw_text: &str,
        sentences: Vec<String>,
        reason: ReadingReason,
    ) -> Result<CommandResult, AppError> {
        self.check_cancelled()?;
        let count = sentences.len();
        let id = self.stores.materials.put_reading(&ReadingDraft {
            material_id: source_hash.into(),
            source_hash: source_hash.into(),
            processing_fingerprint: fingerprint.into(),
            language: request.language.clone(),
            raw_text: raw_text.into(),
            sentences,
            reason,
        })?;
        let result = CommandResult {
            material_id: id,
            sentence_count: count,
        };
        self.finish(&request.idempotency_key, fingerprint, &result)?;
        Ok(result)
    }
}
