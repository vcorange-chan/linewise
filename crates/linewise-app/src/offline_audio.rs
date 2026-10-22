//! Local sentence orchestration over recorded ASR evidence. Sentence rules live
//! in core; timing is reused only where source cues or complete word evidence
//! support the requested boundary. This module never dispatches a text model.
use crate::{contract::SentenceGrouping, App, AppError};
use linewise_core::{
    cachekey::content_hash,
    offline_sentences::{english_sentence_spans, SentenceEnding, ENGLISH_OFFLINE_SENTENCE_RECIPE},
    segment_cues, Stage, Subtitle, SubtitleCue, WordSpan,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// The recipe is part of persisted processing identity. Future languages or
/// changed rules need a distinct variant/recipe rather than reinterpreting jobs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfflineAudioMode {
    EnglishSentencesV1,
}
impl OfflineAudioMode {
    pub const fn recipe(self) -> &'static str {
        match self {
            Self::EnglishSentencesV1 => ENGLISH_OFFLINE_SENTENCE_RECIPE,
        }
    }
    /// Native backend/model/device belong to the supplied ASR identity. Text
    /// service settings are intentionally absent from this local identity.
    pub fn processing_identity(self, asr_identity: &str) -> String {
        let mut bytes = self.recipe().as_bytes().to_vec();
        bytes.push(0);
        bytes.extend_from_slice(asr_identity.as_bytes());
        format!("offline-audio-v1:{}", content_hash(&bytes))
    }
    pub(crate) fn validate_language(self, language: &str) -> Result<(), AppError> {
        if language.split('-').next() != Some("en") {
            return Err(AppError::Invalid(
                "english offline sentences require an English language tag".into(),
            ));
        }
        Ok(())
    }
}

pub(crate) enum SentenceStoragePolicy {
    LegacyResegment { report_segment: bool },
    PreserveEnglishSentencesV1,
}
impl SentenceStoragePolicy {
    pub(crate) fn report_segment(&self) -> bool {
        match self {
            Self::LegacyResegment { report_segment } => *report_segment,
            Self::PreserveEnglishSentencesV1 => true,
        }
    }
}

/// The raw ASR object remains separately stored unchanged. This derived track
/// has one cue per rule candidate, and retains each candidate's ending evidence;
/// an unpunctuated tail is not claimed to be a complete grammatical sentence.
#[derive(Debug)]
pub struct OfflineSentencePlan {
    pub linear: Subtitle,
    pub endings: Vec<SentenceEnding>,
}

fn ctc_required(cue_id: u64) -> AppError {
    AppError::Invalid(format!(
        "offline sentence boundary requires CTC alignment: cue {cue_id} lacks complete reliable word timing"
    ))
}

/// Match every lexical source token in order to supplied word evidence. A
/// WordSpan may cover several tokens, but must never be split internally.
/// Unknown confidence remains unknown; no score or timestamp is fabricated.
fn word_ranges(cue: &SubtitleCue) -> Option<Vec<(Range<usize>, &WordSpan)>> {
    let source: Vec<_> = cue.text.unicode_word_indices().collect();
    let mut cursor = 0;
    let mut ranges = Vec::with_capacity(cue.words.len());
    for word in &cue.words {
        if word
            .confidence
            .is_some_and(|score| !score.is_finite() || !(0.0..=1.0).contains(&score))
        {
            return None;
        }
        let first = cursor;
        for token in word.text.unicode_words() {
            if source.get(cursor).map(|(_, text)| *text) != Some(token) {
                return None;
            }
            cursor += 1;
        }
        if cursor == first {
            return None;
        }
        let start = source[first].0;
        let (last, token) = source[cursor - 1];
        ranges.push((start..last + token.len(), word));
    }
    (cursor == source.len() && !ranges.is_empty()).then_some(ranges)
}

struct TimedPart {
    start_ms: u64,
    end_ms: u64,
    words: Vec<WordSpan>,
}
fn timed_part(cue: &SubtitleCue, range: Range<usize>) -> Result<TimedPart, AppError> {
    let at_start = cue.text[..range.start].trim().is_empty();
    let at_end = cue.text[range.end..].trim().is_empty();
    let evidence = word_ranges(cue);
    if (!at_start || !at_end || cue.end_estimated) && evidence.is_none() {
        return Err(ctc_required(cue.id));
    }
    let mut words = Vec::new();
    if let Some(evidence) = evidence {
        for (source, word) in evidence {
            if source.start < range.end && source.end > range.start {
                if source.start < range.start || source.end > range.end {
                    return Err(ctc_required(cue.id));
                }
                words.push(word.clone());
            }
        }
    }
    let start_ms = if at_start {
        cue.start_ms
    } else {
        words.first().ok_or_else(|| ctc_required(cue.id))?.start_ms
    };
    let end_ms = if at_end && !cue.end_estimated {
        cue.end_ms
    } else {
        words.last().ok_or_else(|| ctc_required(cue.id))?.end_ms
    };
    Ok(TimedPart {
        start_ms,
        end_ms,
        words,
    })
}

/// Derive sentence cues from one continuous transcript. Existing core joining
/// retains every original cue byte and only supplies its existing separators.
/// A sentence cut inside a coarse cue requires complete matching word evidence;
/// callers may perform CTC and retry, but this function never interpolates.
pub fn plan_english_sentences(raw: &Subtitle) -> Result<OfflineSentencePlan, AppError> {
    OfflineAudioMode::EnglishSentencesV1.validate_language(&raw.lang)?;
    let source = linewise_core::linearize(raw)
        .map_err(|e| AppError::Invalid(format!("subtitle validation: {e:?}")))?;
    if source.cues.is_empty() {
        return Err(AppError::Invalid("no subtitle cues".into()));
    }
    let joined = segment_cues(&source.cues, &[(0..source.cues.len()).collect()])
        .map_err(|e| AppError::Invalid(e.to_string()))?;
    let text = &joined[0].raw_text;
    if text.unicode_words().next().is_none() {
        return Err(AppError::Invalid(
            "offline transcript has no speech text".into(),
        ));
    }
    // Map the exact core join back to each original nonempty cue. The join can
    // insert at most one separator; it never rewrites the cue contents.
    let mut mapped = Vec::with_capacity(source.cues.len());
    let mut cursor = 0;
    for cue in &source.cues {
        if cue.text.is_empty() {
            continue;
        }
        let offset = text[cursor..]
            .find(&cue.text)
            .filter(|offset| *offset <= 1)
            .ok_or_else(|| {
                AppError::Invalid("offline source mapping differs from core join".into())
            })?;
        let start = cursor + offset;
        cursor = start + cue.text.len();
        mapped.push((start..cursor, cue));
    }
    let spans = english_sentence_spans(text);
    let mut cues = Vec::with_capacity(spans.len());
    let mut endings = Vec::with_capacity(spans.len());
    let mut first = 0;
    for span in spans {
        let candidate = &text[span.start..span.end];
        let content_start = span.start + candidate.len() - candidate.trim_start().len();
        let content_end = span.end - (candidate.len() - candidate.trim_end().len());
        while first < mapped.len() && mapped[first].0.end <= content_start {
            first += 1;
        }
        let mut start_ms = u64::MAX;
        let mut end_ms = 0;
        let mut words = Vec::new();
        for (range, cue) in &mapped[first..] {
            if range.start >= content_end {
                break;
            }
            let start = content_start.max(range.start) - range.start;
            let end = content_end.min(range.end) - range.start;
            if start >= end || cue.text[start..end].trim().is_empty() {
                continue;
            }
            let part = timed_part(cue, start..end)?;
            start_ms = start_ms.min(part.start_ms);
            end_ms = end_ms.max(part.end_ms);
            words.extend(part.words);
        }
        if start_ms >= end_ms {
            return Err(AppError::Invalid(
                "offline sentence has no evidenced audio range".into(),
            ));
        }
        if !candidate
            .unicode_words()
            .eq(words.iter().flat_map(|word| word.text.unicode_words()))
        {
            words.clear();
        }
        cues.push(SubtitleCue {
            id: cues.len() as u64,
            start_ms,
            end_ms,
            end_estimated: false,
            text: candidate.into(),
            words,
        });
        endings.push(span.ending);
    }
    let linear = Subtitle {
        lang: raw.lang.clone(),
        cues,
    };
    linewise_core::validate::validate_subtitle(&linear)
        .map_err(|e| AppError::Invalid(format!("offline sentence validation: {e:?}")))?;
    Ok(OfflineSentencePlan { linear, endings })
}

impl App {
    pub(crate) fn store_offline_audio(
        &mut self,
        source_hash: &str,
        fingerprint: &str,
        raw: Subtitle,
        mode: OfflineAudioMode,
    ) -> Result<crate::contract::CommandResult, AppError> {
        self.check_cancelled()?;
        self.emit(crate::contract::Event::TaskStageChanged {
            stage: Stage::Segment,
            percent: 0,
        })?;
        let plan = match mode {
            OfflineAudioMode::EnglishSentencesV1 => plan_english_sentences(&raw)?,
        };
        let grouping = SentenceGrouping {
            groups: (0..plan.linear.cues.len())
                .map(|index| vec![index])
                .collect(),
        };
        self.store_confirmed_grouping(
            source_hash,
            fingerprint,
            raw,
            plan.linear,
            grouping,
            SentenceStoragePolicy::PreserveEnglishSentencesV1,
        )
    }
}
