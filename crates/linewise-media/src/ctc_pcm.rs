//! Bounded PCM16 -> mono 16kHz windows on one global sample lattice.
//!
//! Formula: TorchAudio 2.7 `_get_sinc_resample_kernel` / `_apply_sinc_resample_kernel`,
//! sinc_interp_hann, lowpass width 6, rolloff .99. Coefficients are constructed
//! in f64 and stored as f32; accumulation is f32, not a bit-exact Torch kernel.
//! Whole-file zero extension and global phase selection make arbitrary adjacent
//! reads concatenate exactly. No model, download, process or full-course buffer.
use crate::{process::ProcessControl, wav, MediaError, Result};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

pub const RESAMPLER_RECIPE_ID: &str =
    "ctc-pcm16-mono16k-sinc-hann-width6-rolloff099-f64kernel-f32-v1";
pub const OUTPUT_RATE_HZ: u64 = 16_000;
pub const MAX_WINDOW_FRAMES: u64 = 23 * OUTPUT_RATE_HZ;
const FILTER_WIDTH: i64 = 6;
const ROLLOFF: f64 = 0.99;

#[derive(Debug)]
struct Phase {
    first: i64,
    offset: usize,
    len: usize,
}

/// Owns one read handle and a finite-support polyphase kernel. Source format is
/// 1/2-channel little-endian PCM16, 8k..192k. Channels are averaged as f32 before
/// division by 32768. No peak/variance normalization is applied.
pub struct Pcm16kReader {
    file: File,
    info: wav::WavInfo,
    frames: u64,
    original: u64,
    output: u64,
    width: i64,
    phases: Vec<Phase>,
    coefficients: Vec<f32>,
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn ceil_div(a: u64, b: u64) -> u64 {
    a / b + u64::from(!a.is_multiple_of(b))
}

impl Pcm16kReader {
    pub fn open(path: &Path) -> Result<Self> {
        Self::from_file(File::open(path)?)
    }

    /// Consume an existing verified read handle, without reopening a mutable
    /// filesystem path between the caller's hash check and sample reads.
    pub fn from_file(mut file: File) -> Result<Self> {
        file.seek(SeekFrom::Start(0))?;
        let info = wav::inspect_file(&mut file)?;
        if !(1..=2).contains(&info.channels)
            || !(8_000..=192_000).contains(&info.sample_rate_hz)
            || info.frames == 0
        {
            return Err(MediaError::Invalid("unsupported CTC PCM format"));
        }
        if file.metadata()?.len() < info.data_offset + info.data_bytes {
            return Err(MediaError::Invalid("truncated CTC PCM source"));
        }
        let rate = u64::from(info.sample_rate_hz);
        let frames = info
            .frames
            .checked_mul(OUTPUT_RATE_HZ)
            .map(|n| ceil_div(n, rate))
            .ok_or(MediaError::Invalid("CTC PCM sample count overflow"))?;
        let divisor = gcd(rate, OUTPUT_RATE_HZ);
        let original = rate / divisor;
        let output = OUTPUT_RATE_HZ / divisor;
        let mut reader = Self {
            file,
            info,
            frames,
            original,
            output,
            width: 0,
            phases: Vec::new(),
            coefficients: Vec::new(),
        };
        if rate != OUTPUT_RATE_HZ {
            reader.build_kernel()?;
        }
        Ok(reader)
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    fn build_kernel(&mut self) -> Result<()> {
        let base = self.original.min(self.output) as f64 * ROLLOFF;
        self.width = (FILTER_WIDTH as f64 * self.original as f64 / base).ceil() as i64;
        // The dense official representation includes up to original taps per
        // phase that clamp to +/-6. Their f64 Hann*sinc cast is f32 zero. Store
        // only the surrounding finite support: at most 16000 * 148 f32 taps,
        // including nonstandard rates with gcd=1, instead of a multi-GB kernel.
        let capacity = (self.output as usize)
            .checked_mul((2 * self.width + 2) as usize)
            .ok_or(MediaError::Invalid("CTC resampler kernel overflow"))?;
        self.coefficients
            .try_reserve_exact(capacity)
            .map_err(|_| MediaError::Invalid("CTC resampler kernel allocation failed"))?;
        self.phases
            .try_reserve_exact(self.output as usize)
            .map_err(|_| MediaError::Invalid("CTC resampler phase allocation failed"))?;
        for phase in 0..self.output {
            let numerator = phase * self.original;
            let first = (numerator / self.output) as i64 - self.width;
            let end = ceil_div(numerator, self.output) as i64 + self.width + 1;
            let offset = self.coefficients.len();
            for index in first..end {
                let t = ((index as f64 / self.original as f64 - phase as f64 / self.output as f64)
                    * base)
                    .clamp(-(FILTER_WIDTH as f64), FILTER_WIDTH as f64);
                let window = (t * std::f64::consts::PI / FILTER_WIDTH as f64 / 2.0)
                    .cos()
                    .powi(2);
                let angle = t * std::f64::consts::PI;
                let sinc = if angle == 0.0 {
                    1.0
                } else {
                    angle.sin() / angle
                };
                self.coefficients
                    .push((sinc * window * (base / self.original as f64)) as f32);
            }
            self.phases.push(Phase {
                first,
                offset,
                len: (end - first) as usize,
            });
        }
        Ok(())
    }

    fn source_window(
        &mut self,
        start: u64,
        end: u64,
        control: &ProcessControl,
    ) -> Result<Vec<f32>> {
        let count = usize::try_from(end - start)
            .map_err(|_| MediaError::Invalid("CTC PCM window allocation overflow"))?;
        let mut samples = Vec::new();
        samples
            .try_reserve_exact(count)
            .map_err(|_| MediaError::Invalid("CTC PCM window allocation failed"))?;
        let channels = usize::from(self.info.channels);
        self.file.seek(SeekFrom::Start(
            self.info.data_offset + start * channels as u64 * 2,
        ))?;
        let mut buffer = [0_u8; 16 * 1024];
        while samples.len() < count {
            if control.is_cancelled() {
                return Err(MediaError::Cancelled);
            }
            let frames = (count - samples.len()).min(buffer.len() / (channels * 2));
            let bytes = frames * channels * 2;
            self.file.read_exact(&mut buffer[..bytes])?;
            for frame in buffer[..bytes].chunks_exact(channels * 2) {
                let first = f32::from(i16::from_le_bytes([frame[0], frame[1]]));
                let mono = if channels == 2 {
                    (first + f32::from(i16::from_le_bytes([frame[2], frame[3]]))) / 2.0
                } else {
                    first
                };
                samples.push(mono / 32768.0);
            }
        }
        Ok(samples)
    }

    /// Read the global 16kHz half-open interval. Only its source support is
    /// buffered, and zero extension applies at actual file edges, not each read.
    pub fn read_window(
        &mut self,
        start: u64,
        end: u64,
        control: &ProcessControl,
    ) -> Result<Vec<f32>> {
        if control.is_cancelled() {
            return Err(MediaError::Cancelled);
        }
        if start > end || end > self.frames || end - start > MAX_WINDOW_FRAMES {
            return Err(MediaError::Invalid("invalid or oversized CTC PCM window"));
        }
        if start == end {
            return Ok(Vec::new());
        }
        if self.info.sample_rate_hz == OUTPUT_RATE_HZ as u32 {
            return self.source_window(start, end, control);
        }
        // RIFF limits, accepted rate limits and the maximum output window keep
        // these products and the signed support endpoints inside i64/u64.
        let source_start =
            ((start * self.original / self.output) as i64 - self.width).max(0) as u64;
        let source_end = (ceil_div((end - 1) * self.original, self.output) + self.width as u64 + 1)
            .min(self.info.frames);
        let samples = self.source_window(source_start, source_end, control)?;
        let mut result = Vec::new();
        result
            .try_reserve_exact((end - start) as usize)
            .map_err(|_| MediaError::Invalid("CTC output window allocation failed"))?;
        for global in start..end {
            if (global - start).is_multiple_of(1024) && control.is_cancelled() {
                return Err(MediaError::Cancelled);
            }
            let phase = &self.phases[(global % self.output) as usize];
            let base = (global / self.output * self.original) as i64 + phase.first;
            let coefficients = &self.coefficients[phase.offset..phase.offset + phase.len];
            let mut sum = 0.0_f32;
            for (index, coefficient) in coefficients.iter().enumerate() {
                let source = base + index as i64;
                if source >= source_start as i64 && source < source_end as i64 {
                    sum += samples[(source - source_start as i64) as usize] * coefficient;
                }
            }
            result.push(sum);
        }
        if control.is_cancelled() {
            return Err(MediaError::Cancelled);
        }
        Ok(result)
    }
}
