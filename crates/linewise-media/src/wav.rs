//! Bounded-memory PCM16 RIFF/WAVE renderer. Fade bands are outside zero spans.
use crate::{process::ProcessControl, MediaError, Result};
use linewise_core::mute::{MuteSpans, ProcessedAudioContract};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WavInfo {
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub frames: u64,
    pub data_offset: u64,
    pub data_bytes: u64,
}
impl WavInfo {
    pub fn duration_ms(&self) -> u64 {
        self.frames.saturating_mul(1000) / self.sample_rate_hz as u64
    }
}
pub fn inspect(path: &Path) -> Result<WavInfo> {
    inspect_file(&mut File::open(path)?)
}

pub(crate) fn inspect_file(file: &mut File) -> Result<WavInfo> {
    let file_len = file.metadata()?.len();
    let mut header = [0; 12];
    file.read_exact(&mut header)?;
    if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
        return Err(MediaError::Invalid(
            "expected PCM16 RIFF/WAVE; decode source first",
        ));
    }
    let riff_end = u32::from_le_bytes(header[4..8].try_into().unwrap()) as u64 + 8;
    if riff_end > file_len || riff_end < 12 {
        return Err(MediaError::Invalid("truncated WAVE container"));
    }
    let mut format = None;
    let mut data = None;
    while file.stream_position()?.saturating_add(8) <= riff_end {
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk)?;
        let size = u32::from_le_bytes(chunk[4..].try_into().unwrap()) as u64;
        let offset = file.stream_position()?;
        let end = offset
            .checked_add(size)
            .ok_or(MediaError::Invalid("WAVE chunk overflow"))?;
        if end > riff_end {
            return Err(MediaError::Invalid("truncated WAVE chunk"));
        }
        match &chunk[..4] {
            b"fmt " => {
                if size < 16 || format.is_some() {
                    return Err(MediaError::Invalid("invalid WAVE format chunk"));
                }
                let mut fmt = [0; 16];
                file.read_exact(&mut fmt)?;
                let encoding = u16::from_le_bytes(fmt[..2].try_into().unwrap());
                let channels = u16::from_le_bytes(fmt[2..4].try_into().unwrap());
                let rate = u32::from_le_bytes(fmt[4..8].try_into().unwrap());
                let block = u16::from_le_bytes(fmt[12..14].try_into().unwrap());
                let bits = u16::from_le_bytes(fmt[14..16].try_into().unwrap());
                if encoding != 1
                    || bits != 16
                    || channels == 0
                    || channels > 32
                    || rate == 0
                    || block != channels * 2
                {
                    return Err(MediaError::Invalid(
                        "WAVE must be PCM16 with valid rate and channels",
                    ));
                }
                format = Some((channels, rate, block));
            }
            b"data" if data.replace((offset, size)).is_some() => {
                return Err(MediaError::Invalid(
                    "multiple WAVE data chunks are unsupported",
                ));
            }
            _ => {}
        }
        file.seek(SeekFrom::Start(end + size % 2))?;
    }
    let (channels, sample_rate_hz, block) =
        format.ok_or(MediaError::Invalid("WAVE format missing"))?;
    let (data_offset, data_bytes) = data.ok_or(MediaError::Invalid("WAVE data missing"))?;
    if data_bytes % block as u64 != 0 {
        return Err(MediaError::Invalid("partial PCM frame"));
    }
    Ok(WavInfo {
        sample_rate_hz,
        channels,
        frames: data_bytes / block as u64,
        data_offset,
        data_bytes,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderReport {
    /// Sample count is per channel (PCM frames), matching timeline duration.
    pub contract: ProcessedAudioContract,
    pub channels: u16,
    pub verified_zero_frames: u64,
    pub file_sha256: String,
}

pub struct PcmWavRenderer;
impl PcmWavRenderer {
    pub fn render(
        source: &Path,
        target: &Path,
        spans: &MuteSpans,
        fade_ms: u32,
        control: &ProcessControl,
    ) -> Result<RenderReport> {
        if !(20..=50).contains(&fade_ms) {
            return Err(MediaError::Invalid("fade must be 20–50 milliseconds"));
        }
        let mut input = File::open(source)?;
        let info = inspect_file(&mut input)?;
        let contract = ProcessedAudioContract {
            source_pcm_samples: info.frames,
            rendered_pcm_samples: info.frames,
            sample_rate_hz: info.sample_rate_hz,
            mute_spans: spans.clone(),
        };
        if !contract.verify_mute_spans() {
            return Err(MediaError::Invalid("invalid mute intervals"));
        }
        if control.is_cancelled() {
            return Err(MediaError::Cancelled);
        }
        // create_new protects source and existing outputs, including same-file aliases.
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(target)?;
        let result = Self::render_inner(&mut input, &mut output, &info, spans, fade_ms, control);
        drop(output);
        let result = result.and_then(|_| {
            let zeros = verify_rendered(target, &contract, control)?;
            let checksum = crate::checksum::file_sha256(target, control)?;
            Ok((zeros, checksum))
        });
        if result.is_err() {
            let _ = std::fs::remove_file(target);
        }
        let (verified_zero_frames, file_sha256) = result?;
        Ok(RenderReport {
            contract,
            channels: info.channels,
            verified_zero_frames,
            file_sha256,
        })
    }

    fn render_inner(
        input: &mut File,
        output: &mut File,
        info: &WavInfo,
        spans: &MuteSpans,
        fade_ms: u32,
        control: &ProcessControl,
    ) -> Result<u64> {
        input.rewind()?;
        std::io::copy(&mut input.take(info.data_offset), output)?;
        let rate = info.sample_rate_hz as u64;
        let edges: Vec<_> = spans
            .spans
            .iter()
            .map(|span| {
                (
                    (span.start_ms * rate).div_ceil(1000),
                    (span.end_ms * rate).div_ceil(1000),
                )
            })
            .collect();
        let fade_frames = (fade_ms as u64 * rate).div_ceil(1000);
        let frame_bytes = info.channels as usize * 2;
        let mut buffer = vec![0; (65536 / frame_bytes) * frame_bytes];
        let mut remaining = info.data_bytes;
        let mut frame = 0_u64;
        let mut cursor = 0_usize;
        let mut zero_frames = 0;
        while remaining > 0 {
            if control.is_cancelled() {
                return Err(MediaError::Cancelled);
            }
            let count = remaining.min(buffer.len() as u64) as usize;
            input.read_exact(&mut buffer[..count])?;
            for samples in buffer[..count].chunks_exact_mut(frame_bytes) {
                while cursor < edges.len() && edges[cursor].1.saturating_add(fade_frames) <= frame {
                    cursor += 1;
                }
                let mut gain = 1.0_f64;
                let mut is_zero = false;
                for &(start, end) in edges[cursor..]
                    .iter()
                    .take_while(|(start, _)| start.saturating_sub(fade_frames) <= frame)
                {
                    if frame >= start && frame < end {
                        gain = 0.0;
                        is_zero = true;
                        break;
                    }
                    if frame < start {
                        gain = gain.min((start - frame) as f64 / fade_frames as f64);
                    } else if frame < end.saturating_add(fade_frames) {
                        gain = gain.min((frame - end + 1) as f64 / fade_frames as f64);
                    }
                }
                if is_zero {
                    zero_frames += 1;
                    samples.fill(0);
                } else if gain < 1.0 {
                    for sample in samples.chunks_exact_mut(2) {
                        let original = i16::from_le_bytes([sample[0], sample[1]]);
                        sample.copy_from_slice(
                            &((original as f64 * gain).round() as i16).to_le_bytes(),
                        );
                    }
                }
                frame += 1;
            }
            output.write_all(&buffer[..count])?;
            remaining -= count as u64;
        }
        std::io::copy(input, output)?;
        output.sync_all()?;
        if frame != info.frames {
            return Err(MediaError::Invalid("rendered PCM frame count changed"));
        }
        Ok(zero_frames)
    }
}

/// Independent decode-domain verification of a completed artifact. It detects a
/// truncated or stale output and checks every channel of every requested zero frame.
pub fn verify_rendered(
    path: &Path,
    contract: &ProcessedAudioContract,
    control: &ProcessControl,
) -> Result<u64> {
    let mut file = File::open(path)?;
    let info = inspect_file(&mut file)?;
    if !contract.verify_length_unchanged()
        || !contract.verify_mute_spans()
        || info.frames != contract.source_pcm_samples
        || info.sample_rate_hz != contract.sample_rate_hz
    {
        return Err(MediaError::Invalid(
            "rendered media violates PCM timeline contract",
        ));
    }
    let mut buffer = [0_u8; 65536];
    let rate = info.sample_rate_hz as u64;
    let frame_bytes = info.channels as u64 * 2;
    let mut verified = 0;
    for span in &contract.mute_spans.spans {
        let start = (span.start_ms * rate).div_ceil(1000);
        let end = (span.end_ms * rate).div_ceil(1000);
        file.seek(SeekFrom::Start(info.data_offset + start * frame_bytes))?;
        let mut remaining = (end - start) * frame_bytes;
        while remaining > 0 {
            if control.is_cancelled() {
                return Err(MediaError::Cancelled);
            }
            let length = remaining.min(buffer.len() as u64) as usize;
            file.read_exact(&mut buffer[..length])?;
            if buffer[..length].iter().any(|sample| *sample != 0) {
                return Err(MediaError::Invalid(
                    "rendered mute interval contains nonzero PCM",
                ));
            }
            remaining -= length as u64;
        }
        verified += end - start;
    }
    Ok(verified)
}
