//! Verified PCM16 frame slices for bounded ASR uploads.
//! Full-track playback and mute rendering remain unchanged; derivatives are
//! transport inputs, never replacements for active course media.
use crate::{checksum::file_sha256, process::ProcessControl, wav, MediaError, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameRange {
    pub start_frame: u64,
    pub end_frame: u64,
}
impl FrameRange {
    /// Both boundaries use ceil, matching the full-track renderer. Adjacent
    /// intervals share exactly one boundary and neither duplicate nor drop it.
    pub fn from_ms(start_ms: u64, end_ms: u64, rate: u32) -> Result<Self> {
        if rate == 0 || start_ms >= end_ms {
            return Err(MediaError::Invalid(
                "positive frame range and rate required",
            ));
        }
        let convert = |ms| {
            u64::try_from((ms as u128 * rate as u128).div_ceil(1000))
                .map_err(|_| MediaError::Invalid("frame boundary overflow"))
        };
        Ok(Self {
            start_frame: convert(start_ms)?,
            end_frame: convert(end_ms)?,
        })
    }
    fn frames(self, source_frames: u64) -> Result<u64> {
        if self.start_frame >= self.end_frame || self.end_frame > source_frames {
            return Err(MediaError::Invalid("frame range lies outside source PCM"));
        }
        Ok(self.end_frame - self.start_frame)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioLayer {
    Raw,
    Clean,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrameSliceReport {
    pub schema_version: u32,
    pub source_layer: AudioLayer,
    pub source_sha256: String,
    pub source_frames: u64,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub range: FrameRange,
    pub clip_frames: u64,
    pub clip_sha256: String,
    pub pcm_sha256: String,
}
fn cancelled(control: &ProcessControl) -> Result<()> {
    if control.is_cancelled() {
        Err(MediaError::Cancelled)
    } else {
        Ok(())
    }
}

/// A full PCM identity verified once while the underlying Windows file is pinned.
#[cfg(windows)]
pub struct VerifiedPcmSource {
    file: crate::checksum::PinnedReadOnlyFile,
    info: wav::WavInfo,
}
#[cfg(windows)]
impl VerifiedPcmSource {
    pub fn open(source: &Path, expected_sha256: &str, control: &ProcessControl) -> Result<Self> {
        let file =
            crate::checksum::PinnedReadOnlyFile::open(source, Some(expected_sha256), control)?;
        let info = file.wav_info()?;
        Ok(Self { file, info })
    }
    pub fn path(&self) -> &Path {
        self.file.path()
    }
    pub fn sha256(&self) -> &str {
        self.file.sha256()
    }
    pub fn info(&self) -> &wav::WavInfo {
        &self.info
    }
}
trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}
#[derive(Clone, Copy)]
enum SliceSource<'a> {
    Path(&'a Path),
    #[cfg(windows)]
    Verified(&'a VerifiedPcmSource),
}
impl<'a> SliceSource<'a> {
    fn matches(self, expected: &str, control: &ProcessControl) -> Result<()> {
        cancelled(control)?;
        match self {
            Self::Path(path) => source_matches(path, expected, control),
            #[cfg(windows)]
            Self::Verified(proof) => {
                if expected != proof.sha256() {
                    return Err(MediaError::Invalid("verified PCM scope changed"));
                }
                Ok(())
            }
        }
    }
    fn info(self) -> Result<wav::WavInfo> {
        match self {
            Self::Path(path) => wav::inspect(path),
            #[cfg(windows)]
            Self::Verified(proof) => Ok(proof.info.clone()),
        }
    }
    fn reader(self) -> Result<Box<dyn ReadSeek + 'a>> {
        match self {
            Self::Path(path) => Ok(Box::new(File::open(path)?)),
            #[cfg(windows)]
            Self::Verified(proof) => Ok(Box::new(proof.file.reader())),
        }
    }
}

fn source_matches(source: &Path, expected: &str, control: &ProcessControl) -> Result<()> {
    if expected.len() != 64
        || !expected.bytes().all(|b| b.is_ascii_hexdigit())
        || file_sha256(source, control)? != expected
    {
        return Err(MediaError::Invalid("source PCM identity changed"));
    }
    Ok(())
}
fn layout(info: &wav::WavInfo, range: FrameRange) -> Result<(u64, u32, u32)> {
    let frames = range.frames(info.frames)?;
    let data_bytes = frames
        .checked_mul(info.channels as u64 * 2)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| *n <= u32::MAX - 36)
        .ok_or(MediaError::Invalid("slice exceeds PCM RIFF capacity"))?;
    let byte_rate = info
        .sample_rate_hz
        .checked_mul(info.channels as u32 * 2)
        .ok_or(MediaError::Invalid("PCM byte rate overflow"))?;
    Ok((frames, data_bytes, byte_rate))
}
/// Create a new derived file, never overwrite either main track or an existing
/// output. No silence/fade/resampling/time-stretch is introduced by slicing.
pub fn slice(
    source: &Path,
    target: &Path,
    range: FrameRange,
    layer: AudioLayer,
    expected_source_sha256: &str,
    control: &ProcessControl,
) -> Result<FrameSliceReport> {
    slice_inner(
        SliceSource::Path(source),
        target,
        range,
        layer,
        expected_source_sha256,
        control,
    )
}
#[cfg(windows)]
pub fn slice_verified(
    source: &VerifiedPcmSource,
    target: &Path,
    range: FrameRange,
    layer: AudioLayer,
    expected_source_sha256: &str,
    control: &ProcessControl,
) -> Result<FrameSliceReport> {
    slice_inner(
        SliceSource::Verified(source),
        target,
        range,
        layer,
        expected_source_sha256,
        control,
    )
}
fn slice_inner(
    source: SliceSource<'_>,
    target: &Path,
    range: FrameRange,
    layer: AudioLayer,
    expected_source_sha256: &str,
    control: &ProcessControl,
) -> Result<FrameSliceReport> {
    cancelled(control)?;
    source.matches(expected_source_sha256, control)?;
    let info = source.info()?;
    let (clip_frames, data_bytes, byte_rate) = layout(&info, range)?;
    let mut input = source.reader()?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)?;
    let result = (|| {
        let mut header = Vec::with_capacity(44);
        header.extend(b"RIFF");
        header.extend((36 + data_bytes).to_le_bytes());
        header.extend(b"WAVEfmt ");
        header.extend(16_u32.to_le_bytes());
        header.extend(1_u16.to_le_bytes());
        header.extend(info.channels.to_le_bytes());
        header.extend(info.sample_rate_hz.to_le_bytes());
        header.extend(byte_rate.to_le_bytes());
        header.extend((info.channels * 2).to_le_bytes());
        header.extend(16_u16.to_le_bytes());
        header.extend(b"data");
        header.extend(data_bytes.to_le_bytes());
        output.write_all(&header)?;
        input.seek(SeekFrom::Start(
            info.data_offset + range.start_frame * info.channels as u64 * 2,
        ))?;
        let mut remaining = data_bytes as u64;
        let mut buffer = [0_u8; 65_536];
        let mut hash = Sha256::new();
        while remaining > 0 {
            cancelled(control)?;
            let length = remaining.min(buffer.len() as u64) as usize;
            input.read_exact(&mut buffer[..length])?;
            output.write_all(&buffer[..length])?;
            hash.update(&buffer[..length]);
            remaining -= length as u64;
        }
        cancelled(control)?;
        output.sync_all()?;
        let report = FrameSliceReport {
            schema_version: 1,
            source_layer: layer,
            source_sha256: expected_source_sha256.into(),
            source_frames: info.frames,
            sample_rate_hz: info.sample_rate_hz,
            channels: info.channels,
            range,
            clip_frames,
            clip_sha256: file_sha256(target, control)?,
            pcm_sha256: format!("{:x}", hash.finalize()),
        };
        verify_inner(source, target, &report, control)?;
        Ok(report)
    })();
    drop(output);
    if result.is_err() {
        let _ = std::fs::remove_file(target);
    }
    result
}
/// Reject stale/truncated/tampered derivatives. Full source hash, format, frame
/// count and every interleaved PCM byte are checked against the accepted range.
pub fn verify(
    source: &Path,
    clip: &Path,
    report: &FrameSliceReport,
    control: &ProcessControl,
) -> Result<()> {
    verify_inner(SliceSource::Path(source), clip, report, control)
}
#[cfg(windows)]
pub fn verify_verified(
    source: &VerifiedPcmSource,
    clip: &Path,
    report: &FrameSliceReport,
    control: &ProcessControl,
) -> Result<()> {
    verify_inner(SliceSource::Verified(source), clip, report, control)
}
fn verify_inner(
    source: SliceSource<'_>,
    clip: &Path,
    report: &FrameSliceReport,
    control: &ProcessControl,
) -> Result<()> {
    cancelled(control)?;
    source.matches(&report.source_sha256, control)?;
    let source_info = source.info()?;
    let clip_info = wav::inspect(clip)?;
    let (frames, bytes, _) = layout(&source_info, report.range)?;
    if report.schema_version != 1
        || report.source_frames != source_info.frames
        || report.sample_rate_hz != source_info.sample_rate_hz
        || report.channels != source_info.channels
        || report.clip_frames != frames
        || clip_info.frames != frames
        || clip_info.sample_rate_hz != source_info.sample_rate_hz
        || clip_info.channels != source_info.channels
        || clip_info.data_offset != 44
        || std::fs::metadata(clip)?.len() != 44 + bytes as u64
    {
        return Err(MediaError::Invalid("slice metadata or frame count changed"));
    }
    if file_sha256(clip, control)? != report.clip_sha256 {
        return Err(MediaError::Invalid("slice checksum changed"));
    }
    let mut original = source.reader()?;
    let mut derived = File::open(clip)?;
    original.seek(SeekFrom::Start(
        source_info.data_offset + report.range.start_frame * source_info.channels as u64 * 2,
    ))?;
    derived.seek(SeekFrom::Start(clip_info.data_offset))?;
    let mut source_buffer = [0_u8; 65_536];
    let mut clip_buffer = [0_u8; 65_536];
    let mut remaining = bytes as u64;
    let mut hash = Sha256::new();
    while remaining > 0 {
        cancelled(control)?;
        let length = remaining.min(source_buffer.len() as u64) as usize;
        original.read_exact(&mut source_buffer[..length])?;
        derived.read_exact(&mut clip_buffer[..length])?;
        if source_buffer[..length] != clip_buffer[..length] {
            return Err(MediaError::Invalid(
                "slice PCM differs from source frame range",
            ));
        }
        hash.update(&clip_buffer[..length]);
        remaining -= length as u64;
    }
    if format!("{:x}", hash.finalize()) != report.pcm_sha256 {
        return Err(MediaError::Invalid("slice PCM identity changed"));
    }
    source.matches(&report.source_sha256, control)
}

#[cfg(all(test, windows))]
mod verified_tests {
    use super::*;
    fn source(path: &Path) {
        let mut bytes = Vec::new();
        let data: Vec<u8> = (0..64i16).flat_map(i16::to_le_bytes).collect();
        bytes.extend(b"RIFF");
        bytes.extend((36 + data.len() as u32).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(16000u32.to_le_bytes());
        bytes.extend(32000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend(data);
        std::fs::write(path, bytes).unwrap();
    }
    #[test]
    fn verified_slice_matches_legacy_bytes_and_still_rejects_forged_clip_or_report() {
        let root = std::env::temp_dir().join(format!(
            "linewise-verified-slice-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let pcm = root.join("source.wav");
        source(&pcm);
        let control = ProcessControl::default();
        let expected = file_sha256(&pcm, &control).unwrap();
        let original = root.join("legacy.wav");
        let optimized = root.join("verified.wav");
        let range = FrameRange {
            start_frame: 3,
            end_frame: 17,
        };
        let legacy = slice(&pcm, &original, range, AudioLayer::Raw, &expected, &control).unwrap();
        let proof = VerifiedPcmSource::open(&pcm, &expected, &control).unwrap();
        let mut report = slice_verified(
            &proof,
            &optimized,
            range,
            AudioLayer::Raw,
            &expected,
            &control,
        )
        .unwrap();
        assert_eq!(report, legacy);
        assert_eq!(
            std::fs::read(&original).unwrap(),
            std::fs::read(&optimized).unwrap()
        );
        verify_verified(&proof, &optimized, &report, &control).unwrap();
        let mut forged = std::fs::read(&optimized).unwrap();
        forged[44] ^= 1;
        std::fs::write(&optimized, &forged).unwrap();
        report.clip_sha256 = file_sha256(&optimized, &control).unwrap();
        report.pcm_sha256 = format!("{:x}", Sha256::digest(&forged[44..]));
        // Even forged self-consistent clip hashes cannot replace held source bytes.
        assert!(verify_verified(&proof, &optimized, &report, &control).is_err());
        let mut wrong = legacy;
        wrong.source_sha256 = "0".repeat(64);
        assert!(verify_verified(&proof, &original, &wrong, &control).is_err());
        control.cancel();
        assert!(matches!(
            verify_verified(&proof, &original, &report, &control),
            Err(MediaError::Cancelled)
        ));
        drop(proof);
        std::fs::remove_dir_all(root).unwrap();
    }
}
