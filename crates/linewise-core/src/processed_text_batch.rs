//! V6 referenced processed text. Source ownership is independent of rendering.
//! Deliberately does not call historical V5 guard/basic_cleanup: those recipes
//! retain their 20% change threshold and audio-evidence adoption permissions.
use crate::{
    source_text_batch::{
        SourceSentenceSpan, SourceTextPlan, SourceTextWindow, MAX_CONTEXT_CHARACTERS,
    },
    text_batch::{BatchOptionalField, BatchTextRecipe, TextBatchOperation},
    EditOp, EditOpKind, EditScript, Reason, Span,
};
use serde::{Deserialize, Serialize};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
#[path = "processed_text_tail.rs"]
mod tail;
pub use tail::{
    validate_referenced_text_prefix, PrefixTailValidation, TailCoverageRecovery, TailRecoveryReason,
};
#[path = "processed_text_endpoints.rs"]
mod endpoints;
pub use endpoints::decode_endpoint_text_response;
#[path = "processed_text_anchor_recovery.rs"]
mod anchors;
pub use anchors::decode_endpoint_text_response_local_recovery;
#[path = "processed_text_recovery.rs"]
mod recovery;
pub use recovery::{
    validate_referenced_text_local_recovery, LocalReferencedRecovery,
    LOCAL_SOURCE_RECOVERY_DIAGNOSTIC,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceUnitRange {
    pub start: usize,
    pub end: usize,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceTextUnit {
    pub id: usize,
    pub text: String,
}
#[derive(Debug, Clone)]
pub struct ReferencedTextPlan {
    pub source: SourceTextPlan,
    pub units: Vec<SourceTextUnit>,
    /// Canonical UTF-8 byte ranges; IDs address this exact bound window only.
    pub unit_spans: Vec<Range<usize>>,
}
impl ReferencedTextPlan {
    pub fn from_source_plan(source: &SourceTextPlan) -> Self {
        let text = &source.source_text;
        // Precompute unsafe interiors once. Calling the historical full-text
        // boundary scanner for every unit would make a large window quadratic.
        let mut forbidden = vec![false; text.len() + 1];
        for (start, word) in text.unicode_word_indices() {
            if word.chars().any(|c| c.is_ascii_alphanumeric()) {
                let segments: Vec<_> = word.trim_matches('.').split('.').collect();
                let abbreviation = segments.len() > 1
                    && segments.iter().all(|s| {
                        !s.is_empty() && s.len() <= 3 && s.chars().all(|c| c.is_ascii_alphabetic())
                    });
                let decimal = segments.len() > 1
                    && segments
                        .iter()
                        .all(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()));
                for (offset, _) in word.char_indices().skip(1) {
                    forbidden[start + offset] =
                        !word[..offset].ends_with('.') || abbreviation || decimal;
                }
            }
        }
        let mut cuts = vec![0];
        for (offset, part) in text.grapheme_indices(true) {
            if offset == 0 || part.chars().all(char::is_whitespace) || forbidden[offset] {
                continue;
            }
            let left = text[..offset].chars().next_back();
            let right = part.chars().next();
            if right.is_some_and(|c| ".,;:!?%)]}’\"".contains(c))
                || (matches!(left, Some('-' | '\'' | '’'))
                    && right.is_some_and(|c| c.is_ascii_alphabetic()))
                || (left.is_some_and(|c| c.is_ascii_alphabetic())
                    && matches!(right, Some('-' | '\'' | '’')))
            {
                continue;
            }
            cuts.push(offset);
        }
        if cuts.last() != Some(&text.len()) {
            cuts.push(text.len());
        }
        let unit_spans: Vec<_> = cuts.windows(2).map(|p| p[0]..p[1]).collect();
        let units = unit_spans
            .iter()
            .enumerate()
            .map(|(id, span)| SourceTextUnit {
                id,
                text: text[span.clone()].to_owned(),
            })
            .collect();
        Self {
            source: source.clone(),
            units,
            unit_spans,
        }
    }
    /// A local integer ID is meaningful only within this source/window/version.
    pub fn source_binding(&self, parent_request_hash: &str) -> String {
        let bytes = serde_json::to_vec(&(
            "referenced_processed_text_v6",
            parent_request_hash,
            &self.units,
        ))
        .expect("serializable source units");
        crate::cachekey::content_hash(&bytes)
    }
    pub fn span(&self, range: SourceUnitRange) -> Result<SourceSentenceSpan, String> {
        if range.start >= range.end || range.end > self.units.len() {
            return Err("V6 source range is empty or outside bound source units".into());
        }
        let owned = self.unit_spans[range.start].start..self.unit_spans[range.end - 1].end;
        let text = &self.source.source_text[owned.clone()];
        let trim = text.trim();
        if trim.is_empty() {
            return Err("V6 source range contains no text".into());
        }
        let lead = text.len() - text.trim_start().len();
        let canonical_span = owned.start + lead..owned.start + lead + trim.len();
        let projected = self.source.raw_span_for(canonical_span.clone())?;
        let raw_start = if range.start == 0 {
            0
        } else {
            // Whitespace belongs to the following sentence, matching V5 projection.
            let prior = &self.source.source_text[..owned.start];
            let end = prior.trim_end().len();
            if end == 0 {
                0
            } else {
                self.source.raw_span_for(0..end)?.end
            }
        };
        let raw_end = if range.end == self.units.len() {
            self.source.raw_text.len()
        } else {
            projected.end
        };
        Ok(SourceSentenceSpan {
            source_text: trim.to_owned(),
            raw_text: self.source.raw_text[raw_start..raw_end].to_owned(),
            canonical_span,
            raw_span: raw_start..raw_end,
        })
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferencedTextBatchRequest {
    pub operation: TextBatchOperation,
    pub recipe: BatchTextRecipe,
    pub schema_version: u32,
    pub language: String,
    pub target_language: String,
    pub window: SourceTextWindow,
    pub context_before: Vec<String>,
    pub context_after: Vec<String>,
    pub source_binding: String,
    pub source_units: Vec<SourceTextUnit>,
}
impl ReferencedTextBatchRequest {
    pub fn validate(&self, input_bytes: usize) -> Result<(), String> {
        if self.operation != TextBatchOperation::ProcessReferencedTextBatchV1
            || !matches!(
                (self.recipe, self.schema_version),
                (BatchTextRecipe::ReferencedProcessedTextV6, 1)
                    | (BatchTextRecipe::EndpointProcessedTextV7, 2)
                    | (BatchTextRecipe::EndpointProcessedTextV8, 2)
            )
            || self.window.parent_request_hash.is_empty()
        {
            return Err("invalid V6 referenced processed text recipe".into());
        }
        let text: String = self.source_units.iter().map(|u| u.text.as_str()).collect();
        let plan = ReferencedTextPlan::from_source_plan(&SourceTextPlan::from_text(&text));
        let limits = self.window.budget_limits();
        if input_bytes > limits.max_input_bytes
            || text.chars().count() > limits.max_source_characters
            || self
                .context_before
                .iter()
                .chain(&self.context_after)
                .map(|s| s.chars().count())
                .sum::<usize>()
                > MAX_CONTEXT_CHARACTERS
            || text.trim().is_empty()
            || plan.units != self.source_units
            || plan.source_binding(&self.window.parent_request_hash) != self.source_binding
        {
            return Err("invalid, unbound or over-budget V6 source units".into());
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferencedTextReviewRecipe {
    ReferencedTextReviewV1,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewReferencedTextBatchRequest {
    pub operation: TextBatchOperation,
    pub recipe: BatchTextRecipe,
    pub schema_version: u32,
    pub review_recipe: ReferencedTextReviewRecipe,
    pub thinking_recipe: crate::course_batches::BatchReviewThinkingRecipe,
    pub language: String,
    pub target_language: String,
    pub window: SourceTextWindow,
    pub context_before: Vec<String>,
    pub context_after: Vec<String>,
    pub source_binding: String,
    pub source_units: Vec<SourceTextUnit>,
    pub processor_plan: Vec<ProcessedTextSentence>,
}
impl ReviewReferencedTextBatchRequest {
    pub fn validate(&self, input_bytes: usize) -> Result<(), String> {
        if self.operation != TextBatchOperation::ReviewReferencedTextBatchV1 {
            return Err("invalid V6 review operation".into());
        }
        let request = ReferencedTextBatchRequest {
            operation: TextBatchOperation::ProcessReferencedTextBatchV1,
            recipe: self.recipe,
            schema_version: self.schema_version,
            language: self.language.clone(),
            target_language: self.target_language.clone(),
            window: self.window.clone(),
            context_before: self.context_before.clone(),
            context_after: self.context_after.clone(),
            source_binding: self.source_binding.clone(),
            source_units: self.source_units.clone(),
        };
        request.validate(input_bytes)?;
        let text: String = self.source_units.iter().map(|u| u.text.as_str()).collect();
        let plan = ReferencedTextPlan::from_source_plan(&SourceTextPlan::from_text(&text));
        validate_referenced_text_response(
            &plan,
            &ReferencedTextBatchResponse {
                schema_version: 1,
                source_binding: self.source_binding.clone(),
                sentences: self.processor_plan.clone(),
                pending_tail: None,
            },
            true,
            &self.target_language,
            &self.source_binding,
            &self.language,
        )?;
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceDeletionReason {
    Filler,
    StutterRepeat,
    RedundantSo,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeletedSourceRange {
    pub source_range: SourceUnitRange,
    pub reason: SourceDeletionReason,
}
/// A syntactically present but invalid enhancement is never confused with a
/// successful empty edit. These local diagnostics are not model wire fields.
#[derive(Debug, Clone)]
pub enum ProcessedTextFieldError {
    ProcessedText(String),
    DeletedRanges(String),
    Translation(String),
}
#[derive(Debug, Clone, Serialize)]
pub struct ProcessedTextSentence {
    pub source_range: SourceUnitRange,
    pub processed_text: String,
    pub deleted_ranges: Vec<DeletedSourceRange>,
    pub translation: Option<String>,
    #[serde(skip)]
    pub enhancement_errors: Vec<ProcessedTextFieldError>,
}
/// Ownership remains typed and strict; only per-sentence enhancements defer
/// their field validation until after the complete source partition is known.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProcessedTextSentence {
    source_range: SourceUnitRange,
    #[serde(default)]
    processed_text: BatchOptionalField,
    #[serde(default)]
    deleted_ranges: BatchOptionalField,
    #[serde(default)]
    translation: BatchOptionalField,
}
impl<'de> Deserialize<'de> for ProcessedTextSentence {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawProcessedTextSentence::deserialize(deserializer)?;
        let mut enhancement_errors = Vec::new();
        let processed_text = match &raw.processed_text {
            BatchOptionalField::Present(value) => serde_json::from_str::<String>(value.get())
                .unwrap_or_else(|_| {
                    enhancement_errors.push(ProcessedTextFieldError::ProcessedText(
                        "processed_text must be a string".into(),
                    ));
                    String::new()
                }),
            BatchOptionalField::Missing => {
                enhancement_errors.push(ProcessedTextFieldError::ProcessedText(
                    "processed_text is missing".into(),
                ));
                String::new()
            }
        };
        let deleted_ranges = match &raw.deleted_ranges {
            BatchOptionalField::Present(value) => {
                serde_json::from_str::<Vec<DeletedSourceRange>>(value.get()).unwrap_or_else(|_| {
                    enhancement_errors.push(ProcessedTextFieldError::DeletedRanges(
                    "deleted_ranges must contain valid source ranges and known deletion reasons"
                        .into(),
                ));
                    Vec::new()
                })
            }
            BatchOptionalField::Missing => {
                enhancement_errors.push(ProcessedTextFieldError::DeletedRanges(
                    "deleted_ranges is missing".into(),
                ));
                Vec::new()
            }
        };
        let translation = match &raw.translation {
            BatchOptionalField::Present(value) => {
                serde_json::from_str::<Option<String>>(value.get()).unwrap_or_else(|_| {
                    enhancement_errors.push(ProcessedTextFieldError::Translation(
                        "translation must be a string or null".into(),
                    ));
                    None
                })
            }
            BatchOptionalField::Missing => None,
        };
        Ok(Self {
            source_range: raw.source_range,
            processed_text,
            deleted_ranges,
            translation,
            enhancement_errors,
        })
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferencedTextBatchResponse {
    pub schema_version: u32,
    pub source_binding: String,
    pub sentences: Vec<ProcessedTextSentence>,
    pub pending_tail: Option<SourceUnitRange>,
}
#[derive(Debug, Clone)]
pub struct AdoptedProcessedSentence {
    pub span: SourceSentenceSpan,
    pub processed_text: String,
    /// Text-only provenance. Never acoustic evidence or permission to mute.
    pub script: Option<EditScript>,
    pub translation: Option<String>,
    pub diagnostics: Vec<String>,
}
#[derive(Debug, Clone)]
pub struct ValidatedProcessedText {
    pub sentences: Vec<AdoptedProcessedSentence>,
    pub pending_tail: Option<SourceSentenceSpan>,
}
/// Punctuation/case are rendering. Words, numbers, contractions, operators and
/// explicit formula/link characters must survive exactly in source order.
fn content_signature(text: &str) -> Vec<String> {
    text.split_word_bounds()
        .filter_map(|part| {
            if part.chars().any(char::is_alphanumeric) {
                Some(part.to_lowercase())
            } else {
                let protected: String = part
                    .chars()
                    .filter(|c| !c.is_whitespace() && !".,;:!?\"“”".contains(*c))
                    .collect();
                (!protected.is_empty()).then_some(protected)
            }
        })
        .collect()
}
fn words(text: &str) -> Vec<String> {
    text.unicode_words().map(str::to_lowercase).collect()
}
fn verify_deletion(
    plan: &ReferencedTextPlan,
    sentence: SourceUnitRange,
    deletion: &DeletedSourceRange,
    language: &str,
) -> Result<(), String> {
    let r = deletion.source_range;
    if r.start < sentence.start || r.end > sentence.end || r.start >= r.end {
        return Err("deleted source reference lies outside its sentence".into());
    }
    let text: String = plan.units[r.start..r.end]
        .iter()
        .map(|u| u.text.as_str())
        .collect();
    let deleted = words(&text);
    if deleted.is_empty()
        || deleted
            .iter()
            .any(|w| crate::guard::EN_NUMBER_WORDS.contains(&w.as_str()))
        || text
            .chars()
            .any(|c| c.is_numeric() || "$€£¥=+*/<>^%\\@#".contains(c))
    {
        return Err("deletion touches immutable or empty content".into());
    }
    let before: String = plan.units[sentence.start..r.start]
        .iter()
        .map(|u| u.text.as_str())
        .collect();
    let after: String = plan.units[r.end..sentence.end]
        .iter()
        .map(|u| u.text.as_str())
        .collect();
    let previous = words(&before);
    let following = words(&after);
    let permitted = match deletion.reason {
        SourceDeletionReason::Filler => {
            let language = language.split(['-', '_']).next().unwrap_or(language);
            deleted.iter().all(|w| match language {
                "en" => matches!(w.as_str(), "um" | "uh" | "erm" | "hmm"),
                "zh" => matches!(w.as_str(), "嗯" | "呃"),
                _ => false,
            })
        }
        // Keep the final repetition; no numbers/negations/content emphasis.
        SourceDeletionReason::StutterRepeat => {
            deleted.len() <= 3
                && following.starts_with(&deleted)
                && !deleted.iter().any(|w| {
                    matches!(
                        w.as_str(),
                        "no" | "not"
                            | "never"
                            | "neither"
                            | "nor"
                            | "none"
                            | "without"
                            | "one"
                            | "two"
                            | "three"
                            | "four"
                            | "five"
                            | "six"
                            | "seven"
                            | "eight"
                            | "nine"
                            | "ten"
                            | "very"
                            | "really"
                            | "more"
                    )
                })
        }
        // A single causal/consequential "so" cannot be proven redundant by text.
        // Only an immediately repeated discourse "so" at the utterance start is
        // accepted; other cases remain a local proposal, preserving source/audio.
        SourceDeletionReason::RedundantSo => {
            deleted == ["so"] && previous.is_empty() && following.first().is_some_and(|w| w == "so")
        }
    };
    if permitted {
        Ok(())
    } else {
        Err("deletion lacks permitted filler/repetition evidence".into())
    }
}
fn adopt_sentence(
    plan: &ReferencedTextPlan,
    candidate: &ProcessedTextSentence,
    language: &str,
) -> Result<(String, Option<EditScript>), String> {
    for error in &candidate.enhancement_errors {
        match error {
            ProcessedTextFieldError::ProcessedText(detail)
            | ProcessedTextFieldError::DeletedRanges(detail) => return Err(detail.clone()),
            ProcessedTextFieldError::Translation(_) => {}
        }
    }
    let mut cursor = candidate.source_range.start;
    let mut retained = String::new();
    for deleted in &candidate.deleted_ranges {
        if deleted.source_range.start < cursor {
            return Err("deletion references overlap or are out of order".into());
        }
        verify_deletion(plan, candidate.source_range, deleted, language)?;
        for unit in &plan.units[cursor..deleted.source_range.start] {
            retained.push_str(&unit.text);
        }
        cursor = deleted.source_range.end;
    }
    for unit in &plan.units[cursor..candidate.source_range.end] {
        retained.push_str(&unit.text);
    }
    if candidate.processed_text.trim().is_empty()
        || content_signature(&retained) != content_signature(&candidate.processed_text)
    {
        return Err("processed text adds, drops or changes meaning-bearing source content".into());
    }
    let span = plan.span(candidate.source_range)?;
    let processed = candidate.processed_text.trim().to_owned();
    let script = derive_script(plan, candidate, &span, &processed)?;
    Ok((processed, script))
}
fn signature_spans(text: &str) -> Vec<Range<usize>> {
    text.split_word_bound_indices()
        .filter_map(|(start, part)| {
            (!content_signature(part).is_empty()).then_some(start..start + part.len())
        })
        .collect()
}
fn derive_script(
    plan: &ReferencedTextPlan,
    candidate: &ProcessedTextSentence,
    sentence: &SourceSentenceSpan,
    processed: &str,
) -> Result<Option<EditScript>, String> {
    if sentence.source_text == processed && candidate.deleted_ranges.is_empty() {
        return Ok(None);
    }
    let mut fragments = Vec::new();
    let mut cursor = sentence.canonical_span.start;
    for deletion in &candidate.deleted_ranges {
        let span = plan.span(deletion.source_range)?.canonical_span;
        if cursor < span.start {
            fragments.push((cursor..span.start, None));
        }
        let reason = match deletion.reason {
            SourceDeletionReason::StutterRepeat => Reason::StutterRepeat,
            SourceDeletionReason::Filler | SourceDeletionReason::RedundantSo => Reason::Filler,
        };
        fragments.push((span.clone(), Some(reason)));
        cursor = span.end;
    }
    if cursor < sentence.canonical_span.end {
        fragments.push((cursor..sentence.canonical_span.end, None));
    }
    let target_tokens = signature_spans(processed);
    let mut used_tokens = 0;
    let mut target_start = 0;
    let mut ops = Vec::new();
    for (bytes, deletion) in fragments {
        let original = &plan.source.source_text[bytes.clone()];
        let src_span = Span {
            start: plan.source.source_text[sentence.canonical_span.start..bytes.start]
                .chars()
                .count() as u32,
            end: plan.source.source_text[sentence.canonical_span.start..bytes.end]
                .chars()
                .count() as u32,
        };
        let (op, new_text, reason) = if let Some(reason) = deletion {
            (EditOpKind::Delete, None, Some(reason))
        } else {
            used_tokens += content_signature(original).len();
            let target_end = target_tokens
                .get(used_tokens)
                .map_or(processed.len(), |r| r.start);
            if target_end < target_start {
                return Err("invalid V6 format projection".into());
            }
            let selected = &processed[target_start..target_end];
            target_start = target_end;
            if original == selected {
                (EditOpKind::Keep, None, None)
            } else {
                (
                    EditOpKind::Substitute,
                    Some(selected.to_owned()),
                    Some(Reason::AsrError),
                )
            }
        };
        ops.push(EditOp {
            op,
            src_span,
            new_text,
            ts: None,
            grounded: None,
            reason,
        });
    }
    let script = EditScript {
        schema_version: crate::EDIT_SCRIPT_SCHEMA_VERSION,
        ops,
    };
    crate::validate::validate_edit_script(&sentence.source_text, &script)
        .map_err(|_| "V6 derived script is not structurally valid")?;
    if crate::guard::apply_edit_script(&sentence.source_text, &script) != processed {
        return Err("V6 derived script does not reproduce processed text".into());
    }
    Ok(Some(script))
}
/// V6 adoption permissions after the program binds real word evidence. This
/// deliberately leaves historical guard/basic_cleanup behavior unchanged.
/// Substitutions may change rendering only; every Delete requires textual
/// evidence and is separately subject to App's real audio binding/mute checks.
pub fn validate_referenced_cleanup_script(
    language: &str,
    raw: &str,
    script: &EditScript,
) -> Result<(), String> {
    crate::validate::validate_edit_script(raw, script)
        .map_err(|_| "invalid V6 cleanup script".to_owned())?;
    let p = ReferencedTextPlan::from_source_plan(&SourceTextPlan::from_text(raw));
    for op in &script.ops {
        let start: usize = raw
            .chars()
            .take(op.src_span.start as usize)
            .map(char::len_utf8)
            .sum();
        let end: usize = raw
            .chars()
            .take(op.src_span.end as usize)
            .map(char::len_utf8)
            .sum();
        let source = &raw[start..end];
        match op.op {
            EditOpKind::Keep => {}
            EditOpKind::Substitute => {
                if content_signature(source)
                    != content_signature(op.new_text.as_deref().unwrap_or(""))
                {
                    return Err("V6 substitution changes meaning-bearing source".into());
                }
            }
            EditOpKind::Delete => {
                // Match the exact canonical unit interval, excluding surrounding
                // whitespace only. No substring filler or partial-word deletion.
                let trim = source.trim();
                let first_raw = start + source.len() - source.trim_start().len();
                let last_raw = start + source.trim_end().len();
                let canonical_start = p
                    .source
                    .characters
                    .iter()
                    .find(|c| c.raw_span.start == first_raw)
                    .map(|c| c.canonical_span.start);
                let canonical_end = p
                    .source
                    .characters
                    .iter()
                    .find(|c| c.raw_span.end == last_raw)
                    .map(|c| c.canonical_span.end);
                let range = canonical_start.zip(canonical_end).and_then(|(a, b)| {
                    let from = p.unit_spans.iter().position(|r| r.start == a)?;
                    let to = p.unit_spans.iter().position(|r| {
                        p.source.source_text[r.clone()].trim_end().len() + r.start == b
                    })?;
                    Some(SourceUnitRange {
                        start: from,
                        end: to + 1,
                    })
                });
                let reason = match op.reason {
                    Some(Reason::StutterRepeat) => SourceDeletionReason::StutterRepeat,
                    Some(Reason::Filler | Reason::Interjection) => {
                        if words(trim) == ["so"] {
                            SourceDeletionReason::RedundantSo
                        } else {
                            SourceDeletionReason::Filler
                        }
                    }
                    _ => return Err("V6 delete has no permitted reason".into()),
                };
                if !range.is_some_and(|range| {
                    verify_deletion(
                        &p,
                        SourceUnitRange {
                            start: 0,
                            end: p.units.len(),
                        },
                        &DeletedSourceRange {
                            source_range: range,
                            reason,
                        },
                        language,
                    )
                    .is_ok()
                }) {
                    return Err("V6 delete lacks source evidence".into());
                }
            }
            EditOpKind::Strip => return Err("V6 strip is outside current permissions".into()),
        }
    }
    if crate::guard::apply_edit_script(raw, script)
        .trim()
        .is_empty()
    {
        return Err("V6 cleanup empties spoken content".into());
    }
    Ok(())
}
/// Validate ownership globally; adopt optional content locally. No source search,
/// gap filling, fuzzy source copying or timing interpolation is allowed.
fn validate_referenced_sentence_prefix(
    plan: &ReferencedTextPlan,
    response: &ReferencedTextBatchResponse,
    target_language: &str,
    source_binding: &str,
    language: &str,
) -> Result<(Vec<AdoptedProcessedSentence>, usize), String> {
    if response.schema_version != 1
        || response.source_binding != source_binding
        || plan.units.is_empty()
    {
        return Err("invalid or differently bound V6 response".into());
    }
    let mut cursor = 0;
    let mut adopted = Vec::new();
    for candidate in &response.sentences {
        if candidate.source_range.start != cursor {
            return Err("V6 sentence references have a gap, overlap or reordered source".into());
        }
        let span = plan.span(candidate.source_range)?;
        cursor = candidate.source_range.end;
        let mut diagnostics = candidate
            .enhancement_errors
            .iter()
            .filter_map(|error| match error {
                ProcessedTextFieldError::Translation(detail) => {
                    Some(format!("V6 translation rejected: {detail}"))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        let (processed_text, script, mut translation) =
            match adopt_sentence(plan, candidate, language) {
                Ok((text, script)) => (text, script, candidate.translation.clone()),
                Err(error) => {
                    diagnostics.push(format!(
                        "V6 local cleanup fallback: {error}; original audio retained"
                    ));
                    (span.source_text.clone(), None, None)
                }
            };
        if target_language.is_empty() && translation.is_some() {
            translation = None;
            diagnostics.push("V6 unrequested translation rejected; adopted text retained".into());
        }
        if translation.as_ref().is_some_and(|t| t.trim().is_empty()) {
            translation = None;
            diagnostics.push("V6 translation is empty; translation required again".into());
        }
        if !target_language.is_empty() && translation.is_none() {
            diagnostics.push("V6 translation unavailable for adopted text".into());
        }
        adopted.push(AdoptedProcessedSentence {
            span,
            processed_text,
            script,
            translation,
            diagnostics,
        });
    }
    Ok((adopted, cursor))
}
pub fn validate_referenced_text_response(
    plan: &ReferencedTextPlan,
    response: &ReferencedTextBatchResponse,
    source_complete: bool,
    target_language: &str,
    source_binding: &str,
    language: &str,
) -> Result<ValidatedProcessedText, String> {
    let (adopted, mut cursor) = validate_referenced_sentence_prefix(
        plan,
        response,
        target_language,
        source_binding,
        language,
    )?;
    let pending_tail = if let Some(tail) = response.pending_tail {
        if source_complete || tail.start != cursor || tail.end != plan.units.len() {
            return Err("V6 pending tail must be the complete continuous non-EOF suffix".into());
        }
        cursor = tail.end;
        Some(plan.span(tail)?)
    } else {
        None
    };
    if cursor != plan.units.len() {
        return Err("V6 references do not cover the complete source".into());
    }
    Ok(ValidatedProcessedText {
        sentences: adopted,
        pending_tail,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn plan(text: &str) -> ReferencedTextPlan {
        ReferencedTextPlan::from_source_plan(&SourceTextPlan::from_text(text))
    }
    fn candidate(p: &ReferencedTextPlan, text: &str) -> ProcessedTextSentence {
        ProcessedTextSentence {
            source_range: SourceUnitRange {
                start: 0,
                end: p.units.len(),
            },
            processed_text: text.into(),
            deleted_ranges: vec![],
            translation: Some("译文".into()),
            enhancement_errors: vec![],
        }
    }
    fn validate(
        p: &ReferencedTextPlan,
        sentences: Vec<ProcessedTextSentence>,
    ) -> Result<ValidatedProcessedText, String> {
        validate_referenced_text_response(
            p,
            &ReferencedTextBatchResponse {
                schema_version: 1,
                source_binding: p.source_binding("window"),
                sentences,
                pending_tail: None,
            },
            true,
            "zh",
            &p.source_binding("window"),
            "en",
        )
    }
    #[test]
    fn source_units_follow_safe_grapheme_word_number_and_abbreviation_boundaries() {
        let p = plan("We don't re-enter U.S. code at 3.14.中文 á.Finished.Next");
        for unit in p.unit_spans.iter().skip(1) {
            assert!(crate::source_text_batch::safe_text_cut(
                &p.source.source_text,
                unit.start
            ));
        }
        assert!(p.units.iter().any(|u| u.text.contains("don't")));
        assert!(p.units.iter().any(|u| u.text.contains("3.14")));
        assert!(p.units.iter().any(|u| u.text.starts_with("Next")));
    }
    #[test]
    fn explicit_deletions_survive_formatting_and_are_revalidated_after_real_binding() {
        let p = plan("  Um, uh, we agree.  ");
        let we = p
            .units
            .iter()
            .position(|u| u.text.starts_with("we"))
            .unwrap();
        let mut c = candidate(&p, "We agree!");
        c.deleted_ranges.push(DeletedSourceRange {
            source_range: SourceUnitRange { start: 0, end: we },
            reason: SourceDeletionReason::Filler,
        });
        let adopted = validate(&p, vec![c]).unwrap();
        let s = &adopted.sentences[0];
        let mut script = s.script.clone().unwrap();
        assert_eq!(
            script
                .ops
                .iter()
                .filter(|o| o.op == EditOpKind::Delete)
                .count(),
            1
        );
        assert_eq!(
            crate::guard::apply_edit_script(&s.span.source_text, &script),
            "We agree!"
        );
        assert!(validate_referenced_cleanup_script("en", &s.span.source_text, &script).is_ok());
        let delete = script
            .ops
            .iter_mut()
            .find(|o| o.op == EditOpKind::Delete)
            .unwrap();
        delete.grounded = Some(true);
        delete.ts = Some(crate::timing::WordSpanRange {
            from_word: 0,
            to_word: 2,
        });
        assert!(validate_referenced_cleanup_script("en", &s.span.source_text, &script).is_ok());
        assert!(validate_referenced_cleanup_script("de", &s.span.source_text, &script).is_err());
    }
    #[test]
    fn script_validator_rejects_deletion_substrings_semantics_and_false_repetitions() {
        for (raw, from, to, kind, replacement) in [
            ("umbrella stays", 0, 2, EditOpKind::Delete, None),
            ("we do not agree", 6, 9, EditOpKind::Delete, None),
            ("so we agree", 0, 2, EditOpKind::Delete, None),
            (
                "value is 3",
                0,
                10,
                EditOpKind::Substitute,
                Some("value is 4"),
            ),
        ] {
            let mut ops = Vec::new();
            if from > 0 {
                ops.push(EditOp {
                    op: EditOpKind::Keep,
                    src_span: Span {
                        start: 0,
                        end: from,
                    },
                    new_text: None,
                    ts: None,
                    grounded: None,
                    reason: None,
                });
            }
            ops.push(EditOp {
                op: kind,
                src_span: Span {
                    start: from,
                    end: to,
                },
                new_text: replacement.map(str::to_owned),
                ts: None,
                grounded: None,
                reason: Some(if kind == EditOpKind::Delete {
                    Reason::Filler
                } else {
                    Reason::AsrError
                }),
            });
            if to < raw.chars().count() as u32 {
                ops.push(EditOp {
                    op: EditOpKind::Keep,
                    src_span: Span {
                        start: to,
                        end: raw.chars().count() as u32,
                    },
                    new_text: None,
                    ts: None,
                    grounded: None,
                    reason: None,
                });
            }
            assert!(validate_referenced_cleanup_script(
                "en",
                raw,
                &EditScript {
                    schema_version: 2,
                    ops
                }
            )
            .is_err());
        }
    }
    #[test]
    fn reference_units_preserve_raw_and_allow_intra_cue_semantic_splits() {
        let raw = "  First claim. Next claim?  ";
        let p = plan(raw);
        assert_eq!(
            p.units.iter().map(|u| u.text.as_str()).collect::<String>(),
            p.source.source_text
        );
        let cut = p
            .units
            .iter()
            .position(|u| u.text.starts_with("Next"))
            .unwrap();
        let mut first = candidate(&p, "First claim!");
        first.source_range.end = cut;
        let mut next = candidate(&p, "Next claim.");
        next.source_range.start = cut;
        let result = validate(&p, vec![first, next]).unwrap();
        assert_eq!(result.sentences.len(), 2);
        assert_eq!(
            result
                .sentences
                .iter()
                .map(|s| s.span.raw_text.as_str())
                .collect::<String>(),
            raw
        );
        assert_eq!(result.sentences[0].processed_text, "First claim!");
        assert!(result.sentences[0].diagnostics.is_empty());
    }
    #[test]
    fn deletion_over_twenty_percent_is_versioned_and_must_be_evidenced() {
        let p = plan("Um, uh, we agree.");
        let we = p
            .units
            .iter()
            .position(|u| u.text.starts_with("we"))
            .unwrap();
        let mut c = candidate(&p, "We agree.");
        c.deleted_ranges.push(DeletedSourceRange {
            source_range: SourceUnitRange { start: 0, end: we },
            reason: SourceDeletionReason::Filler,
        });
        let r = validate(&p, vec![c]).unwrap();
        assert_eq!(r.sentences[0].processed_text, "We agree.");
        assert!(r.sentences[0].diagnostics.is_empty());
        assert!(r.sentences[0]
            .script
            .as_ref()
            .unwrap()
            .ops
            .iter()
            .all(|op| op.ts.is_none() && op.grounded.is_none()));
    }
    #[test]
    fn lexical_changes_and_bad_delete_labels_fall_back_locally() {
        for (raw, processed) in [
            ("We do not agree.", "We agree."),
            ("Value 1.2.", "Value 12."),
            ("a + b = c.", "a b c."),
            ("(a + b) * c.", "a + b * c."),
            ("We agree.", "We strongly agree."),
        ] {
            let p = plan(raw);
            let r = validate(&p, vec![candidate(&p, processed)]).unwrap();
            assert_eq!(r.sentences[0].processed_text, raw);
            assert!(r.sentences[0].translation.is_none());
            assert!(r.sentences[0].script.is_none());
        }
        let p = plan("So we conclude.");
        let mut c = candidate(&p, "We conclude.");
        c.deleted_ranges.push(DeletedSourceRange {
            source_range: SourceUnitRange { start: 0, end: 1 },
            reason: SourceDeletionReason::RedundantSo,
        });
        assert!(validate(&p, vec![c]).unwrap().sentences[0].script.is_none());
    }
    #[test]
    fn repetitions_keep_numbers_and_only_drop_a_supported_repeated_word() {
        for (raw, expected_adopted) in [("I I agree.", true), ("twenty twenty items.", false)] {
            let p = plan(raw);
            let mut c = candidate(
                &p,
                if expected_adopted {
                    "I agree."
                } else {
                    "Twenty items."
                },
            );
            c.deleted_ranges.push(DeletedSourceRange {
                source_range: SourceUnitRange { start: 0, end: 1 },
                reason: SourceDeletionReason::StutterRepeat,
            });
            let result = validate(&p, vec![c]).unwrap();
            assert_eq!(result.sentences[0].script.is_some(), expected_adopted);
        }
    }
    #[test]
    fn tail_coverage_and_source_binding_are_strict() {
        let p = plan("A whole sentence. And the");
        let tail_start = p
            .units
            .iter()
            .position(|u| u.text.starts_with("And"))
            .unwrap();
        let mut c = candidate(&p, "A whole sentence.");
        c.source_range.end = tail_start;
        let mut response = ReferencedTextBatchResponse {
            schema_version: 1,
            source_binding: p.source_binding("window"),
            sentences: vec![c],
            pending_tail: Some(SourceUnitRange {
                start: tail_start,
                end: p.units.len(),
            }),
        };
        assert!(validate_referenced_text_response(
            &p,
            &response,
            false,
            "zh",
            &p.source_binding("window"),
            "en"
        )
        .unwrap()
        .pending_tail
        .is_some());
        assert!(validate_referenced_text_response(
            &p,
            &response,
            true,
            "zh",
            &p.source_binding("window"),
            "en"
        )
        .is_err());
        response.source_binding = p.source_binding("other-window");
        assert!(validate_referenced_text_response(
            &p,
            &response,
            false,
            "zh",
            &p.source_binding("window"),
            "en"
        )
        .is_err());
        response.source_binding = p.source_binding("window");
        response.pending_tail.as_mut().unwrap().start += 1;
        assert!(validate_referenced_text_response(
            &p,
            &response,
            false,
            "zh",
            &p.source_binding("window"),
            "en"
        )
        .is_err());
    }

    fn two_sentence_response(
        plan: &ReferencedTextPlan,
        first_text: &str,
        second_text: &str,
    ) -> serde_json::Value {
        let cut = plan
            .units
            .iter()
            .position(|unit| unit.text.starts_with("Next"))
            .unwrap();
        serde_json::json!({
            "schema_version":1,"source_binding":plan.source_binding("window"),
            "sentences":[
                {"source_range":{"start":0,"end":cut},"processed_text":first_text,
                 "deleted_ranges":[],"translation":"first translation"},
                {"source_range":{"start":cut,"end":plan.units.len()},"processed_text":second_text,
                 "deleted_ranges":[],"translation":"second translation"}
            ],"pending_tail":null
        })
    }
    fn parse_and_validate(
        plan: &ReferencedTextPlan,
        value: &serde_json::Value,
    ) -> Result<ValidatedProcessedText, String> {
        let response: ReferencedTextBatchResponse =
            serde_json::from_str(&value.to_string()).map_err(|_| "response schema rejected")?;
        validate_referenced_text_response(
            plan,
            &response,
            true,
            "zh",
            &plan.source_binding("window"),
            "en",
        )
    }
    #[test]
    fn invalid_translation_type_keeps_valid_body_and_adjacent_sentence() {
        let p = plan("First claim. Next claim.");
        for invalid in [
            serde_json::json!({"text":"wrong shape"}),
            serde_json::json!(42),
            serde_json::json!(""),
            serde_json::Value::Null,
        ] {
            let mut wire = two_sentence_response(&p, "FIRST CLAIM!", "Next claim.");
            wire["sentences"][0]["translation"] = invalid;
            let adopted = parse_and_validate(&p, &wire).unwrap();
            assert_eq!(adopted.sentences[0].processed_text, "FIRST CLAIM!");
            assert!(adopted.sentences[0].script.is_some());
            assert!(adopted.sentences[0].translation.is_none());
            assert!(!adopted.sentences[0].diagnostics.is_empty());
            assert_eq!(
                adopted.sentences[1].translation.as_deref(),
                Some("second translation")
            );
            assert!(adopted.sentences[1].diagnostics.is_empty());
        }
    }
    #[test]
    fn invalid_deletion_reason_or_processed_text_falls_back_only_its_sentence() {
        let p = plan("Um, first claim. Next claim.");
        let base = two_sentence_response(&p, "First claim.", "Next claim.");
        let mut unknown_reason = base.clone();
        unknown_reason["sentences"][0]["deleted_ranges"] = serde_json::json!([
            {"source_range":{"start":0,"end":1},"reason":"remove_anything"}]);
        let mut bad_deleted_type = base.clone();
        bad_deleted_type["sentences"][0]["deleted_ranges"] = serde_json::json!("not an array");
        let mut bad_processed_type = base;
        bad_processed_type["sentences"][0]["processed_text"] = serde_json::json!(true);
        for wire in [unknown_reason, bad_deleted_type, bad_processed_type] {
            let response: ReferencedTextBatchResponse =
                serde_json::from_value(wire.clone()).unwrap();
            assert!(!response.sentences[0].enhancement_errors.is_empty());
            assert!(serde_json::to_value(&response).unwrap()["sentences"][0]
                .get("enhancement_errors")
                .is_none());
            let adopted = parse_and_validate(&p, &wire).unwrap();
            assert_eq!(adopted.sentences[0].processed_text, "Um, first claim.");
            assert!(adopted.sentences[0].script.is_none());
            assert!(adopted.sentences[0].translation.is_none());
            assert!(!adopted.sentences[0].diagnostics.is_empty());
            assert_eq!(adopted.sentences[1].processed_text, "Next claim.");
            assert_eq!(
                adopted.sentences[1].translation.as_deref(),
                Some("second translation")
            );
            assert!(adopted.sentences[1].diagnostics.is_empty());
        }
    }
    #[test]
    fn invalid_source_range_or_binding_still_rejects_the_complete_response() {
        let p = plan("First claim. Next claim.");
        let base = two_sentence_response(&p, "First claim.", "Next claim.");
        let mut bad_type = base.clone();
        bad_type["sentences"][0]["source_range"]["start"] = serde_json::json!(true);
        assert!(serde_json::from_value::<ReferencedTextBatchResponse>(bad_type).is_err());
        let mut overlap = base.clone();
        overlap["sentences"][1]["source_range"]["start"] = serde_json::json!(0);
        assert!(parse_and_validate(&p, &overlap).is_err());
        let mut outside = base.clone();
        outside["sentences"][1]["source_range"]["end"] = serde_json::json!(p.units.len() + 1);
        assert!(parse_and_validate(&p, &outside).is_err());
        let mut wrong_binding = base;
        wrong_binding["source_binding"] = serde_json::json!("another bound source");
        assert!(parse_and_validate(&p, &wrong_binding).is_err());
    }
}
