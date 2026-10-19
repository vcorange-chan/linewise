//! 显式本地CTC权重的forced alignment；调用者先保存raw再解析验证。
use crate::{
    process::{capture, ProcessControl},
    speech::ForcedAlignmentRuntime,
    MediaError, Result,
};
use linewise_core::Subtitle;
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Clone)]
pub struct CtcAlignmentRuntime {
    pub python_executable: PathBuf,
    pub model_path: PathBuf,
    pub job_root: PathBuf,
}
#[derive(Serialize)]
struct WorkerRequest<'a> {
    audio_path: &'a Path,
    model_path: &'a Path,
    language: &'a str,
    sentences: &'a [String],
}
/// status是运行时事实，unsupported/failed不是伪造的时间轴。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlignmentStatus {
    Aligned,
    Unsupported,
    Failed,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlignmentResponse {
    pub status: AlignmentStatus,
    pub subtitle: Option<Subtitle>,
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acoustic_boundaries: Option<linewise_core::acoustic_boundary::AcousticBoundaries>,
}
impl CtcAlignmentRuntime {
    /// Capability of the explicitly installed LS960 adapter, with zero IO.
    pub fn supports_language(language: &str) -> bool {
        language
            .split('-')
            .next()
            .is_some_and(|tag| tag.eq_ignore_ascii_case("en"))
    }
    pub fn align_segments_raw(
        &self,
        audio: &Path,
        sentences: &[String],
        language: &str,
        control: &ProcessControl,
    ) -> Result<Vec<u8>> {
        if !self.python_executable.is_file() || !self.model_path.is_file() || !audio.is_file() {
            return Err(MediaError::Invalid(
                "local CTC runtime/model/audio is not installed",
            ));
        }
        if sentences.is_empty() || sentences.iter().any(|s| s.is_empty()) {
            return Err(MediaError::Invalid(
                "alignment requires nonempty original text segments",
            ));
        }
        std::fs::create_dir_all(&self.job_root)?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| MediaError::Invalid("clock unavailable for alignment job"))?
            .as_nanos();
        let directory = self
            .job_root
            .join(format!("ctc-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&directory)?;
        let script = directory.join("align.py");
        let request = directory.join("request.json");
        let mut script_file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&script)?;
        script_file.write_all(include_bytes!("ctc_alignment.py"))?;
        script_file.sync_all()?;
        drop(script_file);
        let mut input = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&request)?;
        serde_json::to_writer(
            &mut input,
            &WorkerRequest {
                audio_path: audio,
                model_path: &self.model_path,
                language,
                sentences,
            },
        )?;
        input.sync_all()?;
        drop(input);
        // stdout只传结构化原件，异常详情不打印文本/源路径。无hub/get_model下载调用。
        let result = capture(
            Command::new(&self.python_executable)
                .arg(&script)
                .arg(&request)
                .env("HF_HUB_OFFLINE", "1")
                .env("TRANSFORMERS_OFFLINE", "1"),
            control,
            16 * 1024 * 1024,
        );
        let _ = std::fs::remove_file(request.with_extension("emissions"));
        let _ = std::fs::remove_file(script);
        let _ = std::fs::remove_file(request);
        let _ = std::fs::remove_dir(directory);
        result
    }
}
impl ForcedAlignmentRuntime for CtcAlignmentRuntime {
    fn align_raw(
        &self,
        audio: &Path,
        text: &str,
        language: &str,
        control: &ProcessControl,
    ) -> Result<Vec<u8>> {
        self.align_segments_raw(audio, &[text.to_string()], language, control)
    }
}
/// 仅在raw持久化后调用。字幕正文必须是原句原样，时间来自CTC证据。
pub fn parse_alignment_response(
    raw: &[u8],
    sentences: &[String],
    language: &str,
) -> Result<AlignmentResponse> {
    let response: AlignmentResponse = serde_json::from_slice(raw)?;
    if let Some(boundaries) = &response.acoustic_boundaries {
        let subtitle = response
            .subtitle
            .as_ref()
            .ok_or(MediaError::Invalid("acoustic ranges have no alignment"))?;
        if boundaries.sentences.len() != subtitle.cues.len()
            || boundaries
                .sentences
                .iter()
                .zip(&subtitle.cues)
                .any(|(range, cue)| {
                    range.evidence.start_ms != cue.start_ms || range.evidence.end_ms != cue.end_ms
                })
        {
            return Err(MediaError::Invalid(
                "acoustic ranges changed alignment evidence",
            ));
        }
        boundaries
            .validate(
                subtitle
                    .cues
                    .last()
                    .map_or(0, |cue| cue.end_ms)
                    .saturating_add(boundaries.policy.maximum_padding_ms),
            )
            .map_err(MediaError::Invalid)?;
    }
    match response.status {
        AlignmentStatus::Aligned => {
            let subtitle = response.subtitle.as_ref().ok_or(MediaError::Invalid(
                "aligned response missing word evidence",
            ))?;
            if subtitle.lang != language
                || subtitle.cues.len() != sentences.len()
                || subtitle.cues.iter().zip(sentences).any(|(cue, text)| {
                    cue.text != *text || cue.words.is_empty() || cue.end_estimated
                })
            {
                return Err(MediaError::Invalid(
                    "alignment changed original text or omitted evidence",
                ));
            }
            for cue in &subtitle.cues {
                let mut cursor = 0;
                for word in &cue.words {
                    if word.text.trim().is_empty()
                        || word
                            .confidence
                            .is_none_or(|value| !value.is_finite() || !(0.5..=1.0).contains(&value))
                    {
                        return Err(MediaError::Invalid(
                            "missing or low-confidence aligned word evidence",
                        ));
                    }
                    let position = cue.text[cursor..]
                        .find(&word.text)
                        .ok_or(MediaError::Invalid("aligned word was not in original text"))?;
                    if cue.text[cursor..cursor + position]
                        .chars()
                        .any(|c| c.is_alphanumeric() || c == '_')
                    {
                        return Err(MediaError::Invalid(
                            "alignment omitted original word evidence",
                        ));
                    }
                    cursor += position + word.text.len();
                }
                if cue.text[cursor..]
                    .chars()
                    .any(|c| c.is_alphanumeric() || c == '_')
                {
                    return Err(MediaError::Invalid(
                        "alignment omitted original word evidence",
                    ));
                }
            }
            linewise_core::validate_subtitle(subtitle)
                .map_err(|_| MediaError::Invalid("invalid forced-alignment time evidence"))?;
            if subtitle
                .cues
                .windows(2)
                .any(|c| c[0].end_ms > c[1].start_ms)
            {
                return Err(MediaError::Invalid(
                    "forced alignment sentence times overlap",
                ));
            }
        }
        _ if response.subtitle.is_some() => {
            return Err(MediaError::Invalid(
                "failed alignment must not carry fabricated timing",
            ))
        }
        _ => (),
    }
    Ok(response)
}
