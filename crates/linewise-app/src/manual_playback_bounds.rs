//! User-owned listening ranges, separate from ASR/word evidence and text choices.
use crate::{App, AppError};
use linewise_core::{
    acoustic_boundary::TimeRange,
    cachekey::content_hash,
    execution::{Material, MediaAssets, SentenceChoice},
    ports::{IdemBegin, SentencePlaybackBoundsMutation, StorageError},
    sentence_playback_bounds::{
        adjusted, validate_range, BoundaryDirection, BoundaryEdge, SentencePlaybackBoundsReceipt,
        UserPlaybackBounds, USER_BOUNDARY_STEP_MS,
    },
};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentenceBoundaryReference {
    pub material_id: String,
    pub sentence_id: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentenceBoundaryDraft {
    pub material_id: String,
    pub sentence_id: String,
    pub binding_hash: String,
    pub original_start_ms: u64,
    pub original_end_ms: u64,
    pub default_start_ms: u64,
    pub default_end_ms: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub expected_choice: SentenceChoice,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdjustSentenceBoundaryRequest {
    pub draft: SentenceBoundaryDraft,
    pub edge: BoundaryEdge,
    pub direction: BoundaryDirection,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveSentenceBoundaryRequest {
    pub request_id: String,
    pub draft: SentenceBoundaryDraft,
    pub now_ms: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoundaryDirections {
    pub earlier: bool,
    pub later: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoundaryAdjustments {
    pub start: BoundaryDirections,
    pub end: BoundaryDirections,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentenceBoundaryView {
    pub draft: SentenceBoundaryDraft,
    pub duration_ms: u64,
    pub step_ms: u64,
    pub can_save: bool,
    pub can_preview: bool,
    pub adjustments: BoundaryAdjustments,
    pub warnings: Vec<String>,
}
#[derive(Serialize)]
pub struct SavedSentenceBoundary {
    pub material_id: String,
    pub record: SentencePlaybackBoundsReceipt,
    pub course: crate::workspace::CourseView,
    pub boundary: SentenceBoundaryView,
}
#[derive(Serialize)]
pub struct SentenceBoundaryPreview {
    pub view: crate::playback::PlaybackView,
    pub candidate: BoundaryPreviewRange,
}
#[derive(Serialize)]
pub struct BoundaryPreviewRange {
    pub sentence_index: usize,
    pub start_ms: u64,
    pub end_ms: u64,
}
struct Context {
    material: Material,
    index: usize,
    media: MediaAssets,
    choice: SentenceChoice,
    binding_hash: String,
    default: TimeRange,
    previous_end: Option<u64>,
    next_start: Option<u64>,
}
fn invalid(message: impl Into<String>) -> AppError {
    AppError::Invalid(message.into())
}
fn conflict() -> AppError {
    AppError::Storage(StorageError::Conflict(
        "sentence boundary source or choice changed; reload draft".into(),
    ))
}
fn default_range(sentence: &linewise_core::Sentence, media: &MediaAssets) -> TimeRange {
    let evidence = TimeRange {
        start_ms: sentence.start_ms,
        end_ms: sentence.end_ms,
    };
    media
        .acoustic_boundaries
        .as_ref()
        .map_or(evidence, |a| a.playback_for(evidence))
}
impl App {
    fn boundary_context(&self, reference: &SentenceBoundaryReference) -> Result<Context, AppError> {
        let material = self
            .stores
            .materials
            .get(&reference.material_id)?
            .ok_or_else(|| invalid("course not found"))?;
        let ids = material.sentence_ids();
        let index = ids
            .iter()
            .position(|id| id == &reference.sentence_id)
            .ok_or_else(|| invalid("sentence not in course"))?;
        let media = self
            .media_assets(&reference.material_id)?
            .ok_or_else(|| invalid("media.not_prepared"))?;
        let sentence = &material.sentences[index];
        let default = default_range(sentence, &media);
        validate_range(default, media.contract.source_duration_ms()).map_err(invalid)?;
        let choice = self.sentence_choice(&reference.sentence_id)?;
        let binding_hash = content_hash(
            &serde_json::to_vec(&(
                "manual-playback-bounds-v1",
                &material.source_hash,
                &reference.sentence_id,
                sentence,
                &media.raw_audio_path,
                media.contract.source_pcm_samples,
                media.contract.sample_rate_hz,
            ))
            .map_err(|e| invalid(e.to_string()))?,
        );
        let neighbor = |i: usize| -> Result<TimeRange, AppError> {
            let s = &material.sentences[i];
            let c = self.sentence_choice(&ids[i])?;
            Ok(c.playback_bounds
                .filter(|b| b.matches(&material.source_hash, s))
                .map_or_else(|| default_range(s, &media), |b| b.playback))
        };
        let previous_end = index
            .checked_sub(1)
            .map(|i| neighbor(i).map(|r| r.end_ms))
            .transpose()?;
        let next_start = (index + 1 < material.sentences.len())
            .then(|| neighbor(index + 1).map(|r| r.start_ms))
            .transpose()?;
        Ok(Context {
            material,
            index,
            media,
            choice,
            binding_hash,
            default,
            previous_end,
            next_start,
        })
    }
    fn boundary_view(
        &self,
        ctx: &Context,
        range: TimeRange,
    ) -> Result<SentenceBoundaryView, AppError> {
        let sentence = &ctx.material.sentences[ctx.index];
        let duration = ctx.media.contract.source_duration_ms();
        validate_range(range, duration).map_err(invalid)?;
        let mut warnings = vec![];
        if ctx.previous_end.is_some_and(|end| range.start_ms < end) {
            warnings.push("手调范围与上一句重叠，试听可能听到上一句；原文和词时间未改变。".into());
        }
        if ctx.next_start.is_some_and(|start| range.end_ms > start) {
            warnings.push("手调范围与下一句重叠，试听可能听到下一句；原文和词时间未改变。".into());
        }
        Ok(SentenceBoundaryView {
            draft: SentenceBoundaryDraft {
                material_id: ctx.material.material_id.clone(),
                sentence_id: ctx.choice.sentence_id.clone(),
                binding_hash: ctx.binding_hash.clone(),
                original_start_ms: sentence.start_ms,
                original_end_ms: sentence.end_ms,
                default_start_ms: ctx.default.start_ms,
                default_end_ms: ctx.default.end_ms,
                start_ms: range.start_ms,
                end_ms: range.end_ms,
                expected_choice: ctx.choice.clone(),
            },
            duration_ms: duration,
            step_ms: USER_BOUNDARY_STEP_MS,
            can_save: true,
            can_preview: true,
            adjustments: BoundaryAdjustments {
                start: BoundaryDirections {
                    earlier: range.start_ms > 0,
                    later: range
                        .start_ms
                        .checked_add(USER_BOUNDARY_STEP_MS)
                        .is_some_and(|v| v < range.end_ms),
                },
                end: BoundaryDirections {
                    earlier: range
                        .end_ms
                        .checked_sub(USER_BOUNDARY_STEP_MS)
                        .is_some_and(|v| v > range.start_ms),
                    later: range.end_ms < duration,
                },
            },
            warnings,
        })
    }
    fn checked_boundary_context(&self, draft: &SentenceBoundaryDraft) -> Result<Context, AppError> {
        let ctx = self.boundary_context(&SentenceBoundaryReference {
            material_id: draft.material_id.clone(),
            sentence_id: draft.sentence_id.clone(),
        })?;
        let s = &ctx.material.sentences[ctx.index];
        if draft.binding_hash != ctx.binding_hash
            || draft.expected_choice != ctx.choice
            || draft.original_start_ms != s.start_ms
            || draft.original_end_ms != s.end_ms
            || draft.default_start_ms != ctx.default.start_ms
            || draft.default_end_ms != ctx.default.end_ms
        {
            return Err(conflict());
        }
        validate_range(
            TimeRange {
                start_ms: draft.start_ms,
                end_ms: draft.end_ms,
            },
            ctx.media.contract.source_duration_ms(),
        )
        .map_err(invalid)?;
        Ok(ctx)
    }
    pub fn sentence_boundary_draft(
        &self,
        reference: SentenceBoundaryReference,
    ) -> Result<SentenceBoundaryView, AppError> {
        let ctx = self.boundary_context(&reference)?;
        let range = ctx
            .choice
            .playback_bounds
            .as_ref()
            .filter(|b| {
                b.matches(
                    &ctx.material.source_hash,
                    &ctx.material.sentences[ctx.index],
                ) && b.playback.end_ms <= ctx.media.contract.source_duration_ms()
            })
            .map_or(ctx.default, |b| b.playback);
        self.boundary_view(&ctx, range)
    }
    pub fn adjust_sentence_boundary(
        &self,
        request: AdjustSentenceBoundaryRequest,
    ) -> Result<SentenceBoundaryView, AppError> {
        let ctx = self.checked_boundary_context(&request.draft)?;
        let range = adjusted(
            TimeRange {
                start_ms: request.draft.start_ms,
                end_ms: request.draft.end_ms,
            },
            request.edge,
            request.direction,
            ctx.media.contract.source_duration_ms(),
        )
        .map_err(invalid)?;
        self.boundary_view(&ctx, range)
    }
    pub fn preview_sentence_boundary(
        &self,
        draft: SentenceBoundaryDraft,
    ) -> Result<SentenceBoundaryPreview, AppError> {
        let ctx = self.checked_boundary_context(&draft)?;
        let range = TimeRange {
            start_ms: draft.start_ms,
            end_ms: draft.end_ms,
        };
        let course = self.course(&draft.material_id)?;
        let view = self
            .playback_reader()
            .open_manual_boundary_audition(&course, ctx.index, range, ctx.media)?;
        Ok(SentenceBoundaryPreview {
            view,
            candidate: BoundaryPreviewRange {
                sentence_index: 0,
                start_ms: range.start_ms,
                end_ms: range.end_ms,
            },
        })
    }
    pub fn save_sentence_boundary(
        &self,
        request: SaveSentenceBoundaryRequest,
    ) -> Result<SavedSentenceBoundary, AppError> {
        crate::workspace::valid_command(&request.request_id, request.now_ms)?;
        let fingerprint = content_hash(
            &serde_json::to_vec(&("save-sentence-playback-bounds-v1", &request))
                .map_err(|e| invalid(e.to_string()))?,
        );
        let bytes = if let IdemBegin::Replayed(bytes) =
            self.stores
                .idempotency
                .begin(&request.request_id, &fingerprint, request.now_ms)?
        {
            bytes
        } else {
            let ctx = self.checked_boundary_context(&request.draft)?;
            let bounds = UserPlaybackBounds {
                source_hash: ctx.material.source_hash.clone(),
                source_text_hash: content_hash(
                    ctx.material.sentences[ctx.index].raw_text.as_bytes(),
                ),
                evidence: TimeRange {
                    start_ms: request.draft.original_start_ms,
                    end_ms: request.draft.original_end_ms,
                },
                playback: TimeRange {
                    start_ms: request.draft.start_ms,
                    end_ms: request.draft.end_ms,
                },
            };
            let mutation = SentencePlaybackBoundsMutation {
                request_id: request.request_id,
                fingerprint,
                material_id: ctx.material.material_id.clone(),
                expected_source_hash: ctx.material.source_hash.clone(),
                expected_sentence: ctx.material.sentences[ctx.index].clone(),
                expected_choice: ctx.choice,
                expected_media: ctx.media,
                bounds,
            };
            let mut saved = None;
            self.playback_reader()
                .commit_manual_boundary(&request.draft.material_id, || {
                    saved = Some(
                        self.stores
                            .materials
                            .commit_sentence_playback_bounds(&mutation)?,
                    );
                    self.course(&request.draft.material_id)
                })?;
            saved.ok_or_else(|| invalid("boundary receipt missing"))?
        };
        let record: SentencePlaybackBoundsReceipt =
            serde_json::from_slice(&bytes).map_err(|e| invalid(e.to_string()))?;
        // Permanent receipt replay must not restore older bounds over a newer save.
        let course = self.course(&request.draft.material_id)?;
        let boundary = self.sentence_boundary_draft(SentenceBoundaryReference {
            material_id: request.draft.material_id.clone(),
            sentence_id: request.draft.sentence_id,
        })?;
        Ok(SavedSentenceBoundary {
            material_id: request.draft.material_id,
            record,
            course,
            boundary,
        })
    }
}
