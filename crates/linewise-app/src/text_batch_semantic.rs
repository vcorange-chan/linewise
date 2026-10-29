//! V5: semantic raw text first; acoustic evidence is resolved afterwards.
use super::*;
use crate::contract::Event;
use crate::text_import::{
    LocalAlignmentRequest, SemanticAlignmentWindow, SemanticAlignmentWindowResponse,
    TextAlignmentStatus,
};
use linewise_core::{source_text_batch as source, SplitFidelity, SubtitleCue};
use linewise_providers::transport::RawProvider;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone)]
pub struct SemanticAudioAlignment {
    pub provider: Arc<dyn RawProvider>,
    pub acoustic_refinement: bool,
    pub audio_path: String,
    pub audio_hash: String,
    pub sample_rate_hz: u32,
    pub source_frames: u64,
    pub fallback_recipe:
        Option<linewise_core::semantic_audio_identity::SemanticAlignmentFallbackRecipe>,
}
struct AudioStageProgress {
    sink: Option<Arc<dyn linewise_core::course_batches::StageProgressSink>>,
    cancel: crate::cancellation::CancellationToken,
    stage: CourseBatchStage,
    completed: u64,
    failed: bool,
    finished: bool,
}
impl AudioStageProgress {
    fn start(app: &App, stage: CourseBatchStage) -> Self {
        let value = Self {
            sink: app.processing_progress_sink(),
            cancel: app.cancellation_token(),
            stage,
            completed: 0,
            failed: false,
            finished: false,
        };
        value.report(StageActivity::Running, None);
        value
    }
    fn report(&self, status: StageActivity, total: Option<u64>) {
        if let Some(sink) = &self.sink {
            sink.report(MeasuredStageProgress {
                stage: self.stage,
                status,
                basis: ProgressBasis::ReceivedInput,
                unit: ProgressUnit::Items,
                completed: self.completed,
                total,
                batch: sink.current_batch(self.stage),
            });
        }
    }
    fn finish(mut self) {
        let status = if self.failed {
            StageActivity::Failed
        } else {
            StageActivity::Completed
        };
        self.report(status, (!self.failed).then_some(self.completed));
        self.finished = true;
    }
}
impl Drop for AudioStageProgress {
    fn drop(&mut self) {
        if !self.finished {
            self.report(
                if self.cancel.is_cancelled() {
                    StageActivity::Stopped
                } else {
                    StageActivity::Failed
                },
                None,
            );
        }
    }
}

#[path = "text_batch_boundary_search.rs"]
mod boundary_search;
use boundary_search::BoundarySearch;
#[path = "text_batch_word_timing.rs"]
mod word_timing;

type SourcePlanReply = (
    source::SourceTextBatchResponse,
    Vec<source::SourceSentenceSpan>,
);
type SourceReviewDecision = Option<Result<SourcePlanReply, String>>;

struct LocalFragment {
    row: usize,
    canonical_span: Range<usize>,
    text: String,
}
struct BoundaryNeighborhood {
    scope: SemanticAlignmentWindow,
    fragments: Vec<LocalFragment>,
}
#[derive(Clone)]
struct Row {
    origin: FinalTextOrigin,
    span: source::SourceSentenceSpan,
    script: Option<EditScript>,
    translation: Option<String>,
    auxiliary_issue: AuxiliaryIssue,
    failure: Option<String>,
    start: Option<u64>,
    end: Option<u64>,
    words: Vec<linewise_core::WordSpan>,
    // Explicit source-byte membership for a partial measured word list. None
    // retains the historical complete-list matching behavior.
    word_sources: Option<Vec<Range<usize>>>,
    coarse: bool,
    join_previous: bool,
    review_notice: Option<String>,
}
// Optional local enhancement must prove that execution never started. Keep
// this exact marker list separate from cloud/text cleanup's broader policy.
fn optional_local_audio_failure(error: AppError) -> Result<String, AppError> {
    use linewise_providers::{NotSentCause, ProviderError};
    let provider = match &error {
        AppError::Provider(provider) => Some(provider),
        AppError::ProviderDetailed(failure) => Some(&failure.error),
        _ => None,
    };
    if let Some(ProviderError::NotSent {
        cause: NotSentCause::InvalidInput { detail },
    }) = provider
    {
        if matches!(
            detail.as_str(),
            "silero_invalid_source_anchors"
                | "silero_requires_word_anchors"
                | "requires_word_anchors"
                | "silero_not_configured"
                | "silero_model_unavailable"
                | "silero_runtime_unavailable"
                | "alignment_model_unavailable"
                | "alignment_runtime_unavailable"
                | "alignment_evaluation_unavailable"
        ) {
            // Never copy arbitrary provider details (paths or credentials).
            return Ok(format!("not_sent.invalid_input：{detail}"));
        }
    }
    Err(error)
}
fn optional_acoustic_reason(reason: &str) -> bool {
    matches!(
        reason,
        "silero_onnx_runtime_failed"
            | "silero_runtime_io_mismatch"
            | "silero_probability_invalid"
            | "silero_state_invalid"
            | "silero_audio_duration_unsupported"
            | "silero_requires_word_anchors"
    )
}
fn acoustic_notice(row: &mut Row, reason: &str) {
    let message = format!("声音边界修整未完成，保留原始声音范围；{reason}");
    row.review_notice = Some(
        row.review_notice
            .take()
            .map_or_else(|| message.clone(), |old| format!("{old}\n{message}")),
    );
}
// Preserve the original order and actual clocks; discard only unusable items.
fn reliable_anchor_indices(cue: &SubtitleCue) -> Vec<usize> {
    let mut previous = cue.start_ms;
    cue.words
        .iter()
        .enumerate()
        .filter_map(|(index, word)| {
            if word.start_ms < previous
                || word.start_ms >= word.end_ms
                || word.end_ms > cue.end_ms
                || word.text.trim().is_empty()
                || word
                    .confidence
                    .is_some_and(|p| !p.is_finite() || !(0.0..=1.0).contains(&p))
            {
                return None;
            }
            previous = word.end_ms;
            Some(index)
        })
        .collect()
}
fn retain_reliable_row_anchors(row: &mut Row) -> Result<(), AppError> {
    let Some((start_ms, end_ms)) = row.start.zip(row.end) else {
        return Ok(());
    };
    if row
        .word_sources
        .as_ref()
        .is_some_and(|spans| spans.len() != row.words.len())
    {
        return Err(AppError::Invalid(
            "semantic word source mapping changed".into(),
        ));
    }
    let cue = SubtitleCue {
        id: 0,
        start_ms,
        end_ms,
        end_estimated: false,
        text: row.span.source_text.clone(),
        words: row.words.clone(),
    };
    let kept = reliable_anchor_indices(&cue);
    if kept.len() == row.words.len() {
        return Ok(());
    }
    let mappings = row.word_sources.as_ref().map_or_else(
        || linewise_core::timing::source_word_anchors(&cue.text, &cue.words),
        |spans| spans.iter().cloned().enumerate().collect(),
    );
    let mut words = Vec::new();
    let mut spans = Vec::new();
    for (index, span) in mappings {
        if kept.binary_search(&index).is_ok() {
            words.push(cue.words[index].clone());
            spans.push(span);
        }
    }
    row.words = words;
    row.word_sources = Some(spans);
    if row.words.is_empty() {
        row.coarse = true;
    }
    acoustic_notice(row, "silero_invalid_word_anchor");
    Ok(())
}
fn text_end(text: &str, start: usize, maximum: usize) -> usize {
    let limit = text[start..]
        .char_indices()
        .nth(maximum)
        .map_or(text.len(), |(n, _)| start + n);
    text[start..]
        .split_word_bound_indices()
        .map(|(n, s)| start + n + s.len())
        .take_while(|end| *end <= limit)
        .last()
        .unwrap_or(start)
}
fn raw_cues(plan: &source::SourceTextPlan, range: &Range<usize>) -> Option<Range<usize>> {
    let mut indices = plan
        .fragments
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            let start = r.start.max(range.start);
            let end = r.end.min(range.end);
            // Raw ownership includes neighboring whitespace for lossless replay.
            // Only non-whitespace source content can make a cue acoustically shared.
            start < end
                && plan
                    .raw_text
                    .get(start..end)
                    .is_some_and(|text| text.chars().any(|ch| !ch.is_whitespace()))
        })
        .map(|(i, _)| i);
    let first = indices.next()?;
    Some(first..indices.next_back().unwrap_or(first) + 1)
}
fn project_row(
    plan: &source::SourceTextPlan,
    raw: &Subtitle,
    row: &mut Row,
) -> Result<(), AppError> {
    let indices = raw_cues(plan, &row.span.raw_span)
        .ok_or_else(|| AppError::Invalid("semantic source has no ASR membership".into()))?;
    let first = &raw.cues[indices.start];
    let last = &raw.cues[indices.end - 1];
    let first_range = &plan.fragments[indices.start];
    let last_range = &plan.fragments[indices.end - 1];
    let start = row
        .span
        .raw_span
        .start
        .saturating_sub(first_range.start)
        .min(first.text.len());
    let end = row
        .span
        .raw_span
        .end
        .saturating_sub(last_range.start)
        .min(last.text.len());
    row.start = if first.text[..start].trim().is_empty() {
        Some(first.start_ms)
    } else {
        crate::offline_audio::timed_part(first, start..first.text.len())
            .ok()
            .map(|p| p.start_ms)
    };
    row.end = if last.text[end..].trim().is_empty() && !last.end_estimated {
        Some(last.end_ms)
    } else {
        crate::offline_audio::timed_part(last, 0..end)
            .ok()
            .map(|p| p.end_ms)
    };
    let mut words = Vec::new();
    let mut reliable = true;
    for i in indices {
        let r = &plan.fragments[i];
        let cue = &raw.cues[i];
        let lo = row.span.raw_span.start.max(r.start) - r.start;
        let hi = row.span.raw_span.end.min(r.end) - r.start;
        match crate::offline_audio::timed_part(cue, lo..hi) {
            Ok(part) if !part.words.is_empty() => words.extend(part.words),
            _ => reliable = false,
        }
    }
    row.words = if reliable { words } else { vec![] };
    Ok(())
}
fn source_row(
    plan: &source::SourceTextPlan,
    range: Range<usize>,
    raw_start: usize,
    failure: Option<String>,
) -> Result<Row, AppError> {
    let projected = plan
        .raw_span_for(range.clone())
        .map_err(AppError::Invalid)?;
    let raw_end = if range.end == plan.source_text.len() {
        plan.raw_text.len()
    } else {
        projected.end
    };
    Ok(Row {
        origin: FinalTextOrigin::Primary,
        span: source::SourceSentenceSpan {
            source_text: plan.source_text[range.clone()].to_owned(),
            raw_text: plan.raw_text[raw_start..raw_end].to_owned(),
            canonical_span: range,
            raw_span: raw_start..raw_end,
        },
        script: None,
        translation: None,
        auxiliary_issue: AuxiliaryIssue::default(),
        failure,
        start: None,
        end: None,
        words: vec![],
        word_sources: None,
        coarse: false,
        join_previous: false,
        review_notice: None,
    })
}

/// Primary ownership is frozen before independent verification starts. This
/// value contains no borrowed prefix and can be prepared one batch ahead.
pub struct SemanticPrimaryTranscript {
    prefix_binding: (String, String, String),
    execution_fence: Option<(String, u64, linewise_core::processing_queue::WorkerLease)>,
    batch_binding: Option<linewise_core::course_batches::BatchPosition>,
    raw: Subtitle,
    retained_raw: Subtitle,
    plan: source::SourceTextPlan,
    rows: Vec<Row>,
    chunks: Vec<ReferencedPrimaryChunk>,
    degraded_ranges: Vec<Range<u64>>,
    spec: CoursePreparationSpec,
    alignment: Option<SemanticAudioAlignment>,
    coarse_tail: bool,
    budget_recipe: Option<source::SourceTextBudgetRecipe>,
}
impl SemanticPrimaryTranscript {
    pub fn consumed_raw_cues(&self) -> usize {
        self.raw.cues.len()
    }
    pub fn retained_raw(&self) -> &Subtitle {
        &self.retained_raw
    }
}
fn preserve_primary_for_review_gaps(
    primary: &[Row],
    reviewed: Vec<Row>,
    fallback: &[Range<usize>],
) -> Vec<Row> {
    if fallback.is_empty() {
        return reviewed;
    }
    let intersects = |a: &Range<usize>, b: &Range<usize>| a.start < b.end && b.start < a.end;
    let mut protected = primary
        .iter()
        .map(|row| {
            // A failed primary's raw-only fallback is not a validated semantic
            // sentence. Do not let it swallow independently proved review
            // sentences merely because one local review component was rejected.
            !(row.coarse && row.failure.is_some() && row.script.is_none() && row.translation.is_none())
                && fallback.iter().any(|range| intersects(&row.span.canonical_span, range))
        })
        .collect::<Vec<_>>();
    // If a review group crosses a retained primary sentence, retain every
    // primary sentence touched by that group. Never publish half a translation
    // or let a valid neighboring group overlap the retained source.
    loop {
        let before = protected.clone();
        for candidate in &reviewed {
            if primary.iter().enumerate().any(|(index, row)| {
                protected[index]
                    && intersects(&row.span.canonical_span, &candidate.span.canonical_span)
            }) {
                for (index, row) in primary.iter().enumerate() {
                    if intersects(&row.span.canonical_span, &candidate.span.canonical_span) {
                        protected[index] = true;
                    }
                }
            }
        }
        if protected == before {
            break;
        }
    }
    let retain = |row: &Row| {
        let mut row = row.clone();
        let reason = "该源范围的核对候选不可采用，保留主处理的完整句、正文及对应译文";
        row.review_notice = Some(
            row.review_notice
                .take()
                .map_or_else(|| reason.into(), |old| format!("{old}\n{reason}")),
        );
        row
    };
    let mut result = reviewed
        .into_iter()
        .filter(|candidate| {
            !primary.iter().enumerate().any(|(index, row)| {
                protected[index]
                    && intersects(&row.span.canonical_span, &candidate.span.canonical_span)
            })
        })
        .collect::<Vec<_>>();
    result.extend(
        primary
            .iter()
            .enumerate()
            .filter(|(index, _)| protected[*index])
            .map(|(_, row)| retain(row)),
    );
    result.sort_by_key(|row| row.span.canonical_span.start);
    let expected = primary
        .iter()
        .map(|row| row.span.raw_text.as_str())
        .collect::<String>();
    let actual = result
        .iter()
        .map(|row| row.span.raw_text.as_str())
        .collect::<String>();
    if actual != expected {
        // Optional review never turns a source-coverage mismatch into a lesson
        // failure or a duplicate/gap. The known primary remains usable.
        return primary.iter().map(retain).collect();
    }
    result
}

struct ReferencedPrimaryChunk {
    offset: usize,
    request: linewise_core::processed_text_batch::ReferencedTextBatchRequest,
    response: linewise_core::processed_text_batch::ReferencedTextBatchResponse,
}
#[cfg(test)]
mod endpoint_review_recovery_tests {
    use super::*;
    #[test]
    fn failed_whole_primary_does_not_swallow_valid_review_sentences_around_a_local_gap() {
        let plan=source::SourceTextPlan::from_fragments(&["Alpha. ".into(),"Beta. ".into(),"Gamma.".into()]);
        let mut failed=source_row(&plan,0..19,0,Some("response schema rejected".into())).unwrap();
        failed.coarse=true;
        let mut rows=Vec::new();let mut raw_start=0;
        for (index,range) in [0..6,7..12,13..19].into_iter().enumerate() {
            let mut row=source_row(&plan,range,raw_start,None).unwrap();
            raw_start=row.span.raw_span.end;
            row.origin=FinalTextOrigin::Review;
            if index!=1 {row.translation=Some(format!("review-{index}"));} else {row.coarse=true;}
            rows.push(row);
        }
        let result=preserve_primary_for_review_gaps(&[failed],rows,std::slice::from_ref(&(7..12)));
        assert_eq!(result.len(),3);
        assert_eq!(result.iter().map(|r|r.span.raw_text.as_str()).collect::<String>(),plan.raw_text);
        assert_eq!(result[0].translation.as_deref(),Some("review-0"));
        assert!(result[1].translation.is_none());
        assert_eq!(result[2].translation.as_deref(),Some("review-2"));
    }
    #[test]
    fn review_crossing_bad_component_retains_whole_primary_sentences_without_duplicates() {
        let plan = source::SourceTextPlan::from_fragments(&[
            "Alpha. ".into(),
            "Beta. ".into(),
            "Gamma.".into(),
        ]);
        let mut first = source_row(&plan, 0..6, 0, None).unwrap();
        first.translation = Some("primary-alpha".into());
        let mut second = source_row(&plan, 7..12, first.span.raw_span.end, None).unwrap();
        second.translation = Some("primary-beta".into());
        let mut third = source_row(&plan, 13..19, second.span.raw_span.end, None).unwrap();
        third.translation = Some("primary-gamma".into());
        let primary = vec![first, second, third];
        let mut merged = source_row(&plan, 0..12, 0, None).unwrap();
        merged.origin = FinalTextOrigin::Review;
        merged.translation = Some("review-alpha-beta".into());
        let mut reviewed_last = source_row(&plan, 13..19, merged.span.raw_span.end, None).unwrap();
        reviewed_last.origin = FinalTextOrigin::Review;
        reviewed_last.translation = Some("review-gamma".into());
        let result = preserve_primary_for_review_gaps(
            &primary,
            vec![merged, reviewed_last],
            std::slice::from_ref(&(7..12)),
        );
        assert_eq!(result.len(), 3);
        assert_eq!(
            result
                .iter()
                .map(|r| r.span.raw_text.as_str())
                .collect::<String>(),
            plan.raw_text
        );
        assert_eq!(
            result
                .iter()
                .map(|r| r.translation.as_deref().unwrap())
                .collect::<Vec<_>>(),
            ["primary-alpha", "primary-beta", "review-gamma"]
        );
        assert_eq!(result[2].origin, FinalTextOrigin::Review);
    }
}
impl App {
    pub async fn prepare_semantic_primary(
        &mut self,
        input: TranscriptBatchInput<'_>,
        has_more_source: bool,
        alignment: Option<SemanticAudioAlignment>,
        budget_recipe: Option<source::SourceTextBudgetRecipe>,
    ) -> Result<SemanticPrimaryTranscript, AppError> {
        self.prepare_semantic_primary_with_tail_recipe(
            input,
            has_more_source,
            alignment,
            budget_recipe,
            None,
        )
        .await
    }
    pub async fn prepare_semantic_primary_with_tail_recipe(
        &mut self,
        input: TranscriptBatchInput<'_>,
        has_more_source: bool,
        alignment: Option<SemanticAudioAlignment>,
        budget_recipe: Option<source::SourceTextBudgetRecipe>,
        tail_recipe: Option<linewise_core::semantic_audio_identity::SemanticTailRecipe>,
    ) -> Result<SemanticPrimaryTranscript, AppError> {
        use linewise_core::processed_text_batch as referenced;
        require_recipe(input.spec)?;
        if !referenced_recipe(input.spec.text_batch_recipe) {
            return Err(AppError::Invalid(
                "referenced primary requires frozen V6 recipe".into(),
            ));
        }
        self.check_cancelled()?;
        let execution_fence = self.active_processing_job()?.and_then(|job| {
            job.worker
                .map(|worker| (job.command.request_id, job.generation, worker))
        });
        let batch_binding = self
            .processing_progress_sink()
            .and_then(|sink| sink.current_batch(CourseBatchStage::Text));
        self.text_batch_capability(!input.spec.target_language.is_empty())
            .filter(|cap| cap.joint)
            .ok_or_else(|| AppError::Invalid("V6 requires frozen joint text processing".into()))?;
        linewise_core::validate_subtitle(&input.raw)
            .map_err(|_| AppError::Invalid("referenced ASR source timeline invalid".into()))?;
        let mut raw = input.raw;
        for (index, cue) in raw.cues.iter_mut().enumerate() {
            cue.id = index as u64;
        }
        let plan = source::SourceTextPlan::from_fragments(
            &raw.cues
                .iter()
                .map(|cue| cue.text.clone())
                .collect::<Vec<_>>(),
        );
        if plan.source_text.is_empty() {
            return Err(AppError::Invalid("referenced ASR source empty".into()));
        }
        let parent = content_hash(
            &serde_json::to_vec(&(&input.prefix.processing_fingerprint, input.spec, &raw))
                .map_err(|_| AppError::Invalid("referenced source identity failed".into()))?,
        );
        let mut rows = Vec::<Row>::new();
        let mut chunks = Vec::new();
        let mut pending_suffix = false;
        let mut start = 0;
        let mut raw_start = 0;
        let maximum = source::source_text_budget_limits(budget_recipe).max_source_characters;
        while start < plan.source_text.len() {
            self.check_cancelled()?;
            while plan.source_text[start..].starts_with(char::is_whitespace) {
                start += plan.source_text[start..]
                    .chars()
                    .next()
                    .expect("remaining char")
                    .len_utf8();
            }
            if start == plan.source_text.len() {
                break;
            }
            let mut end = text_end(&plan.source_text, start, maximum);
            if end <= start {
                let mut row = source_row(
                    &plan,
                    start..plan.source_text.len(),
                    raw_start,
                    Some("来源单元超过请求预算，保留原文粗范围".into()),
                )?;
                row.coarse = true;
                rows.push(row);
                break;
            }
            end = start + plan.source_text[start..end].trim_end().len();
            let view = referenced::ReferencedTextPlan::from_source_plan(
                &source::SourceTextPlan::from_text(&plan.source_text[start..end]),
            );
            let mut before = rows
                .iter()
                .rev()
                .take(2)
                .map(|row| row.span.source_text.clone())
                .collect::<Vec<_>>();
            before.reverse();
            while before
                .iter()
                .map(|text| text.chars().count())
                .sum::<usize>()
                > source::MAX_CONTEXT_CHARACTERS
            {
                before.remove(0);
            }
            let complete = end == plan.source_text.len() && !has_more_source;
            // Equal text at two different positions is still different source
            // ownership. Bind the local unit IDs to the original window offset.
            let window_parent = content_hash(
                &serde_json::to_vec(&(parent.as_str(), start, end))
                    .map_err(|_| AppError::Invalid("referenced window identity failed".into()))?,
            );
            let request = referenced::ReferencedTextBatchRequest {
                operation: TextBatchOperation::ProcessReferencedTextBatchV1,
                recipe: input
                    .spec
                    .text_batch_recipe
                    .expect("referenced recipe checked"),
                schema_version: if matches!(input.spec.text_batch_recipe,
                    Some(BatchTextRecipe::EndpointProcessedTextV7 | BatchTextRecipe::EndpointProcessedTextV8))
                {
                    2
                } else {
                    1
                },
                language: raw.lang.clone(),
                target_language: input.spec.target_language.clone(),
                window: source::SourceTextWindow {
                    budget_recipe,
                    parent_request_hash: window_parent.clone(),
                    source_complete: complete,
                },
                context_before: before,
                context_after: vec![],
                source_binding: view.source_binding(&window_parent),
                source_units: view.units.clone(),
            };
            let logical = value(&request)?;
            let bytes = serde_json::to_vec(&logical)
                .map_err(|_| AppError::Invalid("referenced request serialization failed".into()))?;
            let reply = match request.validate(bytes.len()) {
                Ok(()) if request.recipe == BatchTextRecipe::EndpointProcessedTextV8 => self
                    .recorded::<serde_json::Value>(logical)
                    .await
                    .and_then(|wire| {
                        let normalized = referenced::decode_endpoint_text_response_local_recovery(
                            &view, wire, complete, &request.target_language,
                            &request.source_binding, &request.language,
                        ).map_err(AppError::ResponseFormat)?;
                        Ok((normalized.response, normalized.validation.validated,
                            normalized.validation.recovery, normalized.fallback_ranges))
                    }),
                Ok(()) if request.recipe == BatchTextRecipe::EndpointProcessedTextV7 => self
                    .recorded::<serde_json::Value>(logical)
                    .await
                    .and_then(|wire| {
                        let response = referenced::decode_endpoint_text_response(
                            &view, wire, complete, &request.source_binding,
                        ).map_err(AppError::ResponseFormat)?;
                        let normalized = referenced::validate_referenced_text_local_recovery(
                            &view, &response, complete, &request.target_language,
                            &request.source_binding, &request.language,
                        ).map_err(AppError::ResponseFormat)?;
                        Ok((normalized.response, normalized.validation.validated,
                            normalized.validation.recovery, normalized.fallback_ranges))
                    }),
                Ok(()) => self
                    .recorded::<referenced::ReferencedTextBatchResponse>(logical)
                    .await
                    .and_then(|response| {
                        let validation = if tail_recipe == Some(linewise_core::semantic_audio_identity::SemanticTailRecipe::HoldUnclaimedSuffixV2) {
                            referenced::validate_referenced_text_prefix(
                                &view,&response,complete,&request.target_language,&request.source_binding,&request.language,
                            )
                        } else {
                            referenced::validate_referenced_text_response(
                                &view,&response,complete,&request.target_language,&request.source_binding,&request.language,
                            ).map(|validated| referenced::PrefixTailValidation { validated,recovery:None })
                        };
                        validation.map(|validation| (response,validation.validated,validation.recovery,vec![]))
                        .map_err(AppError::ResponseFormat)
                    }),
                Err(reason) => Err(AppError::ResponseFormat(reason)),
            };
            self.check_cancelled()?;
            let (response, validated, recovery, failure, fallback_ranges) = match reply {
                Ok((response, validated, recovery, fallback_ranges)) => {
                    (response, validated, recovery, None, fallback_ranges)
                }
                Err(error) => {
                    let reason = optional(error)?;
                    let response = referenced::ReferencedTextBatchResponse {
                        schema_version: 1,
                        source_binding: request.source_binding.clone(),
                        sentences: vec![referenced::ProcessedTextSentence {
                            source_range: referenced::SourceUnitRange {
                                start: 0,
                                end: view.units.len(),
                            },
                            processed_text: view.source.source_text.clone(),
                            deleted_ranges: vec![],
                            translation: None,
                            enhancement_errors: vec![],
                        }],
                        pending_tail: None,
                    };
                    let validated = referenced::validate_referenced_text_response(
                        &view,
                        &response,
                        complete,
                        "",
                        &request.source_binding,
                        &request.language,
                    )
                    .map_err(AppError::Invalid)?;
                    (response, validated, None, Some(reason), vec![])
                }
            };
            if let Some(coverage) = &recovery {
                let request_fingerprint = content_hash(&bytes);
                // One small per-window observation, not a sentence warning or a
                // rewritten success response; reopening recomputes from raw.
                if !self.events_since(0).iter().any(|event| {
                    matches!(&event.event,
                    Event::TextTailDeferred { request_fingerprint: prior, coverage: old }
                    if prior == &request_fingerprint && old == coverage)
                }) {
                    self.emit(Event::TextTailDeferred {
                        request_fingerprint,
                        coverage: coverage.clone(),
                    })?;
                }
            }
            for adopted in validated.sentences {
                let mut row = source_row(
                    &plan,
                    start + adopted.span.canonical_span.start
                        ..start + adopted.span.canonical_span.end,
                    raw_start,
                    failure.clone(),
                )?;
                row.script = adopted.script;
                row.translation = adopted.translation;
                if !adopted.diagnostics.is_empty() {
                    row.review_notice = Some(adopted.diagnostics.join("\n"));
                }
                row.coarse = failure.is_some()
                    || fallback_ranges.iter().any(|range| {
                        view.span(*range).is_ok_and(|fallback| {
                            fallback.canonical_span.start < adopted.span.canonical_span.end
                                && adopted.span.canonical_span.start < fallback.canonical_span.end
                        })
                    });
                raw_start = row.span.raw_span.end;
                rows.push(row);
            }
            if let Some(coverage) = recovery.filter(|coverage| coverage.source_complete) {
                let tail = view
                    .span(referenced::SourceUnitRange {
                        start: coverage.verified_units,
                        end: coverage.total_units,
                    })
                    .map_err(AppError::Invalid)?;
                let mut row = source_row(
                    &plan,
                    start + tail.canonical_span.start..end,
                    raw_start,
                    None,
                )?;
                row.coarse = true;
                row.review_notice = Some(format!(
                    "主处理仅确认连续前缀 {}/{} 个来源单元；末尾未确认范围保留原文原声粗块，未另行请求或冒充完整句。",
                    coverage.verified_units, coverage.total_units
                ));
                raw_start = row.span.raw_span.end;
                rows.push(row);
            }
            let pending = validated.pending_tail;
            chunks.push(ReferencedPrimaryChunk {
                offset: start,
                request,
                response,
            });
            if let Some(tail) = pending {
                let next = start + tail.canonical_span.start;
                if end == plan.source_text.len() {
                    pending_suffix = true;
                    // A sentinel participates in the whole-original-cue holdback;
                    // verification never decides how much source the next owns.
                    let mut row = source_row(&plan, next..end, raw_start, None)?;
                    row.coarse = true;
                    rows.push(row);
                    break;
                }
                if next <= start {
                    // A semantic thought longer than the frozen request budget
                    // cannot make the retained source grow without bound. Keep
                    // this original block, with an explicit coarse diagnostic.
                    let mut row = source_row(
                        &plan,
                        start..end,
                        raw_start,
                        Some("完整语义尾句超过请求预算，保留原文粗块，未冒充完整句".into()),
                    )?;
                    row.coarse = true;
                    raw_start = row.span.raw_span.end;
                    rows.push(row);
                    start = end;
                } else {
                    start = next;
                }
            } else {
                start = end;
            }
        }
        let consumed = if has_more_source && pending_suffix {
            referenced_owned_prefix(&plan, &raw, &mut rows)?
        } else {
            raw.cues.len()
        };
        let retained_raw = Subtitle {
            lang: raw.lang.clone(),
            cues: raw.cues.split_off(consumed),
        };
        Ok(SemanticPrimaryTranscript {
            prefix_binding: (
                input.prefix.material_id.clone(),
                input.prefix.source_hash.clone(),
                input.prefix.processing_fingerprint.clone(),
            ),
            execution_fence,
            batch_binding,
            raw,
            retained_raw,
            plan,
            rows,
            chunks,
            degraded_ranges: input.degraded_ranges,
            spec: input.spec.clone(),
            alignment,
            coarse_tail: input.coarse_tail,
            budget_recipe,
        })
    }

    pub async fn finish_semantic_primary(
        &mut self,
        prefix: &Material,
        mut primary: SemanticPrimaryTranscript,
    ) -> Result<PreparedTranscriptBatch, AppError> {
        use linewise_core::processed_text_batch as referenced;
        self.check_cancelled()?;
        let fence = self.active_processing_job()?.and_then(|job| {
            job.worker
                .map(|worker| (job.command.request_id, job.generation, worker))
        });
        let batch = self
            .processing_progress_sink()
            .and_then(|sink| sink.current_batch(CourseBatchStage::Text));
        if primary.execution_fence != fence || primary.batch_binding != batch {
            return Err(AppError::Cancelled);
        }
        if primary.prefix_binding
            != (
                prefix.material_id.clone(),
                prefix.source_hash.clone(),
                prefix.processing_fingerprint.clone(),
            )
        {
            return Err(AppError::Invalid(
                "referenced primary prefix identity changed".into(),
            ));
        }
        let cap = self
            .text_batch_capability(!primary.spec.target_language.is_empty())
            .filter(|cap| cap.joint)
            .ok_or_else(|| AppError::Invalid("V6 joint text processing missing".into()))?;
        let cut = primary
            .rows
            .last()
            .map(|row| row.span.canonical_span.end)
            .unwrap_or(0);
        if let Some(review) = primary.spec.batch_review.as_ref().filter(|review| {
            review.mode == linewise_core::course_batches::BatchReviewMode::Configured
        }) {
            for chunk in &primary.chunks {
                let original_view = referenced::ReferencedTextPlan::from_source_plan(
                    &source::SourceTextPlan::from_text(
                        &chunk
                            .request
                            .source_units
                            .iter()
                            .map(|unit| unit.text.as_str())
                            .collect::<String>(),
                    ),
                );
                let mut processor_plan = Vec::new();
                let mut owned_end = 0;
                for sentence in &chunk.response.sentences {
                    let span = original_view
                        .span(sentence.source_range)
                        .map_err(AppError::Invalid)?;
                    if chunk.offset + span.canonical_span.end > cut {
                        break;
                    }
                    owned_end = span.canonical_span.end;
                    processor_plan.push(sentence.clone());
                }
                if processor_plan.is_empty() {
                    continue;
                }
                let view = referenced::ReferencedTextPlan::from_source_plan(
                    &source::SourceTextPlan::from_text(
                        &original_view.source.source_text[..owned_end],
                    ),
                );
                if let Some(last) = processor_plan.last_mut() {
                    last.source_range.end = view.units.len();
                }
                let request = referenced::ReviewReferencedTextBatchRequest {
                    operation: TextBatchOperation::ReviewReferencedTextBatchV1,
                    recipe: primary
                        .spec
                        .text_batch_recipe
                        .expect("referenced recipe checked"),
                    schema_version: if matches!(primary.spec.text_batch_recipe,
                        Some(BatchTextRecipe::EndpointProcessedTextV7 | BatchTextRecipe::EndpointProcessedTextV8))
                    {
                        2
                    } else {
                        1
                    },
                    review_recipe: referenced::ReferencedTextReviewRecipe::ReferencedTextReviewV1,
                    thinking_recipe: review.thinking_recipe.ok_or_else(|| {
                        AppError::Invalid("referenced review thinking recipe missing".into())
                    })?,
                    language: chunk.request.language.clone(),
                    target_language: chunk.request.target_language.clone(),
                    window: source::SourceTextWindow {
                        source_complete: true,
                        ..chunk.request.window.clone()
                    },
                    context_before: chunk.request.context_before.clone(),
                    context_after: vec![],
                    source_binding: view.source_binding(&chunk.request.window.parent_request_hash),
                    source_units: view.units.clone(),
                    processor_plan,
                };
                let logical = value(&request)?;
                let bytes = serde_json::to_vec(&logical).map_err(|_| {
                    AppError::Invalid("referenced review serialization failed".into())
                })?;
                let total = request.processor_plan.len() as u64;
                report(
                    self,
                    CourseBatchStage::Verification,
                    StageActivity::WaitingForProvider,
                    0,
                    total,
                );
                let result = match request.validate(bytes.len()) {
                    Ok(()) if request.recipe == BatchTextRecipe::EndpointProcessedTextV8 => self
                        .recorded::<serde_json::Value>(logical)
                        .await
                        .and_then(|wire| {
                            let normalized = referenced::decode_endpoint_text_response_local_recovery(
                                &view, wire, true, &request.target_language,
                                &request.source_binding, &request.language,
                            ).map_err(AppError::ResponseFormat)?;
                            Ok((normalized.validation.validated,
                                normalized.rejected_candidate_ranges))
                        }),
                    Ok(()) if request.recipe == BatchTextRecipe::EndpointProcessedTextV7 => self
                        .recorded::<serde_json::Value>(logical)
                        .await
                        .and_then(|wire| {
                            let response = referenced::decode_endpoint_text_response(
                                &view,
                                wire,
                                true,
                                &request.source_binding,
                            )
                            .map_err(AppError::ResponseFormat)?;
                            let normalized = referenced::validate_referenced_text_local_recovery(
                                &view,
                                &response,
                                true,
                                &request.target_language,
                                &request.source_binding,
                                &request.language,
                            )
                            .map_err(AppError::ResponseFormat)?;
                            Ok((
                                normalized.validation.validated,
                                normalized.rejected_candidate_ranges,
                            ))
                        }),
                    Ok(()) => self
                        .recorded::<referenced::ReferencedTextBatchResponse>(logical)
                        .await
                        .and_then(|response| {
                            referenced::validate_referenced_text_response(
                                &view,
                                &response,
                                true,
                                &request.target_language,
                                &request.source_binding,
                                &request.language,
                            )
                            .map(|validated| (validated, vec![]))
                            .map_err(AppError::ResponseFormat)
                        }),
                    Err(reason) => Err(AppError::ResponseFormat(reason)),
                };
                self.check_cancelled()?;
                report(
                    self,
                    CourseBatchStage::Verification,
                    if result.is_ok() {
                        StageActivity::Completed
                    } else {
                        StageActivity::Failed
                    },
                    if result.is_ok() { total } else { 0 },
                    total,
                );
                let first = primary
                    .rows
                    .iter()
                    .position(|row| row.span.canonical_span.start >= chunk.offset);
                let Some(first) = first else {
                    continue;
                };
                let end = primary
                    .rows
                    .iter()
                    .position(|row| row.span.canonical_span.start >= chunk.offset + owned_end)
                    .unwrap_or(primary.rows.len());
                match result {
                    Ok((validated, fallback_ranges)) => {
                        let rescued = primary.rows[first..end]
                            .iter()
                            .any(|row| row.failure.is_some());
                        let mut raw_start = primary.rows[first].span.raw_span.start;
                        let mut replacement = Vec::new();
                        for adopted in validated.sentences {
                            let mut row = source_row(
                                &primary.plan,
                                chunk.offset + adopted.span.canonical_span.start
                                    ..chunk.offset + adopted.span.canonical_span.end,
                                raw_start,
                                None,
                            )?;
                            row.origin = FinalTextOrigin::Review;
                            row.script = adopted.script;
                            row.translation = adopted.translation;
                            let mut diagnostics = adopted.diagnostics;
                            if rescued {
                                diagnostics
                                    .push("主处理候选未采用，已采用独立核对的完整原文计划".into());
                            }
                            row.review_notice =
                                (!diagnostics.is_empty()).then(|| diagnostics.join("\n"));
                            raw_start = row.span.raw_span.end;
                            replacement.push(row);
                        }
                        let gaps = fallback_ranges
                            .iter()
                            .map(|range| {
                                view.span(*range).map(|span| {
                                    chunk.offset + span.canonical_span.start
                                        ..chunk.offset + span.canonical_span.end
                                })
                            })
                            .collect::<Result<Vec<_>, _>>()
                            .map_err(AppError::Invalid)?;
                        let replacement = preserve_primary_for_review_gaps(
                            &primary.rows[first..end],
                            replacement,
                            &gaps,
                        );
                        primary.rows.splice(first..end, replacement);
                    }
                    Err(error) => {
                        let reason = optional(error)?;
                        for row in &mut primary.rows[first..end] {
                            let notice =
                                format!("批次核对未完成：已保留主处理的原文计划与译文；{reason}");
                            row.review_notice = Some(row.review_notice.take().map_or_else(
                                || notice.clone(),
                                |prior| format!("{prior}\n{notice}"),
                            ));
                        }
                    }
                }
            }
        }
        let retained_translations = primary
            .rows
            .iter()
            .filter_map(|row| {
                row.translation.as_ref().map(|translation| {
                    let body = row.script.as_ref().map_or_else(
                        || row.span.source_text.clone(),
                        |script| {
                            linewise_core::guard::apply_edit_script(&row.span.source_text, script)
                        },
                    );
                    BoundTranslation {
                        source_span: row.span.canonical_span.clone(),
                        origin_members: vec![row.origin],
                        text_hash: content_hash(body.as_bytes()),
                        translation: translation.clone(),
                    }
                })
            })
            .collect::<Vec<_>>();
        let mut evidence = primary.raw.clone();
        for cue in &mut evidence.cues {
            if primary
                .degraded_ranges
                .iter()
                .any(|range| cue.start_ms < range.end && range.start < cue.end_ms)
            {
                cue.words.clear();
            }
        }
        for row in &mut primary.rows {
            project_row(&primary.plan, &evidence, row)?;
        }
        if let Some(alignment) = primary.alignment {
            self.align_semantic_rows(
                &primary.plan,
                &evidence,
                &mut primary.rows,
                &alignment,
                prefix
                    .sentences
                    .last()
                    .map_or(0, |sentence| sentence.end_ms),
            )
            .await?;
        }
        // Only the final source and real word evidence may bind deletion audio.
        // Formatting substitutions remain textual and never claim grounding.
        for row in &mut primary.rows {
            if let Some(script) = row.script.take() {
                if script
                    .ops
                    .iter()
                    .any(|op| op.op == linewise_core::EditOpKind::Delete)
                {
                    match word_timing::bind_final_text_edits(row, script) {
                        Ok(script) => row.script = Some(script),
                        Err(reason) => {
                            row.translation = None;
                            row.auxiliary_issue.edit_error = Some(reason);
                        }
                    }
                } else {
                    row.script = Some(script);
                }
            }
        }
        let mut prepared = materialize(prefix, &primary.raw, &primary.plan, primary.rows, vec![])?;
        if let Some(metadata) = &mut prepared.final_text {
            metadata.retained = retained_translations;
        }
        let mut spec = primary.spec;
        if spec.batch_review.as_ref().is_some_and(|review| {
            review.mode == linewise_core::course_batches::BatchReviewMode::Configured
        }) {
            spec.batch_review = None;
        }
        let consumed_raw_cues = primary.raw.cues.len();
        let mut result = self
            .finish_transcript_source(
                prefix,
                &spec,
                primary.coarse_tail && primary.retained_raw.cues.is_empty(),
                cap,
                prepared,
                source::source_text_budget_limits(primary.budget_recipe).max_response_bytes,
            )
            .await?;
        result.consumed_raw_cues = consumed_raw_cues;
        result.retained_raw = primary.retained_raw;
        Ok(result)
    }
}

impl App {
    pub async fn prepare_transcript_batch_with_alignment(
        &mut self,
        input: TranscriptBatchInput<'_>,
        alignment: Option<SemanticAudioAlignment>,
    ) -> Result<PreparedTranscriptBatch, AppError> {
        self.prepare_transcript_batch_with_alignment_and_budget(input, alignment, None)
            .await
    }
    pub async fn prepare_transcript_batch_with_alignment_and_budget(
        &mut self,
        input: TranscriptBatchInput<'_>,
        alignment: Option<SemanticAudioAlignment>,
        budget_recipe: Option<source::SourceTextBudgetRecipe>,
    ) -> Result<PreparedTranscriptBatch, AppError> {
        if referenced_recipe(input.spec.text_batch_recipe) {
            let prefix = input.prefix;
            let primary = self
                .prepare_semantic_primary(input, false, alignment, budget_recipe)
                .await?;
            self.finish_semantic_primary(prefix, primary).await
        } else if input.spec.text_batch_recipe == Some(BatchTextRecipe::SemanticTextFirstV5) {
            self.prepare_semantic_transcript(input, alignment, None, budget_recipe)
                .await
        } else if budget_recipe.is_some() {
            Err(AppError::Invalid(
                "semantic source budget requires V5".into(),
            ))
        } else {
            self.prepare_transcript_batch(input).await
        }
    }
    /// Windowed production uses real source completion, independently of an
    /// approximate acoustic tail. Historical whole-batch entry points stay exact.
    pub async fn prepare_transcript_window(
        &mut self,
        input: TranscriptBatchInput<'_>,
        has_more_source: bool,
        alignment: Option<SemanticAudioAlignment>,
    ) -> Result<PreparedTranscriptBatch, AppError> {
        self.prepare_transcript_window_with_budget(input, has_more_source, alignment, None)
            .await
    }
    /// Only an admitted/frozen budget opts into larger semantic requests. Old
    /// public methods retain their exact twelve-thousand-character requests.
    pub async fn prepare_transcript_window_with_budget(
        &mut self,
        input: TranscriptBatchInput<'_>,
        has_more_source: bool,
        alignment: Option<SemanticAudioAlignment>,
        budget_recipe: Option<source::SourceTextBudgetRecipe>,
    ) -> Result<PreparedTranscriptBatch, AppError> {
        if referenced_recipe(input.spec.text_batch_recipe) {
            let prefix = input.prefix;
            let primary = self
                .prepare_semantic_primary(input, has_more_source, alignment, budget_recipe)
                .await?;
            self.finish_semantic_primary(prefix, primary).await
        } else if input.spec.text_batch_recipe == Some(BatchTextRecipe::SemanticTextFirstV5) {
            self.prepare_semantic_transcript(input, alignment, Some(has_more_source), budget_recipe)
                .await
        } else if budget_recipe.is_some() {
            Err(AppError::Invalid(
                "semantic source budget requires V5".into(),
            ))
        } else {
            self.prepare_transcript_batch_with_alignment(input, alignment)
                .await
        }
    }
    pub(super) async fn prepare_semantic_transcript(
        &mut self,
        input: TranscriptBatchInput<'_>,
        alignment: Option<SemanticAudioAlignment>,
        has_more_source: Option<bool>,
        budget_recipe: Option<source::SourceTextBudgetRecipe>,
    ) -> Result<PreparedTranscriptBatch, AppError> {
        require_recipe(input.spec)?;
        self.check_cancelled()?;
        let cap = self
            .text_batch_capability(!input.spec.target_language.is_empty())
            .filter(|c| c.joint)
            .ok_or_else(|| {
                AppError::Invalid("V5 requires a frozen joint text processing service".into())
            })?;
        linewise_core::validate_subtitle(&input.raw)
            .map_err(|_| AppError::Invalid("semantic ASR source timeline invalid".into()))?;
        if input.raw.cues.is_empty() {
            return Err(AppError::Invalid("semantic ASR source is empty".into()));
        }
        let mut raw = input.raw;
        for (i, cue) in raw.cues.iter_mut().enumerate() {
            cue.id = i as u64;
        }
        let plan = source::SourceTextPlan::from_fragments(
            &raw.cues.iter().map(|c| c.text.clone()).collect::<Vec<_>>(),
        );
        if plan.source_text.is_empty() {
            return Err(AppError::Invalid("semantic source text is empty".into()));
        }
        let parent = content_hash(
            &serde_json::to_vec(&(
                input.prefix.processing_fingerprint.as_str(),
                input.spec,
                &raw,
            ))
            .map_err(|_| {
                AppError::Invalid("semantic source identity serialization failed".into())
            })?,
        );
        let mut rows = Vec::<Row>::new();
        let mut issues = Vec::new();
        let mut start = 0;
        let mut raw_start = 0;
        let mut continuing_budget_tail = false;
        while start < plan.source_text.len() {
            self.check_cancelled()?;
            while plan.source_text[start..].starts_with(char::is_whitespace) {
                start += plan.source_text[start..]
                    .chars()
                    .next()
                    .expect("remaining character")
                    .len_utf8();
            }
            if start == plan.source_text.len() {
                break;
            }
            let mut end = text_end(
                &plan.source_text,
                start,
                source::source_text_budget_limits(budget_recipe).max_source_characters,
            );
            if end <= start {
                end = plan.source_text.len();
                let mut row = source_row(
                    &plan,
                    start..end,
                    raw_start,
                    Some("原文词单元超出请求预算，保留粗范围，未截词或发超大请求".into()),
                )?;
                row.coarse = true;
                raw_start = row.span.raw_span.end;
                rows.push(row);
                start = end;
                continue;
            }
            while end > start && plan.source_text[..end].ends_with(char::is_whitespace) {
                end -= plan.source_text[..end]
                    .chars()
                    .next_back()
                    .expect("nonempty window")
                    .len_utf8();
            }
            let view = source::SourceTextPlan::from_text(&plan.source_text[start..end]);
            let mut before = rows
                .iter()
                .rev()
                .take(2)
                .map(|r| r.span.source_text.clone())
                .collect::<Vec<_>>();
            before.reverse();
            while before.iter().map(|s| s.chars().count()).sum::<usize>()
                > source::MAX_CONTEXT_CHARACTERS
            {
                before.remove(0);
            }
            let request = source::SourceTextBatchRequest {
                operation: TextBatchOperation::ProcessSourceTextBatchV1,
                recipe: BatchTextRecipe::SemanticTextFirstV5,
                schema_version: 1,
                language: raw.lang.clone(),
                target_language: input.spec.target_language.clone(),
                window: source::SourceTextWindow {
                    budget_recipe,
                    parent_request_hash: parent.clone(),
                    source_complete: end == plan.source_text.len()
                        && !has_more_source.unwrap_or(input.coarse_tail),
                },
                context_before: before,
                context_after: vec![],
                source_text: view.source_text.clone(),
            };
            let logical = value(&request)?;
            let bytes = serde_json::to_vec(&logical)
                .map_err(|_| AppError::Invalid("semantic request serialization failed".into()))?;
            let task = content_hash(
                format!("{}:{}", self.provider.identity(), content_hash(&bytes)).as_bytes(),
            );
            let reply = match request.validate(bytes.len()) {
                Ok(()) => self
                    .recorded::<source::SourceTextBatchResponse>(logical)
                    .await
                    .and_then(|r| {
                        source::validate_source_text_response(&view, &r)
                            .map(|s| (r, s))
                            .map_err(|e| {
                                AppError::ResponseFormat(format!("semantic text coverage: {e}"))
                            })
                    }),
                Err(reason) => Err(AppError::ResponseFormat(reason)),
            };
            self.check_cancelled()?;
            let (main, main_spans, main_error) = match reply {
                Ok((response, spans)) => (response, spans, None),
                Err(error) => {
                    let reason = optional(error)?;
                    let response = source::SourceTextBatchResponse {
                        schema_version: 1,
                        sentences: vec![source::SourceTextSentence {
                            source_text: view.source_text.clone(),
                            edit_script: BatchOptionalField::Missing,
                            script: BatchOptionalField::Missing,
                            translation: BatchOptionalField::Missing,
                        }],
                    };
                    let spans = source::validate_source_text_response(&view, &response)
                        .map_err(AppError::Invalid)?;
                    (response, spans, Some(reason))
                }
            };
            let reviewed = self
                .review_semantic_source(&request, &view, &main, &main_spans, input.spec)
                .await?;
            let (response, spans, review_notice, used_review) = match reviewed {
                Some(Ok((response, spans))) => (
                    response,
                    spans,
                    main_error
                        .as_ref()
                        .map(|r| format!("主处理候选未采用，已采用独立核对的完整原文计划；{r}")),
                    true,
                ),
                Some(Err(reason)) => (
                    main,
                    main_spans,
                    Some(format!(
                        "批次核对未完成：已保留主处理的原文计划与译文；{reason}"
                    )),
                    false,
                ),
                None => (main, main_spans, None, false),
            };
            let reply = if let Some(reason) = main_error.filter(|_| !used_review) {
                Err(reason)
            } else {
                Ok((response, spans))
            };
            match reply {
                Ok((response, spans)) => {
                    let hold = end < plan.source_text.len() && spans.len() > 1;
                    let count = spans.len() - usize::from(hold);
                    for (response, span) in response.sentences.into_iter().zip(spans).take(count) {
                        let aux = response.decode_auxiliary_for(&span);
                        let mut row = source_row(
                            &plan,
                            start + span.canonical_span.start..start + span.canonical_span.end,
                            raw_start,
                            None,
                        )?;
                        row.join_previous = std::mem::take(&mut continuing_budget_tail);
                        row.review_notice = review_notice.clone();
                        row.script = aux.script;
                        row.translation = aux.translation;
                        row.auxiliary_issue = AuxiliaryIssue {
                            edit_error: aux.edit_error,
                            translation_error: aux.translation_error,
                        };
                        row.coarse = end < plan.source_text.len() && !hold;
                        if row.coarse {
                            row.failure =
                                Some("完整语义话语超过请求预算，原文粗范围保留，未冒充整句".into());
                        }
                        raw_start = row.span.raw_span.end;
                        rows.push(row);
                    }
                    let next = rows
                        .last()
                        .map(|r| r.span.canonical_span.end)
                        .unwrap_or(end);
                    if next <= start {
                        return Err(AppError::Invalid(
                            "semantic source cursor did not advance".into(),
                        ));
                    }
                    continuing_budget_tail = end < plan.source_text.len() && !hold;
                    start = if hold { next } else { end };
                }
                Err(reason) => {
                    let mut row = source_row(&plan, start..end, raw_start, Some(reason.clone()))?;
                    row.coarse = true;
                    row.join_previous = continuing_budget_tail;
                    row.review_notice = review_notice.clone();
                    continuing_budget_tail = end < plan.source_text.len();
                    if let Some(cues) = raw_cues(&plan, &row.span.raw_span) {
                        issues.push(AudioBatchWindowIssue {
                            first_cue_index: cues.start,
                            end_cue_index: cues.end,
                            start_ms: raw.cues[cues.start].start_ms,
                            end_ms: raw.cues[cues.end - 1].end_ms,
                            task_id: task,
                            reason,
                        });
                    }
                    raw_start = row.span.raw_span.end;
                    rows.push(row);
                    start = end;
                }
            }
        }
        // Only complete original cues can be committed. Preserve the last
        // semantic group and recursively any preceding group sharing its cue.
        let consumed_raw_cues = if has_more_source == Some(true) {
            semantic_window_prefix(&plan, &raw, &mut rows)?
        } else {
            raw.cues.len()
        };
        let retained_raw = Subtitle {
            lang: raw.lang.clone(),
            cues: raw.cues.split_off(consumed_raw_cues),
        };
        let mut evidence = raw.clone();
        for cue in &mut evidence.cues {
            if input
                .degraded_ranges
                .iter()
                .any(|r| cue.start_ms < r.end && r.start < cue.end_ms)
            {
                cue.words.clear();
            }
        }
        for row in &mut rows {
            project_row(&plan, &evidence, row)?;
        }
        if let Some(alignment) = alignment {
            self.align_semantic_rows(
                &plan,
                &evidence,
                &mut rows,
                &alignment,
                input
                    .prefix
                    .sentences
                    .last()
                    .map_or(0, |sentence| sentence.end_ms),
            )
            .await?;
        }
        for row in &mut rows {
            if let Some(script) = row.script.take() {
                match word_timing::bind_final_text_edits(row, script) {
                    Ok(script) => row.script = Some(script),
                    Err(reason) => {
                        row.translation = None;
                        row.auxiliary_issue.edit_error = Some(reason);
                    }
                }
            }
        }
        let prepared = materialize(input.prefix, &raw, &plan, rows, issues)?;
        let mut final_spec = input.spec.clone();
        if final_spec
            .batch_review
            .as_ref()
            .is_some_and(|r| r.mode == linewise_core::course_batches::BatchReviewMode::Configured)
        {
            final_spec.batch_review = None;
        }
        let mut result = self
            .finish_transcript_source(
                input.prefix,
                &final_spec,
                input.coarse_tail && retained_raw.cues.is_empty(),
                cap,
                prepared,
                budget_recipe.map_or(MAX_RESPONSE_BYTES, |budget| {
                    source::source_text_budget_limits(Some(budget)).max_response_bytes
                }),
            )
            .await?;
        result.consumed_raw_cues = consumed_raw_cues;
        result.retained_raw = retained_raw;
        Ok(result)
    }
    async fn review_semantic_source(
        &self,
        request: &source::SourceTextBatchRequest,
        plan: &source::SourceTextPlan,
        main: &source::SourceTextBatchResponse,
        spans: &[source::SourceSentenceSpan],
        spec: &CoursePreparationSpec,
    ) -> Result<SourceReviewDecision, AppError> {
        let Some(review) = spec
            .batch_review
            .as_ref()
            .filter(|r| r.mode == linewise_core::course_batches::BatchReviewMode::Configured)
        else {
            return Ok(None);
        };
        let processor_plan = main
            .sentences
            .iter()
            .zip(spans)
            .map(|(sentence, span)| {
                let aux = sentence.decode_auxiliary_for(span);
                source::ProcessorTextSentence {
                    source_text: span.source_text.clone(),
                    edit_script: aux.script,
                    translation: aux.translation.filter(|_| !spec.target_language.is_empty()),
                }
            })
            .collect();
        let review_request = source::ReviewSourceTextBatchRequest {
            operation: TextBatchOperation::ReviewSourceTextBatchV1,
            recipe: BatchTextRecipe::SemanticTextFirstV5,
            schema_version: 1,
            review_recipe: source::SourceTextReviewRecipe::SourceTextReviewV1,
            thinking_recipe: review.thinking_recipe.ok_or_else(|| {
                AppError::Invalid("configured source review thinking recipe missing".into())
            })?,
            language: request.language.clone(),
            target_language: request.target_language.clone(),
            window: request.window.clone(),
            context_before: request.context_before.clone(),
            context_after: request.context_after.clone(),
            source_text: request.source_text.clone(),
            processor_plan,
        };
        let logical = value(&review_request)?;
        let bytes = serde_json::to_vec(&logical)
            .map_err(|_| AppError::Invalid("source review serialization failed".into()))?;
        let review_total = main.sentences.len() as u64;
        report(
            self,
            CourseBatchStage::Verification,
            StageActivity::WaitingForProvider,
            0,
            review_total,
        );
        let result = match review_request.validate(bytes.len()) {
            Ok(()) => self
                .recorded::<source::SourceTextBatchResponse>(logical)
                .await
                .and_then(|r| {
                    source::validate_source_text_response(plan, &r)
                        .map(|s| (r, s))
                        .map_err(|e| {
                            AppError::ResponseFormat(format!("source review coverage: {e}"))
                        })
                }),
            Err(reason) => Err(AppError::ResponseFormat(reason)),
        };
        self.check_cancelled()?;
        report(
            self,
            CourseBatchStage::Verification,
            if result.is_ok() {
                StageActivity::Completed
            } else {
                StageActivity::Failed
            },
            if result.is_ok() { review_total } else { 0 },
            review_total,
        );
        Ok(Some(match result {
            Ok(result) => Ok(result),
            Err(error) => Err(optional(error)?),
        }))
    }
    async fn align_semantic_rows(
        &self,
        plan: &source::SourceTextPlan,
        raw: &Subtitle,
        rows: &mut [Row],
        alignment: &SemanticAudioAlignment,
        preceding_end_ms: u64,
    ) -> Result<(), AppError> {
        if alignment.audio_path.is_empty()
            || alignment.audio_hash.len() != 64
            || !(8_000..=192_000).contains(&alignment.sample_rate_hz)
            || alignment.source_frames == 0
        {
            return Err(AppError::Invalid(
                "semantic alignment PCM identity invalid".into(),
            ));
        }
        let mut alignment_progress: Option<AudioStageProgress> = None;
        let mut index = 0;
        while index + 1 < rows.len() {
            if rows[index].end.is_some() && rows[index + 1].start.is_some() {
                index += 1;
                continue;
            }
            let Some(mut neighborhood) = boundary_neighborhood(plan, raw, rows, index, alignment)?
            else {
                rows[index].coarse = true;
                rows[index + 1].coarse = true;
                index += 1;
                continue;
            };
            let mut search = alignment.fallback_recipe.map(|recipe| {
                if recipe == linewise_core::semantic_audio_identity::SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsAndWordTargetsV2 {
                    BoundarySearch::new_partial(plan, raw)
                } else {
                    BoundarySearch::new(plan, raw)
                }
            });
            let mut fallback_rounds = 0usize;
            loop {
                if let Some(search) = &mut search {
                    search.remember(&neighborhood.scope, &neighborhood.fragments);
                }
                let scope = neighborhood.scope;
                let start_frame = scope.start_frame;
                let end_frame = scope.end_frame;
                let fragments = neighborhood.fragments;
                let sentences = fragments.iter().map(|f| f.text.clone()).collect::<Vec<_>>();
                let request = LocalAlignmentRequest {
                    operation: "align_semantic_window_v5".into(),
                    audio_path: alignment.audio_path.clone(),
                    source_hash: alignment.audio_hash.clone(),
                    language: raw.lang.clone(),
                    sentences: sentences.clone(),
                    semantic_window: Some(scope.clone()),
                };
                let bytes = serde_json::to_vec(&request).map_err(|_| {
                    AppError::Invalid("semantic alignment request serialization failed".into())
                })?;
                self.check_cancelled()?;
                let provider = crate::cancellation::guard_provider(
                    alignment.provider.clone(),
                    self.cancellation_token(),
                );
                let progress = alignment_progress.get_or_insert_with(|| {
                    AudioStageProgress::start(self, CourseBatchStage::Alignment)
                });
                let response = crate::local_provider::execute_local::<
                    SemanticAlignmentWindowResponse,
                >(&*self.stores.checkpoints, &*provider, &bytes)
                .await;
                self.check_cancelled()?;
                let response = match response {
                    Err(AppError::Provider(linewise_providers::ProviderError::Cancelled)) => {
                        return Err(AppError::Cancelled);
                    }
                    Err(AppError::ProviderDetailed(failure))
                        if matches!(
                            failure.error,
                            linewise_providers::ProviderError::Cancelled
                        ) =>
                    {
                        return Err(AppError::Cancelled);
                    }
                    other => other?,
                };
                if response.status == TextAlignmentStatus::Aligned {
                    progress.completed += 1;
                } else {
                    progress.failed = true;
                }
                if response.semantic_window != scope
                    || response.sentences != sentences
                    || response.pcm_sha256 != alignment.audio_hash
                    || response.source_offset_ms != frame_ms(start_frame, alignment.sample_rate_hz)
                    || response.duration_ms
                        != frame_ms(end_frame - start_frame, alignment.sample_rate_hz)
                {
                    return Err(AppError::Invalid(
                        "semantic alignment response identity changed".into(),
                    ));
                }
                if response.status == TextAlignmentStatus::Aligned {
                    let boundary = response.plan.as_ref().ok_or_else(|| {
                        AppError::Invalid("semantic alignment omitted its boundary plan".into())
                    })?;
                    if boundary.source_sentence_count != sentences.len()
                        || boundary.recipe
                            != linewise_core::sentence_boundary_v2::SENTENCE_BOUNDARY_RECIPE_V2
                        || boundary.policy.validate().is_err()
                        || response
                            .report_sha256
                            .as_ref()
                            .is_none_or(|h| h.len() != 64)
                        || response
                            .window_pcm_sha256
                            .as_ref()
                            .is_none_or(|h| h.len() != 64)
                    {
                        return Err(AppError::Invalid(
                            "semantic alignment evidence missing".into(),
                        ));
                    }
                    if let Some(search) = &mut search {
                        if let Err(reason) = search.absorb(plan, &fragments, &response) {
                            for row in &mut rows[index..=index + 1] {
                                row.review_notice = Some(row.review_notice.take().map_or_else(
                                    || reason.clone(),
                                    |old| format!("{old}\n{reason}"),
                                ));
                                row.coarse = true;
                            }
                            break;
                        }
                    }
                    let mut covered = 0;
                    for unit in &boundary.units {
                        if unit.sentence_start != covered
                            || unit.sentence_end <= covered
                            || unit.sentence_end > sentences.len()
                            || unit.word_timing_verified
                            || unit.ctc_evidence.start_ms >= unit.ctc_evidence.end_ms
                            || unit.ctc_evidence.end_ms > response.duration_ms
                        {
                            return Err(AppError::Invalid(
                                "semantic alignment plan coverage differs".into(),
                            ));
                        }
                        if let Some(range) = unit.playback {
                            if range.start_ms >= range.end_ms || range.end_ms > response.duration_ms
                            {
                                return Err(AppError::Invalid(
                                    "semantic alignment time is outside PCM window".into(),
                                ));
                            }
                            adopt_semantic_endpoints(
                                rows,
                                &fragments,
                                unit,
                                &scope,
                                alignment.source_frames,
                                response.source_offset_ms,
                            );
                        }
                        covered = unit.sentence_end;
                    }
                    if covered != sentences.len() {
                        return Err(AppError::Invalid(
                            "semantic alignment source tail missing".into(),
                        ));
                    }
                } else if response.plan.is_some() {
                    return Err(AppError::Invalid(
                        "unavailable semantic alignment carries a boundary plan".into(),
                    ));
                }
                if rows[index].end.is_some() && rows[index + 1].start.is_some() {
                    break;
                }
                let eligible = response.status == TextAlignmentStatus::Aligned
                    || boundary_search::local_failure_can_search(&response);
                if !eligible || fallback_rounds >= 3 {
                    break;
                }
                let Some(search) = &mut search else { break };
                let Some(next) = search.next(plan, rows, index, alignment) else {
                    break;
                };
                fallback_rounds += 1;
                neighborhood = next;
            }
            index += 1;
        }
        if let Some(progress) = alignment_progress {
            progress.finish();
        }
        if alignment.acoustic_refinement {
            if alignment.fallback_recipe == Some(
                linewise_core::semantic_audio_identity::SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsAndWordTargetsV2,
            ) {
                self.align_missing_cleanup_words(plan, raw, rows, alignment).await?;
            }
            self.refine_reliable_semantic_audio(plan, raw, rows, alignment, preceding_end_ms)
                .await?;
        } else if alignment.fallback_recipe == Some(
            linewise_core::semantic_audio_identity::SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsAndWordTargetsV2,
        ) {
            self.align_missing_cleanup_words(plan, raw, rows, alignment).await?;
        }
        Ok(())
    }
    async fn refine_reliable_semantic_audio(
        &self,
        plan: &source::SourceTextPlan,
        raw: &Subtitle,
        rows: &mut [Row],
        alignment: &SemanticAudioAlignment,
        preceding_end_ms: u64,
    ) -> Result<(), AppError> {
        use crate::text_import::{LocalAcousticRequest, LocalAcousticResponse};
        use linewise_core::native_stage::NativeAcousticAnchorKind;
        for row in rows.iter_mut() {
            retain_reliable_row_anchors(row)?;
        }
        let mut anchors = rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                row.start
                    .zip(row.end)
                    .filter(|(s, e)| s < e)
                    .map(|(start_ms, end_ms)| {
                        (
                            Some(i),
                            SubtitleCue {
                                id: i as u64,
                                start_ms,
                                end_ms,
                                end_estimated: false,
                                text: row.span.source_text.clone(),
                                words: row.words.clone(),
                            },
                        )
                    })
            })
            .collect::<Vec<_>>();
        // Unresolved semantic endpoints cannot be invented for VAD. Observe
        // original ASR envelopes instead, retaining the unresolved coarse rows.
        if anchors.is_empty() {
            anchors = raw
                .cues
                .iter()
                .cloned()
                .map(|mut cue| {
                    let kept = reliable_anchor_indices(&cue);
                    cue.words = kept
                        .into_iter()
                        .map(|index| cue.words[index].clone())
                        .collect();
                    (None, cue)
                })
                .collect();
        }
        if anchors.is_empty() {
            return Ok(());
        }
        let kind = if anchors.iter().all(|(_, cue)| !cue.words.is_empty()) {
            NativeAcousticAnchorKind::SourceWords
        } else {
            NativeAcousticAnchorKind::SourceEnvelopes
        };
        let rate = u64::from(alignment.sample_rate_hz);
        let start_frame = anchors[0]
            .1
            .start_ms
            .saturating_sub(150)
            .saturating_mul(rate)
            / 1000;
        let end_frame = anchors
            .last()
            .unwrap()
            .1
            .end_ms
            .saturating_add(150)
            .saturating_mul(rate)
            .div_ceil(1000)
            .min(alignment.source_frames);
        if start_frame >= end_frame {
            return Err(AppError::Invalid("Silero source scope invalid".into()));
        }
        let offset = frame_ms(start_frame, alignment.sample_rate_hz);
        let subtitle = Subtitle {
            lang: raw.lang.clone(),
            cues: anchors
                .iter()
                .enumerate()
                .map(|(id, (_, source))| {
                    let mut cue = source.clone();
                    cue.id = id as u64;
                    cue.start_ms -= offset;
                    cue.end_ms -= offset;
                    for word in &mut cue.words {
                        word.start_ms -= offset;
                        word.end_ms -= offset;
                    }
                    cue
                })
                .collect(),
        };
        let request = LocalAcousticRequest {
            operation: "refine_semantic_audio_v1".into(),
            anchor_kind: kind,
            audio_path: alignment.audio_path.clone(),
            source_hash: alignment.audio_hash.clone(),
            scope: SemanticAlignmentWindow {
                source_text_sha256: content_hash(plan.source_text.as_bytes()),
                source_start: 0,
                source_end: plan.source_text.len(),
                start_frame,
                end_frame,
                sample_rate_hz: alignment.sample_rate_hz,
            },
            subtitle,
        };
        let bytes = serde_json::to_vec(&request)
            .map_err(|_| AppError::Invalid("Silero anchors encoding failed".into()))?;
        let provider = crate::cancellation::guard_provider(
            alignment.provider.clone(),
            self.cancellation_token(),
        );
        self.check_cancelled()?;
        let mut progress = AudioStageProgress::start(self, CourseBatchStage::Acoustic);
        let response = crate::local_provider::execute_local::<LocalAcousticResponse>(
            &*self.stores.checkpoints,
            &*provider,
            &bytes,
        )
        .await;
        self.check_cancelled()?;
        let response = match response {
            Ok(response) => response,
            Err(error) => {
                let reason = optional_local_audio_failure(error)?;
                for (index, _) in &anchors {
                    if let Some(index) = index {
                        acoustic_notice(&mut rows[*index], &reason);
                    }
                }
                progress.failed = true;
                progress.finish();
                return Ok(());
            }
        };
        if response.source_hash != request.source_hash || response.scope != request.scope {
            return Err(AppError::Invalid("Silero source identity changed".into()));
        }
        if let Some(boundaries) = response.boundaries {
            if response.reason.is_some() {
                return Err(AppError::Invalid("Silero success carries a failure".into()));
            }
            if boundaries.sentences.len() != anchors.len() {
                return Err(AppError::Invalid("Silero anchor coverage changed".into()));
            }
            // Validate every retained source anchor before touching any row.
            // A bad optional playback candidate may fall back; another source
            // or a corrupt identity never gains that permission.
            for (range, (_, original)) in boundaries.sentences.iter().zip(&anchors) {
                if offset.checked_add(range.evidence.start_ms) != Some(original.start_ms)
                    || offset.checked_add(range.evidence.end_ms) != Some(original.end_ms)
                {
                    return Err(AppError::Invalid("Silero original anchor changed".into()));
                }
            }
            if boundaries.recipe.is_empty()
                || boundaries.model_sha256.len() != 64
                || !boundaries.model_sha256.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(AppError::Invalid("Silero boundary identity invalid".into()));
            }
            boundaries.policy.validate().map_err(|e| AppError::Invalid(e.into()))?;
            if boundaries.validate(
                frame_ms(end_frame - start_frame, alignment.sample_rate_hz).saturating_add(1),
            ).is_err() {
                for (index, _) in &anchors {
                    if let Some(index) = index {
                        acoustic_notice(&mut rows[*index], "silero_invalid_playback_ranges");
                    }
                }
                progress.failed = true;
                progress.finish();
                return Ok(());
            }
            for (n, (index, original)) in anchors.iter().enumerate() {
                let range = &boundaries.sentences[n];
                let original_start = original.start_ms;
                let original_end = original.end_ms;
                if offset + range.evidence.start_ms != original_start
                    || offset + range.evidence.end_ms != original_end
                {
                    return Err(AppError::Invalid("Silero original anchor changed".into()));
                }
                let Some(i) = *index else { continue };
                // Source envelopes never gain word verification from Silero.
                if rows[i].words.is_empty() {
                    rows[i].coarse = true;
                }
                // An unrefined neighbour still owns its original envelope.
                let left = i
                    .checked_sub(1)
                    .and_then(|p| rows[p].end)
                    .unwrap_or(preceding_end_ms);
                let right = rows
                    .get(i + 1)
                    .and_then(|r| r.start)
                    .unwrap_or(frame_ms(alignment.source_frames, alignment.sample_rate_hz));
                // If a published neighbour already occupies optional margin,
                // do not cut source sound here. Shared composition reclaims
                // that margin atomically when the next batch is published.
                rows[i].start = Some(
                    (offset + range.playback.start_ms)
                        .max(left)
                        .min(original_start),
                );
                rows[i].end = Some(
                    (offset + range.playback.end_ms)
                        .min(right)
                        .max(original_end),
                );
            }
            progress.completed = anchors.len() as u64;
        } else if let Some(reason) = response.reason {
            if !optional_acoustic_reason(&reason) {
                return Err(AppError::Invalid(
                    "Silero failure marker unsupported".into(),
                ));
            }
            progress.failed = true;
            for (index, _) in anchors {
                let Some(i) = index else { continue };
                acoustic_notice(&mut rows[i], &reason);
            }
        } else {
            return Err(AppError::Invalid("Silero result missing".into()));
        }
        progress.finish();
        Ok(())
    }
}
fn adopt_semantic_endpoints(
    rows: &mut [Row],
    fragments: &[LocalFragment],
    unit: &linewise_core::sentence_boundary_v2::SentenceBoundaryUnitV2,
    scope: &SemanticAlignmentWindow,
    source_frames: u64,
    offset_ms: u64,
) {
    let Some(range) = unit.playback else {
        return;
    };
    let first_fragment = &fragments[unit.sentence_start];
    let last_fragment = &fragments[unit.sentence_end - 1];
    let a = first_fragment.row;
    let b = last_fragment.row;
    // Context fragments never confer completeness on a clipped sentence edge.
    let start_matches = first_fragment.canonical_span.start == rows[a].span.canonical_span.start
        && (unit.start_basis
            != Some(linewise_core::sentence_boundary_v2::BoundaryBasisV2::SourceBoundary)
            || scope.start_frame == 0);
    let end_matches = last_fragment.canonical_span.end == rows[b].span.canonical_span.end
        && (unit.end_basis
            != Some(linewise_core::sentence_boundary_v2::BoundaryBasisV2::SourceBoundary)
            || scope.end_frame == source_frames);
    if start_matches {
        rows[a].start = rows[a].start.or(Some(offset_ms + range.start_ms));
    }
    if end_matches {
        rows[b].end = rows[b].end.or(Some(offset_ms + range.end_ms));
    }
    if unit.kind == linewise_core::sentence_boundary_v2::BoundaryKindV2::ReliableCoarse
        || !unit.low_word_indices.is_empty()
    {
        if start_matches {
            rows[a].coarse = true;
        }
        if end_matches {
            rows[b].coarse = true;
        }
    }
}

/// Select original ASR audio around a missing endpoint, not whole semantic rows.
/// Text fragments are exact intersections of the existing source character map.
fn boundary_neighborhood(
    plan: &source::SourceTextPlan,
    raw: &Subtitle,
    rows: &[Row],
    boundary: usize,
    alignment: &SemanticAudioAlignment,
) -> Result<Option<BoundaryNeighborhood>, AppError> {
    let left = raw_cues(plan, &rows[boundary].span.raw_span)
        .ok_or_else(|| AppError::Invalid("semantic boundary source membership missing".into()))?;
    let right = raw_cues(plan, &rows[boundary + 1].span.raw_span)
        .ok_or_else(|| AppError::Invalid("semantic boundary source membership missing".into()))?;
    // Start with the original evidence that actually straddles this cut.
    // Unrelated earlier cues can contain unsupported text and must not turn a
    // usable local boundary into an unsupported whole-context alignment.
    let first_cue = left.end - 1;
    let last_cue = right.start;
    neighborhood_for_cues(plan, raw, rows, first_cue, last_cue, alignment)
}

fn neighborhood_for_cues(
    plan: &source::SourceTextPlan,
    raw: &Subtitle,
    rows: &[Row],
    first_cue: usize,
    last_cue: usize,
    alignment: &SemanticAudioAlignment,
) -> Result<Option<BoundaryNeighborhood>, AppError> {
    if last_cue < first_cue {
        return Err(AppError::Invalid(
            "semantic boundary source order changed".into(),
        ));
    }
    let rate = u64::from(alignment.sample_rate_hz);
    let end_frame = raw.cues[last_cue]
        .end_ms
        .saturating_mul(rate)
        .div_ceil(1000)
        .min(alignment.source_frames);
    let start_frame = raw.cues[first_cue].start_ms.saturating_mul(rate) / 1000;
    if start_frame >= end_frame {
        return Err(AppError::Invalid(
            "semantic boundary PCM scope invalid".into(),
        ));
    }
    if end_frame - start_frame > rate * crate::text_import::SEMANTIC_ALIGNMENT_MAX_SECONDS {
        return Ok(None);
    }
    let raw_range = plan.fragments[first_cue].start..plan.fragments[last_cue].end;
    let mut characters = plan
        .characters
        .iter()
        .filter(|c| c.raw_span.start < raw_range.end && raw_range.start < c.raw_span.end);
    let first = characters
        .next()
        .ok_or_else(|| AppError::Invalid("semantic boundary text projection empty".into()))?;
    let last = characters.next_back().unwrap_or(first);
    let canonical = first.canonical_span.start..last.canonical_span.end;
    let mut fragments = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let start = row.span.canonical_span.start.max(canonical.start);
        let end = row.span.canonical_span.end.min(canonical.end);
        if start >= end {
            continue;
        }
        let text = &plan.source_text[start..end];
        let leading = text.len() - text.trim_start().len();
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        fragments.push(LocalFragment {
            row: index,
            canonical_span: start + leading..start + leading + trimmed.len(),
            text: trimmed.to_owned(),
        });
    }
    let Some(first) = fragments.first() else {
        return Err(AppError::Invalid(
            "semantic boundary original fragments empty".into(),
        ));
    };
    let last = fragments.last().expect("nonempty fragments");
    let scope = SemanticAlignmentWindow {
        source_text_sha256: content_hash(plan.source_text.as_bytes()),
        source_start: first.canonical_span.start,
        source_end: last.canonical_span.end,
        start_frame,
        end_frame,
        sample_rate_hz: alignment.sample_rate_hz,
    };
    Ok(Some(BoundaryNeighborhood { scope, fragments }))
}

fn frame_ms(frames: u64, rate: u32) -> u64 {
    let value = u128::from(frames) * 1000;
    let rate = u128::from(rate);
    let (whole, remainder) = (value / rate, value % rate);
    (whole + u128::from(remainder * 2 > rate || (remainder * 2 == rate && whole % 2 == 1))) as u64
}
/// V5 model proposals contain text coordinates only. Acoustic fields are
/// program evidence derived after timing; the recorded proposal is untouched.
fn bind_text_edits(row: &Row, mut script: EditScript) -> Result<EditScript, String> {
    use linewise_core::{edit_script::EditOpKind, WordSpanRange};
    let cue = SubtitleCue {
        id: 0,
        start_ms: row.start.unwrap_or(0),
        end_ms: row.end.unwrap_or(0),
        end_estimated: false,
        text: row.span.source_text.clone(),
        words: row.words.clone(),
    };
    let evidence = if let Some(sources) = &row.word_sources {
        (sources.len() == cue.words.len())
            .then(|| sources.iter().cloned().zip(&cue.words).collect())
    } else {
        crate::offline_audio::word_ranges(&cue)
    };
    let byte_at = |n: u32| {
        let n = n as usize;
        if n == cue.text.chars().count() {
            Some(cue.text.len())
        } else {
            cue.text.char_indices().nth(n).map(|(i, _)| i)
        }
    };
    for op in &mut script.ops {
        if op.ts.is_some() || op.grounded.is_some() {
            return Err("文字候选不能自行声明声学证据".into());
        }
        if !matches!(op.op, EditOpKind::Delete | EditOpKind::Substitute) {
            continue;
        }
        let lo = byte_at(op.src_span.start).ok_or("文字候选字符范围越界")?;
        let hi = byte_at(op.src_span.end).ok_or("文字候选字符范围越界")?;
        if lo >= hi {
            return Err("文字候选字符范围无效".into());
        }
        let words = evidence
            .as_ref()
            .ok_or("没有可验证词时间，文字清洗候选仅保留为原件")?;
        let selected = words
            .iter()
            .enumerate()
            .filter(|(_, (r, _))| r.start < hi && lo < r.end)
            .collect::<Vec<_>>();
        let (Some((first, (a, _))), Some((last, (b, _)))) =
            (selected.first().copied(), selected.last().copied())
        else {
            return Err("清洗片段没有完整词时间证据".into());
        };
        if a.start < lo || b.end > hi {
            return Err("清洗字符范围切断原词，未采用候选".into());
        }
        if row.word_sources.is_some()
            && !cue.text[lo..hi]
                .unicode_word_indices()
                .all(|(offset, text)| {
                    let span = lo + offset..lo + offset + text.len();
                    selected.iter().any(|(_, (source, _))| {
                        source.start <= span.start && span.end <= source.end
                    })
                })
        {
            return Err("清洗目标仍有缺失词时间，仅保留该处原声".into());
        }
        op.ts = Some(WordSpanRange {
            from_word: first as u32,
            to_word: (last + 1) as u32,
        });
        op.grounded = Some(true);
    }
    Ok(script)
}

/// V6 pending ownership is explicit. Even an all-window pending clause stays
/// with the following primary; verification cannot force its publication.
fn referenced_owned_prefix(
    plan: &source::SourceTextPlan,
    raw: &Subtitle,
    rows: &mut Vec<Row>,
) -> Result<usize, AppError> {
    let last = rows
        .last()
        .ok_or_else(|| AppError::Invalid("referenced tail missing".into()))?;
    let mut cut = raw_cues(plan, &last.span.raw_span)
        .ok_or_else(|| AppError::Invalid("referenced tail membership missing".into()))?
        .start;
    loop {
        let previous = cut;
        for row in rows.iter() {
            let cues = raw_cues(plan, &row.span.raw_span)
                .ok_or_else(|| AppError::Invalid("referenced source membership missing".into()))?;
            if cues.start < cut && cut < cues.end {
                cut = cues.start;
            }
        }
        if cut == previous {
            break;
        }
    }
    if cut > raw.cues.len() {
        return Err(AppError::Invalid(
            "referenced ownership outside source".into(),
        ));
    }
    if cut == 0 && rows.iter().any(|row| row.coarse && row.failure.is_some()) {
        // One indivisible original cue can span the entire request budget. An
        // explicit coarse original block is bounded fallback, never a semantic
        // completion or permission for review to steal the next source window.
        for (index, row) in rows.iter_mut().enumerate() {
            row.coarse = true;
            row.join_previous = index > 0;
            row.review_notice =
                Some("语义尾部超过预算且共享完整原片段，已保留原文原声粗块，完整句界待核对".into());
        }
        return Ok(raw.cues.len());
    }
    rows.retain(|row| raw_cues(plan, &row.span.raw_span).is_some_and(|cues| cues.end <= cut));
    Ok(cut)
}

/// Semantic holdback always maps back to full immutable source cues. No
/// sentence is committed partially just because another sentence shares a cue.
fn semantic_window_prefix(
    plan: &source::SourceTextPlan,
    raw: &Subtitle,
    rows: &mut Vec<Row>,
) -> Result<usize, AppError> {
    let last = rows
        .last()
        .ok_or_else(|| AppError::Invalid("semantic window has no source rows".into()))?;
    let mut cut = raw_cues(plan, &last.span.raw_span)
        .ok_or_else(|| AppError::Invalid("semantic window tail membership missing".into()))?
        .start;
    loop {
        let previous = cut;
        for row in rows.iter() {
            let cues = raw_cues(plan, &row.span.raw_span)
                .ok_or_else(|| AppError::Invalid("semantic window membership missing".into()))?;
            if cues.start < cut && cut < cues.end {
                cut = cues.start;
            }
        }
        if cut == previous {
            break;
        }
    }
    if cut == 0 {
        // A single huge group/shared cue cannot yield a nonempty prefix. Make
        // bounded progress as one marked raw block rather than emit an empty
        // publication, loop forever, or pretend to know an internal boundary.
        for (index, row) in rows.iter_mut().enumerate() {
            row.coarse = true;
            row.join_previous = index > 0;
            let reason = "非末窗的语义尾组覆盖全部输入或与前组共享原片段，暂无可发布的完整片段前缀；本窗按原文粗范围保留，未冒充完整句。";
            row.review_notice = Some(
                row.review_notice
                    .take()
                    .map_or_else(|| reason.into(), |old| format!("{old}\n{reason}")),
            );
        }
        return Ok(raw.cues.len());
    }
    rows.retain(|row| raw_cues(plan, &row.span.raw_span).is_some_and(|cues| cues.end <= cut));
    Ok(cut)
}

fn materialize(
    prefix: &Material,
    raw: &Subtitle,
    plan: &source::SourceTextPlan,
    mut rows: Vec<Row>,
    window_issues: Vec<AudioBatchWindowIssue>,
) -> Result<PreparedSourceMaterial, AppError> {
    for i in 0..rows.len().saturating_sub(1) {
        if rows[i]
            .end
            .zip(rows[i + 1].start)
            .is_some_and(|(a, b)| a > b)
        {
            rows[i].end = None;
            rows[i + 1].start = None;
        }
    }
    let mut cues = Vec::new();
    let mut sentences = Vec::new();
    let mut proposals = Vec::new();
    let mut notices = Vec::new();
    let mut origins = Vec::new();
    let mut source_spans = Vec::new();
    let mut first = 0;
    while first < rows.len() {
        let mut end = first + 1;
        while end < rows.len()
            && (rows[end].join_previous || rows[end - 1].end.is_none() || rows[end].start.is_none())
        {
            end += 1;
        }
        let a = &rows[first];
        let b = &rows[end - 1];
        let membership = raw_cues(plan, &(a.span.raw_span.start..b.span.raw_span.end))
            .ok_or_else(|| AppError::Invalid("semantic final source membership missing".into()))?;
        let start_ms = a.start.unwrap_or(raw.cues[membership.start].start_ms);
        let end_ms = b.end.unwrap_or(raw.cues[membership.end - 1].end_ms);
        if start_ms >= end_ms {
            return Err(AppError::Invalid(
                "semantic final playback range invalid".into(),
            ));
        }
        let text =
            plan.source_text[a.span.canonical_span.start..b.span.canonical_span.end].to_owned();
        let coarse = end - first > 1
            || rows[first..end].iter().any(|r| r.coarse)
            || a.start.is_none()
            || b.end.is_none();
        let words = if end - first == 1 {
            a.words.clone()
        } else {
            vec![]
        };
        let index = cues.len();
        let sentence = Sentence {
            id: index as u64,
            first_cue_index: index as u32,
            last_cue_index: index as u32,
            start_ms,
            end_ms,
            raw_text: text.clone(),
            words: words.clone(),
            fidelity: if coarse {
                SplitFidelity::Degraded
            } else {
                SplitFidelity::Evidenced
            },
        };
        cues.push(SubtitleCue {
            id: index as u64,
            start_ms,
            end_ms,
            end_estimated: false,
            text,
            words,
        });
        let proposal = if end - first == 1 {
            Proposal {
                word_timing_policy: a.word_sources.as_ref().map(|spans| {
                    linewise_core::mute::WordTimingPolicy::SourceMappedPartialV2 {
                        source_text_sha256: content_hash(sentence.raw_text.as_bytes()),
                        word_source_bytes: spans.clone(),
                    }
                }),
                sentence: sentence.clone(),
                script: a.script.clone(),
                translation: a.translation.clone(),
                failure: a.failure.clone(),
                auxiliary_issue: AuxiliaryIssue {
                    edit_error: a.auxiliary_issue.edit_error.clone(),
                    translation_error: a.auxiliary_issue.translation_error.clone(),
                },
            }
        } else {
            // Preserve every desired semantic boundary in its saved raw response.
            // A joined playback unit cannot borrow a different clean body's MT.
            let unedited = rows[first..end].iter().all(|r| {
                r.script.is_none() && r.auxiliary_issue.edit_error.is_none() && r.failure.is_none()
            });
            let translation = unedited
                .then(|| {
                    rows[first..end]
                        .iter()
                        .map(|r| r.translation.clone())
                        .collect::<Option<Vec<_>>>()
                })
                .flatten()
                .map(|s| s.join("\n"));
            Proposal{word_timing_policy:None,sentence:sentence.clone(),script:None,translation,failure:None,auxiliary_issue:AuxiliaryIssue{edit_error:(!unedited).then(||"语义句已保留，但缺少可靠内部声音切点；连为原文粗播放块，清洗候选仅保留为原件".into()),translation_error:None}}
        };
        let mut warnings = Vec::new();
        for row in &rows[first..end] {
            if let Some(reason) = &row.review_notice {
                if !warnings.contains(reason) {
                    warnings.push(reason.clone());
                }
            }
        }
        notices.push((!warnings.is_empty()).then(|| warnings.join("\n")));
        let members = rows[first..end]
            .iter()
            .map(|row| row.origin)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        origins.push(members);
        source_spans.push(a.span.canonical_span.start..b.span.canonical_span.end);
        sentences.push(sentence);
        proposals.push(proposal);
        first = end;
    }
    let linear = Subtitle {
        lang: raw.lang.clone(),
        cues,
    };
    linewise_core::validate_subtitle(&linear)
        .map_err(|_| AppError::Invalid("semantic material timeline invalid".into()))?;
    Ok(PreparedSourceMaterial {
        material: Material {
            material_id: prefix.material_id.clone(),
            source_hash: prefix.source_hash.clone(),
            processing_fingerprint: prefix.processing_fingerprint.clone(),
            raw: raw.clone(),
            linear,
            sentences: sentences.clone(),
        },
        proposals,
        original_groups: sentences,
        window_issues,
        notices,
        final_text: Some(FinalTextMetadata {
            origins,
            source_spans,
            retained: vec![],
        }),
    })
}

#[cfg(test)]
mod endpoint_tests {
    use super::*;
    use linewise_core::{acoustic_boundary::TimeRange, sentence_boundary_v2::*};
    #[test]
    fn minimal_cross_cue_boundary_neighborhood_keeps_only_both_adjacent_cues() {
        let cue = |id, start_ms, end_ms, end_estimated, text: &str| SubtitleCue {
            id,
            start_ms,
            end_ms,
            end_estimated,
            text: text.into(),
            words: vec![],
        };
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![
                cue(0, 0, 10_000, false, "Earlier context mentions version 3.0."),
                cue(1, 10_000, 14_000, true, "First target clause."),
                cue(2, 14_000, 18_000, false, "Second target clause."),
            ],
        };
        let plan = source::SourceTextPlan::from_fragments(
            &raw.cues.iter().map(|c| c.text.clone()).collect::<Vec<_>>(),
        );
        let split = plan.source_text.find("Second").unwrap();
        let left_end = plan.source_text[..split].trim_end().len();
        let left = source_row(&plan, 0..left_end, 0, None).unwrap();
        let right = source_row(
            &plan,
            split..plan.source_text.len(),
            left.span.raw_span.end,
            None,
        )
        .unwrap();
        let mut rows = vec![left, right];
        for row in &mut rows {
            project_row(&plan, &raw, row).unwrap();
        }
        assert!(rows[0].end.is_none(), "estimated end still needs evidence");
        let alignment = SemanticAudioAlignment {
            acoustic_refinement: false,
            provider: Arc::new(linewise_providers::transport::UnconfiguredProvider),
            audio_path: "sealed.wav".into(),
            audio_hash: "a".repeat(64),
            sample_rate_hz: 16_000,
            source_frames: 288_000,
            fallback_recipe: None,
        };
        let neighborhood = boundary_neighborhood(&plan, &raw, &rows, 0, &alignment)
            .unwrap()
            .unwrap();
        assert_eq!(
            (neighborhood.scope.start_frame, neighborhood.scope.end_frame),
            (160_000, 288_000)
        );
        assert_eq!(
            neighborhood
                .fragments
                .iter()
                .map(|f| f.text.as_str())
                .collect::<Vec<_>>(),
            ["First target clause.", "Second target clause."]
        );
        assert_eq!(
            rows[0].start,
            Some(0),
            "context clipping does not rewrite existing endpoints"
        );
    }

    #[test]
    fn clipped_context_endpoints_never_become_complete_semantic_sentence_edges() {
        let plan = source::SourceTextPlan::from_text(
            "A complete sentence extends before and after this local context.",
        );
        let row = source_row(&plan, 0..plan.source_text.len(), 0, None).unwrap();
        let mut rows = vec![row];
        let mut fragments = vec![LocalFragment {
            row: 0,
            canonical_span: 2..plan.source_text.len() - 4,
            text: "partial context".into(),
        }];
        let scope = SemanticAlignmentWindow {
            source_text_sha256: "a".repeat(64),
            source_start: 2,
            source_end: plan.source_text.len() - 4,
            start_frame: 16_000,
            end_frame: 32_000,
            sample_rate_hz: 16_000,
        };
        let mut unit = SentenceBoundaryUnitV2 {
            sentence_start: 0,
            sentence_end: 1,
            ctc_evidence: TimeRange {
                start_ms: 20,
                end_ms: 900,
            },
            playback: Some(TimeRange {
                start_ms: 20,
                end_ms: 900,
            }),
            kind: BoundaryKindV2::ReliableCtc,
            start_basis: Some(BoundaryBasisV2::ReliableCtc),
            end_basis: Some(BoundaryBasisV2::ReliableCtc),
            low_word_indices: vec![],
            unresolved_boundaries: vec![],
            issues: vec![],
            coarse_source_sha256: None,
            word_timing_verified: false,
        };
        adopt_semantic_endpoints(&mut rows, &fragments, &unit, &scope, 160_000, 1000);
        assert_eq!((rows[0].start, rows[0].end), (None, None));
        fragments[0].canonical_span = rows[0].span.canonical_span.clone();
        unit.start_basis = Some(BoundaryBasisV2::SourceBoundary);
        unit.end_basis = Some(BoundaryBasisV2::SourceBoundary);
        adopt_semantic_endpoints(&mut rows, &fragments, &unit, &scope, 160_000, 1000);
        assert_eq!(
            (rows[0].start, rows[0].end),
            (None, None),
            "an internal clip edge is not an original source edge"
        );
    }
}

#[cfg(test)]
mod referenced_budget_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Pending(AtomicUsize);
    #[async_trait::async_trait]
    impl RawProvider for Pending {
        fn identity(&self) -> &str {
            "referenced-pending-budget"
        }
        fn capability(&self) -> linewise_providers::transport::DispatchCapability {
            linewise_providers::transport::DispatchCapability::LocalReadOnly
        }
        fn text_batch_capability(&self, mt: bool) -> Option<TextBatchCapability> {
            Some(TextBatchCapability {
                joint: true,
                rewrite: true,
                translate: mt,
            })
        }
        async fn send(
            &self,
            _: &str,
            raw: &[u8],
        ) -> Result<Vec<u8>, linewise_providers::ProviderError> {
            let value: serde_json::Value = serde_json::from_slice(raw).unwrap();
            let units = value["source_units"].as_array().unwrap();
            let size = units
                .iter()
                .map(|unit| unit["text"].as_str().unwrap().chars().count())
                .sum::<usize>();
            assert!(size <= source::MAX_SOURCE_CHARACTERS);
            self.0.fetch_add(1, Ordering::AcqRel);
            Ok(serde_json::to_vec(&serde_json::json!({"schema_version":1,
                "source_binding":value["source_binding"],"sentences":[],
                "pending_tail":{"start":0,"end":units.len()}}))
            .unwrap())
        }
    }
    #[test]
    fn oversized_all_pending_cue_uses_bounded_requests_and_explicit_coarse_original() {
        let provider = Arc::new(Pending(AtomicUsize::new(0)));
        let mut app = App::new(
            linewise_storage::SqliteStores::memory().unwrap(),
            provider.clone(),
        );
        let prefix = Material {
            material_id: "private-budget".into(),
            source_hash: "a".repeat(64),
            processing_fingerprint: "b".repeat(64),
            raw: Subtitle {
                lang: "en".into(),
                cues: vec![],
            },
            linear: Subtitle {
                lang: "en".into(),
                cues: vec![],
            },
            sentences: vec![],
        };
        let spec = CoursePreparationSpec {
            target_language: String::new(),
            translation_recipe:
                linewise_core::course_batches::PreparationTranslationRecipe::NeighborContextV1,
            batch_review: None,
            text_batch_recipe: Some(BatchTextRecipe::ReferencedProcessedTextV6),
        };
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![SubtitleCue {
                id: 0,
                start_ms: 0,
                end_ms: 1000,
                end_estimated: false,
                text: "word ".repeat(2 * source::MAX_SOURCE_CHARACTERS / 5 + 20),
                words: vec![],
            }],
        };
        let primary = futures::executor::block_on(app.prepare_semantic_primary(
            TranscriptBatchInput {
                prefix: &prefix,
                raw,
                degraded_ranges: vec![],
                spec: &spec,
                sentence_policy: None,
                coarse_tail: false,
            },
            true,
            None,
            None,
        ))
        .unwrap();
        assert_eq!(primary.consumed_raw_cues(), 1);
        assert!(primary.retained_raw().cues.is_empty());
        assert!(primary.rows.iter().all(|row| row.coarse));
        assert!(primary.rows.iter().any(|row| row.review_notice.is_some()));
        assert_eq!(provider.0.load(Ordering::Acquire), 3);
    }
}

#[cfg(test)]
mod cue_whitespace_ownership_tests {
    use super::*;
    #[test]
    fn whitespace_intersection_does_not_own_neighboring_speech_or_change_raw_bytes() {
        for spacing in [" ", "\t\r\n", "\u{2003}\u{a0}"] {
            let plan = source::SourceTextPlan::from_fragments(&[
                format!("Alpha.{spacing}"),
                "Beta.".into(),
            ]);
            let split = plan.source_text.find("Beta.").unwrap();
            let left = source_row(&plan, 0..split - 1, 0, None).unwrap();
            let right = source_row(
                &plan,
                split..plan.source_text.len(),
                left.span.raw_span.end,
                None,
            )
            .unwrap();
            assert_eq!(raw_cues(&plan, &right.span.raw_span), Some(1..2));
            assert_eq!(
                format!("{}{}", left.span.raw_text, right.span.raw_text),
                plan.raw_text
            );
            assert_eq!(right.span.raw_span.start, left.span.raw_span.end);
            assert!(right.span.raw_text.starts_with(spacing));
            let spoken_overlap = plan.fragments[0].end - spacing.len() - 1..plan.fragments[1].end;
            assert_eq!(raw_cues(&plan, &spoken_overlap), Some(0..2));
        }
    }

    #[test]
    #[ignore = "requires explicit private saved-original fixture; no network"]
    fn private_saved_151_tail_projection_is_nonempty_without_changing_original_bytes() {
        use linewise_core::processed_text_batch::{ReferencedTextPlan, SourceUnitRange};
        use linewise_providers::{
            cloud_asr::{cloud_asr_provider, CloudAsrConfig, CloudAsrKind},
            config::MemorySecrets,
        };
        let path = std::env::var("LINEWISE_PRIVATE_TAIL_FIXTURE").expect("private fixture path");
        let fixture: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let provider = cloud_asr_provider(
            CloudAsrConfig {
                provider: CloudAsrKind::ElevenLabs,
                endpoint: "https://api.elevenlabs.io/v1/speech-to-text".into(),
                model: "scribe_v2".into(),
                credential_ref: "unused-private-replay".into(),
                timeout_ms: 1000,
            },
            Arc::new(MemorySecrets::default()),
        )
        .unwrap();
        let request = serde_json::to_vec(&serde_json::json!({"operation":"transcribe_audio","audio_path":"unused-saved-original.wav","source_hash":"0".repeat(64),"language":"en"})).unwrap();
        let decoded = provider
            .decode_response_for(&request, fixture["asr"].as_str().unwrap().as_bytes())
            .unwrap();
        let mut raw: Subtitle = serde_json::from_slice(&decoded).unwrap();
        for (id, cue) in raw.cues.iter_mut().enumerate() {
            cue.id = id as u64;
            cue.start_ms += 600_000;
            cue.end_ms += 600_000;
            for word in &mut cue.words {
                word.start_ms += 600_000;
                word.end_ms += 600_000;
            }
        }
        assert_eq!(raw.cues.len(), 1434);
        let original_bytes = serde_json::to_vec(&raw).unwrap();
        let plan = source::SourceTextPlan::from_fragments(
            &raw.cues
                .iter()
                .map(|cue| cue.text.clone())
                .collect::<Vec<_>>(),
        );
        let view = ReferencedTextPlan::from_source_plan(&source::SourceTextPlan::from_text(
            &plan.source_text,
        ));
        assert_eq!(view.units.len(), 1462);
        let response = &fixture["primary"];
        assert_eq!(response["sentences"].as_array().unwrap().len(), 151);
        let mut rows = vec![];
        let mut raw_start = 0;
        for sentence in response["sentences"].as_array().unwrap() {
            let range: SourceUnitRange =
                serde_json::from_value(sentence["source_range"].clone()).unwrap();
            let span = view.span(range).unwrap();
            let row = source_row(&plan, span.canonical_span, raw_start, None).unwrap();
            raw_start = row.span.raw_span.end;
            rows.push(row);
        }
        let tail: SourceUnitRange =
            serde_json::from_value(response["pending_tail"].clone()).unwrap();
        assert_eq!((tail.start, tail.end), (1434, 1462));
        let span = view.span(tail).unwrap();
        let mut row = source_row(&plan, span.canonical_span, raw_start, None).unwrap();
        row.coarse = true;
        rows.push(row);
        assert_eq!(
            rows.iter()
                .map(|row| row.span.raw_text.as_str())
                .collect::<String>(),
            plan.raw_text
        );
        let cut = referenced_owned_prefix(&plan, &raw, &mut rows).unwrap();
        assert!(cut > 0 && cut < raw.cues.len());
        assert!(!rows.is_empty() && rows.len() <= 151);
        assert_eq!(serde_json::to_vec(&raw).unwrap(), original_bytes);
        let mut rejoined = raw.cues[..cut].to_vec();
        rejoined.extend_from_slice(&raw.cues[cut..]);
        assert_eq!(rejoined, raw.cues);
        println!(
            "PRIVATE_CUE_OWNERSHIP cues={} units={} owned_cues={} retained_cues={} kept_sentences={}",
            raw.cues.len(),
            view.units.len(),
            cut,
            raw.cues.len() - cut,
            rows.len()
        );
    }
}

#[cfg(test)]
mod acoustic_degradation_tests {
    use super::*;
    use linewise_core::WordSpan;
    use linewise_providers::{NotSentCause, ProviderError};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn not_sent(code: &str) -> ProviderError {
        ProviderError::NotSent {
            cause: NotSentCause::InvalidInput {
                detail: code.into(),
            },
        }
    }
    fn fixture(mapped: bool) -> (source::SourceTextPlan, Subtitle, Vec<Row>) {
        let text = "one two three four five";
        let words = [
            ("one", 100, 200),
            ("two", 150, 250),
            ("three", 350, 450),
            ("four", 800, 1100),
            ("five", 700, 800),
        ]
        .into_iter()
        .map(|(text, start_ms, end_ms)| WordSpan {
            text: text.into(),
            start_ms,
            end_ms,
            confidence: Some(0.9),
        })
        .collect::<Vec<_>>();
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![SubtitleCue {
                id: 0,
                start_ms: 0,
                end_ms: 1000,
                end_estimated: false,
                text: text.into(),
                words: words.clone(),
            }],
        };
        let plan = source::SourceTextPlan::from_fragments(&[text.into()]);
        let mut row = source_row(&plan, 0..text.len(), 0, None).unwrap();
        row.start = Some(0);
        row.end = Some(1000);
        row.words = words;
        row.word_sources = mapped.then(|| vec![0..3, 4..7, 8..13, 14..18, 19..23]);
        row.translation = Some("一二三四五".into());
        (plan, raw, vec![row])
    }
    #[test]
    fn invalid_derived_words_retain_good_clocks_and_paired_source_maps() {
        for mapped in [false, true] {
            let (plan, raw, mut rows) = fixture(mapped);
            let original = raw.clone();
            retain_reliable_row_anchors(&mut rows[0]).unwrap();
            assert_eq!(
                rows[0].words,
                vec![
                    raw.cues[0].words[0].clone(),
                    raw.cues[0].words[2].clone(),
                    raw.cues[0].words[4].clone()
                ]
            );
            assert_eq!(rows[0].word_sources, Some(vec![0..3, 8..13, 19..23]));
            assert_eq!(rows[0].translation.as_deref(), Some("一二三四五"));
            assert_eq!(raw, original);
            assert!(!rows[0].coarse);
            assert!(rows[0]
                .review_notice
                .as_ref()
                .unwrap()
                .contains("silero_invalid_word_anchor"));
            let empty = Subtitle {
                lang: "en".into(),
                cues: vec![],
            };
            let prefix = Material {
                material_id: "acoustic-words".into(),
                source_hash: "a".repeat(64),
                processing_fingerprint: "b".repeat(64),
                raw: empty.clone(),
                linear: empty,
                sentences: vec![],
            };
            let prepared = materialize(&prefix, &raw, &plan, rows, vec![]).unwrap();
            assert_eq!(prepared.material.raw, original);
            assert_eq!(prepared.material.linear.cues[0].words.len(), 3);
            assert_eq!(
                prepared.proposals[0].translation.as_deref(),
                Some("一二三四五")
            );
            assert!(matches!(&prepared.proposals[0].word_timing_policy,
                Some(linewise_core::mute::WordTimingPolicy::SourceMappedPartialV2 { word_source_bytes,.. })
                if word_source_bytes == &vec![0..3,8..13,19..23]));
        }
    }
    struct Failure {
        error: ProviderError,
        calls: AtomicUsize,
    }
    #[async_trait::async_trait]
    impl RawProvider for Failure {
        fn identity(&self) -> &str {
            "acoustic-degradation-fixture-v1"
        }
        fn capability(&self) -> linewise_providers::transport::DispatchCapability {
            linewise_providers::transport::DispatchCapability::LocalReadOnly
        }
        async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let input: crate::text_import::LocalAcousticRequest =
                serde_json::from_slice(bytes).unwrap();
            assert!(linewise_core::validate_subtitle(&input.subtitle).is_ok());
            assert_eq!(input.subtitle.cues[0].words.len(), 3);
            Err(self.error.clone())
        }
    }
    #[test]
    fn acoustic_known_not_sent_retains_text_translation_and_other_words() {
        futures::executor::block_on(async {
            for code in [
                "silero_invalid_source_anchors",
                "silero_runtime_unavailable",
                "silero_model_unavailable",
                "silero_requires_word_anchors",
            ] {
                let provider = Arc::new(Failure {
                    error: not_sent(code),
                    calls: AtomicUsize::new(0),
                });
                let app = App::new(
                    linewise_storage::SqliteStores::memory().unwrap(),
                    provider.clone(),
                );
                let (plan, raw, mut rows) = fixture(true);
                let alignment = SemanticAudioAlignment {
                    provider: provider.clone(),
                    acoustic_refinement: true,
                    audio_path: "sealed.wav".into(),
                    audio_hash: "a".repeat(64),
                    sample_rate_hz: 16000,
                    source_frames: 16000,
                    fallback_recipe: None,
                };
                app.refine_reliable_semantic_audio(&plan, &raw, &mut rows, &alignment, 0)
                    .await
                    .unwrap();
                assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
                assert_eq!(rows[0].span.source_text, "one two three four five");
                assert_eq!(rows[0].translation.as_deref(), Some("一二三四五"));
                assert_eq!((rows[0].start, rows[0].end), (Some(0), Some(1000)));
                assert_eq!(rows[0].words.len(), 3);
                assert_eq!(rows[0].word_sources, Some(vec![0..3, 8..13, 19..23]));
                assert!(rows[0].review_notice.as_ref().unwrap().contains(code));
            }
        });
    }
    #[test]
    fn optional_local_audio_keeps_unknown_cancellation_identity_and_storage_strict() {
        for error in [
            AppError::Cancelled,
            AppError::Provider(ProviderError::Cancelled),
            AppError::Ambiguous("pending runtime".into()),
            AppError::Provider(ProviderError::Ambiguous {
                task_ref: "pending".into(),
            }),
            AppError::Storage(linewise_core::ports::StorageError::Io("unavailable".into())),
            AppError::Invalid("source identity changed".into()),
            AppError::ResponseFormat("damaged original".into()),
            AppError::Provider(not_sent("alignment_model_changed")),
            AppError::Provider(not_sent("silero_pcm_identity_changed")),
            AppError::Provider(not_sent("silero_storage_unavailable")),
            AppError::Provider(not_sent("silero_invalid_identity")),
            AppError::Provider(not_sent("silero_stage_failed")),
            AppError::Provider(not_sent("silero_runtime_unavailable C:/secret/key")),
            AppError::Provider(not_sent("unknown")),
        ] {
            assert!(optional_local_audio_failure(error).is_err());
        }
        let detailed = linewise_providers::transport::ProviderFailure {
            error: not_sent("silero_runtime_unavailable"),
            details: None,
        };
        assert_eq!(
            optional_local_audio_failure(AppError::ProviderDetailed(detailed)).unwrap(),
            "not_sent.invalid_input：silero_runtime_unavailable"
        );
        assert!(!optional_acoustic_reason("unknown C:/secret/key"));
    }
}
