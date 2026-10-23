//! Model-independent, bounded CTC forced alignment for the installed English alphabet.
//!
//! The caller supplies real log-probabilities, not ASR replacement text. Text is
//! retained verbatim; acoustic greedy words are used only to choose long-audio
//! section boundaries. No IO, model loading, network, or platform scheduling.
//! Constants and confidence/anchor rules follow `ctc_alignment.py`. The Python
//! runtime remains unchanged and is not wired to this module in this batch.
use linewise_core::{timing::WordSpan, Subtitle, SubtitleCue};
use serde::Serialize;
use std::{collections::BTreeMap, fmt};

pub const SAMPLE_RATE: u64 = 16_000;
pub const STRIDE_SAMPLES: u64 = 320;
pub const RECEPTIVE_SAMPLES: u64 = 400;
pub const MAX_SECTION_FRAMES: usize = 60 * 50;
pub const MAX_AUDIO_FRAMES: u64 = 14_400 * 50;
pub const MAX_TRELLIS_CELLS: usize = 10_000_000;
pub const MIN_WORD_CONFIDENCE: f64 = 0.5;
const PREFERRED_SECTION_FRAMES: u64 = 50 * 50;
const MIN_ANCHOR_SECTION_FRAMES: u64 = 10 * 50;
const MIN_ANCHOR_CONFIDENCE: f64 = 0.8;
// Numerical input-format tolerance only; never used to relax word confidence.
const LOG_PROBABILITY_SUM_TOLERANCE: f64 = 0.001;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CtcError {
    InvalidVocabulary,
    EmptySegment,
    CharactersNotInModel,
    InvalidEmissions,
    InvalidSection,
    WindowWorkingSetExceeded,
    NoPath,
    TargetCoverageMismatch,
    EvidenceBelowThreshold,
    ReliableAnchorUnavailable,
    RemainingAudioHasNoTextAnchor,
    EvidenceExceedsAudio,
    UnsupportedLanguage,
    ArithmeticOverflow,
}
impl CtcError {
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidVocabulary => "incompatible_ctc_model_vocabulary",
            Self::EmptySegment => "segment_has_no_alignable_words",
            Self::CharactersNotInModel => "characters_not_in_installed_model",
            Self::InvalidEmissions => "ctc_invalid_log_probabilities",
            Self::InvalidSection => "ctc_invalid_section",
            Self::WindowWorkingSetExceeded => "alignment_window_working_set_exceeds_limit",
            Self::NoPath => "ctc_path_unavailable",
            Self::TargetCoverageMismatch => "ctc_target_coverage_mismatch",
            Self::EvidenceBelowThreshold => "ctc_evidence_below_threshold",
            Self::ReliableAnchorUnavailable => "reliable_long_audio_anchor_unavailable",
            Self::RemainingAudioHasNoTextAnchor => "remaining_audio_has_no_text_anchor",
            Self::EvidenceExceedsAudio => "ctc_evidence_exceeds_audio",
            Self::UnsupportedLanguage => "language_not_installed",
            Self::ArithmeticOverflow => "ctc_frame_arithmetic_overflow",
        }
    }
}
impl fmt::Display for CtcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}
impl std::error::Error for CtcError {}
pub type Result<T> = std::result::Result<T, CtcError>;

/// Numeric/index-only failure evidence. No transcript, audio, path or model bytes.
/// The public error code and acceptance policy remain unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStage {
    AlignSection,
    AssembleSubtitle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidencePredicate {
    NonPositiveInterval,
    NonFiniteConfidence,
    BelowMinimumConfidence,
    AboveMaximumConfidence,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct EvidenceRejection {
    pub stage: EvidenceStage,
    pub predicate: EvidencePredicate,
    pub word_index: usize,
    pub sentence_index: usize,
    pub section_frame_start: u64,
    pub section_frame_end: u64,
    pub start_frame: u64,
    pub end_frame: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    /// Non-finite scores are represented by the explicit predicate plus null.
    pub confidence: Option<f64>,
    pub minimum_confidence: f64,
}

fn rejecting_predicate(start_ms: u64, end_ms: u64, confidence: f64) -> Option<EvidencePredicate> {
    if start_ms >= end_ms {
        Some(EvidencePredicate::NonPositiveInterval)
    } else if !confidence.is_finite() {
        Some(EvidencePredicate::NonFiniteConfidence)
    } else if confidence < MIN_WORD_CONFIDENCE {
        Some(EvidencePredicate::BelowMinimumConfidence)
    } else if confidence > 1.0 {
        Some(EvidencePredicate::AboveMaximumConfidence)
    } else {
        None
    }
}

/// Explicit label order is part of the model identity. Index zero is blank;
/// all other labels are the 26 uppercase ASCII letters, apostrophe and `|`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Vocabulary {
    labels: Vec<char>,
    dictionary: BTreeMap<char, usize>,
}
impl Vocabulary {
    pub fn english(labels: &[&str]) -> Result<Self> {
        if labels.len() != 29 || labels[0].is_empty() {
            return Err(CtcError::InvalidVocabulary);
        }
        let mut dictionary = BTreeMap::new();
        let mut characters = vec!['\0'];
        for (index, label) in labels.iter().enumerate().skip(1) {
            let mut chars = label.chars();
            let ch = chars.next().ok_or(CtcError::InvalidVocabulary)?;
            if chars.next().is_some()
                || !(ch.is_ascii_uppercase() || ch == '\'' || ch == '|')
                || dictionary.insert(ch, index).is_some()
            {
                return Err(CtcError::InvalidVocabulary);
            }
            characters.push(ch);
        }
        if !('A'..='Z').all(|ch| dictionary.contains_key(&ch))
            || !dictionary.contains_key(&'\'')
            || !dictionary.contains_key(&'|')
            || labels.iter().skip(1).any(|label| *label == labels[0])
        {
            return Err(CtcError::InvalidVocabulary);
        }
        Ok(Self {
            labels: characters,
            dictionary,
        })
    }
    pub fn len(&self) -> usize {
        self.labels.len()
    }
    pub fn is_empty(&self) -> bool {
        self.labels.is_empty()
    }
    pub fn token(&self, ch: char) -> Option<usize> {
        self.dictionary.get(&ch).copied()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OriginalWord {
    pub sentence_index: usize,
    pub original: String,
    pub normalized: String,
}
#[derive(Clone, Debug)]
pub struct TextPlan {
    sentences: Vec<String>,
    words: Vec<OriginalWord>,
    vocabulary: Vocabulary,
}
fn word_character(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}
impl TextPlan {
    pub fn english<S: AsRef<str>>(sentences: &[S], vocabulary: &Vocabulary) -> Result<Self> {
        if sentences.is_empty() {
            return Err(CtcError::EmptySegment);
        }
        let mut words = Vec::new();
        for (sentence_index, sentence) in sentences.iter().enumerate() {
            let sentence = sentence.as_ref();
            let before = words.len();
            let mut iter = sentence.char_indices().peekable();
            while let Some((start, ch)) = iter.next() {
                if !word_character(ch) {
                    continue;
                }
                let mut end = start + ch.len_utf8();
                while let Some(&(index, next)) = iter.peek() {
                    if word_character(next) {
                        iter.next();
                        end = index + next.len_utf8();
                    } else if next == '\'' || next == '’' {
                        let mut lookahead = iter.clone();
                        lookahead.next();
                        if !lookahead.peek().is_some_and(|(_, c)| word_character(*c)) {
                            break;
                        }
                        iter.next();
                        end = index + next.len_utf8();
                    } else {
                        break;
                    }
                }
                let original = &sentence[start..end];
                let normalized = original.replace('’', "'").to_uppercase();
                if normalized
                    .chars()
                    .any(|c| vocabulary.token(c).is_none() || c == '|')
                {
                    return Err(CtcError::CharactersNotInModel);
                }
                words.push(OriginalWord {
                    sentence_index,
                    original: original.into(),
                    normalized,
                });
            }
            if words.len() == before {
                return Err(CtcError::EmptySegment);
            }
        }
        Ok(Self {
            sentences: sentences.iter().map(|s| s.as_ref().to_owned()).collect(),
            words,
            vocabulary: vocabulary.clone(),
        })
    }
    pub fn words(&self) -> &[OriginalWord] {
        &self.words
    }
    pub fn sentences(&self) -> &[String] {
        &self.sentences
    }
}

/// A borrowed, normalized log-probability lattice of at most one 60s section.
/// Zero-probability classes may be -infinity. NaN/+infinity/positive log values,
/// an all-impossible row, or non-normalized probabilities are rejected.
#[derive(Debug)]
pub struct Emissions<'a> {
    values: &'a [f32],
    vocabulary: &'a Vocabulary,
    start_frame: u64,
    frames: usize,
}
impl<'a> Emissions<'a> {
    pub fn new(values: &'a [f32], vocabulary: &'a Vocabulary, start_frame: u64) -> Result<Self> {
        let width = vocabulary.len();
        if values.is_empty() || !values.len().is_multiple_of(width) {
            return Err(CtcError::InvalidEmissions);
        }
        let frames = values.len() / width;
        if frames > MAX_SECTION_FRAMES {
            return Err(CtcError::WindowWorkingSetExceeded);
        }
        if start_frame
            .checked_add(frames as u64)
            .ok_or(CtcError::ArithmeticOverflow)?
            > MAX_AUDIO_FRAMES
        {
            return Err(CtcError::EvidenceExceedsAudio);
        }
        for row in values.chunks_exact(width) {
            if row
                .iter()
                .any(|x| x.is_nan() || *x == f32::INFINITY || *x > 0.0)
            {
                return Err(CtcError::InvalidEmissions);
            }
            let sum: f64 = row.iter().map(|x| f64::from(*x).exp()).sum();
            if (sum - 1.0).abs() > LOG_PROBABILITY_SUM_TOLERANCE {
                return Err(CtcError::InvalidEmissions);
            }
        }
        Ok(Self {
            values,
            vocabulary,
            start_frame,
            frames,
        })
    }
    pub fn frames(&self) -> usize {
        self.frames
    }
    pub fn start_frame(&self) -> u64 {
        self.start_frame
    }
    fn score(&self, frame: usize, token: usize) -> f64 {
        f64::from(self.values[frame * self.vocabulary.len() + token])
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AcousticWord {
    pub normalized: String,
    pub start_frame: u64,
    pub end_frame: u64,
    pub confidence: f64,
}
/// Streaming greedy evidence. These words never become output subtitle text.
/// Carry token state across caller-provided bounded emission windows.
pub struct GreedyWords<'a> {
    vocabulary: &'a Vocabulary,
    next_frame: u64,
    previous: usize,
    letters: String,
    start: u64,
    end: u64,
    probability_sum: f64,
    probability_frames: usize,
    words: Vec<AcousticWord>,
}
impl<'a> GreedyWords<'a> {
    pub fn new(vocabulary: &'a Vocabulary) -> Self {
        Self {
            vocabulary,
            next_frame: 0,
            previous: 0,
            letters: String::new(),
            start: 0,
            end: 0,
            probability_sum: 0.0,
            probability_frames: 0,
            words: Vec::new(),
        }
    }
    fn finish_word(&mut self) {
        if self.letters.is_empty() {
            return;
        }
        self.words.push(AcousticWord {
            normalized: std::mem::take(&mut self.letters),
            start_frame: self.start,
            end_frame: self.end,
            confidence: self.probability_sum / self.probability_frames as f64,
        });
        self.probability_sum = 0.0;
        self.probability_frames = 0;
    }
    pub fn push(&mut self, emissions: &Emissions<'_>) -> Result<()> {
        if emissions.vocabulary != self.vocabulary || emissions.start_frame != self.next_frame {
            return Err(CtcError::InvalidSection);
        }
        for local in 0..emissions.frames {
            // Match argmax's first-index tie convention.
            let token = (1..self.vocabulary.len()).fold(0, |best, index| {
                if emissions.score(local, index) > emissions.score(local, best) {
                    index
                } else {
                    best
                }
            });
            let frame = self.next_frame;
            let label = self.vocabulary.labels[token];
            if token != 0 && label == '|' {
                self.finish_word();
            } else if token != 0 {
                if self.letters.is_empty() {
                    self.start = frame;
                }
                if token != self.previous {
                    self.letters.push(label);
                }
                self.probability_sum += f64::from((emissions.score(local, token) as f32).exp());
                self.probability_frames += 1;
                self.end = frame + 1;
            }
            self.previous = token;
            self.next_frame += 1;
        }
        Ok(())
    }
    pub fn finish(mut self) -> Vec<AcousticWord> {
        self.finish_word();
        self.words
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Section {
    pub word_start: usize,
    pub word_end: usize,
    pub frame_start: u64,
    pub frame_end: u64,
}
/// Same ordered-character anchor policy as Python partition(): >=4 acoustic
/// words / >=16 characters, minimum confidence .8, bounded original-text search,
/// and bounded unexplained character delta. Boundaries are actual acoustic frames.
pub fn plan_sections(
    plan: &TextPlan,
    recognized: &[AcousticWord],
    frame_count: u64,
) -> Result<Vec<Section>> {
    if frame_count == 0 || frame_count > MAX_AUDIO_FRAMES {
        return Err(CtcError::EvidenceExceedsAudio);
    }
    let original = plan
        .words
        .iter()
        .map(|w| w.normalized.as_str())
        .collect::<String>();
    let mut starts = Vec::with_capacity(plan.words.len());
    let mut ends = BTreeMap::new();
    let mut length = 0;
    for (index, word) in plan.words.iter().enumerate() {
        starts.push(length);
        length += word.normalized.len();
        ends.insert(length, index + 1);
    }
    let mut previous_end = 0;
    for word in recognized {
        if word.normalized.is_empty()
            || !word
                .normalized
                .chars()
                .all(|ch| ch.is_ascii_uppercase() || ch == '\'')
            || !word.confidence.is_finite()
            || !(0.0..=1.0).contains(&word.confidence)
            || word.start_frame < previous_end
            || word.start_frame >= word.end_frame
            || word.end_frame > frame_count
        {
            return Err(CtcError::InvalidEmissions);
        }
        previous_end = word.end_frame;
    }
    let (mut target_end, mut acoustic_end, mut acoustic_length) = (0usize, 0usize, 0usize);
    let mut anchors = Vec::new();
    for (index, word) in recognized.iter().enumerate() {
        acoustic_length += word.normalized.len();
        let nearby = &recognized[index.saturating_sub(5)..=index];
        if nearby.len() < 4 || nearby.iter().any(|w| w.confidence < MIN_ANCHOR_CONFIDENCE) {
            continue;
        }
        let context = nearby
            .iter()
            .map(|w| w.normalized.as_str())
            .collect::<String>();
        if context.len() < 16 {
            continue;
        }
        let mut search = target_end.saturating_sub(context.len() - 1);
        let limit = original
            .len()
            .min(target_end.saturating_add(512).saturating_add(context.len()));
        while search < limit {
            let Some(relative) = original[search..limit].find(&context) else {
                break;
            };
            let found = search + relative;
            let candidate = found + context.len();
            if let Some(&word_end) = ends.get(&candidate) {
                let first_word = starts.partition_point(|s| *s < found);
                if word_end.saturating_sub(first_word) >= 4 {
                    // A new anchor must advance both ordered streams. Avoid a
                    // repeated opening being assigned to a later occurrence.
                    if candidate >= target_end {
                        let target_delta = candidate - target_end;
                        let acoustic_delta = acoustic_length - acoustic_end;
                        if target_delta.abs_diff(acoustic_delta) as f64
                            <= 32.0 + acoustic_delta as f64 * 0.2
                        {
                            anchors.push((word_end, word.end_frame));
                            target_end = candidate;
                            acoustic_end = acoustic_length;
                        }
                    }
                    break;
                }
            }
            search = found + 1;
        }
    }
    let (mut word_start, mut frame_start) = (0, 0);
    let mut sections = Vec::new();
    while frame_count - frame_start > MAX_SECTION_FRAMES as u64 {
        let next = anchors.iter().rev().find(|(word, frame)| {
            *word > word_start
                && *word < plan.words.len()
                && *frame >= frame_start + MIN_ANCHOR_SECTION_FRAMES
                && *frame <= frame_start + PREFERRED_SECTION_FRAMES
        });
        let &(word_end, frame_end) = next.ok_or(CtcError::ReliableAnchorUnavailable)?;
        sections.push(Section {
            word_start,
            word_end,
            frame_start,
            frame_end,
        });
        word_start = word_end;
        frame_start = frame_end;
    }
    if word_start >= plan.words.len() {
        return Err(CtcError::RemainingAudioHasNoTextAnchor);
    }
    sections.push(Section {
        word_start,
        word_end: plan.words.len(),
        frame_start,
        frame_end: frame_count,
    });
    Ok(sections)
}

#[derive(Clone, Debug, PartialEq)]
pub struct WordEvidence {
    pub word_index: usize,
    pub sentence_index: usize,
    pub original: String,
    pub start_frame: u64,
    pub end_frame: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub confidence: f64,
}
#[derive(Clone, Debug)]
pub struct SectionEvidence {
    pub section: Section,
    pub words: Vec<WordEvidence>,
    /// Sum of selected frame log-probabilities, including blanks/separators.
    pub path_log_probability: f64,
}
/// Complete structurally valid alignment evidence for explicit review only.
/// Low-confidence words remain rejected by the normal alignment/subtitle APIs;
/// this report does not accept them for playback, editing, or publication.
#[derive(Clone, Debug)]
pub struct SectionEvaluation {
    pub evidence: SectionEvidence,
    pub rejections: Vec<EvidenceRejection>,
}
/// Exact rational half-to-even rounding matching Python round. The LS960 frame
/// cell boundary is (receptive/2 + stride*frame - stride/2), not uniform text time.
pub(crate) fn boundary_ms(frame: u64) -> Result<u64> {
    let numerator = u128::from(frame)
        .checked_mul(u128::from(STRIDE_SAMPLES))
        .and_then(|v| v.checked_add(u128::from((RECEPTIVE_SAMPLES - STRIDE_SAMPLES) / 2)))
        .and_then(|v| v.checked_mul(1000))
        .ok_or(CtcError::ArithmeticOverflow)?;
    let denominator = u128::from(SAMPLE_RATE);
    let (whole, remainder) = (numerator / denominator, numerator % denominator);
    let rounded = whole
        + u128::from(
            remainder * 2 > denominator || (remainder * 2 == denominator && whole % 2 == 1),
        );
    u64::try_from(rounded).map_err(|_| CtcError::ArithmeticOverflow)
}
/// Strict CTC maximum-probability path through every requested character. A
/// repeated character requires a separating blank. Stores two score rows and
/// one byte per traceback cell (not a full f64 trellis); no unbounded allocation.
/// Ties choose stay, advance, then skip; final target wins a final-blank tie.
pub fn align_section(
    plan: &TextPlan,
    section: Section,
    emissions: &Emissions<'_>,
) -> Result<SectionEvidence> {
    align_section_observed(plan, section, emissions, &mut |_| {})
}

/// Same alignment and error contract, with the exact evidence rejection exposed.
pub fn align_section_observed(
    plan: &TextPlan,
    section: Section,
    emissions: &Emissions<'_>,
    observe: &mut dyn FnMut(EvidenceRejection),
) -> Result<SectionEvidence> {
    align_section_with_evaluation(plan, section, emissions, false, observe)
}

/// Reuse the exact strict DP and traceback, retaining every structurally valid
/// word and all below-minimum rejections for review. Any other failure returns
/// an error without a partial report. No subtitle or acceptance decision is made.
pub fn evaluate_section(
    plan: &TextPlan,
    section: Section,
    emissions: &Emissions<'_>,
) -> Result<SectionEvaluation> {
    let mut rejections = Vec::new();
    let evidence =
        align_section_with_evaluation(plan, section, emissions, true, &mut |rejection| {
            rejections.push(rejection);
        })?;
    Ok(SectionEvaluation {
        evidence,
        rejections,
    })
}

fn align_section_with_evaluation(
    plan: &TextPlan,
    section: Section,
    emissions: &Emissions<'_>,
    evaluate_low_confidence: bool,
    observe: &mut dyn FnMut(EvidenceRejection),
) -> Result<SectionEvidence> {
    if plan.vocabulary != *emissions.vocabulary
        || section.word_start >= section.word_end
        || section.word_end > plan.words.len()
        || section.frame_start != emissions.start_frame
        || section.frame_end != emissions.start_frame + emissions.frames as u64
    {
        return Err(CtcError::InvalidSection);
    }
    let words = &plan.words[section.word_start..section.word_end];
    let token_count = words.iter().try_fold(words.len() - 1, |count, word| {
        count
            .checked_add(word.normalized.len())
            .ok_or(CtcError::ArithmeticOverflow)
    })?;
    if emissions
        .frames
        .checked_mul(token_count)
        .ok_or(CtcError::WindowWorkingSetExceeded)?
        > MAX_TRELLIS_CELLS
    {
        return Err(CtcError::WindowWorkingSetExceeded);
    }
    if token_count > emissions.frames {
        return Err(CtcError::NoPath);
    }
    let mut target = Vec::with_capacity(token_count);
    for word in words {
        if !target.is_empty() {
            target.push(plan.vocabulary.token('|').unwrap());
        }
        target.extend(
            word.normalized
                .chars()
                .map(|ch| plan.vocabulary.token(ch).unwrap()),
        );
    }
    let repeats = target.windows(2).filter(|pair| pair[0] == pair[1]).count();
    if target.len() + repeats > emissions.frames {
        return Err(CtcError::NoPath);
    }
    let states = target.len() * 2 + 1;
    let label = |state: usize| {
        if state.is_multiple_of(2) {
            0
        } else {
            target[state / 2]
        }
    };
    let mut previous = vec![f64::NEG_INFINITY; states];
    let mut current = previous.clone();
    previous[0] = emissions.score(0, 0);
    previous[1] = emissions.score(0, target[0]);
    let mut trace = Vec::new();
    trace
        .try_reserve_exact(emissions.frames * states)
        .map_err(|_| CtcError::WindowWorkingSetExceeded)?;
    trace.resize(emissions.frames * states, u8::MAX);
    for frame in 1..emissions.frames {
        current.fill(f64::NEG_INFINITY);
        for state in 0..states {
            let mut best = previous[state];
            let mut delta = 0;
            if state > 0 && previous[state - 1] > best {
                best = previous[state - 1];
                delta = 1;
            }
            if state > 1
                && label(state) != 0
                && label(state) != label(state - 2)
                && previous[state - 2] > best
            {
                best = previous[state - 2];
                delta = 2;
            }
            current[state] = best + emissions.score(frame, label(state));
            if current[state].is_finite() {
                trace[frame * states + state] = delta;
            }
        }
        std::mem::swap(&mut previous, &mut current);
    }
    let mut state = states - 2;
    if previous[states - 1] > previous[state] {
        state = states - 1;
    }
    let path_log_probability = previous[state];
    if !path_log_probability.is_finite() {
        return Err(CtcError::NoPath);
    }
    let mut path = vec![0; emissions.frames];
    for frame in (0..emissions.frames).rev() {
        path[frame] = state;
        if frame > 0 {
            let delta = trace[frame * states + state];
            if delta == u8::MAX {
                return Err(CtcError::TargetCoverageMismatch);
            }
            state = state
                .checked_sub(usize::from(delta))
                .ok_or(CtcError::TargetCoverageMismatch)?;
        }
    }
    let mut spans = vec![None; target.len()];
    for (frame, state) in path.into_iter().enumerate() {
        if state % 2 == 0 {
            continue;
        }
        let token_index = state / 2;
        let probability = (emissions.score(frame, target[token_index]) as f32).exp();
        let span = spans[token_index].get_or_insert((frame, frame + 1, 0.0f32, 0usize));
        span.1 = frame + 1;
        span.2 += probability;
        span.3 += 1;
    }
    if spans.iter().any(Option::is_none) {
        return Err(CtcError::TargetCoverageMismatch);
    }
    let mut evidence = Vec::with_capacity(words.len());
    let mut token_offset = 0;
    for (index, word) in words.iter().enumerate() {
        if index != 0 {
            token_offset += 1;
        }
        let chars = &spans[token_offset..token_offset + word.normalized.len()];
        token_offset += word.normalized.len();
        let first = chars[0].unwrap().0 as u64 + section.frame_start;
        let last = chars[chars.len() - 1].unwrap().1 as u64 + section.frame_start;
        // TorchAudio merge_tokens averages each character's selected-frame
        // probabilities as float32, then Python duration-weights those means.
        let (sum, count) = chars.iter().flatten().fold((0.0, 0usize), |(s, n), span| {
            let mean = span.2 / span.3 as f32;
            (s + f64::from(mean) * span.3 as f64, n + span.3)
        });
        let confidence = sum / count as f64;
        let (start_ms, end_ms) = (boundary_ms(first)?, boundary_ms(last)?);
        if let Some(predicate) = rejecting_predicate(start_ms, end_ms, confidence) {
            observe(EvidenceRejection {
                stage: EvidenceStage::AlignSection,
                predicate,
                word_index: section.word_start + index,
                sentence_index: word.sentence_index,
                section_frame_start: section.frame_start,
                section_frame_end: section.frame_end,
                start_frame: first,
                end_frame: last,
                start_ms,
                end_ms,
                confidence: confidence.is_finite().then_some(confidence),
                minimum_confidence: MIN_WORD_CONFIDENCE,
            });
            if !evaluate_low_confidence
                || predicate != EvidencePredicate::BelowMinimumConfidence
                || !confidence.is_finite()
                || !(0.0..=1.0).contains(&confidence)
            {
                return Err(CtcError::EvidenceBelowThreshold);
            }
        }
        evidence.push(WordEvidence {
            word_index: section.word_start + index,
            sentence_index: word.sentence_index,
            original: word.original.clone(),
            start_frame: first,
            end_frame: last,
            start_ms,
            end_ms,
            confidence,
        });
    }
    Ok(SectionEvidence {
        section,
        words: evidence,
        path_log_probability,
    })
}

/// Join section evidence in exact original order. Original punctuation, spacing
/// and sentence boundaries are copied from TextPlan, never acoustic greedy text.
pub fn assemble_subtitle(
    plan: &TextPlan,
    sections: &[SectionEvidence],
    language: &str,
    audio_duration_ms: u64,
) -> Result<Subtitle> {
    assemble_subtitle_observed(plan, sections, language, audio_duration_ms, &mut |_| {})
}

/// Original assembly semantics; observes only the first rejected word.
pub fn assemble_subtitle_observed(
    plan: &TextPlan,
    sections: &[SectionEvidence],
    language: &str,
    audio_duration_ms: u64,
    observe: &mut dyn FnMut(EvidenceRejection),
) -> Result<Subtitle> {
    if !language
        .split('-')
        .next()
        .is_some_and(|tag| tag.eq_ignore_ascii_case("en"))
    {
        return Err(CtcError::UnsupportedLanguage);
    }
    let mut cues: Vec<SubtitleCue> = Vec::with_capacity(plan.sentences.len());
    let (mut next_word, mut next_frame, mut previous_end) = (0usize, 0u64, 0u64);
    for section in sections {
        if section.section.word_start != next_word
            || section.section.frame_start != next_frame
            || section.section.word_end <= next_word
            || section.words.len() != section.section.word_end - next_word
            || section.section.frame_end <= next_frame
        {
            return Err(CtcError::TargetCoverageMismatch);
        }
        for word in &section.words {
            let original = plan
                .words
                .get(next_word)
                .ok_or(CtcError::TargetCoverageMismatch)?;
            if word.word_index != next_word
                || word.sentence_index != original.sentence_index
                || word.original != original.original
                || word.start_frame < section.section.frame_start
                || word.end_frame > section.section.frame_end
                || word.start_frame >= word.end_frame
                || word.start_ms != boundary_ms(word.start_frame)?
                || word.end_ms != boundary_ms(word.end_frame)?
                || word.start_ms < previous_end
            {
                return Err(CtcError::TargetCoverageMismatch);
            }
            if word.end_ms > audio_duration_ms {
                return Err(CtcError::EvidenceExceedsAudio);
            }
            if let Some(predicate) =
                rejecting_predicate(word.start_ms, word.end_ms, word.confidence)
            {
                observe(EvidenceRejection {
                    stage: EvidenceStage::AssembleSubtitle,
                    predicate,
                    word_index: word.word_index,
                    sentence_index: word.sentence_index,
                    section_frame_start: section.section.frame_start,
                    section_frame_end: section.section.frame_end,
                    start_frame: word.start_frame,
                    end_frame: word.end_frame,
                    start_ms: word.start_ms,
                    end_ms: word.end_ms,
                    confidence: word.confidence.is_finite().then_some(word.confidence),
                    minimum_confidence: MIN_WORD_CONFIDENCE,
                });
                return Err(CtcError::EvidenceBelowThreshold);
            }
            if cues.len() == original.sentence_index {
                cues.push(SubtitleCue {
                    id: original.sentence_index as u64,
                    start_ms: word.start_ms,
                    end_ms: word.end_ms,
                    end_estimated: false,
                    text: plan.sentences[original.sentence_index].clone(),
                    words: Vec::new(),
                });
            }
            let cue = cues
                .get_mut(original.sentence_index)
                .ok_or(CtcError::TargetCoverageMismatch)?;
            cue.end_ms = word.end_ms;
            cue.words.push(WordSpan {
                start_ms: word.start_ms,
                end_ms: word.end_ms,
                text: word.original.clone(),
                confidence: Some(word.confidence as f32),
            });
            previous_end = word.end_ms;
            next_word += 1;
        }
        next_frame = section.section.frame_end;
    }
    if next_word != plan.words.len() || cues.len() != plan.sentences.len() {
        return Err(CtcError::TargetCoverageMismatch);
    }
    let subtitle = Subtitle {
        lang: language.into(),
        cues,
    };
    linewise_core::validate::validate_subtitle(&subtitle)
        .map_err(|_| CtcError::TargetCoverageMismatch)?;
    Ok(subtitle)
}
