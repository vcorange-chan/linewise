//! Complete CTC word evidence for explicit review, never an accepted subtitle.
//! Reading and validating a saved report needs no ORT feature, model, IO or queue.
use crate::ctc;
use linewise_core::sentence_timing_review::{ReviewSentence, ReviewWord};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;

pub const COMPLETE_EVIDENCE_RECIPE_V1: &str = "linewise-ctc-onnx-complete-evidence-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvaluationError {
    UnsupportedVersion,
    InvalidBinding,
    TargetCoverageMismatch,
    InvalidEvidence,
    RejectionMismatch,
    InvalidAcousticEvidence,
}
impl EvaluationError {
    pub fn code(self) -> &'static str {
        match self {
            Self::UnsupportedVersion => "ctc_evaluation_unsupported_version",
            Self::InvalidBinding => "ctc_evaluation_invalid_binding",
            Self::TargetCoverageMismatch => "ctc_evaluation_target_coverage_mismatch",
            Self::InvalidEvidence => "ctc_evaluation_invalid_evidence",
            Self::RejectionMismatch => "ctc_evaluation_rejection_mismatch",
            Self::InvalidAcousticEvidence => "ctc_evaluation_invalid_acoustic_evidence",
        }
    }
}
impl fmt::Display for EvaluationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}
impl std::error::Error for EvaluationError {}
type Result<T> = std::result::Result<T, EvaluationError>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvaluationPcmBinding {
    /// Hash and size of the actual source WAV container, not the resampled buffer.
    pub sha256: String,
    pub bytes: u64,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub frames: u64,
    pub output_samples_16k: u64,
    pub emission_frames: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvaluationBinding {
    pub language: String,
    pub pcm: EvaluationPcmBinding,
    pub sentences: Vec<String>,
    /// SHA256 of serde_json::to_vec(&sentences), retaining boundaries and spelling.
    pub sentences_sha256: String,
    pub model_sha256: String,
    pub model_recipe_sha256: String,
    pub runtime_sha256: String,
    pub alignment_identity: String,
    pub decoder_identity: String,
    pub resampler_recipe: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvaluationSection {
    pub word_start: usize,
    pub word_end: usize,
    pub frame_start: u64,
    pub frame_end: u64,
    pub path_log_probability: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvaluationWord {
    pub word_index: usize,
    pub sentence_index: usize,
    pub original: String,
    pub normalized: String,
    pub start_frame: u64,
    pub end_frame: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub confidence: f64,
}
/// Transport form of the existing rejection, readable without the ORT feature.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvaluationRejection {
    pub stage: String,
    pub predicate: String,
    pub word_index: usize,
    pub sentence_index: usize,
    pub section_frame_start: u64,
    pub section_frame_end: u64,
    pub start_frame: u64,
    pub end_frame: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub confidence: Option<f64>,
    pub minimum_confidence: f64,
}
impl From<ctc::EvidenceRejection> for EvaluationRejection {
    fn from(value: ctc::EvidenceRejection) -> Self {
        Self {
            stage: match value.stage {
                ctc::EvidenceStage::AlignSection => "align_section",
                ctc::EvidenceStage::AssembleSubtitle => "assemble_subtitle",
            }
            .into(),
            predicate: match value.predicate {
                ctc::EvidencePredicate::NonPositiveInterval => "non_positive_interval",
                ctc::EvidencePredicate::NonFiniteConfidence => "non_finite_confidence",
                ctc::EvidencePredicate::BelowMinimumConfidence => "below_minimum_confidence",
                ctc::EvidencePredicate::AboveMaximumConfidence => "above_maximum_confidence",
            }
            .into(),
            word_index: value.word_index,
            sentence_index: value.sentence_index,
            section_frame_start: value.section_frame_start,
            section_frame_end: value.section_frame_end,
            start_frame: value.start_frame,
            end_frame: value.end_frame,
            start_ms: value.start_ms,
            end_ms: value.end_ms,
            confidence: value.confidence,
            minimum_confidence: value.minimum_confidence,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompleteAlignmentEvaluation {
    pub schema_version: u32,
    pub recipe: String,
    pub historical_min_word_confidence: f64,
    pub binding: EvaluationBinding,
    pub sections: Vec<EvaluationSection>,
    pub words: Vec<EvaluationWord>,
    pub rejections: Vec<EvaluationRejection>,
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn valid_hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}
fn text_plan(sentences: &[String]) -> Result<ctc::TextPlan> {
    let vocabulary = ctc::Vocabulary::english(&[
        "-", "|", "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P",
        "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z", "'",
    ])
    .map_err(|_| EvaluationError::InvalidBinding)?;
    ctc::TextPlan::english(sentences, &vocabulary).map_err(|_| EvaluationError::InvalidBinding)
}
/// Exact original PCM duration for explicit sentence-evidence consumers.
/// Retains the evidence lattice's ties-to-even conversion; legacy WAVE display
/// duration continues to use its original floor conversion.
pub fn duration_ms(frames: u64, rate: u32) -> u64 {
    let value = frames * 1000;
    let rate = u64::from(rate);
    let (whole, remainder) = (value / rate, value % rate);
    whole + u64::from(remainder * 2 > rate || (remainder * 2 == rate && whole % 2 == 1))
}
/// Validated exact mapping, reusable by explicit read-only timing strategies.
#[derive(Clone, Debug, PartialEq)]
pub struct SentenceTimingInputs {
    pub sentences: Vec<ReviewSentence>,
    pub words: Vec<ReviewWord>,
    pub duration_ms: u64,
}

impl EvaluationPcmBinding {
    pub fn validate(&self) -> Result<()> {
        if !(8_000..=192_000).contains(&self.sample_rate_hz)
            || !(1..=2).contains(&self.channels)
            || self.frames == 0
            || self.frames > u64::from(self.sample_rate_hz) * 14_400
            || self.bytes < self.frames * u64::from(self.channels) * 2 + 44
            || self.output_samples_16k
                != (self.frames * ctc::SAMPLE_RATE).div_ceil(u64::from(self.sample_rate_hz))
            || self.output_samples_16k < ctc::RECEPTIVE_SAMPLES
            || self.emission_frames
                != (self.output_samples_16k - ctc::RECEPTIVE_SAMPLES) / ctc::STRIDE_SAMPLES + 1
            || !valid_hash(&self.sha256)
        {
            return Err(EvaluationError::InvalidBinding);
        }
        Ok(())
    }
}

/// Explicit projection only. It never rewrites a saved report or upgrades words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SentenceTimingMode {
    LegacyEnglishPunctuation,
    SuppliedSemanticUnitsV5,
}

impl CompleteAlignmentEvaluation {
    /// The one exact original-text/lexical mapping shared by V1 review and V2
    /// acoustic planning. Low words are retained, never repaired or verified.
    pub fn sentence_timing_inputs(&self) -> Result<SentenceTimingInputs> {
        self.sentence_timing_inputs_with_mode(SentenceTimingMode::LegacyEnglishPunctuation)
    }

    pub fn sentence_timing_inputs_with_mode(
        &self,
        mode: SentenceTimingMode,
    ) -> Result<SentenceTimingInputs> {
        use linewise_core::offline_sentences::{english_sentence_spans, OfflineSentenceSpan};
        self.validate()?;
        let mut source_ranges = Vec::new();
        let mut texts = Vec::new();
        for (source_index, source) in self.binding.sentences.iter().enumerate() {
            let mut spans = english_sentence_spans(source);
            if mode == SentenceTimingMode::SuppliedSemanticUnitsV5 {
                // Keep the caller's semantic unit intact, including internal
                // punctuation. The ending remains original punctuation evidence.
                let ending = spans
                    .last()
                    .ok_or(EvaluationError::TargetCoverageMismatch)?
                    .ending;
                spans = vec![OfflineSentenceSpan {
                    start: 0,
                    end: source.len(),
                    ending,
                }];
            }
            for span in spans {
                texts.push(source[span.start..span.end].to_owned());
                source_ranges.push((source_index, span));
            }
        }
        let plan = text_plan(&texts)?;
        if plan.words().len() != self.words.len()
            || plan.words().iter().zip(&self.words).any(|(target, word)| {
                target.original != word.original || target.normalized != word.normalized
            })
        {
            return Err(EvaluationError::TargetCoverageMismatch);
        }
        let mut cursor = 0;
        let mut inputs = Vec::with_capacity(texts.len());
        for (index, (source_sentence_index, span)) in source_ranges.into_iter().enumerate() {
            let start = cursor;
            while plan
                .words()
                .get(cursor)
                .is_some_and(|word| word.sentence_index == index)
            {
                cursor += 1;
            }
            inputs.push(ReviewSentence {
                source_sentence_index,
                source_start: span.start,
                source_end: span.end,
                text: texts[index].clone(),
                ending: span.ending,
                word_start: start,
                word_end: cursor,
            });
        }
        if cursor != self.words.len() {
            return Err(EvaluationError::TargetCoverageMismatch);
        }
        let words = self
            .words
            .iter()
            .map(|word| ReviewWord {
                word_index: word.word_index,
                start_ms: word.start_ms,
                end_ms: word.end_ms,
                confidence: word.confidence,
            })
            .collect();
        Ok(SentenceTimingInputs {
            sentences: inputs,
            words,
            duration_ms: duration_ms(self.binding.pcm.frames, self.binding.pcm.sample_rate_hz),
        })
    }

    /// Read-only original-text projection for explicit sentence audition.
    /// Validating a candidate never accepts its timing or upgrades word evidence.
    pub fn sentence_review(
        &self,
    ) -> Result<linewise_core::sentence_timing_review::SentenceTimingReview> {
        let inputs = self.sentence_timing_inputs()?;
        let review = linewise_core::sentence_timing_review::evaluate(
            &inputs.sentences,
            &inputs.words,
            inputs.duration_ms,
        )
        .map_err(|_| EvaluationError::InvalidEvidence)?;
        if review.historical_min_word_confidence != self.historical_min_word_confidence {
            return Err(EvaluationError::UnsupportedVersion);
        }
        Ok(review)
    }

    /// Plan only, independently of strict subtitle acceptance. All original CTC
    /// words remain unchanged. No human confirmation or course is created.
    /// Coarse evidence must already be verified by the trusted durable adapter.
    pub fn sentence_boundaries_v2(
        &self,
        observation: &crate::vad_observation::SileroObservation,
        coarse: &[linewise_core::sentence_boundary_v2::ReliableCoarseRange],
        policy: linewise_core::sentence_boundary_v2::SentenceBoundaryPolicyV2,
    ) -> Result<linewise_core::sentence_boundary_v2::SentenceBoundaryPlanV2> {
        let inputs = self.sentence_timing_inputs()?;
        let frames = observation
            .frames_v2(&self.binding.pcm)
            .map_err(|_| EvaluationError::InvalidAcousticEvidence)?;
        linewise_core::sentence_boundary_v2::plan(
            &inputs.sentences,
            &inputs.words,
            &frames,
            coarse,
            inputs.duration_ms,
            policy,
        )
        .map_err(|_| EvaluationError::InvalidAcousticEvidence)
    }

    /// Structural and internal-binding validation only. The durable owner must
    /// additionally match the hashes/identity against its own original request.
    /// A valid report can contain words below 0.5; it makes no acceptance claim.
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != 1 || self.recipe != COMPLETE_EVIDENCE_RECIPE_V1 {
            return Err(EvaluationError::UnsupportedVersion);
        }
        let binding = &self.binding;
        let pcm = &binding.pcm;
        if self.historical_min_word_confidence != ctc::MIN_WORD_CONFIDENCE
            || !binding
                .language
                .split('-')
                .next()
                .is_some_and(|tag| tag.eq_ignore_ascii_case("en"))
            || pcm.validate().is_err()
            || ![
                pcm.sha256.as_str(),
                binding.sentences_sha256.as_str(),
                binding.model_sha256.as_str(),
                binding.model_recipe_sha256.as_str(),
                binding.runtime_sha256.as_str(),
                binding.alignment_identity.as_str(),
            ]
            .iter()
            .all(|hash| valid_hash(hash))
            || binding
                .decoder_identity
                .strip_prefix("linewise-ctc-viterbi-f64-stay-advance-skip-v1:")
                .is_none_or(|hash| !valid_hash(hash))
            || binding.resampler_recipe != crate::ctc_pcm::RESAMPLER_RECIPE_ID
            || digest(
                &serde_json::to_vec(&binding.sentences)
                    .map_err(|_| EvaluationError::InvalidBinding)?,
            ) != binding.sentences_sha256
        {
            return Err(EvaluationError::InvalidBinding);
        }
        let plan = text_plan(&binding.sentences)?;
        let mut next_word = 0;
        let mut next_frame = 0;
        let mut previous_end = 0;
        let mut expected_rejections = Vec::new();
        for section in &self.sections {
            if section.word_start != next_word
                || section.word_end <= next_word
                || section.word_end > self.words.len()
                || section.frame_start != next_frame
                || section.frame_end <= next_frame
                || section.frame_end > pcm.emission_frames
                || section.frame_end - section.frame_start > ctc::MAX_SECTION_FRAMES as u64
            {
                return Err(EvaluationError::TargetCoverageMismatch);
            }
            if !section.path_log_probability.is_finite() || section.path_log_probability > 0.0 {
                return Err(EvaluationError::InvalidEvidence);
            }
            for word in &self.words[section.word_start..section.word_end] {
                let original = plan
                    .words()
                    .get(next_word)
                    .ok_or(EvaluationError::TargetCoverageMismatch)?;
                if word.word_index != next_word
                    || word.sentence_index != original.sentence_index
                    || word.original != original.original
                    || word.normalized != original.normalized
                {
                    return Err(EvaluationError::TargetCoverageMismatch);
                }
                let start_ms = ctc::boundary_ms(word.start_frame)
                    .map_err(|_| EvaluationError::InvalidEvidence)?;
                let end_ms = ctc::boundary_ms(word.end_frame)
                    .map_err(|_| EvaluationError::InvalidEvidence)?;
                if word.start_frame < section.frame_start
                    || word.end_frame > section.frame_end
                    || word.start_frame >= word.end_frame
                    || word.start_ms != start_ms
                    || word.end_ms != end_ms
                    || word.start_ms >= word.end_ms
                    || word.start_ms < previous_end
                    || word.end_ms > duration_ms(pcm.frames, pcm.sample_rate_hz)
                    || !word.confidence.is_finite()
                    || !(0.0..=1.0).contains(&word.confidence)
                {
                    return Err(EvaluationError::InvalidEvidence);
                }
                if word.confidence < ctc::MIN_WORD_CONFIDENCE {
                    expected_rejections.push(EvaluationRejection {
                        stage: "align_section".into(),
                        predicate: "below_minimum_confidence".into(),
                        word_index: word.word_index,
                        sentence_index: word.sentence_index,
                        section_frame_start: section.frame_start,
                        section_frame_end: section.frame_end,
                        start_frame: word.start_frame,
                        end_frame: word.end_frame,
                        start_ms: word.start_ms,
                        end_ms: word.end_ms,
                        confidence: Some(word.confidence),
                        minimum_confidence: ctc::MIN_WORD_CONFIDENCE,
                    });
                }
                previous_end = word.end_ms;
                next_word += 1;
            }
            next_frame = section.frame_end;
        }
        if next_word != plan.words().len()
            || next_word != self.words.len()
            || next_frame != pcm.emission_frames
        {
            return Err(EvaluationError::TargetCoverageMismatch);
        }
        if self.rejections != expected_rejections {
            return Err(EvaluationError::RejectionMismatch);
        }
        Ok(())
    }

    #[cfg(feature = "ctc-onnx")]
    pub(crate) fn from_sections(
        binding: EvaluationBinding,
        sections: &[ctc::SectionEvidence],
        rejections: &[ctc::EvidenceRejection],
    ) -> Result<Self> {
        let plan = text_plan(&binding.sentences)?;
        let mut words = Vec::new();
        for word in sections.iter().flat_map(|section| &section.words) {
            let original = plan
                .words()
                .get(word.word_index)
                .ok_or(EvaluationError::TargetCoverageMismatch)?;
            words.push(EvaluationWord {
                word_index: word.word_index,
                sentence_index: word.sentence_index,
                original: word.original.clone(),
                normalized: original.normalized.clone(),
                start_frame: word.start_frame,
                end_frame: word.end_frame,
                start_ms: word.start_ms,
                end_ms: word.end_ms,
                confidence: word.confidence,
            });
        }
        let report = Self {
            schema_version: 1,
            recipe: COMPLETE_EVIDENCE_RECIPE_V1.into(),
            historical_min_word_confidence: ctc::MIN_WORD_CONFIDENCE,
            binding,
            sections: sections
                .iter()
                .map(|section| EvaluationSection {
                    word_start: section.section.word_start,
                    word_end: section.section.word_end,
                    frame_start: section.section.frame_start,
                    frame_end: section.section.frame_end,
                    path_log_probability: section.path_log_probability,
                })
                .collect(),
            words,
            rejections: rejections.iter().copied().map(Into::into).collect(),
        };
        report.validate()?;
        Ok(report)
    }
}
