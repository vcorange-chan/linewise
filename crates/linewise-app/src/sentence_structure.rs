//! Human sentence structure decisions. Source text/evidence stays in the parent revision.
use crate::{App, AppError};
use linewise_core::{
    acoustic_boundary::TimeRange,
    cachekey::content_hash,
    execution::{
        MaterialReviewSnapshot, MediaAssets, SentenceAnalysis, SentenceChoice,
        SentenceStructureMutation,
    },
    ports::{IdemBegin, StorageError},
    segmentation::SplitFidelity,
    sentence_playback_bounds::{BoundaryDirection, UserPlaybackBounds, USER_BOUNDARY_STEP_MS},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StructureAction {
    Split,
    MergeNext,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StructureReference {
    pub material_id: String,
    pub sentence_id: String,
    pub action: StructureAction,
    /// Unicode scalar coordinate in the immutable original sentence, never UTF-16.
    pub split_char: Option<usize>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StructureDraft {
    pub reference: StructureReference,
    pub binding_hash: String,
    pub split_ms: Option<u64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdjustStructureRequest {
    pub draft: StructureDraft,
    pub direction: BoundaryDirection,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewStructureRequest {
    pub draft: StructureDraft,
    pub part: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveStructureRequest {
    pub request_id: String,
    pub draft: StructureDraft,
    /// New translations must be separately matched by the user, never proportionally split.
    pub translations: Vec<String>,
    pub confirmed: bool,
    pub now_ms: i64,
}
#[derive(Debug, Clone, Serialize)]
pub struct StructureView {
    pub draft: StructureDraft,
    pub raw_parts: Vec<String>,
    pub translation_references: Vec<String>,
    pub ranges: Vec<TimeRange>,
    pub can_adjust_earlier: bool,
    pub can_adjust_later: bool,
    pub step_ms: u64,
    pub audio_requires_prepare: bool,
    pub notice: String,
}
struct Context {
    snapshot: MaterialReviewSnapshot,
    media: MediaAssets,
    index: usize,
    parts: Vec<String>,
    range: TimeRange,
    binding: String,
}
fn invalid(message: impl Into<String>) -> AppError {
    AppError::Invalid(message.into())
}
fn conflict() -> AppError {
    AppError::Storage(StorageError::Conflict(
        "sentence structure changed; reload draft".into(),
    ))
}
impl App {
    fn structure_context(&self, reference: &StructureReference) -> Result<Context, AppError> {
        self.stores
            .materials
            .assert_structure_editable(&reference.material_id)?;
        let snapshot = self
            .stores
            .materials
            .review_snapshot(&reference.material_id)?
            .ok_or_else(|| invalid("course not found"))?;
        let index = snapshot
            .material
            .sentence_ids()
            .iter()
            .position(|id| id == &reference.sentence_id)
            .ok_or_else(|| invalid("sentence not in course"))?;
        let media = self
            .media_assets(&reference.material_id)?
            .ok_or_else(|| invalid("media.not_prepared"))?;
        let sentence = &snapshot.material.sentences[index];
        let effective = |i: usize| {
            let s = &snapshot.material.sentences[i];
            snapshot.choices[i]
                .playback_bounds
                .as_ref()
                .filter(|b| b.matches(&snapshot.material.source_hash, s))
                .map_or_else(
                    || {
                        media.acoustic_boundaries.as_ref().map_or(
                            TimeRange {
                                start_ms: s.start_ms,
                                end_ms: s.end_ms,
                            },
                            |b| {
                                b.playback_for(TimeRange {
                                    start_ms: s.start_ms,
                                    end_ms: s.end_ms,
                                })
                            },
                        )
                    },
                    |b| b.playback,
                )
        };
        let mut range = effective(index);
        let parts = match reference.action {
            StructureAction::Split => {
                let coordinate = reference
                    .split_char
                    .ok_or_else(|| invalid("select an original-text split position"))?;
                let byte = sentence
                    .raw_text
                    .char_indices()
                    .nth(coordinate)
                    .map(|(b, _)| b)
                    .ok_or_else(|| invalid("split position must be inside original text"))?;
                if !linewise_core::source_text_batch::safe_text_cut(&sentence.raw_text, byte) {
                    return Err(invalid(
                        "请在完整单词或标点之后选择切分位置，不要拆开单词或可见字符。",
                    ));
                }
                let (left, right) = sentence.raw_text.split_at(byte);
                if left.trim().is_empty() || right.trim().is_empty() {
                    return Err(invalid("split requires two nonempty sentences"));
                }
                vec![left.into(), right.into()]
            }
            StructureAction::MergeNext => {
                if reference.split_char.is_some() {
                    return Err(invalid("merge has no text split position"));
                }
                let next = snapshot
                    .material
                    .sentences
                    .get(index + 1)
                    .ok_or_else(|| invalid("no adjacent next sentence"))?;
                let next_range = effective(index + 1);
                range.start_ms = range.start_ms.min(next_range.start_ms);
                range.end_ms = range.end_ms.max(next_range.end_ms);
                vec![format!("{}{}", sentence.raw_text, next.raw_text)]
            }
        };
        linewise_core::sentence_playback_bounds::validate_range(
            range,
            media.contract.source_duration_ms(),
        )
        .map_err(invalid)?;
        if reference.action == StructureAction::Split && range.end_ms - range.start_ms < 2 {
            return Err(invalid("sentence too short to split"));
        }
        let binding = content_hash(
            &serde_json::to_vec(&("manual-sentence-structure-v1", reference, &snapshot, &media))
                .map_err(|e| invalid(e.to_string()))?,
        );
        Ok(Context {
            snapshot,
            media,
            index,
            parts,
            range,
            binding,
        })
    }
    fn checked_structure(&self, draft: &StructureDraft) -> Result<Context, AppError> {
        let ctx = self.structure_context(&draft.reference)?;
        if ctx.binding != draft.binding_hash {
            return Err(conflict());
        }
        match (draft.reference.action, draft.split_ms) {
            (StructureAction::Split, Some(t)) if ctx.range.start_ms < t && t < ctx.range.end_ms => {}
            (StructureAction::MergeNext, None) => (),
            _ => return Err(invalid("invalid sound split position")),
        }
        Ok(ctx)
    }
    fn structure_view(&self, ctx: &Context, draft: StructureDraft) -> StructureView {
        let ranges = if let Some(t) = draft.split_ms {
            vec![
                TimeRange {
                    start_ms: ctx.range.start_ms,
                    end_ms: t,
                },
                TimeRange {
                    start_ms: t,
                    end_ms: ctx.range.end_ms,
                },
            ]
        } else {
            vec![ctx.range]
        };
        let count = if draft.reference.action == StructureAction::Split {
            1
        } else {
            2
        };
        let audio_requires_prepare = !ctx.media.contract.mute_spans.spans.is_empty()
            && (ctx.index..ctx.index + count).any(|i| {
                ctx.snapshot.analyses[i]
                    .as_ref()
                    .and_then(|a| a.script.as_ref())
                    .is_some_and(|s| {
                        s.ops
                            .iter()
                            .any(|op| op.op == linewise_core::edit_script::EditOpKind::Delete)
                    })
            });
        StructureView {
            can_adjust_earlier:draft.split_ms.is_some_and(|t| t.saturating_sub(USER_BOUNDARY_STEP_MS)>ctx.range.start_ms),
            can_adjust_later:draft.split_ms.is_some_and(|t|t.checked_add(USER_BOUNDARY_STEP_MS).is_some_and(|v|v<ctx.range.end_ms)),
            translation_references:ctx.snapshot.analyses[ctx.index..ctx.index+count].iter().filter_map(|a|a.as_ref().map(|a|a.translation.clone())).filter(|t|!t.trim().is_empty()).collect(),
            audio_requires_prepare,
            draft,raw_parts:ctx.parts.clone(),ranges,step_ms:USER_BOUNDARY_STEP_MS,
            notice:format!("保存为当前课程的新修订；原稿和旧练习留在历史，未变句保留复习状态。声音切点尚未自动对齐，由你试听确认，不会变成ASR/CTC证据。旧译文仅供参考，请分别填写匹配译文，或暂时留空。{}",if audio_requires_prepare {"此课已有静音加工，保存后请使用现有「重新准备音频」入口更新音轨再播放；分合句不会自动调用模型。"} else {""}),
        }
    }
    pub fn sentence_structure_draft(
        &self,
        reference: StructureReference,
    ) -> Result<StructureView, AppError> {
        let ctx = self.structure_context(&reference)?;
        let draft = StructureDraft {
            split_ms: (reference.action == StructureAction::Split)
                .then_some(ctx.range.start_ms + (ctx.range.end_ms - ctx.range.start_ms) / 2),
            reference,
            binding_hash: ctx.binding.clone(),
        };
        Ok(self.structure_view(&ctx, draft))
    }
    pub fn adjust_sentence_structure(
        &self,
        request: AdjustStructureRequest,
    ) -> Result<StructureView, AppError> {
        let ctx = self.checked_structure(&request.draft)?;
        let t = request
            .draft
            .split_ms
            .ok_or_else(|| invalid("merge has no split point"))?;
        let next = match request.direction {
            BoundaryDirection::Earlier => t.checked_sub(USER_BOUNDARY_STEP_MS),
            BoundaryDirection::Later => t.checked_add(USER_BOUNDARY_STEP_MS),
        }
        .ok_or_else(|| invalid("split adjustment out of range"))?;
        if next <= ctx.range.start_ms || next >= ctx.range.end_ms {
            return Err(invalid("split adjustment out of range"));
        }
        let mut draft = request.draft;
        draft.split_ms = Some(next);
        Ok(self.structure_view(&ctx, draft))
    }
    pub fn preview_sentence_structure(
        &self,
        request: PreviewStructureRequest,
    ) -> Result<crate::manual_playback_bounds::SentenceBoundaryPreview, AppError> {
        let ctx = self.checked_structure(&request.draft)?;
        let view = self.structure_view(&ctx, request.draft);
        let range = *view
            .ranges
            .get(request.part)
            .ok_or_else(|| invalid("preview part out of range"))?;
        let course = self.course(&ctx.snapshot.material.material_id)?;
        let playback = self
            .playback_reader()
            .open_manual_boundary_audition(&course, ctx.index, range, ctx.media)?;
        Ok(crate::manual_playback_bounds::SentenceBoundaryPreview {
            view: playback,
            candidate: crate::manual_playback_bounds::BoundaryPreviewRange {
                sentence_index: 0,
                start_ms: range.start_ms,
                end_ms: range.end_ms,
            },
        })
    }
    pub fn save_sentence_structure(
        &self,
        request: SaveStructureRequest,
    ) -> Result<crate::workspace::CourseView, AppError> {
        crate::workspace::valid_command(&request.request_id, request.now_ms)?;
        let fingerprint = content_hash(
            &serde_json::to_vec(&("save-sentence-structure-v1", &request))
                .map_err(|e| invalid(e.to_string()))?,
        );
        if let IdemBegin::Replayed(bytes) =
            self.stores
                .idempotency
                .begin(&request.request_id, &fingerprint, request.now_ms)?
        {
            let saved: crate::workspace::CourseView =
                serde_json::from_slice(&bytes).map_err(|e| invalid(e.to_string()))?;
            let current = self
                .stores
                .materials
                .current_structure_revision(&saved.material_id)?;
            return self.course(&current);
        }
        if !request.confirmed {
            return Err(invalid(
                "confirm the text and listening ranges before saving",
            ));
        }
        let ctx = self.checked_structure(&request.draft)?;
        let view = self.structure_view(&ctx, request.draft.clone());
        if request.translations.len() != ctx.parts.len() {
            return Err(invalid(
                "provide one independently matched translation per new sentence",
            ));
        }
        let mut revised = ctx.snapshot.clone();
        revised.material.material_id = content_hash(
            format!(
                "manual-structure-revision-v1:{}:{}",
                ctx.snapshot.material.material_id, fingerprint
            )
            .as_bytes(),
        );
        let removed = if request.draft.reference.action == StructureAction::Split {
            1
        } else {
            2
        };
        let original = &ctx.snapshot.material.sentences[ctx.index];
        let mut replacements = Vec::new();
        for text in &ctx.parts {
            let mut s = original.clone();
            s.raw_text = text.clone();
            s.words.clear();
            s.fidelity = SplitFidelity::Degraded;
            if removed == 2 {
                let next = &ctx.snapshot.material.sentences[ctx.index + 1];
                s.last_cue_index = next.last_cue_index;
                s.start_ms = s.start_ms.min(next.start_ms);
                s.end_ms = s.end_ms.max(next.end_ms);
            }
            replacements.push(s);
        }
        revised
            .material
            .sentences
            .splice(ctx.index..ctx.index + removed, replacements);
        for (i, s) in revised.material.sentences.iter_mut().enumerate() {
            s.id = i as u64;
        }
        let refs = view.translation_references.join("\n");
        let language = ctx.snapshot.analyses[ctx.index]
            .as_ref()
            .map_or("zh", |a| a.target_language.as_str());
        let new_analyses=ctx.parts.iter().zip(&request.translations).map(|(raw,text)|Some(SentenceAnalysis {
            word_timing_policy: None,
            sentence_id:String::new(),script:None,target_language:language.into(),translation:text.clone(),translation_source_hash:(!text.trim().is_empty()).then(||content_hash(raw.as_bytes())),
            fallback_reason:Some(if refs.is_empty() {"人工分合句；声音范围为用户试听确认，词时间证据未新增。".into()} else {format!("人工分合句；声音范围为用户试听确认，词时间证据未新增。\n旧译文参考：{refs}")}),
        })).collect::<Vec<_>>();
        revised
            .analyses
            .splice(ctx.index..ctx.index + removed, new_analyses);
        revised.choices.splice(
            ctx.index..ctx.index + removed,
            (0..ctx.parts.len()).map(|_| SentenceChoice::default()),
        );
        let new_ids = revised.material.sentence_ids();
        for (i, id) in new_ids.iter().enumerate() {
            revised.choices[i].sentence_id = id.clone();
            if let Some(a) = revised.analyses[i].as_mut() {
                a.sentence_id = id.clone();
            }
        }
        for (offset, range) in view.ranges.iter().enumerate() {
            let i = ctx.index + offset;
            let s = &revised.material.sentences[i];
            revised.choices[i].playback_bounds = Some(UserPlaybackBounds {
                source_hash: revised.material.source_hash.clone(),
                source_text_hash: content_hash(s.raw_text.as_bytes()),
                evidence: TimeRange {
                    start_ms: s.start_ms,
                    end_ms: s.end_ms,
                },
                playback: *range,
            });
        }
        let mut unchanged = Vec::new();
        for old in 0..ctx.snapshot.material.sentences.len() {
            if old < ctx.index {
                unchanged.push((old, old));
            } else if old >= ctx.index + removed {
                unchanged.push((old, old - removed + ctx.parts.len()));
            }
        }
        let bytes = serde_json::to_vec(&crate::workspace::course_from_snapshot(&revised)?)
            .map_err(|e| invalid(e.to_string()))?;
        let result =
            self.stores
                .materials
                .commit_sentence_structure(&SentenceStructureMutation {
                    request_id: request.request_id,
                    fingerprint,
                    expected: ctx.snapshot,
                    revised,
                    expected_media: ctx.media,
                    unchanged,
                    result: bytes,
                    now_ms: request.now_ms,
                })?;
        self.invalidate_playback(&request.draft.reference.material_id)?;
        self.named_course(serde_json::from_slice(&result).map_err(|e| invalid(e.to_string()))?)
    }
}
