//! Explicit V2 partial adoption. The original model response is never repaired.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TailRecoveryReason {
    MissingTail,
    ShortDeclaredTail,
    UnfinishedEofSuffix,
}

/// Small per-window diagnosis. No transcript, reasoning, credentials or audio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TailCoverageRecovery {
    pub source_binding: String,
    pub verified_units: usize,
    pub total_units: usize,
    pub model_pending_tail: Option<SourceUnitRange>,
    pub source_complete: bool,
    pub reason: TailRecoveryReason,
}
impl TailCoverageRecovery {
    pub fn valid(&self) -> bool {
        !self.source_binding.is_empty()
            && self.source_binding.len() <= 160
            && self.verified_units > 0
            && self.verified_units < self.total_units
            && self.model_pending_tail.is_none_or(|tail| {
                tail.start == self.verified_units
                    && tail.end >= tail.start
                    && tail.end <= self.total_units
            })
    }
}
pub struct PrefixTailValidation {
    pub validated: ValidatedProcessedText,
    pub recovery: Option<TailCoverageRecovery>,
}

/// V1 stays strict. V2 may retain only a fully verified continuous sentence
/// prefix, leaving ALL remaining source owned by the program, never the model.
/// Internal gaps, overlaps, changed bindings or impossible ranges still fail.
pub fn validate_referenced_text_prefix(
    plan: &ReferencedTextPlan,
    response: &ReferencedTextBatchResponse,
    source_complete: bool,
    target_language: &str,
    source_binding: &str,
    language: &str,
) -> Result<PrefixTailValidation, String> {
    let original_error = match validate_referenced_text_response(
        plan,
        response,
        source_complete,
        target_language,
        source_binding,
        language,
    ) {
        Ok(validated) => {
            return Ok(PrefixTailValidation {
                validated,
                recovery: None,
            })
        }
        Err(error) => error,
    };
    let cursor = response.sentences.last().map_or(0, |s| s.source_range.end);
    let count = plan.units.len();
    if cursor == 0
        || cursor >= count
        || response.schema_version != 1
        || response.source_binding != source_binding
        || response
            .pending_tail
            .is_some_and(|tail| tail.start != cursor || tail.end < cursor || tail.end > count)
    {
        return Err(original_error);
    }
    // Use the original complete source plan: rebuilding a truncated view would
    // trim whitespace, alter unit IDs or widen the final prefix raw ownership.
    let (sentences, verified) = validate_referenced_sentence_prefix(
        plan,
        response,
        target_language,
        source_binding,
        language,
    )?;
    debug_assert_eq!(verified, cursor);
    let mut validated = ValidatedProcessedText {
        sentences,
        pending_tail: None,
    };
    if !source_complete {
        validated.pending_tail = Some(plan.span(SourceUnitRange {
            start: cursor,
            end: count,
        })?);
    }
    let recovery = TailCoverageRecovery {
        source_binding: source_binding.into(),
        verified_units: cursor,
        total_units: count,
        model_pending_tail: response.pending_tail,
        source_complete,
        reason: if source_complete {
            TailRecoveryReason::UnfinishedEofSuffix
        } else if response.pending_tail.is_none() {
            TailRecoveryReason::MissingTail
        } else {
            TailRecoveryReason::ShortDeclaredTail
        },
    };
    debug_assert!(recovery.valid());
    Ok(PrefixTailValidation {
        validated,
        recovery: Some(recovery),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (ReferencedTextPlan, ReferencedTextBatchResponse) {
        let p = ReferencedTextPlan::from_source_plan(&SourceTextPlan::from_text(
            "A complete sentence. An unfinished tail",
        ));
        let cut = p.units.iter().position(|u| u.text.contains("An")).unwrap();
        let span = p.span(SourceUnitRange { start: 0, end: cut }).unwrap();
        let r = ReferencedTextBatchResponse {
            schema_version: 1,
            source_binding: p.source_binding("parent"),
            sentences: vec![ProcessedTextSentence {
                source_range: SourceUnitRange { start: 0, end: cut },
                processed_text: span.source_text,
                deleted_ranges: vec![],
                translation: Some("完整句译文".into()),
                enhancement_errors: vec![],
            }],
            pending_tail: Some(SourceUnitRange {
                start: cut,
                end: p.units.len() - 1,
            }),
        };
        (p, r)
    }
    #[test]
    fn short_tail_keeps_verified_prefix_and_entire_suffix_without_mutating_original() {
        let (p, r) = fixture();
        let before = serde_json::to_vec(&r).unwrap();
        assert!(
            validate_referenced_text_response(&p, &r, false, "zh", &r.source_binding, "en")
                .is_err()
        );
        let result =
            validate_referenced_text_prefix(&p, &r, false, "zh", &r.source_binding, "en").unwrap();
        assert_eq!(result.validated.sentences.len(), 1);
        assert_eq!(
            result.validated.sentences[0].translation.as_deref(),
            Some("完整句译文")
        );
        assert!(result.validated.sentences[0].diagnostics.is_empty());
        assert!(result.validated.sentences[0].span.raw_span.end < p.source.raw_text.len());
        assert_eq!(
            result.validated.pending_tail.as_ref().unwrap().source_text,
            "An unfinished tail"
        );
        assert_eq!(result.recovery.unwrap().total_units, p.units.len());
        assert_eq!(before, serde_json::to_vec(&r).unwrap());
    }
    #[test]
    fn missing_tail_and_eof_leave_only_the_unclaimed_suffix_unprocessed() {
        let (p, mut r) = fixture();
        r.pending_tail = None;
        for eof in [false, true] {
            let result =
                validate_referenced_text_prefix(&p, &r, eof, "zh", &r.source_binding, "en")
                    .unwrap();
            assert_eq!(result.validated.sentences.len(), 1);
            assert_eq!(result.validated.pending_tail.is_some(), !eof);
            let note = result.recovery.unwrap();
            assert!(note.valid());
            assert_eq!(note.source_complete, eof);
        }
    }
    #[test]
    fn invalid_ownership_is_never_repaired() {
        let (p, r) = fixture();
        let mut bad = r.clone();
        bad.source_binding = "other".into();
        assert!(
            validate_referenced_text_prefix(&p, &bad, false, "zh", &r.source_binding, "en")
                .is_err()
        );
        let mut bad = r.clone();
        bad.sentences[0].source_range.start = 1;
        assert!(
            validate_referenced_text_prefix(&p, &bad, false, "zh", &r.source_binding, "en")
                .is_err()
        );
        let mut bad = r.clone();
        bad.pending_tail.as_mut().unwrap().start += 1;
        assert!(
            validate_referenced_text_prefix(&p, &bad, false, "zh", &r.source_binding, "en")
                .is_err()
        );
        let mut bad = r.clone();
        bad.pending_tail.as_mut().unwrap().end = p.units.len() + 1;
        assert!(
            validate_referenced_text_prefix(&p, &bad, false, "zh", &r.source_binding, "en")
                .is_err()
        );
    }
    #[test]
    fn internal_gap_overlap_and_reorder_never_leave_a_salvageable_prefix() {
        let (p, r) = fixture();
        for start in [0, 2] {
            let mut bad = r.clone();
            let mut first = bad.sentences[0].clone();
            first.source_range.end = 1;
            first.processed_text = p.span(first.source_range).unwrap().source_text;
            bad.sentences[0].source_range.start = start;
            bad.sentences.insert(0, first);
            assert!(validate_referenced_text_prefix(
                &p,
                &bad,
                false,
                "zh",
                &r.source_binding,
                "en"
            )
            .is_err());
        }
        let mut bad = r.clone();
        bad.sentences[0].source_range.end = p.units.len() + 1;
        assert!(
            validate_referenced_text_prefix(&p, &bad, false, "zh", &r.source_binding, "en")
                .is_err()
        );
    }
    #[test]
    fn correct_full_and_pending_responses_keep_the_strict_path() {
        let (p, mut r) = fixture();
        r.pending_tail.as_mut().unwrap().end = p.units.len();
        let result =
            validate_referenced_text_prefix(&p, &r, false, "zh", &r.source_binding, "en").unwrap();
        assert!(result.recovery.is_none());
        assert!(result.validated.pending_tail.is_some());
    }
}
