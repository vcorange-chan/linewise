//! V5: semantic raw text first; acoustic evidence is resolved afterwards.
use super::*;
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
    pub audio_path: String,
    pub audio_hash: String,
    pub sample_rate_hz: u32,
    pub source_frames: u64,
    pub fallback_recipe:
        Option<linewise_core::semantic_audio_identity::SemanticAlignmentFallbackRecipe>,
}
#[path = "text_batch_boundary_search.rs"]
mod boundary_search;
use boundary_search::BoundarySearch;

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
struct Row {
    span: source::SourceSentenceSpan,
    script: Option<EditScript>,
    translation: Option<String>,
    auxiliary_issue: AuxiliaryIssue,
    failure: Option<String>,
    start: Option<u64>,
    end: Option<u64>,
    words: Vec<linewise_core::WordSpan>,
    coarse: bool,
    join_previous: bool,
    review_notice: Option<String>,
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
        .filter(|(_, r)| r.start < range.end && range.start < r.end)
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
        coarse: false,
        join_previous: false,
        review_notice: None,
    })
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
        if input.spec.text_batch_recipe == Some(BatchTextRecipe::SemanticTextFirstV5) {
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
        if input.spec.text_batch_recipe == Some(BatchTextRecipe::SemanticTextFirstV5) {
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
            self.align_semantic_rows(&plan, &evidence, &mut rows, &alignment)
                .await?;
        }
        for row in &mut rows {
            if let Some(script) = row.script.take() {
                match bind_text_edits(row, script) {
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
        report(self, CourseBatchStage::Verification, StageActivity::WaitingForProvider, 0, review_total);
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
        report(self, CourseBatchStage::Verification,
            if result.is_ok() { StageActivity::Completed } else { StageActivity::Failed },
            if result.is_ok() { review_total } else { 0 }, review_total);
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
            let mut search = alignment
                .fallback_recipe
                .map(|_| BoundarySearch::new(plan, raw));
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
                let response = crate::local_provider::execute_local::<
                    SemanticAlignmentWindowResponse,
                >(&*self.stores.checkpoints, &*provider, &bytes)
                .await;
                self.check_cancelled()?;
                let response = match response {
                    Err(AppError::Provider(linewise_providers::ProviderError::Cancelled)) => {
                        return Err(AppError::Cancelled)
                    }
                    Err(AppError::ProviderDetailed(failure))
                        if matches!(
                            failure.error,
                            linewise_providers::ProviderError::Cancelled
                        ) =>
                    {
                        return Err(AppError::Cancelled)
                    }
                    other => other?,
                };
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
    let evidence = crate::offline_audio::word_ranges(&cue);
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
        op.ts = Some(WordSpanRange {
            from_word: first as u32,
            to_word: (last + 1) as u32,
        });
        op.grounded = Some(true);
    }
    Ok(script)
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
            Proposal{sentence:sentence.clone(),script:None,translation,failure:None,auxiliary_issue:AuxiliaryIssue{edit_error:(!unedited).then(||"语义句已保留，但缺少可靠内部声音切点；连为原文粗播放块，清洗候选仅保留为原件".into()),translation_error:None}}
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
