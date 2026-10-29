//! V8 ownership from monotonic source text evidence. V7 numeric commands and
//! original wire bytes remain unchanged. Only bounded candidate resynchronization
//! at a unique exact source anchor is allowed; no fuzzy matching or time.
use super::*;
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    schema_version: u32,
    source_binding: String,
    sentences: Vec<Value>,
    pending_tail: bool,
    // Some providers repeat the requested language as metadata. It is never
    // source ownership or permission to rewrite the immutable transcript.
    #[serde(default)]
    translation_target: Option<String>,
}
struct Anchor {
    end: usize,
    deletions: Vec<DeletedSourceRange>,
}
const MAX_ANCHOR_STATES: usize = 4096;
const MAX_NEIGHBOR_CANDIDATES: usize = 8;

fn anchored(
    plan: &ReferencedTextPlan,
    units: &[Vec<String>],
    start: usize,
    text: &str,
    language: &str,
    require_unique_cleanup: bool,
) -> Option<Anchor> {
    let target = content_signature(text);
    if target.is_empty() || start >= units.len() {
        return None;
    }
    // Exact retained source content is the strongest proof. An invalid model
    // deletion that does not change the actual text is not executed or adopted.
    let mut used = 0;
    for (index, unit) in units.iter().enumerate().skip(start) {
        if used + unit.len() > target.len() || target[used..used + unit.len()] != *unit {
            break;
        }
        used += unit.len();
        if used == target.len() {
            return Some(Anchor {
                end: index + 1,
                deletions: vec![],
            });
        }
    }
    // Explore only continuous consumption and the existing deletion evidence
    // rules. Never jump past an unmatched substantive source unit.
    let mut stack = vec![(start, 0usize, Vec::<DeletedSourceRange>::new())];
    let mut results = Vec::new();
    let mut seen_results = BTreeSet::new();
    let mut states = 0;
    while let Some((at, used, deletions)) = stack.pop() {
        states += 1;
        if states > MAX_ANCHOR_STATES {
            return None;
        }
        if used == target.len() {
            let candidate = ProcessedTextSentence {
                source_range: SourceUnitRange { start, end: at },
                processed_text: text.into(),
                deleted_ranges: deletions.clone(),
                translation: None,
                enhancement_errors: vec![],
            };
            if adopt_sentence(plan, &candidate, language).is_ok() {
                let key = format!("{at}:{}", serde_json::to_string(&deletions).ok()?);
                if seen_results.insert(key) {
                    results.push(Anchor { end: at, deletions });
                }
                if require_unique_cleanup && results.len() > 1 {
                    return None;
                }
                if results.iter().any(|r| r.end != at) {
                    return None;
                }
            }
            continue;
        }
        if at >= units.len() {
            continue;
        }
        let unit = &units[at];
        if used + unit.len() <= target.len() && target[used..used + unit.len()] == *unit {
            stack.push((at + 1, used + unit.len(), deletions.clone()));
        }
        for length in 1..=3 {
            let end = at + length;
            if end > units.len() {
                break;
            }
            for reason in [
                SourceDeletionReason::Filler,
                SourceDeletionReason::StutterRepeat,
                SourceDeletionReason::RedundantSo,
            ] {
                let deletion = DeletedSourceRange {
                    source_range: SourceUnitRange { start: at, end },
                    reason,
                };
                if verify_deletion(
                    plan,
                    SourceUnitRange {
                        start,
                        end: units.len(),
                    },
                    &deletion,
                    language,
                )
                .is_ok()
                {
                    let mut next = deletions.clone();
                    next.push(deletion);
                    stack.push((end, used, next));
                }
            }
        }
    }
    if results.len() == 1 || (!require_unique_cleanup && !results.is_empty()) {
        results.pop()
    } else {
        None
    }
}
/// A resynchronization point must be unique in the entire remaining source.
/// This uses exact existing content signatures, without deletion transitions.
fn unique_exact_anchor(units: &[Vec<String>], cursor: usize, text: &str) -> Option<(usize, usize)> {
    let target = content_signature(text);
    if target.is_empty() {
        return None;
    }
    let mut found = None;
    for start in cursor..units.len() {
        let mut used = 0;
        for (at, unit) in units.iter().enumerate().skip(start) {
            if used + unit.len() > target.len() || target[used..used + unit.len()] != *unit {
                break;
            }
            used += unit.len();
            if used == target.len() {
                if found.is_some() {
                    return None;
                }
                found = Some((start, at + 1));
                break;
            }
        }
    }
    found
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

/// Explicit V8 entry only. Bad in-bounds model endpoints are rejected as
/// ownership evidence; independently proved source text supplies new ranges.
/// Global binding/type failures remain rejected. Only program-
/// proved source ranges are adopted; optional model numeric hints are ignored.
pub fn decode_endpoint_text_response_local_recovery(
    plan: &ReferencedTextPlan,
    value: Value,
    source_complete: bool,
    target_language: &str,
    binding: &str,
    language: &str,
) -> Result<LocalReferencedRecovery, String> {
    let wire: Wire =
        serde_json::from_value(value).map_err(|_| "invalid V8 endpoint response schema")?;
    if wire
        .translation_target
        .as_deref()
        .is_some_and(|target| target != target_language)
    {
        return Err("V8 translation target metadata differs from request".into());
    }
    if wire.schema_version != 2
        || binding.is_empty()
        || wire.source_binding != binding
        || plan.units.is_empty()
    {
        return Err("invalid or differently bound V8 endpoint response".into());
    }
    if source_complete && wire.pending_tail {
        return Err("V8 EOF cannot declare a pending tail".into());
    }
    let mut previous = 0;
    let mut candidates = Vec::new();
    let mut hinted = Vec::new();
    for value in wire.sentences {
        let mut object = value
            .as_object()
            .cloned()
            .ok_or("V8 sentence must be an object")?;
        // Formal V8 has only text/MT. Historical endpoint/delete fields are
        // untrusted optional hints and never gate independently proved content.
        let hint = object.remove("source_end");
        hinted.push(hint.is_some());
        let end = hint
            .and_then(|v| v.as_u64())
            .and_then(|n| usize::try_from(n).ok())
            .filter(|end| *end <= plan.units.len())
            .unwrap_or(previous);
        if object.contains_key("source_range") {
            return Err("V8 sentence has a redundant source range".into());
        }
        object.insert("source_range".into(), json!({"start":previous,"end":end}));
        let candidate: ProcessedTextSentence = serde_json::from_value(Value::Object(object))
            .map_err(|_| "invalid V8 sentence fields")?;
        candidates.push(candidate);
        previous = end;
    }
    let unit_signatures: Vec<_> = plan
        .units
        .iter()
        .map(|unit| content_signature(&unit.text))
        .collect();
    let mut normalized = Vec::new();
    let mut coarse = Vec::new();
    let mut endpoint_rejected = Vec::new();
    let mut cursor = 0;
    let mut index = 0;
    while index < candidates.len() && cursor < plan.units.len() {
        let candidate = &candidates[index];
        if let Some(anchor) = anchored(
            plan,
            &unit_signatures,
            cursor,
            &candidate.processed_text,
            language,
            true,
        ) {
            let range = SourceUnitRange {
                start: cursor,
                end: anchor.end,
            };
            if hinted[index] && range != candidate.source_range {
                endpoint_rejected.push(range);
            }
            normalized.push(ProcessedTextSentence {
                source_range: range,
                processed_text: candidate.processed_text.clone(),
                deleted_ranges: anchor.deletions,
                translation: candidate.translation.clone(),
                enhancement_errors: candidate
                    .enhancement_errors
                    .iter()
                    .filter(|e| matches!(e, ProcessedTextFieldError::Translation(_)))
                    .cloned()
                    .collect(),
            });
            cursor = anchor.end;
            index += 1;
            continue;
        }
        // Only adjacent candidate text can prove the end of an unsafe component.
        // Its original source is retained as coarse; none of its edits/MT survive.
        let mut joined = candidate.processed_text.clone();
        let mut found = None;
        for (next, neighbor) in candidates
            .iter()
            .enumerate()
            .take((index + MAX_NEIGHBOR_CANDIDATES).min(candidates.len()))
            .skip(index + 1)
        {
            joined.push(' ');
            joined.push_str(&neighbor.processed_text);
            if let Some(anchor) = anchored(plan, &unit_signatures, cursor, &joined, language, false)
            {
                found = Some((next, anchor.end));
                break;
            }
        }
        if let Some((last, end)) = found {
            let range = SourceUnitRange { start: cursor, end };
            normalized.push(original(plan, range)?);
            coarse.push(range);
            cursor = end;
            index = last + 1;
        } else {
            let resync = candidates
                .iter()
                .enumerate()
                .take(
                    index
                        .saturating_add(MAX_NEIGHBOR_CANDIDATES + 1)
                        .min(candidates.len()),
                )
                .skip(index + 1)
                .find_map(|(next, neighbor)| {
                    unique_exact_anchor(&unit_signatures, cursor, &neighbor.processed_text)
                        .map(|(start, _)| (next, start))
                });
            if let Some((next, start)) = resync {
                // Rejected candidate text/MT never becomes source evidence.
                // Preserve the ENTIRE unmatched source gap, then resume at the
                // independently proved anchor. A zero gap only rejects an
                // unowned response; it never deletes or duplicates source.
                if start > cursor {
                    let range = SourceUnitRange {
                        start: cursor,
                        end: start,
                    };
                    normalized.push(original(plan, range)?);
                    coarse.push(range);
                }
                cursor = start;
                index = next;
                continue;
            }
            break;
        }
    }
    // No candidate after exhausted source has any independent ownership proof.
    if index < candidates.len() && cursor == plan.units.len() {
        if let Some(last) = normalized.pop() {
            cursor = last.source_range.start;
            coarse.retain(|r| *r != last.source_range);
        }
    }
    if wire.pending_tail && cursor == plan.units.len() {
        // The model asked to defer: do not silently turn that into completeness.
        if let Some(last) = normalized.pop() {
            cursor = last.source_range.start;
            coarse.retain(|r| *r != last.source_range);
        }
    }
    let pending_tail = if cursor < plan.units.len() {
        if source_complete {
            let range = SourceUnitRange {
                start: cursor,
                end: plan.units.len(),
            };
            normalized.push(original(plan, range)?);
            coarse.push(range);
            None
        } else {
            Some(SourceUnitRange {
                start: cursor,
                end: plan.units.len(),
            })
        }
    } else {
        None
    };
    let response = ReferencedTextBatchResponse {
        schema_version: 1,
        source_binding: binding.into(),
        sentences: normalized,
        pending_tail,
    };
    let mut recovered = validate_referenced_text_local_recovery(
        plan,
        &response,
        source_complete,
        target_language,
        binding,
        language,
    )?;
    for adopted in &mut recovered.validation.validated.sentences {
        let range = recovered
            .response
            .sentences
            .iter()
            .find(|s| {
                plan.span(s.source_range)
                    .is_ok_and(|span| span.canonical_span == adopted.span.canonical_span)
            })
            .map(|s| s.source_range);
        if range.is_some_and(|r| coarse.contains(&r)) {
            adopted.diagnostics.push(format!("{LOCAL_SOURCE_RECOVERY_DIAGNOSTIC} V8 adjacent content could not prove individual ownership; original source/audio retained and candidate edits/MT rejected"));
        } else if range.is_some_and(|r| endpoint_rejected.contains(&r)) {
            adopted.diagnostics.push(
                "V8 model endpoint command rejected; ownership proved by continuous source text"
                    .into(),
            );
        }
    }
    recovered.fallback_ranges.extend(coarse.iter().copied());
    recovered.rejected_candidate_ranges.extend(coarse);
    Ok(recovered)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn plan(text: &str) -> ReferencedTextPlan {
        ReferencedTextPlan::from_source_plan(&SourceTextPlan::from_text(text))
    }
    fn wire(rows: Value, tail: bool) -> Value {
        json!({"schema_version":2,"source_binding":"bound","sentences":rows,"pending_tail":tail})
    }
    fn run(p: &ReferencedTextPlan, v: Value, eof: bool) -> Result<LocalReferencedRecovery, String> {
        decode_endpoint_text_response_local_recovery(p, v, eof, "zh", "bound", "en")
    }
    #[test]
    fn endpoint_v8_accepts_only_matching_optional_translation_target_metadata() {
        let p = plan("Alpha. Beta.");
        let mut value = wire(
            json!([
                {"processed_text":"Alpha.","translation":"甲"},
                {"processed_text":"Beta.","translation":"乙"}
            ]),
            false,
        );
        value["translation_target"] = json!("zh");
        let result = run(&p, value.clone(), true).unwrap();
        assert_eq!(result.response.sentences.len(), 2);
        assert!(result.fallback_ranges.is_empty());
        value["translation_target"] = json!("fr");
        assert!(run(&p, value.clone(), true).is_err());
        value["translation_target"] = json!(3);
        assert!(run(&p, value.clone(), true).is_err());
        value["translation_target"] = json!("zh");
        value["source_binding"] = json!("different");
        assert!(run(&p, value.clone(), true).is_err());
        value["source_binding"] = json!("bound");
        value["unexpected"] = json!(true);
        assert!(run(&p, value, true).is_err());
    }
    #[test]
    fn endpoint_v8_text_anchors_restore_duplicate_and_backward_commands_without_changing_v7() {
        let p = plan("Alpha. Beta. Gamma.");
        let v = wire(
            json!([
   {"source_end":1,"processed_text":"Alpha.","deleted_ranges":[],"translation":"A"},
   {"source_end":1,"processed_text":"Beta.","deleted_ranges":[],"translation":"B"},
   {"source_end":3,"processed_text":"Gamma.","deleted_ranges":[],"translation":"C"}]),
            false,
        );
        assert!(decode_endpoint_text_response(&p, v.clone(), true, "bound").is_err());
        let r = run(&p, v, true).unwrap();
        assert_eq!(r.validation.validated.sentences.len(), 3);
        assert_eq!(
            r.validation
                .validated
                .sentences
                .iter()
                .filter(|s| s.translation.is_some())
                .count(),
            3
        );
        assert!(r.fallback_ranges.is_empty());
        assert_eq!(
            r.response.sentences[1].source_range,
            SourceUnitRange { start: 1, end: 2 }
        );
    }
    #[test]
    fn endpoint_v8_invalid_noop_deletion_does_not_discard_matching_text_or_mt() {
        let p = plan("Alpha beta.");
        let v = wire(
            json!([{"source_end":2,"processed_text":"Alpha beta.",
   "deleted_ranges":[{"source_range":{"start":0,"end":1},"reason":"filler"}],"translation":"matching"}]),
            false,
        );
        let r = run(&p, v, true).unwrap();
        assert_eq!(
            r.validation.validated.sentences[0].translation.as_deref(),
            Some("matching")
        );
        assert!(r.response.sentences[0].deleted_ranges.is_empty());
    }
    #[test]
    fn endpoint_v8_only_proven_filler_deletion_is_rebuilt() {
        let p = plan("um Alpha beta.");
        let v = wire(
            json!([{"source_end":3,"processed_text":"Alpha beta.","deleted_ranges":[],"translation":"matching"}]),
            false,
        );
        let r = run(&p, v, true).unwrap();
        assert_eq!(
            r.validation.validated.sentences[0].translation.as_deref(),
            Some("matching")
        );
        assert_eq!(r.response.sentences[0].deleted_ranges.len(), 1);
        let p = plan("not Alpha beta.");
        let v = wire(
            json!([{"source_end":3,"processed_text":"Alpha beta.","deleted_ranges":[],"translation":"unsafe"}]),
            false,
        );
        let r = run(&p, v, true).unwrap();
        assert_eq!(r.fallback_ranges.len(), 1);
        assert!(r.validation.validated.sentences[0].translation.is_none());
    }
    #[test]
    fn endpoint_v8_pending_true_with_exact_full_anchor_withdraws_last_sentence() {
        let p = plan("Alpha. Beta.");
        let v = wire(
            json!([
   {"source_end":1,"processed_text":"Alpha.","deleted_ranges":[],"translation":"A"},
   {"source_end":1,"processed_text":"Beta.","deleted_ranges":[],"translation":"B"}]),
            true,
        );
        let r = run(&p, v, false).unwrap();
        assert_eq!(r.response.sentences.len(), 1);
        assert_eq!(
            r.response.pending_tail,
            Some(SourceUnitRange { start: 1, end: 2 })
        );
    }
    #[test]
    fn endpoint_v8_ignores_optional_numeric_hints_but_rejects_binding_and_eof_tail() {
        let p = plan("Alpha beta.");
        let base = wire(
            json!([{"source_end":2,"processed_text":"Alpha beta.","deleted_ranges":[],"translation":"A"}]),
            false,
        );
        for end in [json!(null), json!(-1), json!(3), json!(1.5), json!("2")] {
            let mut v = base.clone();
            v["sentences"][0]["source_end"] = end;
            let r = run(&p, v, true).unwrap();
            assert_eq!(
                r.validation.validated.sentences[0].translation.as_deref(),
                Some("A")
            );
        }
        let mut v = base.clone();
        v["source_binding"] = json!("other");
        assert!(run(&p, v, true).is_err());
        let mut v = base;
        v["pending_tail"] = json!(true);
        assert!(run(&p, v, true).is_err());
    }
    #[test]
    fn endpoint_v8_formal_text_only_shape_needs_no_numeric_or_delete_program() {
        let p = plan("Alpha. Beta.");
        let v = wire(
            json!([{"processed_text":"Alpha.","translation":"A"},{"processed_text":"Beta.","translation":"B"}]),
            false,
        );
        let r = run(&p, v, true).unwrap();
        assert_eq!(r.response.sentences.len(), 2);
        assert_eq!(
            r.validation
                .validated
                .sentences
                .iter()
                .filter(|s| s.translation.is_some())
                .count(),
            2
        );
        assert!(r
            .validation
            .validated
            .sentences
            .iter()
            .all(|s| s.diagnostics.is_empty()));
    }
    #[test]
    fn endpoint_v8_ambiguous_cleanup_coarsens_only_a_bounded_adjacent_component() {
        let p = plan("um um Alpha. Beta. Gamma.");
        let v = wire(
            json!([{"processed_text":"um Alpha.","translation":"unsafe"},{"processed_text":"Beta.","translation":"component"},{"processed_text":"Gamma.","translation":"G"}]),
            false,
        );
        let r = run(&p, v, true).unwrap();
        assert_eq!(r.response.sentences.len(), 2);
        assert_eq!(
            r.fallback_ranges,
            vec![SourceUnitRange { start: 0, end: 4 }]
        );
        assert!(r.validation.validated.sentences[0].translation.is_none());
        assert_eq!(
            r.validation.validated.sentences[1].translation.as_deref(),
            Some("G")
        );
        assert_eq!(r.response.sentences[0].processed_text, "um um Alpha. Beta.");
    }
    #[test]
    fn endpoint_v8_resync_preserves_omitted_substantive_source_as_coarse() {
        let p = plan("not Alpha beta. Gamma.");
        let v = wire(
            json!([{"processed_text":"Alpha beta.","translation":"unsafe"},{"processed_text":"Gamma.","translation":"also unsafe after gap"}]),
            false,
        );
        let r = run(&p, v, false).unwrap();
        assert_eq!(r.response.sentences.len(), 2);
        assert_eq!(
            r.fallback_ranges,
            vec![SourceUnitRange { start: 0, end: 3 }]
        );
        assert_eq!(r.response.sentences[0].processed_text, "not Alpha beta.");
        assert!(r.validation.validated.sentences[0].translation.is_none());
        assert_eq!(
            r.validation.validated.sentences[1].translation.as_deref(),
            Some("also unsafe after gap")
        );
        assert!(r.response.pending_tail.is_none());
    }
    #[test]
    fn endpoint_v8_changed_word_coarsens_gap_but_preserves_following_exact_sentence() {
        let p = plan("Alpha beta. Gamma delta.");
        let v = wire(
            json!([{"processed_text":"Alpha CHANGED.","translation":"reject"},{"processed_text":"Gamma delta.","translation":"keep"}]),
            false,
        );
        let r = run(&p, v, false).unwrap();
        assert_eq!(r.response.sentences.len(), 2);
        assert_eq!(
            r.fallback_ranges,
            vec![SourceUnitRange { start: 0, end: 2 }]
        );
        assert_eq!(r.response.sentences[0].processed_text, "Alpha beta.");
        assert!(r.validation.validated.sentences[0].translation.is_none());
        assert_eq!(
            r.validation.validated.sentences[1].translation.as_deref(),
            Some("keep")
        );
        assert_eq!(
            r.response.sentences[1].source_range,
            SourceUnitRange { start: 2, end: 4 }
        );
        assert!(r.response.pending_tail.is_none());
        // A unique anchor at cursor rejects only an extra, unowned candidate.
        let v = wire(
            json!([{"processed_text":"EXTRA RESPONSE.","translation":"reject"},{"processed_text":"Alpha beta. Gamma delta.","translation":"whole"}]),
            false,
        );
        let r = run(&p, v, true).unwrap();
        assert_eq!(r.response.sentences.len(), 1);
        assert!(r.fallback_ranges.is_empty());
        assert_eq!(
            r.response.sentences[0].source_range,
            SourceUnitRange { start: 0, end: 4 }
        );
        assert_eq!(
            r.validation.validated.sentences[0].translation.as_deref(),
            Some("whole")
        );
    }
    #[test]
    fn endpoint_v8_repeated_exact_resync_anchor_remains_ambiguous() {
        let p = plan("Alpha beta. Gamma delta. Gamma delta.");
        let v = wire(
            json!([{"processed_text":"Alpha CHANGED.","translation":"reject"},{"processed_text":"Gamma delta.","translation":"ambiguous"}]),
            false,
        );
        let r = run(&p, v, false).unwrap();
        assert!(r.response.sentences.is_empty());
        assert!(r.fallback_ranges.is_empty());
        assert_eq!(
            r.response.pending_tail,
            Some(SourceUnitRange { start: 0, end: 6 })
        );
    }
    #[test]
    fn endpoint_v8_versioned_request_validation_does_not_relabel_v7() {
        let p = plan("Alpha beta.");
        let parent = "parent";
        let mut request = ReferencedTextBatchRequest {
            operation: TextBatchOperation::ProcessReferencedTextBatchV1,
            recipe: BatchTextRecipe::EndpointProcessedTextV8,
            schema_version: 2,
            language: "en".into(),
            target_language: "zh".into(),
            window: SourceTextWindow {
                parent_request_hash: parent.into(),
                source_complete: true,
                budget_recipe: None,
            },
            context_before: vec![],
            context_after: vec![],
            source_binding: p.source_binding(parent),
            source_units: p.units.clone(),
        };
        let v8 = serde_json::to_vec(&request).unwrap();
        assert!(request.validate(v8.len()).is_ok());
        request.recipe = BatchTextRecipe::EndpointProcessedTextV7;
        assert_ne!(serde_json::to_vec(&request).unwrap(), v8);
        assert!(request.validate(v8.len()).is_ok());
        request.recipe = BatchTextRecipe::EndpointProcessedTextV8;
        request.schema_version = 1;
        assert!(request.validate(v8.len()).is_err());
    }
    #[test]
    #[ignore = "explicit private saved-original fixture only"]
    fn endpoint_v8_saved_first_course_window() {
        let f: Value = serde_json::from_slice(
            &std::fs::read(std::env::var_os("LINEWISE_V8_SAVED_REPLAY").unwrap()).unwrap(),
        )
        .unwrap();
        let raw: crate::Subtitle = serde_json::from_value(f["raw"].clone()).unwrap();
        let source = SourceTextPlan::from_fragments(
            &raw.cues.iter().map(|c| c.text.clone()).collect::<Vec<_>>(),
        );
        let p =
            ReferencedTextPlan::from_source_plan(&SourceTextPlan::from_text(&source.source_text));
        let binding = f["response"]["source_binding"].as_str().unwrap();
        let r = decode_endpoint_text_response_local_recovery(
            &p,
            f["response"].clone(),
            false,
            "zh",
            binding,
            "en",
        )
        .unwrap();
        println!(
            "{}",
            json!({"source_units":p.units.len(),"model_candidates":f["response"]["sentences"].as_array().unwrap().len(),"retained_sentences":r.response.sentences.len(),"retained_mt":r.validation.validated.sentences.iter().filter(|s|s.translation.is_some()).count(),"coarse_components":r.fallback_ranges.len(),"pending_tail":r.response.pending_tail,"claimed_units":r.response.sentences.last().map_or(0,|s|s.source_range.end)})
        );
        assert_eq!(p.units.len(), 1467);
        assert_eq!(r.response.sentences.len(), 142);
        assert_eq!(
            r.validation
                .validated
                .sentences
                .iter()
                .filter(|s| s.translation.is_some())
                .count(),
            142
        );
        assert!(r.fallback_ranges.is_empty());
        assert_eq!(
            r.response.pending_tail,
            Some(SourceUnitRange {
                start: 1439,
                end: 1467
            })
        );
        let mut cursor = 0;
        for row in &r.response.sentences {
            assert_eq!(row.source_range.start, cursor);
            cursor = row.source_range.end;
        }
        assert_eq!(cursor, 1439);
        let mut formal = f["response"].clone();
        for row in formal["sentences"].as_array_mut().unwrap() {
            row.as_object_mut().unwrap().remove("source_end");
            row.as_object_mut().unwrap().remove("deleted_ranges");
        }
        let formal_result = decode_endpoint_text_response_local_recovery(
            &p,
            formal.clone(),
            false,
            "zh",
            binding,
            "en",
        )
        .unwrap();
        assert_eq!(formal_result.response.sentences.len(), 142);
        formal["pending_tail"] = json!(false);
        let eof =
            decode_endpoint_text_response_local_recovery(&p, formal, true, "zh", binding, "en")
                .unwrap();
        assert_eq!(eof.response.sentences.len(), 143);
        assert!(eof.response.pending_tail.is_none());
        assert_eq!(
            eof.validation
                .validated
                .sentences
                .iter()
                .filter(|s| s.translation.is_some())
                .count(),
            143
        );
        assert_eq!(
            eof.response.sentences.last().unwrap().source_range.end,
            1467
        );
    }
}
