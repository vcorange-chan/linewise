//! Reclaim optional playback margins at a batch seam, never source/word evidence.
use crate::execution::Material;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeamResolution {
    Unchanged,
    ReclaimedMargin,
    Unresolved,
}

/// Only the last/first derived playback endpoints may move. Original cues,
/// text, word evidence and stable sentence IDs are immutable. A fence exists
/// only in the gap between the two retained source/word envelopes.
pub fn reconcile(prefix: &mut Material, suffix: &mut Material) -> SeamResolution {
    let (Some(old), Some(new)) = (prefix.sentences.last(), suffix.sentences.first()) else {
        return SeamResolution::Unchanged;
    };
    if old.end_ms <= new.start_ms {
        return SeamResolution::Unchanged;
    }
    let (Some(old_source), Some(new_source), Some(old_cue), Some(new_cue)) = (
        prefix.raw.cues.last(),
        suffix.raw.cues.first(),
        prefix.linear.cues.last(),
        suffix.linear.cues.first(),
    ) else {
        return SeamResolution::Unresolved;
    };
    let left = old
        .words
        .iter()
        .chain(&old_cue.words)
        .chain(&old_source.words)
        .map(|w| w.end_ms)
        .fold(old_source.end_ms, u64::max);
    let right = new
        .words
        .iter()
        .chain(&new_cue.words)
        .chain(&new_source.words)
        .map(|w| w.start_ms)
        .fold(new_source.start_ms, u64::min);
    let maximum_padding = crate::acoustic_boundary::BoundaryPolicy::default().maximum_padding_ms;
    if old.end_ms.saturating_sub(left) > maximum_padding
        || right.saturating_sub(new.start_ms) > maximum_padding
        || left > right
        || old.end_ms < left
        || new.start_ms > right
        || old.last_cue_index as usize + 1 != prefix.linear.cues.len()
    {
        return SeamResolution::Unresolved;
    }
    let fence = left + (right - left) / 2;
    let old_end = old.end_ms.min(fence);
    let new_start = new.start_ms.max(old_end);
    if old.start_ms >= old_end
        || old_cue.start_ms >= old_end
        || new_start >= new.end_ms
        || new_start >= new_cue.end_ms
    {
        return SeamResolution::Unresolved;
    }
    let cue_end = old_cue.end_ms.min(old_end);
    let cue_start = new_cue.start_ms.max(new_start);
    prefix.sentences.last_mut().unwrap().end_ms = old_end;
    prefix.linear.cues.last_mut().unwrap().end_ms = cue_end;
    suffix.sentences.first_mut().unwrap().start_ms = new_start;
    suffix.linear.cues.first_mut().unwrap().start_ms = cue_start;
    SeamResolution::ReclaimedMargin
}

/// Narrow exception to append-only playback coordinates. Recompute the same
/// evidence-bound correction from the actual stored prefix; any other prefix
/// edit or clipped suffix remains a conflict. Historical receipts stay intact.
pub fn preserves_prefix(previous: &Material, next: &Material) -> bool {
    if !next.raw.cues.starts_with(&previous.raw.cues)
        || next.linear.cues.len() < previous.linear.cues.len()
        || next.sentences.len() < previous.sentences.len()
    {
        return false;
    }
    if next.linear.cues.starts_with(&previous.linear.cues)
        && next.sentences.starts_with(&previous.sentences)
    {
        return true;
    }
    let mut expected = previous.clone();
    let mut suffix = next.clone();
    suffix.raw.cues = suffix.raw.cues.split_off(previous.raw.cues.len());
    suffix.linear.cues = suffix.linear.cues.split_off(previous.linear.cues.len());
    suffix.sentences = suffix.sentences.split_off(previous.sentences.len());
    let before = suffix.clone();
    reconcile(&mut expected, &mut suffix) == SeamResolution::ReclaimedMargin
        && suffix == before
        && next.linear.cues.starts_with(&expected.linear.cues)
        && next.sentences.starts_with(&expected.sentences)
}

/// Preserve an explicit user range across a proven optional-margin reclaim.
/// Only its evidence binding changes; the user's chosen sound range is intact.
pub fn rebind_choices(
    previous: &Material,
    next: &Material,
    choices: &mut [crate::execution::SentenceChoice],
) {
    if previous.material_id != next.material_id
        || previous.source_hash != next.source_hash
        || previous.processing_fingerprint != next.processing_fingerprint
        || !preserves_prefix(previous, next)
    {
        return;
    }
    let Some(old) = previous.sentences.last() else {
        return;
    };
    let Some(new) = next.sentences.get(previous.sentences.len() - 1) else {
        return;
    };
    if old == new {
        return;
    }
    let ids = previous.sentence_ids();
    let Some(choice) = choices
        .iter_mut()
        .find(|c| Some(&c.sentence_id) == ids.last())
    else {
        return;
    };
    if let Some(bounds) = &mut choice.playback_bounds {
        if bounds.matches(&previous.source_hash, old) {
            bounds.evidence = crate::acoustic_boundary::TimeRange {
                start_ms: new.start_ms,
                end_ms: new.end_ms,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Subtitle, SubtitleCue, WordSpan};
    fn material(start: u64, end: u64) -> Material {
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![SubtitleCue {
                id: 0,
                start_ms: start,
                end_ms: end,
                end_estimated: false,
                text: "Full source sentence.".into(),
                words: vec![],
            }],
        };
        Material {
            material_id: "course".into(),
            source_hash: "source".into(),
            processing_fingerprint: "recipe".into(),
            sentences: crate::segment_cues(&raw.cues, &[vec![0]]).unwrap(),
            linear: raw.clone(),
            raw,
        }
    }
    #[test]
    fn real_0922_padding_overlap_reclaims_only_the_optional_margin() {
        let mut old = material(5970000, 5980320);
        let old_raw = old.raw.clone();
        old.sentences[0].end_ms = 5980420;
        old.linear.cues[0].end_ms = 5980420;
        let mut next = material(5980320, 6008210);
        next.sentences[0].start_ms = 5980220;
        next.linear.cues[0].start_ms = 5980220;
        let next_raw = next.raw.clone();
        let ids = (old.sentence_ids(), next.sentence_ids());
        assert_eq!(
            reconcile(&mut old, &mut next),
            SeamResolution::ReclaimedMargin
        );
        assert_eq!(
            (old.sentences[0].end_ms, next.sentences[0].start_ms),
            (5980320, 5980320)
        );
        assert_eq!(old.raw, old_raw);
        assert_eq!(next.raw, next_raw);
        assert_eq!((old.sentence_ids(), next.sentence_ids()), ids);
        assert_eq!(reconcile(&mut old, &mut next), SeamResolution::Unchanged);
    }
    #[test]
    fn no_overlap_does_not_change_any_material_bytes() {
        let mut a = material(100, 900);
        let mut b = material(1000, 2000);
        let before = (a.clone(), b.clone());
        assert_eq!(reconcile(&mut a, &mut b), SeamResolution::Unchanged);
        assert_eq!((a, b), before);
    }
    #[test]
    fn reliable_word_outside_source_gap_is_never_cut_or_discarded() {
        let mut a = material(100, 900);
        let mut b = material(900, 2000);
        a.sentences[0].end_ms = 1000;
        a.linear.cues[0].end_ms = 1000;
        a.sentences[0].words = vec![WordSpan {
            text: "tail".into(),
            start_ms: 800,
            end_ms: 950,
            confidence: None,
        }];
        let before = (a.clone(), b.clone());
        assert_eq!(reconcile(&mut a, &mut b), SeamResolution::Unresolved);
        assert_eq!((a, b), before);
    }
    #[test]
    fn source_overlap_is_not_disguised_as_optional_padding() {
        let mut a = material(100, 1000);
        let mut b = material(900, 2000);
        let before = (a.clone(), b.clone());
        assert_eq!(reconcile(&mut a, &mut b), SeamResolution::Unresolved);
        assert_eq!((a, b), before);
    }
    #[test]
    fn oversized_or_manual_extension_is_not_reclaimed_as_optional_padding() {
        let mut a = material(100, 900);
        let mut b = material(900, 2000);
        a.sentences[0].end_ms = 1500;
        a.linear.cues[0].end_ms = 1500;
        let before = (a.clone(), b.clone());
        assert_eq!(reconcile(&mut a, &mut b), SeamResolution::Unresolved);
        assert_eq!((a, b), before);
    }
    #[test]
    fn prefix_exception_rejects_text_or_word_evidence_edits() {
        let mut a = material(100, 900);
        a.linear.cues[0].end_ms = 1000;
        a.sentences[0].end_ms = 1000;
        let mut b = material(900, 2000);
        b.sentences[0].start_ms = 800;
        b.linear.cues[0].start_ms = 800;
        let joined = crate::text_batch::compose_prefix(a.clone(), b, false);
        assert!(preserves_prefix(&a, &joined));
        let mut bad = joined.clone();
        bad.sentences[0].raw_text.push_str(" changed");
        assert!(!preserves_prefix(&a, &bad));
        let mut bad = joined.clone();
        bad.linear.cues[0].end_ms = 850;
        bad.sentences[0].end_ms = 850;
        assert!(!preserves_prefix(&a, &bad));
        let mut bad = joined;
        bad.raw.cues[0].text.push('x');
        assert!(!preserves_prefix(&a, &bad));
    }
}
