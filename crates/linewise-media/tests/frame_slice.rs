use linewise_media::{checksum, process, wav, MediaError, Result};
#[path = "../src/frame_slice.rs"]
mod frame_slice;
use frame_slice::{AudioLayer, FrameRange};
use std::path::{Path, PathBuf};
fn root() -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/frame-slice-tests")
        .join(format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    std::fs::create_dir_all(&root).unwrap();
    root
}
fn fixture(path: &Path) -> Vec<u8> {
    let channels = 2_u16;
    let rate = 44_100_u32;
    let frames = 4000_u32;
    let mut bytes = Vec::new();
    bytes.extend(b"RIFF");
    bytes.extend((36 + frames * 4).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16_u32.to_le_bytes());
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(channels.to_le_bytes());
    bytes.extend(rate.to_le_bytes());
    bytes.extend((rate * 4).to_le_bytes());
    bytes.extend(4_u16.to_le_bytes());
    bytes.extend(16_u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend((frames * 4).to_le_bytes());
    for i in 0..frames {
        bytes.extend((i as i16).to_le_bytes());
        bytes.extend((-(i as i16)).to_le_bytes());
    }
    std::fs::write(path, &bytes).unwrap();
    bytes
}
#[test]
fn exact_stereo_frame_range_preserves_source_and_rejects_changed_derivative() {
    let root = root();
    let source = root.join("原轨🧭.wav");
    let clip = root.join("单句.wav");
    let original = fixture(&source);
    let control = process::ProcessControl::default();
    let hash = checksum::file_sha256(&source, &control).unwrap();
    let report = frame_slice::slice(
        &source,
        &clip,
        FrameRange {
            start_frame: 7,
            end_frame: 1111,
        },
        AudioLayer::Raw,
        &hash,
        &control,
    )
    .unwrap();
    let output = std::fs::read(&clip).unwrap();
    assert_eq!(&output[44..], &original[44 + 7 * 4..44 + 1111 * 4]);
    assert_eq!(report.clip_frames, 1104);
    assert_eq!(report.source_frames, 4000);
    assert_eq!(std::fs::read(&source).unwrap(), original);
    let mut tampered = output;
    tampered[44] ^= 1;
    std::fs::write(&clip, tampered).unwrap();
    assert!(frame_slice::verify(&source, &clip, &report, &control).is_err());
}
#[test]
fn adjacent_millisecond_intervals_use_one_boundary_without_duplicate_frames() {
    assert_eq!(
        FrameRange::from_ms(0, 1, 44_100).unwrap(),
        FrameRange {
            start_frame: 0,
            end_frame: 45
        }
    );
    let left = FrameRange::from_ms(1, 5, 44_100).unwrap();
    let right = FrameRange::from_ms(5, 20, 44_100).unwrap();
    assert_eq!(
        left,
        FrameRange {
            start_frame: 45,
            end_frame: 221
        }
    );
    assert_eq!(
        right,
        FrameRange {
            start_frame: 221,
            end_frame: 882
        }
    );
    assert!(FrameRange::from_ms(u64::MAX - 1, u64::MAX, u32::MAX).is_err());
    assert!(FrameRange::from_ms(1, 1, 44_100).is_err());
}
#[test]
fn invalid_cancelled_stale_and_existing_outputs_never_replace_main_track() {
    let root = root();
    let source = root.join("source.wav");
    let original = fixture(&source);
    let control = process::ProcessControl::default();
    let hash = checksum::file_sha256(&source, &control).unwrap();
    for range in [
        FrameRange {
            start_frame: 0,
            end_frame: 0,
        },
        FrameRange {
            start_frame: 2,
            end_frame: 1,
        },
        FrameRange {
            start_frame: 0,
            end_frame: 4001,
        },
    ] {
        assert!(frame_slice::slice(
            &source,
            &root.join("invalid.wav"),
            range,
            AudioLayer::Clean,
            &hash,
            &control
        )
        .is_err());
    }
    let range = FrameRange {
        start_frame: 0,
        end_frame: 4000,
    };
    assert!(frame_slice::slice(&source, &source, range, AudioLayer::Raw, &hash, &control).is_err());
    assert!(frame_slice::slice(
        &source,
        &root.join("stale.wav"),
        range,
        AudioLayer::Raw,
        &"0".repeat(64),
        &control
    )
    .is_err());
    let cancelled = process::ProcessControl::default();
    cancelled.cancel();
    assert!(matches!(
        frame_slice::slice(
            &source,
            &root.join("cancel.wav"),
            range,
            AudioLayer::Raw,
            &hash,
            &cancelled
        ),
        Err(MediaError::Cancelled)
    ));
    assert!(!root.join("cancel.wav").exists());
    assert!(!root.join("invalid.wav").exists());
    assert_eq!(std::fs::read(&source).unwrap(), original);
}
