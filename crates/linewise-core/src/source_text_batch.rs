//! V5 text-first ownership. No IO, acoustic times, generated offsets or retries.
use crate::text_batch::{
    BatchOptionalField, BatchTextRecipe, DecodedCueGroupAux, ProcessedCueGroupV3,
    TextBatchOperation,
};
use serde::{Deserialize, Serialize};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub const MAX_SOURCE_CHARACTERS: usize = 12_000;
pub const MAX_INPUT_BYTES: usize = 64 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 128 * 1024;
pub const MAX_CONTEXT_CHARACTERS: usize = 1024;

/// Explicit per-request resource recipe. Missing preserves the original V5 wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceTextBudgetRecipe {
    ThirtyMinuteJointV1,
    TwentyMinuteJointStreamV1,
}

/// Bind transport/budget changes to newly admitted business windows only.
pub fn budget_matches_business_window(
    budget: Option<SourceTextBudgetRecipe>,
    window: Option<crate::course_batches::BusinessBatchWindowRecipe>,
) -> bool {
    use crate::course_batches::BusinessBatchWindowRecipe as Window;
    match budget {
        None => true,
        Some(SourceTextBudgetRecipe::ThirtyMinuteJointV1) => {
            window == Some(Window::ThirtyMinutesV1)
        }
        Some(SourceTextBudgetRecipe::TwentyMinuteJointStreamV1) => {
            window == Some(Window::TwentyMinutesV1)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceTextBudgetLimits {
    pub max_source_characters: usize,
    pub max_input_bytes: usize,
    pub max_response_bytes: usize,
    pub max_wire_bytes: usize,
}

/// Shared by window planning, domain validation and the provider wire/decoder.
/// These budgets do not change source ownership or prescribe sentence length.
pub const fn source_text_budget_limits(
    recipe: Option<SourceTextBudgetRecipe>,
) -> SourceTextBudgetLimits {
    match recipe {
        None => SourceTextBudgetLimits {
            max_source_characters: MAX_SOURCE_CHARACTERS,
            max_input_bytes: MAX_INPUT_BYTES,
            max_response_bytes: MAX_RESPONSE_BYTES,
            max_wire_bytes: 192 * 1024,
        },
        Some(
            SourceTextBudgetRecipe::ThirtyMinuteJointV1
            | SourceTextBudgetRecipe::TwentyMinuteJointStreamV1,
        ) => SourceTextBudgetLimits {
            max_source_characters: 48_000,
            max_input_bytes: 256 * 1024,
            max_response_bytes: 512 * 1024,
            max_wire_bytes: 1024 * 1024,
        },
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceTextWindow {
    pub parent_request_hash: String,
    pub source_complete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_recipe: Option<SourceTextBudgetRecipe>,
}
impl SourceTextWindow {
    pub const fn budget_limits(&self) -> SourceTextBudgetLimits {
        source_text_budget_limits(self.budget_recipe)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceTextBatchRequest {
    pub operation: TextBatchOperation,
    pub recipe: BatchTextRecipe,
    pub schema_version: u32,
    pub language: String,
    pub target_language: String,
    pub window: SourceTextWindow,
    pub context_before: Vec<String>,
    pub context_after: Vec<String>,
    pub source_text: String,
}
impl SourceTextBatchRequest {
    pub fn validate(&self, input_bytes: usize) -> Result<(), String> {
        if self.operation != TextBatchOperation::ProcessSourceTextBatchV1
            || self.recipe != BatchTextRecipe::SemanticTextFirstV5
            || self.schema_version != 1
            || self.window.parent_request_hash.is_empty()
        {
            return Err("invalid V5 text-first recipe or schema".into());
        }
        let limits = self.window.budget_limits();
        if input_bytes > limits.max_input_bytes
            || self.source_text.chars().count() > limits.max_source_characters
            || self
                .context_before
                .iter()
                .chain(&self.context_after)
                .map(|s| s.chars().count())
                .sum::<usize>()
                > MAX_CONTEXT_CHARACTERS
        {
            return Err("V5 text-first request exceeds bounded input budget".into());
        }
        if self.source_text.trim().is_empty()
            || SourceTextPlan::from_text(&self.source_text).source_text != self.source_text
        {
            return Err("V5 input requires a nonempty canonical whitespace view".into());
        }
        Ok(())
    }
}
/// Independent optional review happens before acoustic alignment. This is a
/// separate request, leaving the primary V5 request bytes unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceTextReviewRecipe {
    SourceTextReviewV1,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessorTextSentence {
    pub source_text: String,
    pub edit_script: Option<crate::EditScript>,
    pub translation: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewSourceTextBatchRequest {
    pub operation: TextBatchOperation,
    pub recipe: BatchTextRecipe,
    pub schema_version: u32,
    pub review_recipe: SourceTextReviewRecipe,
    pub thinking_recipe: crate::course_batches::BatchReviewThinkingRecipe,
    pub language: String,
    pub target_language: String,
    pub window: SourceTextWindow,
    pub context_before: Vec<String>,
    pub context_after: Vec<String>,
    pub source_text: String,
    pub processor_plan: Vec<ProcessorTextSentence>,
}
impl ReviewSourceTextBatchRequest {
    pub fn validate(&self, input_bytes: usize) -> Result<(), String> {
        if self.operation != TextBatchOperation::ReviewSourceTextBatchV1 {
            return Err("invalid source review operation".into());
        }
        SourceTextBatchRequest {
            operation: TextBatchOperation::ProcessSourceTextBatchV1,
            recipe: self.recipe,
            schema_version: self.schema_version,
            language: self.language.clone(),
            target_language: self.target_language.clone(),
            window: self.window.clone(),
            context_before: self.context_before.clone(),
            context_after: self.context_after.clone(),
            source_text: self.source_text.clone(),
        }
        .validate(input_bytes)?;
        let plan = SourceTextPlan::from_text(&self.source_text);
        let proposal = SourceTextBatchResponse {
            schema_version: 1,
            sentences: self
                .processor_plan
                .iter()
                .map(|s| SourceTextSentence {
                    source_text: s.source_text.clone(),
                    edit_script: BatchOptionalField::Missing,
                    script: BatchOptionalField::Missing,
                    translation: BatchOptionalField::Missing,
                })
                .collect(),
        };
        let spans = validate_source_text_response(&plan, &proposal)?;
        for (sentence, span) in self.processor_plan.iter().zip(spans) {
            if sentence.source_text != span.source_text
                || sentence.edit_script.as_ref().is_some_and(|script| {
                    script.schema_version != crate::EDIT_SCRIPT_SCHEMA_VERSION
                        || script
                            .ops
                            .iter()
                            .any(|op| op.ts.is_some() || op.grounded.is_some())
                })
                || sentence
                    .translation
                    .as_ref()
                    .is_some_and(|t| t.trim().is_empty() || self.target_language.is_empty())
            {
                return Err("source review processor plan is not canonical text-only input".into());
            }
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceTextBatchResponse {
    pub schema_version: u32,
    pub sentences: Vec<SourceTextSentence>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceTextSentence {
    pub source_text: String,
    #[serde(default, skip_serializing_if = "BatchOptionalField::is_missing")]
    pub edit_script: BatchOptionalField,
    #[serde(default, skip_serializing_if = "BatchOptionalField::is_missing")]
    pub script: BatchOptionalField,
    #[serde(default, skip_serializing_if = "BatchOptionalField::is_missing")]
    pub translation: BatchOptionalField,
}
impl SourceTextSentence {
    pub fn decode_auxiliary(&self) -> DecodedCueGroupAux {
        // Reuse exactly the historical V3 RawValue/duplicate-key/alias guards.
        let mut aux = ProcessedCueGroupV3 {
            cue_indices: vec![],
            edit_script: self.edit_script.clone(),
            script: self.script.clone(),
            translation: self.translation.clone(),
        }
        .decode_auxiliary();
        if aux.script.as_ref().is_some_and(|script| {
            script
                .ops
                .iter()
                .any(|op| op.ts.is_some() || op.grounded.is_some())
        }) {
            aux.script = None;
            aux.translation = None;
            aux.edit_error =
                Some("V5 text-only request supplies no word-index or grounded evidence".into());
        }
        aux
    }
    /// Scripts address the exact adopted canonical sentence, never the original
    /// whitespace track. Do not shift/repair an invalid script into success.
    pub fn decode_auxiliary_for(&self, span: &SourceSentenceSpan) -> DecodedCueGroupAux {
        let mut aux = self.decode_auxiliary();
        if aux.script.is_some() && self.source_text != span.source_text {
            aux.script = None;
            aux.translation = None;
            aux.edit_error =
                Some("edit program coordinates do not address the adopted canonical source".into());
        }
        aux
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceCharacterSpan {
    pub canonical_span: Range<usize>,
    pub raw_span: Range<usize>,
}
#[derive(Debug, Clone)]
pub struct SourceTextPlan {
    /// Single whitespace runs become one ASCII space; outer whitespace is not
    /// sent. Punctuation, case, numbers and repeated content are never changed.
    pub source_text: String,
    pub raw_text: String,
    /// Exact each-fragment bytes in raw_text; generated join separators belong
    /// to no fragment. Empty fragments retain an empty range in input order.
    pub fragments: Vec<Range<usize>>,
    /// Unicode scalar map, including collapsed interior whitespace runs.
    pub characters: Vec<SourceCharacterSpan>,
}
impl SourceTextPlan {
    pub fn from_text(raw: &str) -> Self {
        Self::build(raw.to_owned(), std::iter::once(0..raw.len()).collect())
    }
    pub fn from_fragments(fragments: &[String]) -> Self {
        let mut raw = String::new();
        let mut ranges = Vec::with_capacity(fragments.len());
        let mut previous: Option<&str> = None;
        for part in fragments {
            if !part.is_empty() {
                if let Some(previous) = previous {
                    // Invoke the shared script-aware join rather than copying
                    // provider/language conditions into the new contract.
                    if crate::segmentation::join_cue_texts(&[previous, part]).len()
                        > previous.len() + part.len()
                    {
                        raw.push(' ');
                    }
                }
                let start = raw.len();
                raw.push_str(part);
                ranges.push(start..raw.len());
                previous = Some(part);
            } else {
                ranges.push(raw.len()..raw.len());
            }
        }
        Self::build(raw, ranges)
    }
    fn build(raw_text: String, fragments: Vec<Range<usize>>) -> Self {
        let mut source_text = String::new();
        let mut characters = Vec::new();
        let mut pending: Option<Range<usize>> = None;
        for (offset, ch) in raw_text.char_indices() {
            if ch.is_whitespace() {
                let run = pending.get_or_insert(offset..offset);
                run.end = offset + ch.len_utf8();
                continue;
            }
            if let Some(run) = pending.take() {
                if !source_text.is_empty() {
                    let start = source_text.len();
                    source_text.push(' ');
                    characters.push(SourceCharacterSpan {
                        canonical_span: start..source_text.len(),
                        raw_span: run,
                    });
                }
            }
            let start = source_text.len();
            source_text.push(ch);
            characters.push(SourceCharacterSpan {
                canonical_span: start..source_text.len(),
                raw_span: offset..offset + ch.len_utf8(),
            });
        }
        Self {
            source_text,
            raw_text,
            fragments,
            characters,
        }
    }
    /// Exact scalar-aligned projection only, without acoustic interpolation.
    pub fn raw_span_for(&self, canonical_span: Range<usize>) -> Result<Range<usize>, String> {
        let first = self
            .characters
            .iter()
            .find(|c| c.canonical_span.start == canonical_span.start);
        let last = self
            .characters
            .iter()
            .find(|c| c.canonical_span.end == canonical_span.end);
        match (first, last) {
            (Some(first), Some(last)) if canonical_span.start < canonical_span.end => {
                Ok(first.raw_span.start..last.raw_span.end)
            }
            _ => Err("canonical source range is not a nonempty scalar-aligned span".into()),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceSentenceSpan {
    /// Exact adopted sentence in the canonical view, excluding outer spaces.
    pub canonical_span: Range<usize>,
    /// Contiguous complete raw ownership; leading spaces belong to this span,
    /// with final trailing whitespace retained in the final span.
    pub raw_span: Range<usize>,
    pub source_text: String,
    pub raw_text: String,
}
pub fn safe_text_cut(text: &str, cut: usize) -> bool {
    if cut == 0 || cut >= text.len() || !text.is_char_boundary(cut) {
        return false;
    }
    if text
        .grapheme_indices(true)
        .any(|(i, g)| i < cut && cut < i + g.len())
    {
        return false;
    }
    let left = text[..cut].chars().next_back();
    let right = text[cut..].chars().next();
    if right.is_some_and(|c| ".,;:!?%)]}’\"".contains(c)) {
        return false;
    }
    // Contractions and hyphenated English words are indivisible even where
    // UAX word segmentation treats their joining punctuation separately.
    if matches!(left, Some('-' | '\'' | '’')) && right.is_some_and(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    if left.is_some_and(|c| c.is_ascii_alphabetic()) && matches!(right, Some('-' | '\'' | '’')) {
        return false;
    }
    for (start, word) in text.unicode_word_indices() {
        if start < cut
            && cut < start + word.len()
            && word.chars().any(|c| c.is_ascii_alphanumeric())
        {
            let segments: Vec<_> = word.trim_matches('.').split('.').collect();
            let abbreviation = segments.len() > 1
                && segments.iter().all(|s| {
                    !s.is_empty() && s.len() <= 3 && s.chars().all(|c| c.is_ascii_alphabetic())
                });
            let decimal = segments.len() > 1
                && segments
                    .iter()
                    .all(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()));
            // A mistaken no-space ASR period between full words may be a real
            // sentence break; internal abbreviation/decimal points may not.
            if left != Some('.') || abbreviation || decimal {
                return false;
            }
        }
    }
    true
}
/// Strict ordered non-whitespace scalar coverage. The only tolerated format
/// difference is whitespace; punctuation/case/numbers/repetitions must match.
/// Never search ahead, sort, deduplicate, fuzzy match or pad omitted text.
pub fn validate_source_text_response(
    plan: &SourceTextPlan,
    response: &SourceTextBatchResponse,
) -> Result<Vec<SourceSentenceSpan>, String> {
    if response.schema_version != 1 || response.sentences.is_empty() {
        return Err("invalid V5 sentence schema".into());
    }
    let expected: Vec<_> = plan
        .source_text
        .char_indices()
        .filter(|(_, c)| !c.is_whitespace())
        .collect();
    if expected.is_empty() {
        return Err("V5 source has no non-whitespace content".into());
    }
    let mut cursor = 0;
    let mut raw_start = 0;
    let mut result = Vec::with_capacity(response.sentences.len());
    for sentence in &response.sentences {
        let start = cursor;
        for ch in sentence.source_text.chars().filter(|c| !c.is_whitespace()) {
            if expected.get(cursor).map(|(_, c)| *c) != Some(ch) {
                return Err("V5 sentence ownership differs from the ordered source".into());
            }
            cursor += 1;
        }
        if cursor == start {
            return Err("V5 sentence source_text is empty".into());
        }
        let canonical_span =
            expected[start].0..expected[cursor - 1].0 + expected[cursor - 1].1.len_utf8();
        if cursor < expected.len() && !safe_text_cut(&plan.source_text, canonical_span.end) {
            return Err(
                "V5 sentence boundary cuts an English word, abbreviation or punctuation unit"
                    .into(),
            );
        }
        let projected = plan.raw_span_for(canonical_span.clone())?;
        let raw_end = if cursor == expected.len() {
            plan.raw_text.len()
        } else {
            projected.end
        };
        let raw_span = raw_start..raw_end;
        result.push(SourceSentenceSpan {
            source_text: plan.source_text[canonical_span.clone()].to_owned(),
            raw_text: plan.raw_text[raw_span.clone()].to_owned(),
            canonical_span,
            raw_span,
        });
        raw_start = raw_end;
    }
    if cursor != expected.len() {
        return Err("V5 sentence ownership omits the source tail".into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn response(parts: &[&str]) -> SourceTextBatchResponse {
        serde_json::from_value(json!({"schema_version":1,"sentences":parts.iter().map(|s|json!({"source_text":s,"edit_script":null,"translation":null})).collect::<Vec<_>>()})).unwrap()
    }
    fn request(text: &str) -> SourceTextBatchRequest {
        SourceTextBatchRequest {
            operation: TextBatchOperation::ProcessSourceTextBatchV1,
            recipe: BatchTextRecipe::SemanticTextFirstV5,
            schema_version: 1,
            language: "en".into(),
            target_language: "zh".into(),
            window: SourceTextWindow {
                budget_recipe: None,
                parent_request_hash: "parent".into(),
                source_complete: false,
            },
            context_before: vec![],
            context_after: vec![],
            source_text: text.into(),
        }
    }
    #[test]
    fn source_review_freezes_role_policy_and_reuses_the_v5_source_response() {
        let primary = request("The panel works. Now continue.");
        let primary_before = serde_json::to_vec(&primary).unwrap();
        let review:ReviewSourceTextBatchRequest=serde_json::from_value(json!({
            "operation":"review_source_text_batch_v1","recipe":"semantic_text_first_v5","schema_version":1,
            "review_recipe":"source_text_review_v1","thinking_recipe":"enabled_v1",
            "language":"en","target_language":"zh","window":{"parent_request_hash":"parent","source_complete":false},
            "context_before":[],"context_after":[],"source_text":primary.source_text,
            "processor_plan":[{"source_text":"The panel works. Now continue.","edit_script":null,"translation":"existing MT"}]
        })).unwrap();
        assert!(review
            .validate(serde_json::to_vec(&review).unwrap().len())
            .is_ok());
        // Reviewer may correct the source partition before any timing is bound.
        let result = response(&["The panel works.", "Now continue."]);
        assert_eq!(
            validate_source_text_response(&SourceTextPlan::from_text(&review.source_text), &result)
                .unwrap()
                .len(),
            2
        );
        assert_eq!(serde_json::to_vec(&primary).unwrap(), primary_before);
        assert!(!String::from_utf8(primary_before)
            .unwrap()
            .contains("processor_plan"));
        let mut invalid = serde_json::to_value(&review).unwrap();
        invalid["thinking_recipe"] = json!("disabled_v1");
        assert!(serde_json::from_value::<ReviewSourceTextBatchRequest>(invalid).is_err());
        let mut invalid = review.clone();
        invalid.processor_plan.clear();
        assert!(invalid.validate(0).is_err());
        let mut invalid = review;
        invalid.processor_plan[0].source_text = "The panel works.".into();
        assert!(invalid.validate(0).is_err());
    }
    #[test]
    fn source_review_input_rejects_acoustic_plan_fields_and_unrequested_translation() {
        let base = json!({"operation":"review_source_text_batch_v1","recipe":"semantic_text_first_v5","schema_version":1,"review_recipe":"source_text_review_v1","thinking_recipe":"enabled_v1","language":"en","target_language":"","window":{"parent_request_hash":"parent","source_complete":true},"context_before":[],"context_after":[],"source_text":"Hello.","processor_plan":[{"source_text":"Hello.","edit_script":null,"translation":null}]});
        let good: ReviewSourceTextBatchRequest = serde_json::from_value(base.clone()).unwrap();
        assert!(good
            .validate(serde_json::to_vec(&good).unwrap().len())
            .is_ok());
        let mut no_target = base.clone();
        no_target["processor_plan"][0]["translation"] = json!("unrequested");
        assert!(
            serde_json::from_value::<ReviewSourceTextBatchRequest>(no_target)
                .unwrap()
                .validate(0)
                .is_err()
        );
        let mut acoustic = base.clone();
        acoustic["processor_plan"][0]["edit_script"] = json!({"schema_version":2,"ops":[{"op":"keep","src_span":{"start":0,"end":6},"new_text":null,"ts":{"from_word":0,"to_word":1},"grounded":true,"reason":null}]});
        assert!(
            serde_json::from_value::<ReviewSourceTextBatchRequest>(acoustic)
                .unwrap()
                .validate(0)
                .is_err()
        );
        let mut noncanonical = base;
        noncanonical["processor_plan"][0]["source_text"] = json!(" Hello. ");
        assert!(
            serde_json::from_value::<ReviewSourceTextBatchRequest>(noncanonical)
                .unwrap()
                .validate(0)
                .is_err()
        );
        assert!(good.validate(MAX_INPUT_BYTES + 1).is_err());
    }
    #[test]
    fn canonical_whitespace_and_fragment_maps_preserve_every_raw_byte() {
        let fragments = vec![
            "  Hello \t".to_owned(),
            "世界！".into(),
            "".into(),
            " Next.\n".into(),
        ];
        let plan = SourceTextPlan::from_fragments(&fragments);
        assert_eq!(plan.source_text, "Hello 世界！ Next.");
        for (part, range) in fragments.iter().zip(&plan.fragments) {
            assert_eq!(&plan.raw_text[range.clone()], part);
        }
        let spans =
            validate_source_text_response(&plan, &response(&["Hello 世界！", "Next."])).unwrap();
        assert_eq!(spans[0].raw_span.start, 0);
        assert_eq!(spans[0].raw_span.end, spans[1].raw_span.start);
        assert_eq!(spans[1].raw_span.end, plan.raw_text.len());
        assert_eq!(
            spans
                .iter()
                .map(|s| s.raw_text.as_str())
                .collect::<String>(),
            plan.raw_text
        );
        for span in spans {
            assert_eq!(
                &plan.source_text[span.canonical_span.clone()],
                span.source_text
            );
        }
        let cjk = SourceTextPlan::from_fragments(&["今天".into(), "天气。".into()]);
        assert_eq!(cjk.source_text, "今天天气。");
        let latin = SourceTextPlan::from_fragments(&["one".into(), "two".into()]);
        assert_eq!(latin.raw_text, "one two");
        assert_eq!(latin.fragments, vec![0..3, 4..7]);
    }
    #[test]
    fn semantic_sentences_can_cut_inside_one_acoustic_fragment() {
        let plan = SourceTextPlan::from_fragments(&[
            "The feature works. Now keep the continuation together.".into(),
        ]);
        let spans = validate_source_text_response(
            &plan,
            &response(&["The feature works.", "Now keep the continuation together."]),
        )
        .unwrap();
        assert_eq!(spans.len(), 2);
        assert!(spans[0].raw_span.end < plan.fragments[0].end);
        assert!(spans[1].raw_span.start > plan.fragments[0].start);
        assert_eq!(plan.fragments.len(), 1);
    }
    #[test]
    fn whitespace_variation_is_the_only_permitted_source_difference() {
        let plan = SourceTextPlan::from_text("Ａ\t repeat repeat 3.0!\nNext.");
        let spans =
            validate_source_text_response(&plan, &response(&["Ａ repeat\nrepeat 3.0!", " Next. "]))
                .unwrap();
        assert_eq!(spans[0].source_text, "Ａ repeat repeat 3.0!");
        for parts in [
            vec!["A repeat repeat 3.0!", "Next."],
            vec!["Ａ repeat 3.0!", "Next."],
            vec!["Ａ repeat repeat 3.1!", "Next."],
            vec!["Next.", "Ａ repeat repeat 3.0!"],
            vec!["Ａ repeat repeat 3.0!"],
            vec!["Ａ repeat repeat 3.0!", "Next.", "Next."],
            vec!["Ａ repeat repeat 3.0", "Next."],
        ] {
            assert!(
                validate_source_text_response(&plan, &response(&parts)).is_err(),
                "accepted {parts:?}"
            );
        }
    }
    #[test]
    fn english_words_contractions_abbreviations_decimals_and_graphemes_cannot_be_cut() {
        for (source, parts) in [
            ("project", vec!["pro", "ject"]),
            ("don't", vec!["don'", "t"]),
            ("well-known", vec!["well-", "known"]),
            ("U.S.A.", vec!["U.", "S.A."]),
            ("e.g. here", vec!["e.", "g. here"]),
            ("3.0", vec!["3.", "0"]),
            ("Cafe\u{301}.", vec!["Cafe", "\u{301}."]),
            ("Hello.", vec!["Hello", "."]),
        ] {
            assert!(
                validate_source_text_response(
                    &SourceTextPlan::from_text(source),
                    &response(&parts)
                )
                .is_err(),
                "accepted {source}"
            );
        }
        assert!(validate_source_text_response(
            &SourceTextPlan::from_text("product.project. So continue."),
            &response(&["product.", "project.", "So continue."])
        )
        .is_ok());
        assert!(validate_source_text_response(
            &SourceTextPlan::from_text("一句。下一句。"),
            &response(&["一句。", "下一句。"])
        )
        .is_ok());
    }
    #[test]
    fn auxiliary_errors_do_not_destroy_valid_ownership_or_repair_coordinates() {
        let plan = SourceTextPlan::from_text("Hello world.");
        let reply:SourceTextBatchResponse=serde_json::from_value(json!({"schema_version":1,"sentences":[{"source_text":"Hello  world.","edit_script":{"schema_version":2,"ops":[]},"translation":"discard"}]})).unwrap();
        let spans = validate_source_text_response(&plan, &reply).unwrap();
        let aux = reply.sentences[0].decode_auxiliary_for(&spans[0]);
        assert!(aux.edit_error.is_some() && aux.script.is_none() && aux.translation.is_none());
        let reply:SourceTextBatchResponse=serde_json::from_str(r#"{"schema_version":1,"sentences":[{"source_text":"Hello world.","edit_script":{"schema_version":2,"schema_version":2,"ops":[]},"translation":"discard"}]}"#).unwrap();
        assert!(validate_source_text_response(&plan, &reply).is_ok());
        assert!(reply.sentences[0].decode_auxiliary().edit_error.is_some());
        let reply:SourceTextBatchResponse=serde_json::from_value(json!({"schema_version":1,"sentences":[{"source_text":"Hello world.","edit_script":null,"script":null,"translation":"discard"}]})).unwrap();
        assert!(reply.sentences[0].decode_auxiliary().edit_error.is_some());
    }
    #[test]
    fn invented_acoustic_evidence_is_rejected_per_sentence() {
        let reply:SourceTextBatchResponse=serde_json::from_value(json!({"schema_version":1,"sentences":[{"source_text":"Hello.","edit_script":{"schema_version":2,"ops":[{"op":"keep","src_span":{"start":0,"end":6},"new_text":null,"ts":{"from_word":0,"to_word":1},"grounded":true,"reason":null}]},"translation":"discard"}]})).unwrap();
        let plan = SourceTextPlan::from_text("Hello.");
        assert!(validate_source_text_response(&plan, &reply).is_ok());
        let aux = reply.sentences[0].decode_auxiliary();
        assert!(aux.edit_error.is_some() && aux.translation.is_none());
    }
    #[test]
    fn schema_duplicates_extra_keys_and_whitespace_only_sentences_are_rejected() {
        for raw in [
            r#"{"schema_version":1,"sentences":[],"extra":1}"#,
            r#"{"schema_version":1,"sentences":[{"source_text":"a","source_text":"a"}]}"#,
            r#"{"schema_version":1,"sentences":[{"source_text":"a","time":1}]}"#,
        ] {
            assert!(serde_json::from_str::<SourceTextBatchResponse>(raw).is_err());
        }
        let plan = SourceTextPlan::from_text("a");
        for reply in [response(&[]), response(&[" "]), response(&["a", " "])] {
            assert!(validate_source_text_response(&plan, &reply).is_err());
        }
    }
    #[test]
    fn request_budget_and_time_free_shape_are_independent_of_old_cue_limit() {
        let input = request("A complete utterance. ".repeat(100).trim_end());
        let bytes = serde_json::to_vec(&input).unwrap();
        assert!(input.validate(bytes.len()).is_ok());
        assert!(bytes.len() < MAX_INPUT_BYTES);
        let mut value = serde_json::to_value(&input).unwrap();
        value["words"] = json!([]);
        assert!(serde_json::from_value::<SourceTextBatchRequest>(value).is_err());
        assert!(request(&"x".repeat(MAX_SOURCE_CHARACTERS + 1))
            .validate(0)
            .is_err());
        assert!(input.validate(MAX_INPUT_BYTES + 1).is_err());
        assert!(request("  noncanonical").validate(0).is_err());
        assert_eq!(
            serde_json::to_value(input.recipe).unwrap(),
            "semantic_text_first_v5"
        );
        assert_eq!(
            serde_json::to_value(input.operation).unwrap(),
            "process_source_text_batch_v1"
        );
    }
    #[test]
    fn source_budget_none_keeps_exact_historical_window_bytes_and_strict_recipe() {
        let old = r#"{"parent_request_hash":"parent","source_complete":false}"#;
        let window: SourceTextWindow = serde_json::from_str(old).unwrap();
        assert_eq!(window.budget_recipe, None);
        assert_eq!(serde_json::to_string(&window).unwrap(), old);
        assert_eq!(window.budget_limits(), source_text_budget_limits(None));
        assert_eq!(window.budget_limits().max_source_characters, 12_000);
        assert_eq!(window.budget_limits().max_wire_bytes, 192 * 1024);
        let unknown =
            r#"{"parent_request_hash":"parent","source_complete":false,"budget_recipe":"future"}"#;
        assert!(serde_json::from_str::<SourceTextWindow>(unknown).is_err());
        assert_eq!(
            serde_json::to_string(&SourceTextBudgetRecipe::ThirtyMinuteJointV1).unwrap(),
            "\"thirty_minute_joint_v1\""
        );
    }

    #[test]
    fn source_budget_large_accepts_32k_but_preserves_character_and_domain_limits() {
        let mut large = request(&"x".repeat(32_000));
        assert!(large
            .validate(serde_json::to_vec(&large).unwrap().len())
            .is_err());
        large.window.budget_recipe = Some(SourceTextBudgetRecipe::ThirtyMinuteJointV1);
        let limits = large.window.budget_limits();
        assert_eq!(limits.max_source_characters, 48_000);
        assert_eq!(limits.max_input_bytes, 256 * 1024);
        assert_eq!(limits.max_response_bytes, 512 * 1024);
        assert_eq!(limits.max_wire_bytes, 1024 * 1024);
        assert!(large
            .validate(serde_json::to_vec(&large).unwrap().len())
            .is_ok());
        assert!(large.validate(limits.max_input_bytes + 1).is_err());
        large.source_text = "x".repeat(limits.max_source_characters + 1);
        assert!(large.validate(0).is_err());
        large.source_text = "Text.".into();
        large.context_before = vec!["x".repeat(MAX_CONTEXT_CHARACTERS + 1)];
        assert!(large.validate(0).is_err());
    }

    #[test]
    fn source_budget_review_uses_same_large_window_including_processor_draft_bytes() {
        let source = "x".repeat(32_000);
        let mut review: ReviewSourceTextBatchRequest = serde_json::from_value(json!({
            "operation":"review_source_text_batch_v1","recipe":"semantic_text_first_v5","schema_version":1,
            "review_recipe":"source_text_review_v1","thinking_recipe":"enabled_v1","language":"en","target_language":"zh",
            "window":{"parent_request_hash":"parent","source_complete":true,"budget_recipe":"thirty_minute_joint_v1"},
            "context_before":[],"context_after":[],"source_text":source,
            "processor_plan":[{"source_text":source,"edit_script":null,"translation":"文".repeat(32_000)}]
        })).unwrap();
        let bytes = serde_json::to_vec(&review).unwrap().len();
        assert!(bytes > MAX_INPUT_BYTES);
        assert!(review.validate(bytes).is_ok());
        review.window.budget_recipe = None;
        assert!(review.validate(bytes).is_err());
        review.window.budget_recipe = Some(SourceTextBudgetRecipe::ThirtyMinuteJointV1);
        assert!(review
            .validate(review.window.budget_limits().max_input_bytes + 1)
            .is_err());
    }
}

#[cfg(test)]
mod twenty_minute_stream_tests {
    use super::*;
    use crate::course_batches::{business_batch_window_ms, BusinessBatchWindowRecipe as Window};
    #[test]
    fn new_stream_recipe_is_bound_to_twenty_minutes_and_old_thirty_is_not_upgraded() {
        assert_eq!(
            business_batch_window_ms(Some(Window::TwentyMinutesV1)),
            1_200_000
        );
        assert_eq!(
            business_batch_window_ms(Some(Window::ThirtyMinutesV1)),
            1_800_000
        );
        assert_eq!(business_batch_window_ms(None), 600_000);
        assert!(budget_matches_business_window(
            Some(SourceTextBudgetRecipe::TwentyMinuteJointStreamV1),
            Some(Window::TwentyMinutesV1)
        ));
        assert!(!budget_matches_business_window(
            Some(SourceTextBudgetRecipe::TwentyMinuteJointStreamV1),
            Some(Window::ThirtyMinutesV1)
        ));
        assert!(!budget_matches_business_window(
            Some(SourceTextBudgetRecipe::ThirtyMinuteJointV1),
            Some(Window::TwentyMinutesV1)
        ));
        assert!(budget_matches_business_window(None, None));
    }
}
