use linewise_core::mute::{MuteReason, MuteSpan, MuteSpans};
use linewise_media::{
    process::ProcessControl,
    runtime::{FfmpegRuntime, MediaRuntime},
    speech::parse_whisper_response,
    wav::{inspect, PcmWavRenderer},
    MediaError,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);
struct Sandbox(PathBuf);
impl Sandbox {
    fn new() -> Self {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/media-tests")
            .join(format!(
                "{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&directory).unwrap();
        Self(directory)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture(rate: u32, channels: u16, frames: u32) -> Vec<u8> {
    let bytes = frames * channels as u32 * 2;
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + bytes).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(channels.to_le_bytes());
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * channels as u32 * 2).to_le_bytes());
    wav.extend((channels * 2).to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(bytes.to_le_bytes());
    for index in 0..frames {
        for channel in 0..channels {
            wav.extend(
                (if (index + channel as u32).is_multiple_of(2) {
                    12000_i16
                } else {
                    -12000_i16
                })
                .to_le_bytes(),
            );
        }
    }
    wav
}
fn spans(start_ms: u64, end_ms: u64) -> MuteSpans {
    MuteSpans {
        spans: vec![MuteSpan {
            start_ms,
            end_ms,
            reason: MuteReason::Filler,
        }],
    }
}

#[test]
fn streaming_render_preserves_stereo_timeline_and_exact_zero_samples() {
    let dir = Sandbox::new();
    let source = dir.path("原始.wav");
    let target = dir.path("处理.wav");
    let original = fixture(48000, 2, 48000);
    fs::write(&source, &original).unwrap();
    let report = PcmWavRenderer::render(
        &source,
        &target,
        &spans(300, 700),
        30,
        &ProcessControl::default(),
    )
    .unwrap();
    assert!(report.contract.verify_length_unchanged());
    assert!(report.contract.verify_mute_spans());
    assert_eq!(report.verified_zero_frames, 19200);
    assert_eq!(report.channels, 2);
    let rendered = fs::read(&target).unwrap();
    assert_eq!(
        report.file_sha256,
        linewise_core::cachekey::content_hash(&rendered)
    );
    assert_eq!(rendered.len(), original.len());
    assert_eq!(fs::read(&source).unwrap(), original);
    let info = inspect(&target).unwrap();
    assert_eq!(info.frames, 48000);
    for frame in 0..48000_usize {
        let range = 44 + frame * 4..44 + frame * 4 + 4;
        if (14400..33600).contains(&frame) {
            assert_eq!(&rendered[range], &[0; 4]);
        } else if !(12960..35040).contains(&frame) {
            assert_eq!(&rendered[range.clone()], &original[range]);
        }
    }
    // Protection fades attenuate, rather than deleting or shifting neighboring frames.
    let edge = i16::from_le_bytes(
        rendered[44 + 14399 * 4..44 + 14399 * 4 + 2]
            .try_into()
            .unwrap(),
    );
    assert!(edge.abs() < 20);
}

#[test]
fn persisted_artifact_tampering_fails_zero_verification_and_changes_checksum() {
    use std::io::{Seek, SeekFrom, Write};
    let dir = Sandbox::new();
    let source = dir.path("source.wav");
    let target = dir.path("target.wav");
    fs::write(&source, fixture(16000, 1, 16000)).unwrap();
    let control = ProcessControl::default();
    let report = PcmWavRenderer::render(&source, &target, &spans(300, 700), 30, &control).unwrap();
    let info = inspect(&target).unwrap();
    let mut file = fs::OpenOptions::new().write(true).open(&target).unwrap();
    file.seek(SeekFrom::Start(info.data_offset + 8000 * 2))
        .unwrap();
    file.write_all(&1_i16.to_le_bytes()).unwrap();
    drop(file);
    assert!(linewise_media::wav::verify_rendered(&target, &report.contract, &control).is_err());
    assert_ne!(
        linewise_media::checksum::file_sha256(&target, &control).unwrap(),
        report.file_sha256
    );
}

#[test]
fn empty_plan_is_bitwise_copy_and_existing_files_cannot_be_overwritten() {
    let dir = Sandbox::new();
    let source = dir.path("source.wav");
    let target = dir.path("target.wav");
    let original = fixture(16000, 1, 16000);
    fs::write(&source, &original).unwrap();
    PcmWavRenderer::render(
        &source,
        &target,
        &MuteSpans::default(),
        30,
        &ProcessControl::default(),
    )
    .unwrap();
    assert_eq!(fs::read(&target).unwrap(), original);
    assert!(PcmWavRenderer::render(
        &source,
        &source,
        &spans(200, 300),
        30,
        &ProcessControl::default()
    )
    .is_err());
    assert!(PcmWavRenderer::render(
        &source,
        &target,
        &spans(200, 300),
        30,
        &ProcessControl::default()
    )
    .is_err());
    assert_eq!(fs::read(&source).unwrap(), original);
}

#[test]
fn invalid_plan_and_cancel_leave_no_artifact() {
    let dir = Sandbox::new();
    let source = dir.path("source.wav");
    let target = dir.path("target.wav");
    fs::write(&source, fixture(16000, 1, 16000)).unwrap();
    assert!(PcmWavRenderer::render(
        &source,
        &target,
        &spans(200, 1100),
        30,
        &ProcessControl::default()
    )
    .is_err());
    let control = ProcessControl::default();
    control.cancel();
    assert!(matches!(
        PcmWavRenderer::render(&source, &target, &spans(200, 300), 30, &control),
        Err(MediaError::Cancelled)
    ));
    assert!(!target.exists());
    let mut malformed = fixture(16000, 1, 16000);
    malformed.truncate(100);
    fs::write(&source, malformed).unwrap();
    assert!(inspect(&source).is_err());
}

#[test]
fn whisper_parsing_requires_valid_word_evidence_and_retains_raw_bytes() {
    let raw = br#"{"language":"en","segments":[{"start":0.0,"end":1.0,"text":" hi","words":[{"word":" hi","start":0.1,"end":0.7,"probability":0.9}]}]}"#;
    let transcript = parse_whisper_response(raw).unwrap();
    assert_eq!(transcript.cues[0].words[0].start_ms, 100);
    assert_eq!(transcript.cues[0].text, " hi");
    let corrupt = String::from_utf8(raw.to_vec())
        .unwrap()
        .replace("0.7", "2.0");
    assert!(parse_whisper_response(corrupt.as_bytes()).is_err());
    assert!(parse_whisper_response(br#"{"language":"en","segments":[{"start":0.0,"end":1.0,"text":"hi","words":[{"word":"hi","start":0.1,"end":0.7,"probability":2.0}]}]}"#).is_err());
}

#[test]
#[ignore = "requires explicit local FFmpeg executable paths"]
fn actual_ffmpeg_extracts_local_audio_and_rendered_output_decodes() {
    let executable = std::env::var_os("LINEWISE_FFMPEG").expect("set ffmpeg executable");
    let ffprobe = std::env::var_os("LINEWISE_FFPROBE").expect("set companion ffprobe");
    let runtime = FfmpegRuntime {
        ffmpeg: executable.into(),
        ffprobe: ffprobe.into(),
    };
    let dir = Sandbox::new();
    let source = dir.path("source.wav");
    let extracted = dir.path("mono.wav");
    let clean = dir.path("clean.wav");
    fs::write(&source, fixture(48000, 2, 48000)).unwrap();
    let info = runtime.probe(&source, &ProcessControl::default()).unwrap();
    assert_eq!(info.duration_ms, 1000);
    assert_eq!(info.channels, 2);
    let pcm = runtime
        .extract_pcm(&source, &extracted, &ProcessControl::default())
        .unwrap();
    assert_eq!(
        (pcm.sample_rate_hz, pcm.channels, pcm.frames),
        (16000, 1, 16000)
    );
    PcmWavRenderer::render(
        &extracted,
        &clean,
        &spans(300, 700),
        30,
        &ProcessControl::default(),
    )
    .unwrap();
    assert_eq!(
        runtime
            .probe(&clean, &ProcessControl::default())
            .unwrap()
            .duration_ms,
        1000
    );
    assert!(runtime
        .extract_pcm(&source, &source, &ProcessControl::default())
        .is_err());
    // A real video container is demuxed locally; only its audio stream is decoded.
    let video = dir.path("local-video.mkv");
    let status = std::process::Command::new(&runtime.ffmpeg)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=32x32:r=1",
            "-i",
        ])
        .arg(&source)
        .args(["-t", "1", "-c:v", "ffv1", "-c:a", "pcm_s16le"])
        .arg(&video)
        .status()
        .unwrap();
    assert!(status.success());
    let original_video = fs::read(&video).unwrap();
    let video_audio = runtime
        .extract_pcm(
            &video,
            &dir.path("video-audio.wav"),
            &ProcessControl::default(),
        )
        .unwrap();
    assert_eq!(video_audio.frames, 16000);
    assert_eq!(fs::read(video).unwrap(), original_video);
    let offset_video = dir.path("offset-video.mp4");
    let status = std::process::Command::new(&runtime.ffmpeg)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=32x32:r=2:duration=2",
            "-itsoffset",
            "0.5",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=1",
            "-t",
            "2",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
            "-b:a",
            "64k",
        ])
        .arg(&offset_video)
        .status()
        .unwrap();
    assert!(status.success());
    let offset_audio = dir.path("offset-audio.wav");
    let clock = runtime
        .extract_pcm(&offset_video, &offset_audio, &ProcessControl::default())
        .unwrap();
    assert_eq!(clock.frames, 32000); // Entire two-second video timeline.
    let bytes = fs::read(offset_audio).unwrap();
    let samples = &bytes[clock.data_offset as usize..];
    assert!(samples[..12800].iter().all(|sample| *sample == 0)); // first 400 ms
    assert!(samples[51200..64000].iter().all(|sample| *sample == 0)); // final 400 ms
    assert!(samples[22400..35200].iter().any(|sample| *sample != 0));
}

#[test]
#[ignore = "runs installed Whisper model against an explicit local speech fixture"]
fn actual_local_whisper_returns_replayable_word_evidence() {
    use linewise_media::speech::{LocalSpeechRuntime, WhisperPythonRuntime};
    let runtime = WhisperPythonRuntime {
        executable: std::env::var_os("LINEWISE_WHISPER")
            .expect("set whisper executable")
            .into(),
        ffmpeg: std::env::var_os("LINEWISE_FFMPEG")
            .expect("set ffmpeg executable")
            .into(),
        model_dir: std::env::var_os("LINEWISE_WHISPER_MODELS")
            .expect("set model directory")
            .into(),
        model: "small".into(),
    };
    let audio =
        PathBuf::from(std::env::var_os("LINEWISE_SPEECH_FIXTURE").expect("set speech fixture"));
    let dir = Sandbox::new();
    let raw = runtime
        .transcribe_raw(
            &audio,
            "en",
            &dir.path("speech-job"),
            &ProcessControl::default(),
        )
        .unwrap();
    let archived = dir.path("response.json");
    fs::write(&archived, &raw).unwrap();
    let parsed = parse_whisper_response(&fs::read(archived).unwrap()).unwrap();
    assert!(!parsed.cues.is_empty());
    assert!(parsed.cues.iter().any(|cue| !cue.words.is_empty()));
    let text = parsed
        .cues
        .iter()
        .map(|cue| cue.text.as_str())
        .collect::<String>()
        .to_lowercase();
    assert!(text.contains("hello"), "speech fixture should say hello");
}

#[test]
#[ignore = "replays a response produced by real Android JNI inference"]
fn actual_android_asr_response_passes_shared_rust_validation() {
    let path = std::env::var_os("LINEWISE_ANDROID_ASR_RESPONSE")
        .expect("set archived Android response path");
    let raw = fs::read(path).unwrap();
    let subtitle = parse_whisper_response(&raw).unwrap();
    assert_eq!(subtitle.lang, "en");
    assert!(subtitle
        .cues
        .iter()
        .any(|cue| cue.text.to_lowercase().contains("hello")));
    assert!(
        subtitle
            .cues
            .iter()
            .map(|cue| cue.words.len())
            .sum::<usize>()
            > 0
    );
}

#[test]
#[ignore = "requires explicit local FFmpeg executable path"]
fn actual_process_timeout_and_cancellation_reap_ffmpeg() {
    use linewise_media::process::capture;
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let executable = std::env::var_os("LINEWISE_FFMPEG").expect("set ffmpeg executable");
    let mut timeout = ProcessControl::default();
    timeout.timeout = Duration::from_millis(120);
    let start = Instant::now();
    let result = capture(
        Command::new(&executable).args([
            "-v", "error", "-f", "lavfi", "-i", "anullsrc", "-f", "null", "-",
        ]),
        &timeout,
        4096,
    );
    assert!(matches!(result, Err(MediaError::Timeout)));
    assert!(start.elapsed() < Duration::from_secs(5));
    let cancellation = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let control = ProcessControl::from_shared_cancel(cancellation.clone());
    let timer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        cancellation.store(true, Ordering::Relaxed);
    });
    let result = capture(
        Command::new(executable).args([
            "-v", "error", "-f", "lavfi", "-i", "anullsrc", "-f", "null", "-",
        ]),
        &control,
        4096,
    );
    timer.join().unwrap();
    assert!(matches!(result, Err(MediaError::Cancelled)));
}

#[test]
#[ignore = "four-hour PCM streaming stress test writes about 922 MB temporarily"]
fn four_hour_streaming_render_keeps_every_frame() {
    use std::io::{BufWriter, Write};
    use std::time::{Duration, Instant};
    let dir = Sandbox::new();
    let source = dir.path("four-hours.wav");
    let target = dir.path("four-hours-clean.wav");
    let frames = 16000_u32 * 14400;
    let bytes = frames * 2;
    let mut header = fixture(16000, 1, 0);
    header[4..8].copy_from_slice(&(bytes + 36).to_le_bytes());
    header[40..44].copy_from_slice(&bytes.to_le_bytes());
    let mut file = BufWriter::new(fs::File::create(&source).unwrap());
    file.write_all(&header).unwrap();
    let chunk: Vec<_> = (0..16000).flat_map(|_| 12000_i16.to_le_bytes()).collect();
    for _ in 0..14400 {
        file.write_all(&chunk).unwrap();
    }
    file.flush().unwrap();
    drop(file);
    let mute = MuteSpans {
        spans: (0..1440)
            .map(|index| MuteSpan {
                start_ms: index * 10000 + 3000,
                end_ms: index * 10000 + 5000,
                reason: MuteReason::Filler,
            })
            .collect(),
    };
    let start = Instant::now();
    let report =
        PcmWavRenderer::render(&source, &target, &mute, 30, &ProcessControl::default()).unwrap();
    let elapsed = start.elapsed();
    eprintln!(
        "4h PCM render + independent zero verification + SHA256: {elapsed:?}, {} frames, {} zero frames",
        report.contract.rendered_pcm_samples, report.verified_zero_frames
    );
    assert_eq!(report.contract.rendered_pcm_samples, frames as u64);
    assert_eq!(report.verified_zero_frames, 1440 * 32000);
    assert_eq!(inspect(&target).unwrap().duration_ms(), 14400000);
    assert!(elapsed < Duration::from_secs(480));
}
