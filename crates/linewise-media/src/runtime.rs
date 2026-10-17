//! Explicit local FFmpeg adapter; Android may inject a MediaExtractor implementation.
use crate::{
    process::{capture, ProcessControl},
    wav, MediaError, Result,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::OpenOptions,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaInfo {
    pub duration_ms: u64,
    pub sample_rate_hz: u32,
    pub channels: u16,
}

pub trait MediaRuntime: Send + Sync {
    fn probe(&self, source: &Path, control: &ProcessControl) -> Result<MediaInfo>;
    fn extract_pcm(
        &self,
        source: &Path,
        target: &Path,
        control: &ProcessControl,
    ) -> Result<wav::WavInfo>;
}

#[derive(Debug, Clone)]
pub struct FfmpegRuntime {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

impl MediaRuntime for FfmpegRuntime {
    fn probe(&self, source: &Path, control: &ProcessControl) -> Result<MediaInfo> {
        if !source.is_file() {
            return Err(MediaError::Invalid("media source must be a local file"));
        }
        let raw = capture(
            Command::new(&self.ffprobe)
                .args([
                    "-v",
                    "error",
                    "-protocol_whitelist",
                    "file,pipe",
                    "-select_streams",
                    "a:0",
                    "-show_entries",
                    "stream=sample_rate,channels:format=duration",
                    "-of",
                    "json",
                ])
                .arg(source),
            control,
            65536,
        )?;
        let value: serde_json::Value = serde_json::from_slice(&raw)?;
        let stream = value["streams"]
            .as_array()
            .and_then(|items| items.first())
            .ok_or(MediaError::Invalid("source has no audio track"))?;
        let rate = stream["sample_rate"]
            .as_str()
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|v| *v > 0)
            .ok_or(MediaError::Invalid("audio sample rate unavailable"))?;
        let channels = stream["channels"]
            .as_u64()
            .filter(|v| *v > 0 && *v <= 32)
            .ok_or(MediaError::Invalid("audio channels unavailable"))?
            as u16;
        let duration = value["format"]["duration"]
            .as_str()
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0 && *v <= 14400.0)
            .ok_or(MediaError::Invalid(
                "media duration must be known and at most four hours",
            ))?;
        Ok(MediaInfo {
            duration_ms: (duration * 1000.0).round() as u64,
            sample_rate_hz: rate,
            channels,
        })
    }

    fn extract_pcm(
        &self,
        source: &Path,
        target: &Path,
        control: &ProcessControl,
    ) -> Result<wav::WavInfo> {
        let info = self.probe(source, control)?;
        let timeline_seconds = format!("{:.3}", info.duration_ms as f64 / 1000.0);
        // Reserve an unused output. Originals and completed artifacts are never replaced.
        let reservation = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(target)?;
        drop(reservation);
        let result = capture(
            Command::new(&self.ffmpeg)
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-y",
                    "-protocol_whitelist",
                    "file,pipe",
                    "-i",
                ])
                .arg(source)
                .args([
                    "-map",
                    "0:a:0",
                    "-vn",
                    "-sn",
                    "-dn",
                    "-af",
                    "aresample=async=1:first_pts=0,apad",
                    "-t",
                    &timeline_seconds,
                    "-ac",
                    "1",
                    "-ar",
                    "16000",
                    "-c:a",
                    "pcm_s16le",
                    "-fflags",
                    "+bitexact",
                    "-flags:a",
                    "+bitexact",
                    "-f",
                    "wav",
                ])
                .arg(target),
            control,
            65536,
        )
        .and_then(|_| wav::inspect(target));
        if result.is_err() {
            let _ = std::fs::remove_file(target);
        }
        result
    }
}
