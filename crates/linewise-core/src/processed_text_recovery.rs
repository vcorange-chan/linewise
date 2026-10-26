//! Explicit opt-in local source ownership recovery. Never used by V6 strict.
use super::*;

pub const LOCAL_SOURCE_RECOVERY_DIAGNOSTIC: &str = "local source ownership fallback:";

/// A derived, review-safe view; original model response/raw remains immutable.
pub struct LocalReferencedRecovery {
    pub response: ReferencedTextBatchResponse,
    pub validation: PrefixTailValidation,
    /// Only ownership-unsafe coarse blocks; cleanup failures keep their sentence boundaries.
    pub fallback_ranges: Vec<SourceUnitRange>,
    /// Candidate rejection includes ownership blocks and local illegal cleanup.
    pub rejected_candidate_ranges: Vec<SourceUnitRange>,
}
#[derive(Clone)]
struct Block {
    range: SourceUnitRange,
    candidate: Option<usize>,
}
fn push_block(blocks: &mut Vec<Block>, mut block: Block) {
    // Work in supplied command order. Any backwards/overlapping connected
    // component loses ALL model edits/MT; commands are never sorted into validity.
    while blocks
        .last()
        .is_some_and(|previous| previous.range.end > block.range.start)
    {
        let previous = blocks.pop().expect("last block");
        block.range.start = block.range.start.min(previous.range.start);
        block.range.end = block.range.end.max(previous.range.end);
        block.candidate = None;
    }
    let end = blocks.last().map_or(0, |previous| previous.range.end);
    if end < block.range.start {
        // A gap has no proved sentence boundary on either side. Reject both
        // neighboring candidates as one original coarse block, never publish
        // the missing one or two source words as a complete sentence.
        block.range.start = blocks.pop().map_or(0, |previous| previous.range.start);
        block.candidate = None;
    }
    push_contiguous(blocks, block);
}
fn push_contiguous(blocks: &mut Vec<Block>, block: Block) {
    if let Some(previous) = blocks.last_mut() {
        if previous.candidate.is_none()
            && block.candidate.is_none()
            && previous.range.end == block.range.start
        {
            previous.range.end = block.range.end;
            return;
        }
    }
    blocks.push(block);
}
fn original(
    plan: &ReferencedTextPlan,
    range: SourceUnitRange,
) -> Result<ProcessedTextSentence, String> {
    Ok(ProcessedTextSentence {
        source_range: range,
        processed_text: plan.span(range)?.source_text,
        deleted_ranges: vec![],
        translation: None,
        enhancement_errors: vec![],
    })
}

/// First preserve the ordinary strict result. If ownership conflicts, replace
/// only provable interval components/gaps with explicit original source blocks.
/// Invalid identities/empty, reversed or out-of-source claims are not guessed.
pub fn validate_referenced_text_local_recovery(
    plan: &ReferencedTextPlan,
    response: &ReferencedTextBatchResponse,
    source_complete: bool,
    target_language: &str,
    source_binding: &str,
    language: &str,
) -> Result<LocalReferencedRecovery, String> {
    let strict = validate_referenced_text_response(
        plan,
        response,
        source_complete,
        target_language,
        source_binding,
        language,
    );
    if response.schema_version != 1
        || response.source_binding != source_binding
        || source_binding.is_empty()
        || plan.units.is_empty()
    {
        return Err("invalid or differently bound local source response".into());
    }
    let count = plan.units.len();
    if response
        .sentences
        .iter()
        .any(|s| s.source_range.start >= s.source_range.end || s.source_range.end > count)
        || response
            .pending_tail
            .is_some_and(|r| r.start >= r.end || r.end != count)
    {
        return Err("local source recovery cannot locate invalid or out-of-source ranges".into());
    }
    let mut coarse = Vec::new();
    let (mut normalized, mut validated, recovery) = if let Ok(validated) = strict {
        (response.clone(), validated, None)
    } else {
        let mut blocks = Vec::new();
        for (i, candidate) in response.sentences.iter().enumerate() {
            push_block(
                &mut blocks,
                Block {
                    range: candidate.source_range,
                    candidate: Some(i),
                },
            );
        }
        let last = blocks.last().map_or(0, |b| b.range.end);
        let mut cut = count;
        if !source_complete {
            cut = response
                .pending_tail
                .map_or(last, |tail| tail.start.min(last));
            while blocks.last().is_some_and(|b| b.range.end > cut) {
                cut = cut.min(blocks.pop().expect("last block").range.start);
            }
        } else if let Some(tail) = response.pending_tail {
            push_block(
                &mut blocks,
                Block {
                    range: tail,
                    candidate: None,
                },
            );
        }
        if source_complete && blocks.last().map_or(0, |b| b.range.end) < count {
            let start = blocks.last().map_or(0, |b| b.range.end);
            push_block(
                &mut blocks,
                Block {
                    range: SourceUnitRange { start, end: count },
                    candidate: None,
                },
            );
        }
        let mut sentences = Vec::with_capacity(blocks.len());
        for block in blocks {
            if let Some(index) = block.candidate {
                sentences.push(response.sentences[index].clone());
            } else {
                coarse.push(block.range);
                sentences.push(original(plan, block.range)?);
            }
        }
        let pending_tail = (!source_complete && cut < count).then_some(SourceUnitRange {
            start: cut,
            end: count,
        });
        let normalized = ReferencedTextBatchResponse {
            schema_version: 1,
            source_binding: source_binding.into(),
            sentences,
            pending_tail,
        };
        let validated = validate_referenced_text_response(
            plan,
            &normalized,
            source_complete,
            target_language,
            source_binding,
            language,
        )?;
        let recovery =
            (cut > 0 && cut < count && (source_complete || response.pending_tail != pending_tail))
                .then(|| TailCoverageRecovery {
                    source_binding: source_binding.into(),
                    verified_units: cut,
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
                })
                .filter(TailCoverageRecovery::valid);
        (normalized, validated, recovery)
    };
    let mut fallback_ranges = Vec::new();
    let mut rejected_candidate_ranges = Vec::new();
    for (candidate, adopted) in normalized
        .sentences
        .iter_mut()
        .zip(&mut validated.sentences)
    {
        let ownership_fallback = coarse.contains(&candidate.source_range);
        if ownership_fallback || adopt_sentence(plan, candidate, language).is_err() {
            *candidate = original(plan, candidate.source_range)?;
            rejected_candidate_ranges.push(candidate.source_range);
            if ownership_fallback {
                fallback_ranges.push(candidate.source_range);
                adopted.diagnostics.push(format!("{LOCAL_SOURCE_RECOVERY_DIAGNOSTIC} original source/audio retained; candidate edits and translation rejected"));
            }
        } else {
            candidate.processed_text = adopted.processed_text.clone();
            candidate.translation = adopted.translation.clone();
            candidate.enhancement_errors.clear();
        }
    }
    // Review receives this derived, strictly valid view, never the bad original.
    validate_referenced_text_response(
        plan,
        &normalized,
        source_complete,
        target_language,
        source_binding,
        language,
    )?;
    Ok(LocalReferencedRecovery {
        response: normalized,
        validation: PrefixTailValidation {
            validated,
            recovery,
        },
        fallback_ranges,
        rejected_candidate_ranges,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn plan() -> ReferencedTextPlan {
        ReferencedTextPlan::from_source_plan(&SourceTextPlan::from_text(
            "alpha beta gamma delta epsilon zeta eta theta iota kappa",
        ))
    }
    fn response(
        plan: &ReferencedTextPlan,
        ranges: &[(usize, usize)],
    ) -> ReferencedTextBatchResponse {
        ReferencedTextBatchResponse {
            schema_version: 1,
            source_binding: "bound".into(),
            pending_tail: None,
            sentences: ranges
                .iter()
                .map(|&(start, end)| ProcessedTextSentence {
                    source_range: SourceUnitRange { start, end },
                    processed_text: plan
                        .span(SourceUnitRange { start, end })
                        .unwrap()
                        .source_text,
                    deleted_ranges: vec![],
                    translation: Some(format!("MT {start}..{end}")),
                    enhancement_errors: vec![],
                })
                .collect(),
        }
    }
    fn recover(
        plan: &ReferencedTextPlan,
        r: &ReferencedTextBatchResponse,
        complete: bool,
    ) -> LocalReferencedRecovery {
        validate_referenced_text_local_recovery(plan, r, complete, "zh", "bound", "en").unwrap()
    }
    fn coverage(plan: &ReferencedTextPlan, r: &LocalReferencedRecovery) {
        let mut cursor = 0;
        for row in &r.response.sentences {
            assert_eq!(row.source_range.start, cursor);
            cursor = row.source_range.end;
        }
        if let Some(tail) = r.response.pending_tail {
            assert_eq!(tail.start, cursor);
            cursor = tail.end;
        }
        assert_eq!(cursor, plan.units.len());
        assert!(validate_referenced_text_response(
            plan,
            &r.response,
            r.response.pending_tail.is_none(),
            "zh",
            "bound",
            "en"
        )
        .is_ok());
        for range in &r.fallback_ranges {
            let row = r
                .response
                .sentences
                .iter()
                .find(|row| row.source_range == *range)
                .unwrap();
            assert_eq!(row.processed_text, plan.span(*range).unwrap().source_text);
            assert!(row.deleted_ranges.is_empty());
            assert!(row.translation.is_none());
        }
    }
    #[test]
    fn local_recovery_gaps_keep_neighboring_valid_text_and_mt_without_dropping_units() {
        let p = plan();
        let r = response(&p, &[(0, 2), (3, 5), (5, 10)]);
        assert!(validate_referenced_text_response(&p, &r, true, "zh", "bound", "en").is_err());
        let out = recover(&p, &r, true);
        coverage(&p, &out);
        assert_eq!(out.fallback_ranges, [SourceUnitRange { start: 0, end: 5 }]);
        assert_eq!(out.response.sentences.len(), 2);
        assert_eq!(
            out.response.sentences[1].translation,
            r.sentences[2].translation
        );
        assert_eq!(
            out.validation
                .validated
                .sentences
                .iter()
                .filter(|s| s
                    .diagnostics
                    .iter()
                    .any(|d| d.starts_with(LOCAL_SOURCE_RECOVERY_DIAGNOSTIC)))
                .count(),
            1
        );
    }
    #[test]
    fn local_recovery_overlap_transitivity_and_backwards_components_are_not_sorted_into_success() {
        let p = plan();
        for (ranges, bad) in [
            (
                vec![(0, 2), (2, 5), (4, 7), (7, 10)],
                SourceUnitRange { start: 2, end: 7 },
            ),
            (
                vec![(0, 1), (1, 4), (3, 6), (5, 8), (8, 10)],
                SourceUnitRange { start: 1, end: 8 },
            ),
            (
                vec![(0, 2), (4, 6), (2, 4), (6, 10)],
                SourceUnitRange { start: 0, end: 6 },
            ),
        ] {
            let r = response(&p, &ranges);
            let out = recover(&p, &r, true);
            coverage(&p, &out);
            assert_eq!(out.fallback_ranges, [bad]);
            for candidate in &r.sentences {
                if candidate.source_range.end <= bad.start
                    || candidate.source_range.start >= bad.end
                {
                    let kept = out
                        .response
                        .sentences
                        .iter()
                        .find(|row| row.source_range == candidate.source_range)
                        .unwrap();
                    assert_eq!(kept.translation, candidate.translation);
                }
            }
            assert!(
                validate_referenced_text_response(&p, &r, true, "zh", "bound", "en").is_err(),
                "legacy strict does not inherit opt-in recovery"
            );
        }
    }
    #[test]
    fn local_recovery_leading_and_eof_gaps_are_explicit_original_blocks() {
        let p = plan();
        let r = response(&p, &[(2, 4), (6, 8)]);
        let out = recover(&p, &r, true);
        coverage(&p, &out);
        assert_eq!(out.fallback_ranges, [SourceUnitRange { start: 0, end: 10 }]);
        assert_eq!(out.response.sentences.len(), 1);
    }
    #[test]
    fn local_recovery_non_eof_preserves_all_unclaimed_suffix_and_tail_overlap_component() {
        let p = plan();
        let mut r = response(&p, &[(0, 2), (3, 5)]);
        r.pending_tail = Some(SourceUnitRange { start: 5, end: 10 });
        let out = recover(&p, &r, false);
        coverage(&p, &out);
        assert_eq!(out.response.pending_tail, r.pending_tail);
        r.pending_tail = None;
        let out = recover(&p, &r, false);
        coverage(&p, &out);
        assert_eq!(
            out.response.pending_tail,
            Some(SourceUnitRange { start: 5, end: 10 })
        );
        assert!(out.validation.recovery.is_some());
        let mut r = response(&p, &[(0, 2), (2, 5)]);
        r.pending_tail = Some(SourceUnitRange { start: 4, end: 10 });
        let out = recover(&p, &r, false);
        coverage(&p, &out);
        assert_eq!(
            out.response.pending_tail,
            Some(SourceUnitRange { start: 2, end: 10 })
        );
        assert_eq!(out.response.sentences.len(), 1);
        assert!(out
            .validation
            .recovery
            .as_ref()
            .is_none_or(TailCoverageRecovery::valid));
    }
    #[test]
    fn local_recovery_normalizes_invalid_enhancements_before_review_without_reusing_wrong_mt() {
        let p = plan();
        let mut r = response(&p, &[(0, 4), (4, 10)]);
        r.sentences[0].processed_text = "invented content".into();
        let out = recover(&p, &r, true);
        coverage(&p, &out);
        assert!(
            out.fallback_ranges.is_empty(),
            "bad cleanup does not invalidate a proved sentence range"
        );
        assert_eq!(
            out.rejected_candidate_ranges,
            [SourceUnitRange { start: 0, end: 4 }]
        );
        assert!(out.response.sentences[0].translation.is_none());
        assert_eq!(
            out.response.sentences[1].translation,
            r.sentences[1].translation
        );
        assert!(out.response.sentences[0].enhancement_errors.is_empty());
        assert_eq!(
            r.sentences[0].processed_text, "invented content",
            "original response is never rewritten"
        );
    }
    #[test]
    fn local_recovery_rejects_binding_and_unlocatable_ranges_instead_of_clipping_commands() {
        let p = plan();
        let base = response(&p, &[(0, 4), (4, 10)]);
        for bad in [
            SourceUnitRange { start: 4, end: 11 },
            SourceUnitRange { start: 4, end: 4 },
            SourceUnitRange { start: 9, end: 4 },
        ] {
            let mut r = base.clone();
            r.sentences[1].source_range = bad;
            assert!(
                validate_referenced_text_local_recovery(&p, &r, true, "zh", "bound", "en").is_err()
            );
        }
        let mut r = base.clone();
        r.source_binding = "wrong".into();
        assert!(
            validate_referenced_text_local_recovery(&p, &r, true, "zh", "bound", "en").is_err()
        );
        let mut r = base;
        r.schema_version = 2;
        assert!(
            validate_referenced_text_local_recovery(&p, &r, true, "zh", "bound", "en").is_err()
        );
    }
}
