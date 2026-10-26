//! Local sentence orchestration over recorded ASR evidence. Sentence rules live
//! in core; timing is reused only where source cues or complete word evidence
//! support the requested boundary. This module never dispatches a text model.
use crate::{contract::SentenceGrouping, App, AppError};
use linewise_core::{
    cachekey::content_hash,
    offline_sentences::{english_sentence_spans, SentenceEnding, ENGLISH_OFFLINE_SENTENCE_RECIPE},
    segment_cues, Stage, Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::transport::RawProvider;
use std::{ops::Range, sync::Arc};

pub const OFFLINE_AUDIO_CONTINUITY_RECIPE: &str = "offline-audio-v2";
pub const OFFLINE_NATIVE_CTC_RECIPE: &str = "offline-audio-native-ctc-boundaries-v3";

/// Trusted local adapters are supplied by the shared composition root. The CTC
/// adapter is not called unless the sentence plan needs additional timing.
#[derive(Clone)]
pub struct OfflineAudioExecution {
    pub mode: OfflineAudioMode,
    pub alignment: Option<Arc<dyn RawProvider>>,
}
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
        format!("{OFFLINE_AUDIO_CONTINUITY_RECIPE}:{}", content_hash(&bytes))
    }
    /// Continuity and CTC policies belong to the outer processing identity only.
    /// None uses the current no-CTC policy; ASR request identity stays unchanged.
    pub fn processing_identity_with_alignment(
        self,
        asr_identity: &str,
        alignment_identity: Option<&str>,
    ) -> String {
        let Some(alignment_identity) = alignment_identity else {
            return self.processing_identity(asr_identity);
        };
        let bytes = [
            OFFLINE_NATIVE_CTC_RECIPE,
            self.recipe(),
            asr_identity,
            alignment_identity,
        ]
        .join("\0");
        format!(
            "{OFFLINE_NATIVE_CTC_RECIPE}:{}",
            content_hash(bytes.as_bytes())
        )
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
    LegacyResegment {
        report_segment: bool,
        degraded_ranges: Vec<Range<u64>>,
    },
    PreserveGroupedSentencesV1 {
        report_segment: bool,
        degraded_sentences: Vec<usize>,
        degraded_ranges: Vec<Range<u64>>,
    },
    PreserveEnglishSentencesV1 {
        report_segment: bool,
        degraded_sentences: Vec<usize>,
        degraded_ranges: Vec<Range<u64>>,
    },
}
impl SentenceStoragePolicy {
    pub(crate) fn report_segment(&self) -> bool {
        match self {
            Self::LegacyResegment { report_segment, .. }
            | Self::PreserveEnglishSentencesV1 { report_segment, .. }
            | Self::PreserveGroupedSentencesV1 { report_segment, .. } => *report_segment,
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

/// Sentence text is already determined by core. Only its missing audio
/// evidence needs alignment; an unpunctuated tail stays explicitly labelled.
#[derive(Debug)]
pub struct OfflineAlignmentNeed {
    pub cue_id: u64,
    pub sentences: Vec<String>,
    pub endings: Vec<SentenceEnding>,
}
#[derive(Debug)]
pub enum OfflineSentenceReadiness {
    Ready(OfflineSentencePlan),
    NeedsAlignment(OfflineAlignmentNeed),
}

fn ctc_required(cue_id: u64) -> AppError {
    AppError::Invalid(format!(
        "offline sentence boundary requires CTC alignment: cue {cue_id} lacks complete reliable word timing"
    ))
}

/// Match every lexical source token in order to supplied word evidence. A
/// WordSpan may cover several tokens, but must never be split internally.
/// Unknown confidence remains unknown; no score or timestamp is fabricated.
pub(crate) fn word_ranges(cue: &SubtitleCue) -> Option<Vec<(Range<usize>, &WordSpan)>> {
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

/// Explicit partial evidence for the new source-mapped processing recipe.
/// Old complete-list callers continue using word_ranges unchanged.
pub(crate) fn partial_word_ranges(cue: &SubtitleCue) -> Vec<(Range<usize>, &WordSpan)> {
    linewise_core::timing::source_word_anchors(&cue.text, &cue.words)
        .into_iter()
        .filter_map(|(index, span)| {
            let word = &cue.words[index];
            (word.start_ms < word.end_ms
                && cue.start_ms <= word.start_ms
                && word.end_ms <= cue.end_ms
                && !word
                    .confidence
                    .is_some_and(|p| !p.is_finite() || !(0.0..=1.0).contains(&p)))
            .then_some((span, word))
        })
        .collect()
}

pub(crate) struct TimedPart {
    pub(crate) start_ms: u64,
    pub(crate) end_ms: u64,
    pub(crate) words: Vec<WordSpan>,
}
pub(crate) fn timed_part(cue: &SubtitleCue, range: Range<usize>) -> Result<TimedPart, u64> {
    let at_start = cue.text[..range.start].trim().is_empty();
    let at_end = cue.text[range.end..].trim().is_empty();
    let evidence = word_ranges(cue);
    if (!at_start || !at_end || cue.end_estimated) && evidence.is_none() {
        return Err(cue.id);
    }
    let mut words = Vec::new();
    if let Some(evidence) = evidence {
        for (source, word) in evidence {
            if source.start < range.end && source.end > range.start {
                if source.start < range.start || source.end > range.end {
                    return Err(cue.id);
                }
                words.push(word.clone());
            }
        }
    }
    let start_ms = if at_start {
        cue.start_ms
    } else {
        words.first().ok_or(cue.id)?.start_ms
    };
    let end_ms = if at_end && !cue.end_estimated {
        cue.end_ms
    } else {
        words.last().ok_or(cue.id)?.end_ms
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
    match offline_sentence_readiness(raw)? {
        OfflineSentenceReadiness::Ready(plan) => Ok(plan),
        OfflineSentenceReadiness::NeedsAlignment(need) => Err(ctc_required(need.cue_id)),
    }
}

/// Derive a coarse fallback only from the independently retained Whisper cues.
/// No failed CTC word or timestamp participates in this projection.
fn retained_whisper_plan(raw: &Subtitle) -> Result<(OfflineSentencePlan, Vec<usize>), AppError> {
    let source = linewise_core::linearize(raw)
        .map_err(|e| AppError::Invalid(format!("subtitle validation: {e:?}")))?;
    let joined = segment_cues(&source.cues, &[(0..source.cues.len()).collect()])
        .map_err(|e| AppError::Invalid(e.to_string()))?;
    let text = &joined[0].raw_text;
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
    let mut degraded = Vec::new();
    let mut first = 0;
    for last in 0..spans.len() {
        if last + 1 < spans.len() {
            let boundary = spans[last].end;
            // Both sides must have an original reliable endpoint. Otherwise the
            // two neighboring candidates remain one connected coarse block.
            if retained_bounds(&mapped, text, 0..boundary).is_err()
                || retained_bounds(&mapped, text, boundary..text.len()).is_err()
            {
                continue;
            }
        }
        let range = spans[first].start..spans[last].end;
        let (start_ms, end_ms) =
            retained_bounds(&mapped, text, range.clone()).map_err(ctc_required)?;
        let candidate = &text[range.clone()];
        let content_start = range.start + candidate.len() - candidate.trim_start().len();
        let content_end = range.end - (candidate.len() - candidate.trim_end().len());
        let mut words = Vec::new();
        let mut exact = first == last;
        let left = mapped.partition_point(|(source, _)| source.end <= content_start);
        for (source, cue) in &mapped[left..] {
            if source.start >= content_end {
                break;
            }
            let start = content_start.max(source.start) - source.start;
            let end = content_end.min(source.end) - source.start;
            if start >= end || cue.text[start..end].trim().is_empty() {
                continue;
            }
            match timed_part(cue, start..end) {
                Ok(part) => words.extend(part.words),
                Err(_) => exact = false,
            }
        }
        if !exact {
            degraded.push(cues.len());
            words.clear();
        } else if !candidate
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
        endings.push(spans[last].ending);
        first = last + 1;
    }
    let linear = Subtitle {
        lang: raw.lang.clone(),
        cues,
    };
    linewise_core::validate_subtitle(&linear)
        .map_err(|e| AppError::Invalid(format!("offline retained range validation: {e:?}")))?;
    Ok((OfflineSentencePlan { linear, endings }, degraded))
}

/// V2 request units, not asserted sentences. Split only at punctuation
/// candidates backed by existing word boundaries. The model may merge across
/// these units and across incorrect ASR punctuation; raw input stays separate.
pub(crate) fn english_semantic_atoms(
    linear: &Subtitle,
) -> Result<(Subtitle, Vec<usize>), AppError> {
    OfflineAudioMode::EnglishSentencesV1.validate_language(&linear.lang)?;
    let mut cues = Vec::new();
    let mut coarse = Vec::new();
    for original in &linear.cues {
        let source = Subtitle {
            lang: linear.lang.clone(),
            cues: vec![original.clone()],
        };
        let plan = match retained_whisper_plan(&source) {
            Ok((plan, degraded)) => Some((plan, degraded)),
            Err(AppError::Invalid(reason))
                if reason.starts_with("offline sentence boundary requires CTC alignment:") =>
            {
                None
            }
            Err(error) => return Err(error),
        };
        if let Some((plan, degraded)) = plan.filter(|(plan, _)| !plan.linear.cues.is_empty()) {
            let offset = cues.len();
            coarse.extend(degraded.into_iter().map(|index| offset + index));
            for mut cue in plan.linear.cues {
                cue.id = cues.len() as u64;
                cues.push(cue);
            }
        } else {
            coarse.push(cues.len());
            let mut cue = original.clone();
            cue.id = cues.len() as u64;
            cues.push(cue);
        }
    }
    let derived = Subtitle {
        lang: linear.lang.clone(),
        cues,
    };
    linewise_core::validate_subtitle(&derived)
        .map_err(|e| AppError::Invalid(format!("semantic atom timeline invalid: {e:?}")))?;
    Ok((derived, coarse))
}

/// Refine only within the semantic groups already accepted from the model.
/// Core English sentence spans and the offline path's exact source mapping
/// are reused; no duration/character threshold or time interpolation appears.
pub(crate) fn english_grouped_sentence_plan(
    linear: &Subtitle,
    grouping: &crate::grouping::CueGrouping,
) -> Result<(Subtitle, Vec<usize>), AppError> {
    OfflineAudioMode::EnglishSentencesV1.validate_language(&linear.lang)?;
    let grouped = segment_cues(&linear.cues, &grouping.groups)
        .map_err(|e| AppError::Invalid(e.to_string()))?;
    let mut cues = Vec::new();
    let mut degraded = Vec::new();
    for (group, sentence) in grouping.groups.iter().zip(grouped) {
        let source = Subtitle {
            lang: linear.lang.clone(),
            cues: group
                .iter()
                .map(|&index| linear.cues[index].clone())
                .collect(),
        };
        let untrusted_group = grouping.uncertain_boundaries.iter().any(|&boundary| {
            (sentence.first_cue_index as usize) < boundary
                && boundary <= sentence.last_cue_index as usize
        }) || grouping.coarse_ranges.iter().any(|range| {
            (sentence.first_cue_index as usize) < range.end
                && range.start <= sentence.last_cue_index as usize
        });
        let planned = match retained_whisper_plan(&source) {
            Ok((plan, uncertain)) if !plan.linear.cues.is_empty() => Some((plan, uncertain)),
            Ok(_) => None,
            Err(AppError::Invalid(message))
                if message.starts_with("offline sentence boundary requires CTC alignment:") =>
            {
                None
            }
            Err(error) => return Err(error),
        };
        if let Some((plan, uncertain)) = planned {
            let offset = cues.len();
            for (index, mut cue) in plan.linear.cues.into_iter().enumerate() {
                if untrusted_group
                    || uncertain.contains(&index)
                    || plan.endings[index] == SentenceEnding::UnpunctuatedTail
                {
                    degraded.push(offset + index);
                    cue.words.clear();
                }
                cue.id = cues.len() as u64;
                cues.push(cue);
            }
        } else {
            // Original group bounds remain the only available evidence. Keep
            // all text in one coarse unit; do not force alignment or fail class.
            degraded.push(cues.len());
            cues.push(SubtitleCue {
                id: cues.len() as u64,
                start_ms: sentence.start_ms,
                end_ms: sentence.end_ms,
                end_estimated: source.cues.last().is_some_and(|cue| cue.end_estimated),
                text: sentence.raw_text,
                words: vec![],
            });
        }
    }
    Ok((
        Subtitle {
            lang: linear.lang.clone(),
            cues,
        },
        degraded,
    ))
}
/// Find outer bounds without treating uncertain internal cue ends as cuts.
/// An estimated outer end still requires complete original word evidence.
fn retained_bounds(
    mapped: &[(Range<usize>, &SubtitleCue)],
    text: &str,
    range: Range<usize>,
) -> Result<(u64, u64), u64> {
    let candidate = &text[range.clone()];
    let content_start = range.start + candidate.len() - candidate.trim_start().len();
    let content_end = range.end - (candidate.len() - candidate.trim_end().len());
    let left = mapped.partition_point(|(source, _)| source.end <= content_start);
    let right = mapped.partition_point(|(source, _)| source.start < content_end);
    let Some((first_range, first)) = mapped.get(left).filter(|_| left < right) else {
        return Err(0);
    };
    let (last_range, last) = &mapped[right - 1];
    let local_start = content_start.max(first_range.start) - first_range.start;
    let local_end = content_end.min(last_range.end) - last_range.start;
    let start_ms = if first.text[..local_start].trim().is_empty() {
        first.start_ms
    } else {
        word_ranges(first)
            .and_then(|words| {
                words
                    .into_iter()
                    .find(|(source, _)| source.end > local_start)
            })
            .filter(|(source, _)| source.start >= local_start)
            .map(|(_, word)| word.start_ms)
            .ok_or(first.id)?
    };
    let end_ms = if last.text[local_end..].trim().is_empty() && !last.end_estimated {
        last.end_ms
    } else {
        word_ranges(last)
            .and_then(|words| {
                words
                    .into_iter()
                    .rev()
                    .find(|(source, _)| source.start < local_end)
            })
            .filter(|(source, _)| source.end <= local_end)
            .map(|(_, word)| word.end_ms)
            .ok_or(last.id)?
    };
    if start_ms >= end_ms {
        return Err(first.id);
    }
    Ok((start_ms, end_ms))
}

/// Structured counterpart to the historical error-returning wrapper. Core
/// sentence candidates are computed once and passed unchanged to local CTC.
pub fn offline_sentence_readiness(raw: &Subtitle) -> Result<OfflineSentenceReadiness, AppError> {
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
    let sentences: Vec<_> = spans
        .iter()
        .map(|span| text[span.start..span.end].to_owned())
        .collect();
    let endings: Vec<_> = spans.iter().map(|span| span.ending).collect();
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
            let part = match timed_part(cue, start..end) {
                Ok(part) => part,
                Err(cue_id) => {
                    return Ok(OfflineSentenceReadiness::NeedsAlignment(
                        OfflineAlignmentNeed {
                            cue_id,
                            sentences,
                            endings,
                        },
                    ))
                }
            };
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
    }
    let linear = Subtitle {
        lang: raw.lang.clone(),
        cues,
    };
    linewise_core::validate::validate_subtitle(&linear)
        .map_err(|e| AppError::Invalid(format!("offline sentence validation: {e:?}")))?;
    Ok(OfflineSentenceReadiness::Ready(OfflineSentencePlan {
        linear,
        endings,
    }))
}

fn aligned_sentence_plan(
    reply: crate::text_import::TextAlignmentResponse,
    need: OfflineAlignmentNeed,
    request: &crate::audio_import::ProcessAudioRequest,
) -> Result<OfflineSentencePlan, AppError> {
    if reply.status != crate::text_import::TextAlignmentStatus::Aligned {
        return Err(AppError::Invalid(format!(
            "offline CTC alignment failed: {:?}: {}",
            reply.status,
            reply
                .reason
                .as_deref()
                .unwrap_or("no verified sentence timing"),
        )));
    }
    let linear = reply
        .subtitle
        .ok_or_else(|| AppError::Invalid("offline CTC alignment omitted sentence timing".into()))?;
    let valid = linear.lang == request.language
        && linear.cues.len() == need.sentences.len()
        && linear.cues.iter().zip(&need.sentences).all(|(cue, text)| {
            cue.text == *text
                && !cue.end_estimated
                && cue.end_ms <= request.media_duration_ms
                && cue.words.iter().all(|word| word.confidence.is_some())
                && word_ranges(cue).is_some()
        })
        && linewise_core::validate_subtitle(&linear).is_ok();
    if !valid {
        return Err(AppError::Invalid(
            "offline CTC alignment does not preserve full text and valid word timing".into(),
        ));
    }
    // The native provider has already enforced its existing 0.5 CTC quality
    // gate. App checks correspondence, without introducing another threshold.
    Ok(OfflineSentencePlan {
        linear,
        endings: need.endings,
    })
}

impl App {
    /// Optional semantic grouping cannot veto independently saved ASR ranges.
    /// Reuse the existing English rules without CTC; every fallback unit stays
    /// explicitly coarse, including units with sentence-like punctuation.
    pub fn build_retained_audio_material(
        &mut self,
        source_hash: &str,
        fingerprint: &str,
        raw: Subtitle,
        degraded_ranges: Vec<Range<u64>>,
    ) -> Result<linewise_core::execution::Material, AppError> {
        self.check_cancelled()?;
        let mut planning = raw.clone();
        for cue in &mut planning.cues {
            if degraded_ranges
                .iter()
                .any(|r| cue.start_ms < r.end && r.start < cue.end_ms)
            {
                cue.words.clear();
            }
        }
        let linear = if raw.lang.split('-').next() == Some("en") {
            retained_whisper_plan(&planning)?.0.linear
        } else {
            linewise_core::linearize(&planning)
                .map_err(|e| AppError::Invalid(format!("subtitle validation: {e:?}")))?
        };
        let count = linear.cues.len();
        self.build_grouping_with_quality(
            source_hash,
            fingerprint,
            raw,
            linear,
            crate::grouping::CueGrouping {
                groups: (0..count).map(|i| vec![i]).collect(),
                uncertain_boundaries: vec![],
                coarse_ranges: vec![],
                window_issues: vec![],
            },
            SentenceStoragePolicy::PreserveEnglishSentencesV1 {
                report_segment: true,
                degraded_sentences: (0..count).collect(),
                degraded_ranges,
            },
        )
    }
    pub(crate) fn store_retained_audio_grouping(
        &mut self,
        source_hash: &str,
        fingerprint: &str,
        raw: Subtitle,
        degraded_ranges: Vec<Range<u64>>,
    ) -> Result<crate::contract::CommandResult, AppError> {
        let material =
            self.build_retained_audio_material(source_hash, fingerprint, raw, degraded_ranges)?;
        let ids = material.sentence_ids();
        let result = self.store_built_material(material)?;
        for id in ids {
            self.check_cancelled()?;
            self.stores.materials.save_analysis(&linewise_core::execution::SentenceAnalysis {
                word_timing_policy: None,
                sentence_id: id, script: None, target_language: String::new(), translation: String::new(), translation_source_hash: None,
                fallback_reason: Some("语义划句未完成（服务失败或结果未知）；已保留原文原声和原始范围，可继续学习；句界待核对，未重新发送未知请求。".into()),
            })?;
        }
        Ok(result)
    }
    pub(crate) async fn store_offline_audio(
        &mut self,
        source_hash: &str,
        fingerprint: &str,
        raw: Subtitle,
        request: &crate::audio_import::ProcessAudioRequest,
        execution: OfflineAudioExecution,
        degraded_ranges: Vec<Range<u64>>,
    ) -> Result<crate::contract::CommandResult, AppError> {
        self.check_cancelled()?;
        self.emit(crate::contract::Event::TaskStageChanged {
            stage: Stage::Segment,
            percent: 0,
        })?;
        let mut planning = raw.clone();
        for cue in &mut planning.cues {
            if degraded_ranges
                .iter()
                .any(|range| cue.start_ms < range.end && range.start < cue.end_ms)
            {
                cue.words.clear();
            }
        }
        let (plan, report_segment, degraded_sentences, repaired_timing) =
            match offline_sentence_readiness(&planning)? {
                OfflineSentenceReadiness::Ready(plan) => (plan, true, vec![], false),
                OfflineSentenceReadiness::NeedsAlignment(_) if execution.alignment.is_none() => {
                    // Missing optional CTC cannot veto independently evidenced
                    // Whisper outer ranges. Uncertain internal cuts stay connected.
                    let (plan, degraded) = retained_whisper_plan(&planning)?;
                    (plan, true, degraded, false)
                }
                OfflineSentenceReadiness::NeedsAlignment(need) => {
                    let alignment = execution
                        .alignment
                        .expect("alignment presence matched above");
                    let alignment =
                        crate::cancellation::guard_provider(alignment, self.cancellation_token());
                    self.emit(crate::contract::Event::TaskStageChanged {
                        stage: Stage::Segment,
                        percent: 100,
                    })?;
                    self.emit(crate::contract::Event::TaskStageChanged {
                        stage: Stage::Refill,
                        percent: 0,
                    })?;
                    let bytes = serde_json::to_vec(&crate::text_import::LocalAlignmentRequest {
                        operation: "align_text".into(),
                        audio_path: request.audio_path.clone(),
                        source_hash: request.source_hash.clone(),
                        language: request.language.clone(),
                        sentences: need.sentences.clone(),
                        semantic_window: None,
                    })
                    .map_err(|error| AppError::Invalid(error.to_string()))?;
                    self.check_cancelled()?;
                    let reply: crate::text_import::TextAlignmentResponse =
                        crate::local_provider::execute_local(
                            &*self.stores.checkpoints,
                            &*alignment,
                            &bytes,
                        )
                        .await?;
                    self.check_cancelled()?;
                    let (plan, degraded, repaired) = if matches!(
                        reply.status,
                        crate::text_import::TextAlignmentStatus::Failed
                            | crate::text_import::TextAlignmentStatus::Unsupported
                    ) && reply.subtitle.is_none()
                        && reply.acoustic_boundaries.is_none()
                    {
                        let (plan, degraded) = retained_whisper_plan(&planning)?;
                        (plan, degraded, false)
                    } else {
                        (aligned_sentence_plan(reply, need, request)?, vec![], true)
                    };
                    self.emit(crate::contract::Event::TaskStageChanged {
                        stage: Stage::Refill,
                        percent: 100,
                    })?;
                    (plan, false, degraded, repaired)
                }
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
            SentenceStoragePolicy::PreserveEnglishSentencesV1 {
                report_segment,
                degraded_sentences,
                // Complete independently verified CTC may repair the source
                // cue's internal timing; otherwise retain its coarse marker.
                degraded_ranges: if repaired_timing {
                    vec![]
                } else {
                    degraded_ranges
                },
            },
        )
    }
}

#[cfg(test)]
mod semantic_atom_tests {
    use super::*;
    fn cue(text: &str, start: u64, end: u64, words: Vec<WordSpan>) -> SubtitleCue {
        SubtitleCue {
            id: 0,
            start_ms: start,
            end_ms: end,
            text: text.into(),
            words,
            end_estimated: false,
        }
    }
    fn word(text: &str, start: u64, end: u64) -> WordSpan {
        WordSpan {
            text: text.into(),
            start_ms: start,
            end_ms: end,
            confidence: None,
        }
    }
    #[test]
    fn semantic_atoms_use_real_word_boundary_and_keep_missing_internal_cut_coarse() {
        let text=" as well. Lastly, we'll talk about a few neat features of Astro along the way, like View Transitions,";
        let words = vec![
            word(" as", 60000, 60220),
            word(" well.", 60220, 60560),
            word(" Lastly,", 61030, 61260),
            word(" we'll", 61260, 61420),
            word(" talk", 61420, 61550),
            word(" about", 61550, 61760),
            word(" a", 61760, 61920),
            word(" few", 61920, 62070),
            word(" neat", 62070, 62270),
            word(" features", 62270, 62700),
            word(" of", 62700, 62860),
            word(" Astro", 62860, 63200),
            word(" along", 63200, 63440),
            word(" the", 63440, 63540),
            word(" way,", 63540, 63810),
            word(" like", 63810, 64000),
            word(" View", 64000, 64280),
            word(" Transitions,", 64280, 64960),
        ];
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![
                cue(text, 60000, 64960, words.clone()),
                cue(
                    " just one line of code. Now, if you enjoy what we cover",
                    69920,
                    74640,
                    vec![],
                ),
            ],
        };
        let before = serde_json::to_vec(&raw).unwrap();
        let (atoms, coarse) = english_semantic_atoms(&raw).unwrap();
        assert_eq!(atoms.cues.len(), 3);
        assert_eq!(
            (atoms.cues[0].start_ms, atoms.cues[0].end_ms),
            (60000, 60560)
        );
        assert_eq!(
            (atoms.cues[1].start_ms, atoms.cues[1].end_ms),
            (61030, 64960)
        );
        assert_eq!(atoms.cues[0].text, " as well.");
        assert!(atoms.cues[1].text.starts_with(" Lastly,"));
        assert_eq!(atoms.cues[0].words, words[..2]);
        assert_eq!(atoms.cues[1].words, words[2..]);
        assert_eq!(
            (atoms.cues[2].start_ms, atoms.cues[2].end_ms),
            (69920, 74640)
        );
        assert_eq!(atoms.cues[2].text, raw.cues[1].text);
        assert_eq!(coarse, vec![2]);
        assert_eq!(
            atoms
                .cues
                .iter()
                .map(|c| c.text.as_str())
                .collect::<String>(),
            raw.cues.iter().map(|c| c.text.as_str()).collect::<String>()
        );
        assert_eq!(serde_json::to_vec(&raw).unwrap(), before);
    }
    #[test]
    fn semantic_atoms_keep_long_single_clause_and_abbreviations_without_length_cut() {
        let text = format!(
            "Dr. Smith measured 3.14 units and {}.",
            "kept studying ".repeat(80)
        );
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![cue(&text, 0, 80000, vec![])],
        };
        let (atoms, coarse) = english_semantic_atoms(&raw).unwrap();
        assert_eq!(atoms.cues.len(), 1);
        assert_eq!(atoms.cues[0].text, text);
        assert!(coarse.is_empty());
    }
}
