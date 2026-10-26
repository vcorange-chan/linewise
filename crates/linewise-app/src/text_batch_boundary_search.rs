//! Bounded source/evidence search. No IO, model selection, clocks or midpoint cuts.
use super::*;
use std::collections::BTreeSet;
#[derive(Clone)]
struct Anchor {
    source: Range<usize>,
    start_ms: u64,
    end_ms: u64,
    confidence: Option<f32>,
}
#[derive(Clone)]
struct Bracket {
    left: Anchor,
    right: Anchor,
}
pub(super) struct BoundarySearch {
    anchors: Vec<Anchor>,
    visited: BTreeSet<(usize, usize, u64, u64)>,
    bracket: Option<Bracket>,
    probes: BTreeSet<(u64, u64, Vec<Vec<String>>)>,
}
fn canonical_word(plan: &source::SourceTextPlan, raw: Range<usize>) -> Option<Range<usize>> {
    let mut chars = plan
        .characters
        .iter()
        .filter(|c| c.raw_span.start >= raw.start && c.raw_span.end <= raw.end);
    let first = chars.next()?;
    let last = chars.next_back().unwrap_or(first);
    let span = first.canonical_span.start..last.canonical_span.end;
    (plan.raw_span_for(span.clone()).ok()? == raw).then_some(span)
}
impl BoundarySearch {
    pub fn new(plan: &source::SourceTextPlan, raw: &Subtitle) -> Self {
        Self::from_words(plan, raw, false)
    }
    pub(super) fn new_partial(plan: &source::SourceTextPlan, raw: &Subtitle) -> Self {
        Self::from_words(plan, raw, true)
    }
    fn from_words(plan: &source::SourceTextPlan, raw: &Subtitle, partial: bool) -> Self {
        let mut search = Self {
            anchors: vec![],
            visited: BTreeSet::new(),
            bracket: None,
            probes: BTreeSet::new(),
        };
        for (index, cue) in raw.cues.iter().enumerate() {
            let words = if partial {
                crate::offline_audio::partial_word_ranges(cue)
            } else {
                crate::offline_audio::word_ranges(cue).unwrap_or_default()
            };
            for (span, word) in words {
                if word.start_ms >= word.end_ms
                    || word.start_ms < cue.start_ms
                    || word.end_ms > cue.end_ms
                    || word.confidence.is_some_and(|p| {
                        f64::from(p) < linewise_core::sentence_timing_review::HISTORICAL_MIN_WORD_CONFIDENCE
                    })
                {
                    continue;
                }
                let base = plan.fragments[index].start;
                if let Some(source) = canonical_word(plan, base + span.start..base + span.end) {
                    search.add(Anchor {
                        source,
                        start_ms: word.start_ms,
                        end_ms: word.end_ms,
                        confidence: word.confidence,
                    });
                }
            }
        }
        search
    }
    fn add(&mut self, anchor: Anchor) {
        for old in &self.anchors {
            if old.source == anchor.source {
                return;
            }
            if old.source.start < anchor.source.end && anchor.source.start < old.source.end {
                // A coarse original WordSpan may contain several lexical words.
                // A strictly nested measured word can refine it, not overwrite it.
                if old.source.start <= anchor.source.start
                    && anchor.source.end <= old.source.end
                    && old.start_ms <= anchor.start_ms
                    && anchor.end_ms <= old.end_ms
                {
                    continue;
                }
                return;
            }
            if old.source.end <= anchor.source.start && old.end_ms > anchor.start_ms
                || anchor.source.end <= old.source.start && anchor.end_ms > old.start_ms
            {
                return;
            }
        }
        self.anchors.push(anchor);
    }
    pub fn remember(&mut self, scope: &SemanticAlignmentWindow, fragments: &[LocalFragment]) {
        self.visited.insert((
            scope.source_start,
            scope.source_end,
            scope.start_frame,
            scope.end_frame,
        ));
        self.probes.insert(probe_key(scope, fragments));
    }
    /// Validate complete ordered words before adding ANY candidate from a reply.
    /// Unsupported/Failed replies must never call this method.
    pub fn absorb(
        &mut self,
        plan: &source::SourceTextPlan,
        fragments: &[LocalFragment],
        response: &SemanticAlignmentWindowResponse,
    ) -> Result<(), String> {
        let hash = |h: &Option<String>| {
            h.as_ref().is_some_and(|s| {
                s.len() == 64
                    && s.bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
        };
        if !hash(&response.report_sha256)
            || !hash(&response.window_pcm_sha256)
            || response
                .plan
                .as_ref()
                .is_none_or(|p| p.word_count != response.words.len())
        {
            return Err("局部CTC完整词原件证明不一致".into());
        }
        let mut previous_end = 0;
        let mut previous_sentence = 0;
        for (i, word) in response.words.iter().enumerate() {
            if word.word_index != i
                || word.sentence_index >= fragments.len()
                || i > 0 && word.sentence_index < previous_sentence
                || word.start_ms >= word.end_ms
                || word.end_ms > response.duration_ms
                || word.start_ms < previous_end
                || !word.confidence.is_finite()
                || !(0.0..=1.0).contains(&word.confidence)
            {
                return Err("局部CTC词顺序、时间或置信字段不可核定".into());
            }
            previous_end = word.end_ms;
            previous_sentence = word.sentence_index;
        }
        let mut candidates = vec![];
        for (index, fragment) in fragments.iter().enumerate() {
            if plan.source_text.get(fragment.canonical_span.clone()) != Some(fragment.text.as_str())
            {
                return Err("局部CTC原文片段映射不一致".into());
            }
            let words = response
                .words
                .iter()
                .filter(|w| w.sentence_index == index)
                .collect::<Vec<_>>();
            let spans = recorded_word_spans(&fragment.text, &words)?;
            for (span, word) in spans.into_iter().zip(words) {
                if word.confidence
                    >= linewise_core::sentence_timing_review::HISTORICAL_MIN_WORD_CONFIDENCE
                {
                    candidates.push(Anchor {
                        source: fragment.canonical_span.start + span.start
                            ..fragment.canonical_span.start + span.end,
                        start_ms: response
                            .source_offset_ms
                            .checked_add(word.start_ms)
                            .ok_or("局部CTC词时间溢出")?,
                        end_ms: response
                            .source_offset_ms
                            .checked_add(word.end_ms)
                            .ok_or("局部CTC词时间溢出")?,
                        confidence: Some(word.confidence as f32),
                    });
                }
            }
        }
        for anchor in candidates {
            self.add(anchor);
        }
        Ok(())
    }
    /// Source-coordinate anchors only; this is never a claim that every word
    /// in a semantic sentence has timing. Existing ASR anchors win conflicts.
    pub(super) fn word_anchors(&self) -> Vec<(Range<usize>, linewise_core::WordSpan)> {
        let mut anchors = self.anchors.iter().collect::<Vec<_>>();
        anchors.sort_by_key(|anchor| (anchor.source.start, anchor.source.end));
        anchors
            .into_iter()
            .map(|anchor| {
                (
                    anchor.source.clone(),
                    linewise_core::WordSpan {
                        start_ms: anchor.start_ms,
                        end_ms: anchor.end_ms,
                        text: String::new(), // Filled only from the exact immutable source span.
                        confidence: anchor.confidence,
                    },
                )
            })
            .collect()
    }
    pub fn next(
        &mut self,
        plan: &source::SourceTextPlan,
        rows: &[Row],
        boundary: usize,
        alignment: &SemanticAudioAlignment,
    ) -> Option<BoundaryNeighborhood> {
        let left = self
            .anchors
            .iter()
            .filter(|a| a.source.end <= rows[boundary].span.canonical_span.end)
            .max_by_key(|a| a.source.end)?
            .clone();
        let right = self
            .anchors
            .iter()
            .filter(|a| a.source.start >= rows[boundary + 1].span.canonical_span.start)
            .min_by_key(|a| a.source.start)?
            .clone();
        if left.source.end > right.source.start || left.end_ms > right.start_ms {
            return None;
        }
        if let Some(old) = &self.bracket {
            let source_inward = left.source.end >= old.left.source.end
                && right.source.start <= old.right.source.start;
            let time_inward =
                left.end_ms >= old.left.end_ms && right.start_ms <= old.right.start_ms;
            let source_progress = left.source.end > old.left.source.end
                || right.source.start < old.right.source.start;
            let time_progress =
                left.end_ms > old.left.end_ms || right.start_ms < old.right.start_ms;
            if !source_inward || !time_inward || !source_progress || !time_progress {
                return None;
            }
        }
        let rate = u64::from(alignment.sample_rate_hz);
        let start_frame = left.start_ms.checked_mul(rate)? / 1000;
        let end_frame = right
            .end_ms
            .checked_mul(rate)?
            .div_ceil(1000)
            .min(alignment.source_frames);
        if start_frame >= end_frame
            || end_frame - start_frame > rate * crate::text_import::SEMANTIC_ALIGNMENT_MAX_SECONDS
        {
            return None;
        }
        let key = (left.source.start, right.source.end, start_frame, end_frame);
        if self.visited.contains(&key) {
            return None;
        }
        let fragments = rows
            .iter()
            .enumerate()
            .filter_map(|(row, value)| {
                let start = value.span.canonical_span.start.max(left.source.start);
                let end = value.span.canonical_span.end.min(right.source.end);
                (start < end).then(|| LocalFragment {
                    row,
                    canonical_span: start..end,
                    text: plan.source_text[start..end].to_owned(),
                })
            })
            .collect::<Vec<_>>();
        if !fragments.iter().any(|f| f.row == boundary)
            || !fragments.iter().any(|f| f.row == boundary + 1)
        {
            return None;
        }
        let scope = SemanticAlignmentWindow {
            source_text_sha256: content_hash(plan.source_text.as_bytes()),
            source_start: left.source.start,
            source_end: right.source.end,
            start_frame,
            end_frame,
            sample_rate_hz: alignment.sample_rate_hz,
        };
        let probe = probe_key(&scope, &fragments);
        if !self.probes.insert(probe) {
            return None;
        }
        self.visited.insert(key);
        self.bracket = Some(Bracket { left, right });
        Some(BoundaryNeighborhood { scope, fragments })
    }
}
fn lexical(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}
/// Locate the already-recorded native word sequence by exact ordered prefixes.
/// This is NOT a second model tokenizer or a substring search: punctuation can
/// separate native words (code.Now), but no lexical character may be skipped,
/// no word may be split, and the complete fragment must be accounted for.
fn recorded_word_spans(
    text: &str,
    words: &[&crate::text_import::SemanticAlignmentWord],
) -> Result<Vec<Range<usize>>, String> {
    let mut cursor = 0;
    let mut spans = Vec::with_capacity(words.len());
    for word in words {
        while cursor < text.len() {
            let ch = text[cursor..].chars().next().unwrap();
            if lexical(ch) {
                break;
            }
            cursor += ch.len_utf8();
        }
        let original = &word.original;
        let chars = original.chars().collect::<Vec<_>>();
        if chars.is_empty()
            || !lexical(chars[0])
            || !lexical(*chars.last().unwrap())
            || chars.iter().enumerate().any(|(i, c)| {
                !lexical(*c) && !matches!(*c, '\'' | '’')
                    || matches!(*c, '\'' | '’')
                        && (i == 0
                            || i + 1 == chars.len()
                            || !lexical(chars[i - 1])
                            || !lexical(chars[i + 1]))
            })
            || !text[cursor..].starts_with(original)
        {
            return Err("局部CTC词表未与原文逐词完整匹配".into());
        }
        let end = cursor + original.len();
        let mut after = text[end..].chars();
        if after.next().is_some_and(|ch| {
            lexical(ch) || matches!(ch, '\'' | '’') && after.next().is_some_and(lexical)
        }) {
            return Err("局部CTC词表切断原词".into());
        }
        spans.push(cursor..end);
        cursor = end;
    }
    if spans.is_empty() || text[cursor..].chars().any(lexical) {
        return Err("局部CTC词表未完整覆盖原文".into());
    }
    Ok(spans)
}
fn probe_key(
    scope: &SemanticAlignmentWindow,
    fragments: &[LocalFragment],
) -> (u64, u64, Vec<Vec<String>>) {
    (
        scope.start_frame,
        scope.end_frame,
        fragments
            .iter()
            .map(|f| f.text.unicode_words().map(str::to_owned).collect())
            .collect(),
    )
}
/// Only explicit window-local failures can use independently retained raw
/// anchors. Runtime/model/language/identity/unknown failures never qualify.
pub(super) fn local_failure_can_search(response: &SemanticAlignmentWindowResponse) -> bool {
    matches!(
        response.status,
        TextAlignmentStatus::Unsupported | TextAlignmentStatus::Failed
    ) && matches!(
        response.reason.as_deref(),
        Some(
            "characters_not_in_installed_model"
                | "segment_has_no_alignable_words"
                | "ctc_path_unavailable"
                | "ctc_evidence_below_threshold"
                | "reliable_long_audio_anchor_unavailable"
                | "remaining_audio_has_no_text_anchor"
        )
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    fn word(i: usize, s: &str) -> crate::text_import::SemanticAlignmentWord {
        crate::text_import::SemanticAlignmentWord {
            word_index: i,
            sentence_index: 0,
            original: s.into(),
            start_ms: i as u64 * 100,
            end_ms: i as u64 * 100 + 80,
            confidence: 0.9,
        }
    }
    #[test]
    fn recorded_mapping_preserves_punctuation_and_repeated_words_without_searching() {
        let words = [
            word(0, "code"),
            word(1, "Now"),
            word(2, "same"),
            word(3, "same"),
            word(4, "Let's"),
        ];
        let spans = recorded_word_spans(
            "code.Now same same. Let's",
            &words.iter().collect::<Vec<_>>(),
        )
        .unwrap();
        assert_eq!(spans, vec![0..4, 5..8, 9..13, 14..18, 20..25]);
    }
    #[test]
    fn recorded_mapping_rejects_half_words_and_missing_source_instead_of_finding_later_matches() {
        for (text, values) in [
            ("starter", vec![word(0, "start")]),
            (
                "first missing last",
                vec![word(0, "first"), word(1, "last")],
            ),
            ("Let's", vec![word(0, "Let"), word(1, "s")]),
        ] {
            assert!(recorded_word_spans(text, &values.iter().collect::<Vec<_>>()).is_err());
        }
    }
}
