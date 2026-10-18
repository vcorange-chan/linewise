//! Narrow automatic-adoption permissions. The general edit protocol and
//! historical scripts remain readable; this gate never repairs model output.
use crate::{
    edit_script::{EditOpKind, EditScript, Reason},
    guard::{apply_edit_script, slice_span},
    segmentation::Sentence,
};

/// Additional permissions after the existing schema and rule-lock checks.
/// This controls adoption of a new candidate, not request or raw-cache identity.
pub fn check_candidate(
    language: &str,
    sentence: &Sentence,
    script: &EditScript,
) -> Result<(), &'static str> {
    let language = language.split(['-', '_']).next().unwrap_or(language);
    let mut deletes = false;
    for op in &script.ops {
        if op.op == EditOpKind::Keep {
            continue;
        }
        if op.op != EditOpKind::Delete
            || !matches!(op.reason, Some(Reason::Filler | Reason::Interjection))
        {
            return Err("修改超出基础清洗范围，已保留原句");
        }
        let text = slice_span(&sentence.raw_text, op.src_span);
        let token = text
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        let allowed = match language {
            "en" => matches!(token.as_str(), "um" | "uh" | "erm" | "er" | "hmm"),
            "zh" => matches!(token.as_str(), "嗯" | "呃"),
            _ => false,
        };
        if !allowed {
            return Err("修改涉及非停顿词内容，已保留原句");
        }
        deletes = true;
    }
    if apply_edit_script(&sentence.raw_text, script)
        .trim()
        .is_empty()
    {
        return Err("修改会清空正文，已保留原句");
    }
    if deletes {
        // Reuse the same evidence and neighbour constraints that render audio.
        // In this automatic mode, text-only L3 edits are not adopted.
        let plan = crate::mute::plan_mute(sentence, script, 50)
            .map_err(|_| "声音范围无法确认，已保留原句与原声")?;
        if !plan.degraded_ops.is_empty() || plan.mute_spans.spans.is_empty() {
            return Err("声音范围无法确认，已保留原句与原声");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{edit_script::EditOp, segmentation::SplitFidelity, timing::WordSpan, Span};

    fn sentence(text: &str) -> Sentence {
        Sentence {
            id: 0,
            first_cue_index: 0,
            last_cue_index: 0,
            start_ms: 0,
            end_ms: 3000,
            raw_text: text.into(),
            words: text
                .split_whitespace()
                .enumerate()
                .map(|(i, word)| WordSpan {
                    text: word.into(),
                    start_ms: 100 + i as u64 * 450,
                    end_ms: 400 + i as u64 * 450,
                    confidence: None,
                })
                .collect(),
            fidelity: SplitFidelity::Evidenced,
        }
    }
    fn delete_first(source: &str, end: u32) -> EditScript {
        EditScript {
            schema_version: 2,
            ops: vec![
                EditOp {
                    op: EditOpKind::Delete,
                    src_span: Span { start: 0, end },
                    new_text: None,
                    ts: None,
                    grounded: None,
                    reason: Some(Reason::Filler),
                },
                EditOp {
                    op: EditOpKind::Keep,
                    src_span: Span {
                        start: end,
                        end: source.chars().count() as u32,
                    },
                    new_text: None,
                    ts: None,
                    grounded: None,
                    reason: None,
                },
            ],
        }
    }
    #[test]
    fn evidenced_filler_is_eligible_without_changing_original_evidence() {
        let s = sentence("um we can hear this");
        let script = delete_first(&s.raw_text, 3);
        let before = serde_json::to_vec(&(&s, &script)).unwrap();
        assert_eq!(check_candidate("en-US", &s, &script), Ok(()));
        assert_eq!(before, serde_json::to_vec(&(&s, &script)).unwrap());
    }
    #[test]
    fn model_cannot_label_negation_or_substitution_as_permitted_cleanup() {
        let s = sentence("not all claims are true");
        assert!(check_candidate("en", &s, &delete_first(&s.raw_text, 4)).is_err());
        let s = sentence("um we can hear this");
        let mut script = delete_first(&s.raw_text, 3);
        script.ops[0].op = EditOpKind::Substitute;
        script.ops[0].new_text = Some("sure ".into());
        script.ops[0].reason = Some(Reason::SelfCorrection);
        assert!(check_candidate("en", &s, &script).is_err());
    }
    #[test]
    fn audio_without_word_evidence_keeps_text_and_sound_together() {
        let mut s = sentence("um we can hear this");
        let script = delete_first(&s.raw_text, 3);
        s.words.clear();
        assert_eq!(
            check_candidate("en", &s, &script),
            Err("声音范围无法确认，已保留原句与原声")
        );
    }
    #[test]
    fn filler_substring_inside_a_real_word_is_never_an_audio_edit() {
        let s = sentence("umbrella protects us from rain");
        assert!(check_candidate("en", &s, &delete_first(&s.raw_text, 2)).is_err());
    }
    #[test]
    fn english_fillers_are_not_a_language_independent_delete_list() {
        let s = sentence("er kann das jetzt lesen");
        assert!(check_candidate("de", &s, &delete_first(&s.raw_text, 3)).is_err());
    }
    #[test]
    fn no_change_requires_no_audio_evidence() {
        let mut s = sentence("we can hear this");
        s.words.clear();
        let mut script = delete_first(&s.raw_text, 0);
        script.ops.remove(0);
        assert_eq!(check_candidate("en", &s, &script), Ok(()));
    }
}
