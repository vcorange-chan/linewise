//! Bounded semantic requests. Original cue/text partitions and legacy replay
//! remain independent of provider dispatch; all responses go through executor.
use crate::{
    cancellation::CancellationToken, contract::SentenceGrouping, executor,
    text_import::TextSegmentation, AppError,
};
use linewise_core::{
    cachekey::content_hash,
    dispatch_audit::{retry_decision, DispatchAuditEvent, RetryDecision},
    ports::{CheckpointRepo, StorageError},
    resegment, segment_cues, DispatchStep, Subtitle, SubtitleCue,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use serde::{Deserialize, Serialize};
use std::{
    ops::Range,
    time::{SystemTime, UNIX_EPOCH},
};
use unicode_segmentation::UnicodeSegmentation;

pub(crate) const MAX_CUES: usize = 64;
pub(crate) const MAX_CHARACTERS: usize = 4096;
pub(crate) const MAX_REQUEST_BYTES: usize = 32 * 1024;
const CONTEXT_CHARACTERS: usize = 128;
#[path = "grouping_v2.rs"]
mod cue_v2;

#[derive(Serialize)]
struct LegacyCueRequest<'a> {
    operation: &'static str,
    processing_version: u32,
    language: &'a str,
    cues: &'a [SubtitleCue],
}
#[derive(Serialize)]
struct LegacyTextRequest<'a> {
    operation: &'static str,
    mode: &'static str,
    processing_version: u32,
    language: &'a str,
    text: &'a str,
}
#[derive(Serialize)]
struct Window<'a> {
    version: u32,
    parent_request_hash: &'a str,
    start: usize,
    end: usize,
}
#[derive(Serialize)]
struct Fragment<'a> {
    index: usize,
    text: &'a str,
}
#[derive(Serialize)]
struct CueRequest<'a> {
    operation: &'static str,
    mode: &'static str,
    processing_version: u32,
    language: &'a str,
    window: Window<'a>,
    cues: Vec<Fragment<'a>>,
}
#[derive(Serialize)]
struct TextRequest<'a> {
    operation: &'static str,
    mode: &'static str,
    processing_version: u32,
    language: &'a str,
    window: Window<'a>,
    text: &'a str,
    context_before: &'a str,
    context_after: &'a str,
}
#[derive(Serialize)]
struct SeamRequest<'a> {
    operation: &'static str,
    mode: &'static str,
    processing_version: u32,
    seam_version: u32,
    language: &'a str,
    parent_request_hash: &'a str,
    boundary_kind: &'static str,
    boundary: usize,
    left_sentences: &'a [&'a str],
    right_sentences: &'a [&'a str],
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum SeamDecision {
    Merge,
    Keep,
    Insufficient,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeamResponse {
    decision: SeamDecision,
}
struct SeamPlan {
    /// Edge between original output groups, independent of earlier decisions.
    edge: usize,
    /// No request is sent when complete context cannot fit. Its original edge
    /// can still be retained as an explicitly uncertain coarse block.
    bytes: Option<Vec<u8>>,
}
/// Half-open cue indices are relative to the batch's linear transcript;
/// audio times remain on the source timeline. Raw evidence stays in the journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioBatchWindowIssue {
    pub first_cue_index: usize,
    pub end_cue_index: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub task_id: String,
    pub reason: String,
}
impl AudioBatchWindowIssue {
    pub fn review_notice(&self) -> String {
        format!("语义划句窗口 [{}..{})／{}..{}ms 未采用模型候选：{}；保留原文原声粗范围，句界待核对；证据任务 {}",
            self.first_cue_index,self.end_cue_index,self.start_ms,self.end_ms,self.reason,self.task_id)
    }
}
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CueGrouping {
    pub groups: Vec<Vec<usize>>,
    /// Original cue indices immediately to the right of unconfirmed seams.
    pub uncertain_boundaries: Vec<usize>,
    pub coarse_ranges: Vec<Range<usize>>,
    pub window_issues: Vec<AudioBatchWindowIssue>,
}
pub(crate) struct TextGrouping {
    pub sentences: Vec<String>,
    pub uncertain_seams: bool,
}
#[derive(Default)]
struct SeamOutcome {
    merge_edges: Vec<usize>,
    uncertain_edges: Vec<usize>,
}
struct SeamBoundary {
    kind: &'static str,
    position: usize,
    edge: usize,
}

/// Overlap is complete confirmed sentences, never clipped character prefixes.
/// Plan every seam before dispatch so a known impossible seam costs no requests.
fn seam_plan(
    language: &str,
    parent: &str,
    boundary: SeamBoundary,
    left: &[&str],
    right: &[&str],
) -> Result<SeamPlan, AppError> {
    for (left_count, right_count) in [(2, 2), (1, 2), (2, 1), (1, 1)] {
        let left = &left[left.len().saturating_sub(left_count)..];
        let right = &right[..right.len().min(right_count)];
        if left.is_empty()
            || right.is_empty()
            || left.iter().all(|s| s.trim().is_empty())
            || right.iter().all(|s| s.trim().is_empty())
            || left
                .iter()
                .chain(right)
                .map(|s| s.chars().count())
                .sum::<usize>()
                > MAX_CHARACTERS
        {
            continue;
        }
        let bytes = json(&SeamRequest {
            operation: "group_fragments",
            mode: "grouping_seam",
            processing_version: 1,
            seam_version: 1,
            language,
            parent_request_hash: parent,
            boundary_kind: boundary.kind,
            boundary: boundary.position,
            left_sentences: left,
            right_sentences: right,
        })?;
        if bytes.len() <= MAX_REQUEST_BYTES {
            return Ok(SeamPlan {
                edge: boundary.edge,
                bytes: Some(bytes),
            });
        }
    }
    Ok(SeamPlan {
        edge: boundary.edge,
        bytes: None,
    })
}

fn optional_seam_failure(
    error: &AppError,
    journal: &dyn CheckpointRepo,
    task: &str,
    bytes: &[u8],
) -> Result<bool, AppError> {
    match error {
        AppError::ResponseFormat(_) | AppError::Ambiguous(_) => Ok(true),
        AppError::Provider(ProviderError::Cancelled) => Ok(false),
        AppError::ProviderDetailed(failure) if failure.error == ProviderError::Cancelled => {
            Ok(false)
        }
        AppError::Provider(_) | AppError::ProviderDetailed(_) => Ok(true),
        // Historical code-only permanent rejections are projected by executor
        // as Invalid. Only their exact typed receipt can authorize this local
        // fallback; changed requests/raw or other invalid state remain strict.
        AppError::Invalid(_) => {
            let Some(checkpoint) = journal.latest(task)? else {
                return Ok(false);
            };
            if checkpoint.step != DispatchStep::Sent
                || checkpoint.request_hash != content_hash(bytes)
            {
                return Ok(false);
            }
            let audit = match journal.dispatch_audit(task) {
                Ok(audit) => audit,
                Err(StorageError::Unsupported) => return Ok(false),
                Err(error) => return Err(error.into()),
            };
            Ok(audit.last().is_some_and(|entry| {
                matches!(entry.event, DispatchAuditEvent::PermanentRejected { .. })
            }))
        }
        AppError::Storage(_) | AppError::Cancelled | AppError::TextStageFailure { .. } => Ok(false),
    }
}

async fn seam_decisions(
    journal: &dyn CheckpointRepo,
    provider: &dyn RawProvider,
    plans: &[SeamPlan],
    cancel: &CancellationToken,
    mut progress: impl FnMut(u8),
) -> Result<SeamOutcome, AppError> {
    let mut outcome = SeamOutcome::default();
    for (index, plan) in plans.iter().enumerate() {
        active(cancel)?;
        let decision = if let Some(bytes) = &plan.bytes {
            let task = task_id(provider, bytes);
            let response: Result<SeamResponse, _> =
                executor::execute(journal, provider, &task, bytes).await;
            // Raw is durable before decode, including cancellation in flight.
            active(cancel)?;
            match response {
                Ok(response) => Some(response.decision),
                Err(error) if optional_seam_failure(&error, journal, &task, bytes)? => None,
                Err(error) => return Err(error),
            }
        } else {
            None
        };
        match decision {
            Some(SeamDecision::Merge) => outcome.merge_edges.push(plan.edge),
            Some(SeamDecision::Keep) => {}
            Some(SeamDecision::Insufficient) | None => {
                // A coarse union preserves both original ranges and all text.
                // It is not a claim that this is one confirmed whole sentence.
                outcome.merge_edges.push(plan.edge);
                outcome.uncertain_edges.push(plan.edge);
            }
        }
        progress((70 + (index + 1) * 29 / plans.len()) as u8);
    }
    Ok(outcome)
}

fn merge_groups<T>(groups: Vec<Vec<T>>, edges: &[usize]) -> Vec<Vec<T>> {
    let mut result: Vec<Vec<T>> = vec![];
    let mut edge_iter = edges.iter().copied().peekable();
    for (index, group) in groups.into_iter().enumerate() {
        if edge_iter.peek().copied() == Some(index) && !result.is_empty() {
            result.last_mut().unwrap().extend(group);
            edge_iter.next();
        } else {
            result.push(group);
        }
    }
    result
}
fn json(value: &impl Serialize) -> Result<Vec<u8>, AppError> {
    serde_json::to_vec(value).map_err(|e| AppError::Invalid(e.to_string()))
}
fn bounded_json(value: &impl Serialize) -> Result<Vec<u8>, AppError> {
    let bytes = json(value)?;
    if bytes.len() > MAX_REQUEST_BYTES {
        return Err(AppError::Invalid(
            "semantic request exceeds bounded window".into(),
        ));
    }
    Ok(bytes)
}
fn task_id(provider: &dyn RawProvider, bytes: &[u8]) -> String {
    content_hash(format!("{}:{}", provider.identity(), content_hash(bytes)).as_bytes())
}
fn active(cancel: &CancellationToken) -> Result<(), AppError> {
    if cancel.is_cancelled() {
        Err(AppError::Cancelled)
    } else {
        Ok(())
    }
}

/// Return true only when a recorded legacy response must be replayed. Never
/// bypass an old unknown send by inventing new chunk task IDs.
fn legacy_response_or_safe_migration(
    journal: &dyn CheckpointRepo,
    legacy_task: &str,
    bytes: &[u8],
) -> Result<bool, AppError> {
    let Some(checkpoint) = journal.latest(legacy_task)? else {
        return Ok(false);
    };
    if checkpoint.request_hash != content_hash(bytes) {
        return Err(AppError::Invalid(
            "legacy semantic request identity changed".into(),
        ));
    }
    if checkpoint.step.rank() >= DispatchStep::ResponsePersisted.rank() {
        return Ok(true);
    }
    if checkpoint.step != DispatchStep::Sent {
        return Err(AppError::Ambiguous(legacy_task.into()));
    }
    let entries = match journal.dispatch_audit(legacy_task) {
        Ok(entries) => entries,
        Err(StorageError::Unsupported) => return Err(AppError::Ambiguous(legacy_task.into())),
        Err(error) => return Err(error.into()),
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            duration.as_millis().min(i64::MAX as u128) as i64
        });
    match retry_decision(&entries, now) {
        RetryDecision::Allowed { .. } => Ok(false),
        RetryDecision::WaitUntil(deadline) => Err(AppError::Provider(ProviderError::RateLimited {
            retry_after: Some(deadline.saturating_sub(now).max(0) as u64),
        })),
        RetryDecision::Terminal => Err(executor::terminal_failure(
            &entries,
            "legacy semantic dispatch is terminal",
        )),
        RetryDecision::Ambiguous => Err(AppError::Ambiguous(legacy_task.into())),
    }
}

fn sentence_boundary(text: &str) -> bool {
    text.trim_end()
        .chars()
        .last()
        .is_some_and(|c| matches!(c, '.' | '!' | '?' | '。' | '！' | '？' | '…'))
}
/// Cue boundaries are real timing evidence. An over-budget single cue cannot
/// have any other valid index partition than singleton; core later resegments
/// it with word evidence or retains an explicitly degraded coarse sentence.
pub(crate) fn cue_windows(cues: &[SubtitleCue]) -> Vec<Range<usize>> {
    let mut windows = vec![];
    let mut start = 0;
    while start < cues.len() {
        let mut end = start;
        let mut characters = 0;
        let mut preferred = [None; 3];
        while end < cues.len() && end - start < MAX_CUES {
            let count = cues[end].text.chars().count();
            if end > start && characters + count > MAX_CHARACTERS {
                break;
            }
            characters += count;
            end += 1;
            let text = &cues[end - 1].text;
            if text.contains("\n\n") || text.contains("\r\n\r\n") {
                preferred[2] = Some(end);
            }
            if text.contains('\n') {
                preferred[1] = Some(end);
            }
            if sentence_boundary(text) {
                preferred[0] = Some(end);
            }
            if characters > MAX_CHARACTERS {
                break;
            }
        }
        if end < cues.len() {
            if let Some(boundary) = preferred
                .into_iter()
                .rev()
                .flatten()
                .find(|boundary| *boundary - start >= (end - start).div_ceil(2))
            {
                end = boundary;
            }
        }
        windows.push(start..end);
        start = end;
    }
    windows
}

pub(crate) async fn group_cues(
    journal: &dyn CheckpointRepo,
    provider: &dyn RawProvider,
    subtitle: &Subtitle,
    cancel: &CancellationToken,
    mut progress: impl FnMut(u8),
) -> Result<CueGrouping, AppError> {
    active(cancel)?;
    if subtitle.cues.is_empty() {
        return Err(AppError::Invalid("no subtitle cues".into()));
    }
    if provider.cue_grouping_version() == 2
        && (provider.cue_grouping_can_upgrade()
            || !cue_v2::has_v1_evidence(journal, provider, subtitle)?)
    {
        return cue_v2::group(journal, provider, subtitle, cancel, progress).await;
    } // Field order and processing_version deliberately match the pre-window DTO.
    let legacy = json(&LegacyCueRequest {
        operation: "group_fragments",
        processing_version: 1,
        language: &subtitle.lang,
        cues: &subtitle.cues,
    })?;
    let legacy_task = task_id(provider, &legacy);
    let legacy_fits = subtitle.cues.len() <= MAX_CUES
        && subtitle
            .cues
            .iter()
            .map(|cue| cue.text.chars().count())
            .sum::<usize>()
            <= MAX_CHARACTERS
        && legacy.len() <= MAX_REQUEST_BYTES;
    if legacy_fits
        || legacy_response_or_safe_migration(journal, &legacy_task, &legacy)
            .map_err(|e| text_failure(journal, &legacy_task, e))?
    {
        let grouping: SentenceGrouping =
            executor::execute(journal, provider, &legacy_task, &legacy)
                .await
                .map_err(|e| text_failure(journal, &legacy_task, e))?;
        active(cancel)?;
        segment_cues(&subtitle.cues, &grouping.groups).map_err(|e| {
            text_failure(
                journal,
                &legacy_task,
                AppError::ResponseFormat(format!(
                    "grouping coverage: {}",
                    e.diagnostic(&grouping.groups, subtitle.cues.len())
                )),
            )
        })?;
        return Ok(CueGrouping {
            groups: grouping.groups,
            uncertain_boundaries: vec![],
            coarse_ranges: vec![],
            window_issues: vec![],
        });
    }
    let parent = content_hash(&legacy);
    drop(legacy);
    let mut groups = vec![];
    let mut boundaries = vec![];
    for range in cue_windows(&subtitle.cues) {
        active(cancel)?;
        if range.len() == 1 {
            groups.push(vec![range.start]);
        } else {
            let bytes = bounded_json(&CueRequest {
                operation: "group_fragments",
                mode: "bounded_cues",
                processing_version: 1,
                language: &subtitle.lang,
                window: Window {
                    version: 1,
                    parent_request_hash: &parent,
                    start: range.start,
                    end: range.end,
                },
                cues: subtitle.cues[range.clone()]
                    .iter()
                    .enumerate()
                    .map(|(index, cue)| Fragment {
                        index,
                        text: &cue.text,
                    })
                    .collect(),
            })?;
            let request_task = task_id(provider, &bytes);
            let grouping: SentenceGrouping =
                executor::execute(journal, provider, &request_task, &bytes)
                    .await
                    .map_err(|e| text_failure(journal, &request_task, e))?;
            active(cancel)?;
            segment_cues(&subtitle.cues[range.clone()], &grouping.groups).map_err(|e| {
                text_failure(
                    journal,
                    &request_task,
                    AppError::ResponseFormat(format!(
                        "grouping coverage: {}",
                        e.diagnostic(&grouping.groups, range.len())
                    )),
                )
            })?;
            groups.extend(
                grouping
                    .groups
                    .into_iter()
                    .map(|group| group.into_iter().map(|index| range.start + index).collect()),
            );
        }
        boundaries.push((range.end, groups.len()));
        let percent = range.end.saturating_mul(70) / subtitle.cues.len();
        if percent > 0 {
            progress(percent as u8);
        }
    }
    let sentences =
        segment_cues(&subtitle.cues, &groups).map_err(|e| AppError::Invalid(e.to_string()))?;
    let sentences =
        resegment(&subtitle.cues, &sentences).map_err(|e| AppError::Invalid(e.to_string()))?;
    let mut plans = vec![];
    for &(position, edge) in boundaries.iter().take(boundaries.len().saturating_sub(1)) {
        let split = sentences.partition_point(|s| (s.last_cue_index as usize) < position);
        let left = sentences[split.saturating_sub(2)..split]
            .iter()
            .map(|s| s.raw_text.as_str())
            .collect::<Vec<_>>();
        let right = sentences[split..(split + 2).min(sentences.len())]
            .iter()
            .map(|s| s.raw_text.as_str())
            .collect::<Vec<_>>();
        plans.push(seam_plan(
            &subtitle.lang,
            &parent,
            SeamBoundary {
                kind: "cue_index",
                position,
                edge,
            },
            &left,
            &right,
        )?);
    }
    let outcome = seam_decisions(journal, provider, &plans, cancel, &mut progress).await?;
    let uncertain_boundaries = outcome
        .uncertain_edges
        .iter()
        .map(|&edge| groups[edge][0])
        .collect();
    let groups = merge_groups(groups, &outcome.merge_edges);
    segment_cues(&subtitle.cues, &groups).map_err(|e| AppError::Invalid(e.to_string()))?;
    Ok(CueGrouping {
        groups,
        uncertain_boundaries,
        coarse_ranges: vec![],
        window_issues: vec![],
    })
}

/// Exact UTF-8 ranges with grapheme boundaries. Extremely large single
/// graphemes are rejected so the caller can persist a real reading draft.
pub(crate) fn text_windows(text: &str) -> Result<Vec<Range<usize>>, AppError> {
    let mut windows = vec![];
    let mut start = 0;
    while start < text.len() {
        let mut end = start;
        let mut characters = 0;
        let mut preferred = [None; 4];
        for (offset, grapheme) in text[start..].grapheme_indices(true) {
            let count = grapheme.chars().count();
            if characters + count > MAX_CHARACTERS {
                break;
            }
            characters += count;
            end = start + offset + grapheme.len();
            if grapheme.chars().any(char::is_whitespace) {
                preferred[0] = Some(end);
            }
            if sentence_boundary(grapheme) {
                preferred[1] = Some(end);
            }
            if grapheme.contains('\n') {
                preferred[2] = Some(end);
            }
            if text[start..end].ends_with("\n\n") || text[start..end].ends_with("\r\n\r\n") {
                preferred[3] = Some(end);
            }
        }
        if end == start {
            return Err(AppError::Invalid(
                "one Unicode grapheme exceeds semantic window".into(),
            ));
        }
        if end < text.len() {
            if let Some(boundary) = preferred
                .into_iter()
                .rev()
                .flatten()
                .find(|boundary| *boundary - start >= (end - start) / 2)
            {
                end = boundary;
            }
        }
        windows.push(start..end);
        start = end;
    }
    Ok(windows)
}
fn context_before(text: &str, offset: usize) -> &str {
    let mut start = offset;
    let mut characters = 0;
    for (position, grapheme) in text[..offset].grapheme_indices(true).rev() {
        let count = grapheme.chars().count();
        if characters + count > CONTEXT_CHARACTERS {
            break;
        }
        characters += count;
        start = position;
    }
    &text[start..offset]
}
fn context_after(text: &str, offset: usize) -> &str {
    let mut end = offset;
    let mut characters = 0;
    for (position, grapheme) in text[offset..].grapheme_indices(true) {
        let count = grapheme.chars().count();
        if characters + count > CONTEXT_CHARACTERS {
            break;
        }
        characters += count;
        end = offset + position + grapheme.len();
    }
    &text[offset..end]
}
fn validate_text(response: &TextSegmentation, source: &str) -> Result<(), AppError> {
    if response.sentences.is_empty()
        || response.sentences.iter().any(String::is_empty)
        || response.sentences.concat() != source
    {
        return Err(AppError::Invalid(
            "semantic slices changed original text".into(),
        ));
    }
    Ok(())
}
pub(crate) async fn segment_text(
    journal: &dyn CheckpointRepo,
    provider: &dyn RawProvider,
    text: &str,
    language: &str,
    cancel: &CancellationToken,
    mut progress: impl FnMut(u8),
) -> Result<TextGrouping, AppError> {
    active(cancel)?;
    let legacy = json(&LegacyTextRequest {
        operation: "group_fragments",
        mode: "untimed_text",
        processing_version: 1,
        language,
        text,
    })?;
    let legacy_task = task_id(provider, &legacy);
    if (text.chars().count() <= MAX_CHARACTERS && legacy.len() <= MAX_REQUEST_BYTES)
        || legacy_response_or_safe_migration(journal, &legacy_task, &legacy)
            .map_err(|e| text_failure(journal, &legacy_task, e))?
    {
        let result: TextSegmentation = executor::execute(journal, provider, &legacy_task, &legacy)
            .await
            .map_err(|e| text_failure(journal, &legacy_task, e))?;
        active(cancel)?;
        validate_text(&result, text)?;
        return Ok(TextGrouping {
            sentences: result.sentences,
            uncertain_seams: false,
        });
    }
    let parent = content_hash(&legacy);
    drop(legacy);
    let mut sentences = vec![];
    let mut boundaries = vec![];
    for range in text_windows(text)? {
        active(cancel)?;
        let body = &text[range.clone()];
        let bytes = bounded_json(&TextRequest {
            operation: "group_fragments",
            mode: "untimed_text",
            processing_version: 1,
            language,
            window: Window {
                version: 1,
                parent_request_hash: &parent,
                start: range.start,
                end: range.end,
            },
            text: body,
            context_before: context_before(text, range.start),
            context_after: context_after(text, range.end),
        })?;
        let result: TextSegmentation =
            executor::execute(journal, provider, &task_id(provider, &bytes), &bytes).await?;
        active(cancel)?;
        validate_text(&result, body)?;
        sentences.extend(result.sentences);
        boundaries.push((range.end, sentences.len()));
        let percent = range.end.saturating_mul(70) / text.len();
        if percent > 0 {
            progress(percent as u8);
        }
    }
    let mut plans = vec![];
    for &(position, edge) in boundaries.iter().take(boundaries.len().saturating_sub(1)) {
        let left = sentences[edge.saturating_sub(2)..edge]
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        let right = sentences[edge..(edge + 2).min(sentences.len())]
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        plans.push(seam_plan(
            language,
            &parent,
            SeamBoundary {
                kind: "utf8_offset",
                position,
                edge,
            },
            &left,
            &right,
        )?);
    }
    let outcome = seam_decisions(journal, provider, &plans, cancel, &mut progress).await?;
    let sentences = merge_groups(
        sentences.into_iter().map(|s| vec![s]).collect(),
        &outcome.merge_edges,
    )
    .into_iter()
    .map(|s| s.concat())
    .collect();
    let result = TextSegmentation { sentences };
    validate_text(&result, text)?;
    Ok(TextGrouping {
        sentences: result.sentences,
        uncertain_seams: !outcome.uncertain_edges.is_empty(),
    })
}

fn text_failure(journal: &dyn CheckpointRepo, task: &str, error: AppError) -> AppError {
    text_failure_version(journal, task, error, 1)
}
fn text_failure_version(
    journal: &dyn CheckpointRepo,
    task: &str,
    error: AppError,
    cue_grouping_version: u32,
) -> AppError {
    let optional = match &error {
        AppError::Provider(ProviderError::Cancelled) => false,
        AppError::ProviderDetailed(f) if f.error == ProviderError::Cancelled => false,
        AppError::Provider(_)
        | AppError::ProviderDetailed(_)
        | AppError::ResponseFormat(_)
        | AppError::Ambiguous(_) => true,
        _ => false,
    };
    if optional {
        let actual = match journal.latest(task) {
            Ok(Some(cp)) => cp.task_id,
            Ok(None) => task.into(),
            Err(e) => return AppError::Storage(e),
        };
        AppError::TextStageFailure {
            task_id: actual,
            cue_grouping_version,
            cause: Box::new(error),
        }
    } else {
        error
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use linewise_storage::SqliteStores;
    use serde_json::{json, Value};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    };

    #[derive(Clone, Copy)]
    enum Failure {
        None,
        Ambiguous,
        NotSent,
        RateLimited,
        InvalidPartition,
    }
    struct Fixture {
        calls: AtomicUsize,
        requests: Mutex<Vec<(String, Vec<u8>)>>,
        failure: Failure,
        fail_at: usize,
        cancel_after_first: Option<CancellationToken>,
        seam_decision: &'static str,
        whole_text: bool,
    }
    impl Fixture {
        fn new(failure: Failure, fail_at: usize) -> Self {
            Self {
                calls: AtomicUsize::new(0),
                requests: Mutex::default(),
                failure,
                fail_at,
                cancel_after_first: None,
                seam_decision: "keep",
                whole_text: false,
            }
        }
    }
    #[async_trait]
    impl RawProvider for Fixture {
        fn identity(&self) -> &str {
            "bounded-grouping-fixture-v1"
        }
        async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
            assert!(
                bytes.len() <= MAX_REQUEST_BYTES,
                "actual provider input must be bounded"
            );
            self.requests
                .lock()
                .unwrap()
                .push((task.into(), bytes.to_vec()));
            let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            if call == self.fail_at {
                match self.failure {
                    Failure::Ambiguous => {
                        return Err(ProviderError::Ambiguous {
                            task_ref: task.into(),
                        })
                    }
                    Failure::NotSent => {
                        return Err(ProviderError::NotSent {
                            cause: linewise_providers::NotSentCause::TransportBeforeSend {
                                detail: "fixture never sent".into(),
                            },
                        })
                    }
                    Failure::RateLimited => {
                        return Err(ProviderError::RateLimited {
                            retry_after: Some(60_000),
                        })
                    }
                    Failure::InvalidPartition => return Ok(br#"{"groups":[[0,0]]}"#.to_vec()),
                    Failure::None => {}
                }
            }
            let value: Value = serde_json::from_slice(bytes).unwrap();
            if call == 1 {
                if let Some(cancel) = &self.cancel_after_first {
                    cancel.cancel();
                }
            }
            Ok(if value["mode"] == "grouping_seam" {
                serde_json::to_vec(&json!({"decision":self.seam_decision})).unwrap()
            } else if let Some(text) = value.get("text") {
                let text = text.as_str().unwrap();
                let sentences = if self.whole_text {
                    vec![text]
                } else {
                    text.split_inclusive("\r\n\r\n").collect::<Vec<_>>()
                };
                serde_json::to_vec(&json!({"sentences":sentences})).unwrap()
            } else {
                let count = value["cues"].as_array().unwrap().len();
                let groups = (0..count)
                    .step_by(2)
                    .map(|start| (start..(start + 2).min(count)).collect::<Vec<_>>())
                    .collect::<Vec<_>>();
                serde_json::to_vec(&json!({"groups":groups})).unwrap()
            })
        }
    }
    fn subtitle(count: usize) -> Subtitle {
        Subtitle {
            lang: "en".into(),
            cues: (0..count)
                .map(|i| SubtitleCue {
                    id: i as u64,
                    start_ms: i as u64 * 1000,
                    end_ms: i as u64 * 1000 + 900,
                    end_estimated: false,
                    text: format!("word{i}. "),
                    words: vec![],
                })
                .collect(),
        }
    }
    fn old_cue_request(subtitle: &Subtitle) -> Vec<u8> {
        json(&LegacyCueRequest {
            operation: "group_fragments",
            processing_version: 1,
            language: &subtitle.lang,
            cues: &subtitle.cues,
        })
        .unwrap()
    }

    #[test]
    fn legacy_request_bytes_keep_field_order_version_and_existing_task_identity() {
        let mut input = subtitle(1);
        input.cues[0].text = "one".into();
        assert_eq!(
            String::from_utf8(old_cue_request(&input)).unwrap(),
            r#"{"operation":"group_fragments","processing_version":1,"language":"en","cues":[{"id":0,"start_ms":0,"end_ms":900,"text":"one","words":[]}]}"#
        );
        assert_eq!(json(&LegacyTextRequest{operation:"group_fragments",mode:"untimed_text",processing_version:1,language:"en",text:"exact"}).unwrap(),br#"{"operation":"group_fragments","mode":"untimed_text","processing_version":1,"language":"en","text":"exact"}"#);
    }

    #[test]
    fn legacy_known_word_confidence_keeps_grouping_request_bytes() {
        let mut input = subtitle(1);
        input.cues[0].text = "one".into();
        input.cues[0].words = serde_json::from_slice(
            br#"[{"start_ms":0,"end_ms":900,"text":"one","confidence":0.875}]"#,
        )
        .unwrap();
        assert_eq!(
            old_cue_request(&input),
            br#"{"operation":"group_fragments","processing_version":1,"language":"en","cues":[{"id":0,"start_ms":0,"end_ms":900,"text":"one","words":[{"start_ms":0,"end_ms":900,"text":"one","confidence":0.875}]}]}"#,
        );
    }

    #[test]
    fn unicode_and_paragraph_windows_are_an_exact_partition_and_reject_one_giant_grapheme() {
        let source = "段落🙂👨‍👩‍👧‍👦e\u{301}。\r\n\r\n".repeat(1100);
        let windows = text_windows(&source).unwrap();
        assert!(windows.len() > 2);
        assert_eq!(
            windows
                .iter()
                .map(|range| &source[range.clone()])
                .collect::<String>(),
            source
        );
        let four_hours = subtitle(14_400);
        let cue_blocks = cue_windows(&four_hours.cues);
        assert_eq!(cue_blocks.len(), 225);
        assert_eq!(
            cue_blocks.into_iter().flatten().collect::<Vec<_>>(),
            (0..14_400).collect::<Vec<_>>()
        );
        let boundaries = source
            .grapheme_indices(true)
            .map(|(index, _)| index)
            .chain(std::iter::once(source.len()))
            .collect::<std::collections::BTreeSet<_>>();
        for range in &windows {
            assert!(boundaries.contains(&range.start) && boundaries.contains(&range.end));
            assert!(source[range.clone()].chars().count() <= MAX_CHARACTERS);
        }
        assert!(text_windows(&format!("a{}", "\u{301}".repeat(MAX_CHARACTERS))).is_err());
        let input = subtitle(200);
        assert_eq!(
            cue_windows(&input.cues)
                .into_iter()
                .flatten()
                .collect::<Vec<_>>(),
            (0..200).collect::<Vec<_>>()
        );
    }

    #[test]
    fn local_indexes_map_once_globally_and_completed_chunks_replay_after_sqlite_restart() {
        futures::executor::block_on(async {
            let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/grouping-tests")
                .join(
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap()
                        .as_nanos()
                        .to_string(),
                );
            std::fs::create_dir_all(&root).unwrap();
            let db = root.join("app.sqlite");
            let input = subtitle(200);
            let provider = Fixture::new(Failure::None, 0);
            let cancel = CancellationToken::default();
            let stores = SqliteStores::open(&db).unwrap();
            let mut progress = vec![];
            let grouped = group_cues(&*stores.checkpoints, &provider, &input, &cancel, |p| {
                progress.push(p)
            })
            .await
            .unwrap();
            assert_eq!(
                grouped.groups.iter().flatten().copied().collect::<Vec<_>>(),
                (0..200).collect::<Vec<_>>()
            );
            assert_eq!(provider.calls.load(Ordering::SeqCst), 7);
            assert!(progress.windows(2).all(|pair| pair[0] < pair[1]));
            drop(stores);
            let reopened = SqliteStores::open(&db).unwrap();
            assert_eq!(
                group_cues(&*reopened.checkpoints, &provider, &input, &cancel, |_| {})
                    .await
                    .unwrap(),
                grouped
            );
            assert_eq!(provider.calls.load(Ordering::SeqCst), 7);
        });
    }

    #[test]
    fn unknown_chunk_and_invalid_recorded_partition_never_dispatch_again() {
        futures::executor::block_on(async {
            for failure in [Failure::Ambiguous, Failure::InvalidPartition] {
                let input = subtitle(200);
                let provider = Fixture::new(failure, 2);
                let stores = SqliteStores::memory().unwrap();
                for _ in 0..2 {
                    assert!(group_cues(
                        &*stores.checkpoints,
                        &provider,
                        &input,
                        &CancellationToken::default(),
                        |_| {}
                    )
                    .await
                    .is_err());
                }
                assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
                let requests = provider.requests.lock().unwrap();
                assert!(stores
                    .checkpoints
                    .raw_response(&requests[0].0)
                    .unwrap()
                    .is_some());
                assert_eq!(
                    stores
                        .checkpoints
                        .raw_response(&requests[1].0)
                        .unwrap()
                        .is_some(),
                    matches!(failure, Failure::InvalidPartition)
                );
            }
        });
    }

    #[test]
    fn cancelling_after_a_chunk_keeps_its_raw_response_and_does_not_start_the_next() {
        futures::executor::block_on(async {
            let stores = SqliteStores::memory().unwrap();
            let cancel = CancellationToken::default();
            let provider = Fixture {
                cancel_after_first: Some(cancel.clone()),
                ..Fixture::new(Failure::None, 0)
            };
            let input = subtitle(200);
            assert!(matches!(
                group_cues(&*stores.checkpoints, &provider, &input, &cancel, |_| {}).await,
                Err(AppError::Cancelled)
            ));
            assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
            let task = provider.requests.lock().unwrap()[0].0.clone();
            assert!(stores.checkpoints.raw_response(&task).unwrap().is_some());
            cancel.reset(); // only a new explicit user operation may do this
            assert!(
                group_cues(&*stores.checkpoints, &provider, &input, &cancel, |_| {})
                    .await
                    .is_ok()
            );
            assert_eq!(provider.calls.load(Ordering::SeqCst), 7);
        });
    }

    #[test]
    fn legacy_response_is_replayed_but_unknown_legacy_send_cannot_fan_out_into_chunks() {
        futures::executor::block_on(async {
            for failure in [
                Failure::None,
                Failure::Ambiguous,
                Failure::RateLimited,
                Failure::NotSent,
                Failure::InvalidPartition,
            ] {
                let input = subtitle(130);
                let legacy = old_cue_request(&input);
                let provider = Fixture::new(failure, 1);
                let stores = SqliteStores::memory().unwrap();
                let legacy_task = task_id(&provider, &legacy);
                let old: Result<SentenceGrouping, _> =
                    executor::execute(&*stores.checkpoints, &provider, &legacy_task, &legacy).await;
                let result = group_cues(
                    &*stores.checkpoints,
                    &provider,
                    &input,
                    &CancellationToken::default(),
                    |_| {},
                )
                .await;
                let result = result.map_err(|error| match error {
                    AppError::TextStageFailure {
                        task_id,
                        cue_grouping_version,
                        cause,
                    } => {
                        assert_eq!(task_id, legacy_task);
                        assert_eq!(cue_grouping_version, 1);
                        *cause
                    }
                    error => error,
                });
                match failure {
                    Failure::None => {
                        assert_eq!(result.unwrap().groups, old.unwrap().groups);
                        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
                    }
                    Failure::Ambiguous => {
                        assert!(matches!(result, Err(AppError::Ambiguous(_))));
                        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
                    }
                    Failure::RateLimited => {
                        assert!(matches!(
                            result,
                            Err(AppError::Provider(ProviderError::RateLimited { .. }))
                        ));
                        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
                    }
                    Failure::NotSent => {
                        assert!(result.is_ok());
                        assert_eq!(provider.calls.load(Ordering::SeqCst), 6);
                    }
                    Failure::InvalidPartition => {
                        assert!(matches!(result, Err(AppError::ResponseFormat(message)) if message.starts_with("grouping coverage:")));
                        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
                    }
                }
            }
        });
    }

    #[test]
    fn legacy_permanent_rejection_preserves_its_receipt_without_fanning_out_into_chunks() {
        use linewise_core::{
            dispatch_audit::{DispatchAuditEntry, DispatchAuditEvent},
            execution::Checkpoint,
            processing_queue::ProviderFailureDetails,
        };
        futures::executor::block_on(async {
            for detailed in [false, true] {
                let input = subtitle(130);
                let legacy = old_cue_request(&input);
                let provider = Fixture::new(Failure::None, 0);
                let stores = SqliteStores::memory().unwrap();
                let legacy_task = task_id(&provider, &legacy);
                let hash = content_hash(&legacy);
                for step in [DispatchStep::Dispatched, DispatchStep::Sent] {
                    stores
                        .checkpoints
                        .save(&Checkpoint {
                            task_id: legacy_task.clone(),
                            request_hash: hash.clone(),
                            step,
                            response_hash: None,
                        })
                        .unwrap();
                }
                let details = detailed.then(|| {
                    Box::new(ProviderFailureDetails {
                        http_status: Some(400),
                        ws_message_type: None,
                        vendor_code: Some("invalid_legacy".into()),
                        message: "original legacy rejection".into(),
                        request_id: Some("legacy-1".into()),
                    })
                });
                for event in [
                    DispatchAuditEvent::Intent,
                    DispatchAuditEvent::PermanentRejected {
                        code: 400,
                        details: details.clone(),
                    },
                ] {
                    stores
                        .checkpoints
                        .append_dispatch_audit(&DispatchAuditEntry {
                            task_id: legacy_task.clone(),
                            request_hash: hash.clone(),
                            attempt: 1,
                            event,
                        })
                        .unwrap();
                }
                let error = group_cues(
                    &*stores.checkpoints,
                    &provider,
                    &input,
                    &CancellationToken::default(),
                    |_| {},
                )
                .await
                .unwrap_err();
                let error = match error {
                    AppError::TextStageFailure {
                        task_id,
                        cue_grouping_version,
                        cause,
                    } => {
                        assert_eq!(task_id, legacy_task);
                        assert_eq!(cue_grouping_version, 1);
                        *cause
                    }
                    error => error,
                };
                if detailed {
                    let AppError::ProviderDetailed(failure) = error else {
                        panic!("lost legacy detail: {error:?}")
                    };
                    assert_eq!(failure.details, details);
                } else {
                    assert!(
                        matches!(error,AppError::Invalid(message) if message == "legacy semantic dispatch is terminal")
                    );
                }
                assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
                assert_eq!(
                    stores
                        .checkpoints
                        .dispatch_audit(&legacy_task)
                        .unwrap()
                        .len(),
                    2
                );
            }
        });
    }

    #[test]
    fn huge_single_cue_uses_only_possible_partition_without_sending_an_oversized_body() {
        futures::executor::block_on(async {
            let stores = SqliteStores::memory().unwrap();
            let provider = Fixture::new(Failure::None, 0);
            let mut input = subtitle(1);
            input.cues[0].text = "👨‍👩‍👧‍👦e\u{301}".repeat(2000);
            let result = group_cues(
                &*stores.checkpoints,
                &provider,
                &input,
                &CancellationToken::default(),
                |_| {},
            )
            .await
            .unwrap();
            assert_eq!(result.groups, vec![vec![0]]);
            assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
        });
    }

    #[test]
    fn uncertain_seam_withdraws_word_editing_only_from_its_coarse_block() {
        futures::executor::block_on(async {
            let mut input = subtitle(130);
            for cue in &mut input.cues {
                cue.words.push(linewise_core::WordSpan {
                    start_ms: cue.start_ms,
                    end_ms: cue.end_ms,
                    text: cue.text.trim_end().into(),
                    confidence: None,
                });
            }
            let provider = std::sync::Arc::new(Fixture {
                seam_decision: "insufficient",
                ..Fixture::new(Failure::None, 0)
            });
            let hash = content_hash(&serde_json::to_vec(&input).unwrap());
            let mut app = crate::App::new(SqliteStores::memory().unwrap(), provider);
            let result = app
                .group_and_store(&hash, &hash, input.clone(), input)
                .await
                .unwrap();
            let material = app.material(&result.material_id).unwrap().unwrap();
            let mut coarse = 0;
            for sentence in &material.sentences {
                if sentence.fidelity == linewise_core::SplitFidelity::Degraded {
                    coarse += 1;
                    assert!(sentence.words.is_empty());
                } else {
                    assert!(!sentence.words.is_empty());
                }
            }
            assert_eq!(coarse, 2);
            assert!(material.linear.cues.iter().all(|cue| cue.words.len() == 1));
            assert!(material.raw.cues.iter().all(|cue| cue.words.len() == 1));
        });
    }

    #[test]
    fn text_chunks_exclude_context_from_output_and_reuse_each_recorded_response() {
        futures::executor::block_on(async {
            let stores = SqliteStores::memory().unwrap();
            let provider = Fixture::new(Failure::None, 0);
            let source = "段落🙂👨‍👩‍👧‍👦e\u{301}。\r\n\r\n".repeat(1100);
            for _ in 0..2 {
                let result = segment_text(
                    &*stores.checkpoints,
                    &provider,
                    &source,
                    "en",
                    &CancellationToken::default(),
                    |_| {},
                )
                .await
                .unwrap();
                assert_eq!(result.sentences.concat(), source);
            }
            let requests = provider.requests.lock().unwrap();
            assert_eq!(
                provider.calls.load(Ordering::SeqCst),
                text_windows(&source).unwrap().len() * 2 - 1
            );
            for (_, bytes) in requests.iter() {
                let value: Value = serde_json::from_slice(bytes).unwrap();
                if value["mode"] == "grouping_seam" {
                    continue;
                }
                let start = value["window"]["start"].as_u64().unwrap() as usize;
                let end = value["window"]["end"].as_u64().unwrap() as usize;
                assert_eq!(value["text"].as_str().unwrap(), &source[start..end]);
                assert!(source[..start].ends_with(value["context_before"].as_str().unwrap()));
                assert!(source[end..].starts_with(value["context_after"].as_str().unwrap()));
                assert!(
                    value["context_before"].as_str().unwrap().chars().count() <= CONTEXT_CHARACTERS
                );
                assert!(
                    value["context_after"].as_str().unwrap().chars().count() <= CONTEXT_CHARACTERS
                );
            }
        });
    }
}
