//! Real tiny PCM files, no model, process, ONNX session or network.
use linewise_media::{
    ctc_pcm::{Pcm16kReader, MAX_WINDOW_FRAMES},
    process::ProcessControl,
    MediaError,
};
use std::{fs::File, io::Write, path::PathBuf, sync::atomic::Ordering};

struct Wave {
    path: PathBuf,
}
impl Wave {
    fn new(rate: u32, channels: u16, samples: &[i16]) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "linewise-ctc-pcm-{}-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = std::io::BufWriter::new(
            File::options()
                .write(true)
                .create_new(true)
                .open(&path)
                .unwrap(),
        );
        let size = samples.len() as u32 * 2;
        file.write_all(b"RIFF").unwrap();
        file.write_all(&(36 + size).to_le_bytes()).unwrap();
        file.write_all(b"WAVEfmt ").unwrap();
        file.write_all(&16_u32.to_le_bytes()).unwrap();
        file.write_all(&1_u16.to_le_bytes()).unwrap();
        file.write_all(&channels.to_le_bytes()).unwrap();
        file.write_all(&rate.to_le_bytes()).unwrap();
        file.write_all(&(rate * u32::from(channels) * 2).to_le_bytes())
            .unwrap();
        file.write_all(&(channels * 2).to_le_bytes()).unwrap();
        file.write_all(&16_u16.to_le_bytes()).unwrap();
        file.write_all(b"data").unwrap();
        file.write_all(&size.to_le_bytes()).unwrap();
        for sample in samples {
            file.write_all(&sample.to_le_bytes()).unwrap();
        }
        file.flush().unwrap();
        file.get_ref().sync_all().unwrap();
        Self { path }
    }
}
impl Drop for Wave {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[test]
fn verified_file_handle_is_consumed_without_assuming_its_current_cursor() {
    use std::io::{Seek, SeekFrom};
    let wave = Wave::new(22050, 1, &vec![1234; 2205]);
    let mut file = File::open(&wave.path).unwrap();
    file.seek(SeekFrom::Start(61)).unwrap();
    let mut retained = Pcm16kReader::from_file(file).unwrap();
    let mut by_path = Pcm16kReader::open(&wave.path).unwrap();
    assert_eq!(retained.frames(), by_path.frames());
    let frames = retained.frames();
    assert_eq!(
        retained
            .read_window(0, frames, &ProcessControl::default())
            .unwrap(),
        by_path
            .read_window(0, frames, &ProcessControl::default())
            .unwrap()
    );
}

#[test]
fn native_rate_channel_mean_and_signed_pcm_scale_are_exact() {
    let wave = Wave::new(16000, 2, &[-32768, 32767, -16384, -16384, 123, 321]);
    let mut reader = Pcm16kReader::open(&wave.path).unwrap();
    assert_eq!(reader.frames(), 3);
    assert_eq!(
        reader
            .read_window(0, 3, &ProcessControl::default())
            .unwrap(),
        vec![-0.5 / 32768.0, -0.5, 222.0 / 32768.0]
    );
    assert!(reader
        .read_window(3, 3, &ProcessControl::default())
        .unwrap()
        .is_empty());
}

#[test]
fn ceil_lengths_zero_and_supported_rate_edges_do_not_pad_to_a_window() {
    for rate in [8000_u32, 16000, 22050, 44100, 48000, 191999, 192000] {
        let wave = Wave::new(rate, 1, &vec![0; 101]);
        let mut reader = Pcm16kReader::open(&wave.path).unwrap();
        let expected = (101_u64 * 16000).div_ceil(u64::from(rate));
        assert_eq!(reader.frames(), expected, "rate {rate}");
        assert_eq!(
            reader
                .read_window(0, expected, &ProcessControl::default())
                .unwrap(),
            vec![0.0; expected as usize]
        );
    }
}

#[test]
fn interior_constant_matches_finite_hann_gain_and_zero_extended_file_edges() {
    let samples = vec![16384; 48000];
    let wave = Wave::new(48000, 1, &samples);
    let mut reader = Pcm16kReader::open(&wave.path).unwrap();
    let data = reader
        .read_window(0, reader.frames(), &ProcessControl::default())
        .unwrap();
    // TorchAudio's finite Hann kernel has no DC-renormalization step. For this
    // rate its gain is ~1.00046588, so demanding exactly .5 would change the
    // algorithm. Compare with the independent dense-kernel oracle instead.
    let reference = dense_sample(&samples, 1, 48000, 2000);
    assert!((reference - 0.500_233_05).abs() < 0.000_000_1);
    for sample in &data[20..data.len() - 20] {
        assert!((sample - reference).abs() < 0.000_001);
    }
    // Zero padding is at the file edge: no repeated/clamped first source sample.
    assert!(data[0] > 0.2 && data[0] < 0.4);
    assert!(data.iter().all(|s| s.is_finite()));
}

#[test]
fn impulse_peak_retains_absolute_time_when_requested_from_an_offset_window() {
    let mut samples = vec![0; 4410];
    samples[441] = 32767;
    let wave = Wave::new(44100, 1, &samples);
    let mut reader = Pcm16kReader::open(&wave.path).unwrap();
    let all = reader
        .read_window(0, reader.frames(), &ProcessControl::default())
        .unwrap();
    let peak = all
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .unwrap()
        .0;
    assert_eq!(peak, 160); // 441 / 44100 == 160 / 16000 seconds.
    assert_eq!(
        reader
            .read_window(151, 177, &ProcessControl::default())
            .unwrap(),
        all[151..177]
    );
}

// Independent dense conv1d-index oracle (not the compressed phase representation).
// Test a handful of samples, including both real file edges, without Torch/model.
fn dense_sample(samples: &[i16], channels: usize, rate: u32, output_index: usize) -> f32 {
    fn gcd(mut a: usize, mut b: usize) -> usize {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    }
    let divisor = gcd(rate as usize, 16000);
    let original = rate as usize / divisor;
    let output = 16000 / divisor;
    let base = original.min(output) as f64 * 0.99;
    let width = (6.0 * original as f64 / base).ceil() as isize;
    let phase = output_index % output;
    let block = output_index / output;
    let mut sum = 0.0_f32;
    for index in -width..original as isize + width {
        let t = ((index as f64 / original as f64 - phase as f64 / output as f64) * base)
            .clamp(-6.0, 6.0);
        let angle = t * std::f64::consts::PI;
        let sinc = if angle == 0.0 {
            1.0
        } else {
            angle.sin() / angle
        };
        let window = (angle / 12.0).cos().powi(2);
        let coefficient = (sinc * window * base / original as f64) as f32;
        let source = block as isize * original as isize + index;
        if source >= 0 && (source as usize) < samples.len() / channels {
            let sample = &samples[source as usize * channels..(source as usize + 1) * channels];
            let mono =
                sample.iter().map(|s| f32::from(*s)).sum::<f32>() / channels as f32 / 32768.0;
            sum += mono * coefficient;
        }
    }
    sum
}

#[test]
fn stereo_44100_matches_dense_global_kernel_and_arbitrary_reads_join_exactly() {
    let samples = (0..44101)
        .flat_map(|i| {
            [
                ((i * 73 % 20000) - 10000) as i16,
                ((i * 31 % 22000) - 11000) as i16,
            ]
        })
        .collect::<Vec<_>>();
    let wave = Wave::new(44100, 2, &samples);
    let mut reader = Pcm16kReader::open(&wave.path).unwrap();
    let length = reader.frames();
    let all = reader
        .read_window(0, length, &ProcessControl::default())
        .unwrap();
    let mut joined = Vec::new();
    for range in [0..1, 1..157, 157..313, 313..15999, 15999..length] {
        joined.extend(
            reader
                .read_window(range.start, range.end, &ProcessControl::default())
                .unwrap(),
        );
    }
    assert_eq!(joined, all);
    for index in [0, 1, 157, 313, 15999, length as usize - 1] {
        assert!((all[index] - dense_sample(&samples, 2, 44100, index)).abs() < 0.000001);
    }
}

#[test]
fn cancellation_range_limit_and_unsupported_format_are_explicit_errors() {
    let wave = Wave::new(16000, 1, &vec![0; (MAX_WINDOW_FRAMES + 1) as usize]);
    let mut reader = Pcm16kReader::open(&wave.path).unwrap();
    let control = ProcessControl::default();
    assert!(reader
        .read_window(0, MAX_WINDOW_FRAMES + 1, &control)
        .is_err());
    assert!(reader.read_window(2, 1, &control).is_err());
    assert!(reader
        .read_window(0, reader.frames() + 1, &control)
        .is_err());
    control.cancel();
    assert!(matches!(
        reader.read_window(0, 10, &control),
        Err(MediaError::Cancelled)
    ));
    assert!(matches!(
        reader.read_window(0, 0, &control),
        Err(MediaError::Cancelled)
    ));
    for (rate, channels) in [(7999, 1), (192001, 1), (16000, 3)] {
        let wave = Wave::new(rate, channels, &vec![0; channels as usize * 3]);
        assert!(Pcm16kReader::open(&wave.path).is_err());
    }
}
