//! Local speech boundary. Inference returns raw bytes; parsing is an explicit second
//! operation so the application can record the provider response before advancing.
use crate::{
    process::{capture, ProcessControl},
    MediaError, Result,
};
use linewise_core::{
    subtitle::{Subtitle, SubtitleCue},
    timing::WordSpan,
};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    process::Command,
};

pub trait LocalSpeechRuntime: Send + Sync {
    fn transcribe_raw(
        &self,
        audio: &Path,
        language: &str,
        output_dir: &Path,
        control: &ProcessControl,
    ) -> Result<Vec<u8>>;
}

/// OpenAI Whisper Python CLI adapter. A model must already exist: no downloads.
#[derive(Debug, Clone)]
pub struct WhisperPythonRuntime {
    pub executable: PathBuf,
    pub ffmpeg: PathBuf,
    pub model_dir: PathBuf,
    pub model: String,
}

impl LocalSpeechRuntime for WhisperPythonRuntime {
    fn transcribe_raw(
        &self,
        audio: &Path,
        language: &str,
        output_dir: &Path,
        control: &ProcessControl,
    ) -> Result<Vec<u8>> {
        if !audio.is_file()
            || language.is_empty()
            || self.model.is_empty()
            || self.model.contains(['/', '\\'])
        {
            return Err(MediaError::Invalid("invalid local speech input"));
        }
        let model_path = self.model_dir.join(format!("{}.pt", self.model));
        if !model_path.is_file() {
            return Err(MediaError::Invalid("local Whisper model is not installed"));
        }
        // Per-job directory must be new, preventing stale results from being replayed.
        std::fs::create_dir(output_dir)?;
        let ffmpeg_directory = self
            .ffmpeg
            .parent()
            .ok_or(MediaError::Invalid("FFmpeg executable directory missing"))?;
        let mut executable_paths = vec![ffmpeg_directory.to_path_buf()];
        if let Some(paths) = std::env::var_os("PATH") {
            executable_paths.extend(std::env::split_paths(&paths));
        }
        let path = std::env::join_paths(executable_paths)
            .map_err(|_| MediaError::Invalid("invalid runtime executable path"))?;
        // Passing the model file, rather than its registry name, disables Whisper's
        // downloader/checksum repair branch. Cached model repair is an explicit task.
        let result = capture(
            Command::new(&self.executable)
                .env("PATH", path)
                .arg(audio)
                .arg("--model")
                .arg(&model_path)
                .arg("--model_dir")
                .arg(&self.model_dir)
                .args([
                    "--language",
                    language,
                    "--output_format",
                    "json",
                    "--word_timestamps",
                    "True",
                    "--fp16",
                    "False",
                    "--verbose",
                    "False",
                    "--output_dir",
                ])
                .arg(output_dir),
            control,
            65536,
        );
        result?;
        let stem = audio
            .file_stem()
            .ok_or(MediaError::Invalid("audio filename unavailable"))?;
        let mut filename = stem.to_os_string();
        filename.push(".json");
        let response_path = output_dir.join(filename);
        let size = std::fs::metadata(&response_path)?.len();
        if size > 16 * 1024 * 1024 {
            return Err(MediaError::Invalid("speech response exceeds limit"));
        }
        Ok(std::fs::read(response_path)?)
    }
}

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
        let mut words = Vec::with_capacity(segment.words.len());
        let mut previous_ms = start_ms;
        for word in segment.words {
            let times = milliseconds(word.start)
                .and_then(|start| milliseconds(word.end).map(|end| (start, end)));
            // Keep the original millisecond acceptance for previously valid
            // lists: words also participate in external grouping task bytes.
            let reliable = times.as_ref().is_ok_and(|&(start, end)| {
                start < end && start >= previous_ms && start >= start_ms && end <= end_ms
            }) && word.probability.is_finite()
                && (0.0..=1.0).contains(&word.probability);
            if !reliable {
                // Preserve the cue and exact raw response. As on Android, a
                // partly unreliable list supplies no word timing for this cue.
                words.clear();
                break;
            }
            let (start_ms, end_ms) = times?;
            words.push(WordSpan {
                start_ms,
                end_ms,
                text: word.word,
                confidence: Some(word.probability),
            });
            previous_ms = end_ms;
        }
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
