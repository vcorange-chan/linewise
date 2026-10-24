//! Local speech boundary. Inference returns raw bytes; parsing is an explicit second
//! operation so the application can record the provider response before advancing.
use crate::{process::ProcessControl, MediaError, Result};
use linewise_core::{
    subtitle::{Subtitle, SubtitleCue},
    timing::{word_evidence_within_cue, WordSpan},
};
use serde::Deserialize;
use std::path::Path;
#[derive(Deserialize)]
struct WhisperResponse {
    language: String,
    segments: Vec<WhisperSegment>,
}
#[derive(Deserialize)]
struct WhisperSegment {
    start: f64,
    end: f64,
    text: String,
    #[serde(default)]
    words: Vec<WhisperWord>,
}
#[derive(Deserialize)]
struct WhisperWord {
    start: f64,
    end: f64,
    word: String,
    probability: f32,
}

fn milliseconds(value: f64) -> Result<u64> {
    if !value.is_finite() || !(0.0..=14400.0).contains(&value) {
        return Err(MediaError::Invalid("invalid speech timestamp"));
    }
    Ok((value * 1000.0).round() as u64)
}

pub fn parse_whisper_response(raw: &[u8]) -> Result<Subtitle> {
    let response: WhisperResponse = serde_json::from_slice(raw)?;
    if response.language.is_empty() {
        return Err(MediaError::Invalid("speech language missing"));
    }
    let mut cues = Vec::with_capacity(response.segments.len());
    for (index, segment) in response.segments.into_iter().enumerate() {
        let start_ms = milliseconds(segment.start)?;
        let end_ms = milliseconds(segment.end)?;
        // Whisper may emit decoder markers with no text, words or duration.
        // They supply no cue evidence. Keep original indices for visible cues.
        if segment.text.is_empty() && segment.words.is_empty() && segment.start == segment.end {
            continue;
        }
        // The native worker's original evidence protocol remains strict.
        // This replayable projection keeps an independently reliable segment
        // when its optional word list is unusable, as cloud ASR does.
        let words = word_evidence_within_cue(
            start_ms,
            end_ms,
            segment.words.into_iter().map(|word| {
                Some(WordSpan {
                    start_ms: milliseconds(word.start).ok()?,
                    end_ms: milliseconds(word.end).ok()?,
                    text: word.word,
                    confidence: Some(word.probability),
                })
            }),
        );
        cues.push(SubtitleCue {
            id: index as u64,
            start_ms,
            end_ms,
            end_estimated: false,
            text: segment.text,
            words,
        });
    }
    let subtitle = Subtitle {
        cues,
        lang: response.language,
    };
    linewise_core::validate::validate_subtitle(&subtitle)
        .map_err(|_| MediaError::Invalid("speech word evidence is inconsistent"))?;
    Ok(subtitle)
}

/// Forced alignment is a separate capability: ASR output never substitutes for an
/// alignment result. Mobile/WhisperX adapters implement this boundary explicitly.
pub trait ForcedAlignmentRuntime: Send + Sync {
    fn align_raw(
        &self,
        audio: &Path,
        text: &str,
        language: &str,
        control: &ProcessControl,
    ) -> Result<Vec<u8>>;
}
