//! Actual PCM rendering/SQLite, declared acoustic evidence. No models/network.
use super::*;
use crate::{assemble, WiringSpec};
use linewise_app::playback::{PlaybackIntent, SavePlaybackRequest};
use linewise_core::{
    acoustic_boundary::{AcousticBoundaries, BoundaryPolicy, SentencePlaybackRange, TimeRange},
    execution::{Material, SentenceAnalysis},
    playback::PlaybackMode,
    timing::WordSpanRange,
    EditOp, EditOpKind, EditScript, Reason, Span, Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::transport::UnconfiguredProvider;
use linewise_storage::SqliteStores;
use std::sync::Arc;

struct Fixture {
    root: PathBuf,
    pcm: PathBuf,
    app: App,
    materials: Arc<dyn linewise_core::ports::MaterialRepo>,
}
impl Fixture {
    fn new() -> Self {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "omp-acoustic-media-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        let pcm = root.join("input.wav");
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&32036_u32.to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&16000_u32.to_le_bytes());
        bytes.extend_from_slice(&32000_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&32000_u32.to_le_bytes());
        for _ in 0..16000 {
            bytes.extend_from_slice(&1200_i16.to_le_bytes());
        }
        std::fs::write(&pcm, bytes).unwrap();
        let stores = SqliteStores::open(root.join("state.sqlite")).unwrap();
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![SubtitleCue {
                id: 0,
                start_ms: 100,
                end_ms: 900,
                end_estimated: false,
                text: "Um hello.".into(),
                words: vec![
                    WordSpan {
                        start_ms: 100,
                        end_ms: 400,
                        text: "Um".into(),
                        confidence: Some(1.0),
                    },
                    WordSpan {
                        start_ms: 500,
                        end_ms: 900,
                        text: "hello.".into(),
                        confidence: Some(1.0),
                    },
                ],
            }],
        };
        stores
            .materials
            .put(&Material {
                material_id: "course".into(),
                source_hash: content_hash(b"Um hello."),
                processing_fingerprint: content_hash(b"declared alignment v1"),
                sentences: linewise_core::segment_cues(&raw.cues, &[vec![0]]).unwrap(),
                raw: raw.clone(),
                linear: raw,
            })
            .unwrap();
        let materials = stores.materials.clone();
        let app = assemble(WiringSpec {
            stores,
            provider: Arc::new(UnconfiguredProvider),
        });
        Self {
            root,
            pcm,
            app,
            materials,
        }
    }
    fn render(&self) -> MediaAssets {
        attach_pcm(
            &self.app,
            "course",
            &self.pcm,
            &self.root.join("media"),
            &ProcessControl::default(),
        )
        .unwrap()
    }
    fn seal_declared_ranges(&self) -> MediaAssets {
        let mut assets = self.render();
        assets.acoustic_boundaries = Some(AcousticBoundaries {
            recipe: "declared-test-vad".into(),
            model_sha256: "a".repeat(64),
            policy: BoundaryPolicy::default(),
            sentences: vec![SentencePlaybackRange {
                evidence: TimeRange {
                    start_ms: 100,
                    end_ms: 900,
                },
                playback: TimeRange {
                    start_ms: 0,
                    end_ms: 1000,
                },
                issues: vec![],
            }],
        });
        assets.acoustic_media_identity = Some(
            acoustic_media_identity(
                &self.app,
                "course",
                Path::new(&assets.raw_audio_path),
                &ProcessControl::default(),
            )
            .unwrap(),
        );
        self.app.register_media(&assets).unwrap();
        assets
    }
    fn apply_grounded_cleanup(&self) {
        let material = self.app.material("course").unwrap().unwrap();
        let script = EditScript {
            schema_version: 2,
            ops: vec![
                EditOp {
                    op: EditOpKind::Delete,
                    src_span: Span { start: 0, end: 2 },
                    new_text: None,
                    ts: Some(WordSpanRange {
                        from_word: 0,
                        to_word: 1,
                    }),
                    grounded: Some(true),
                    reason: Some(Reason::Filler),
                },
                EditOp {
                    op: EditOpKind::Keep,
                    src_span: Span { start: 2, end: 9 },
                    new_text: None,
                    ts: None,
                    grounded: None,
                    reason: None,
                },
            ],
        };
        linewise_core::validate::validate_edit_script("Um hello.", &script).unwrap();
        self.materials
            .save_analysis(&SentenceAnalysis {
                word_timing_policy: None,
                sentence_id: material.sentence_ids()[0].clone(),
                script: Some(script),
                target_language: "zh".into(),
                translation: "你好".into(),
                translation_source_hash: None,
                fallback_reason: None,
            })
            .unwrap();
        assert_eq!(self.app.audio_plan("course").unwrap().spans.len(), 1);
    }
}

#[test]
fn cleanup_rerender_failure_retry_and_cold_open_preserve_sealed_ranges_and_bookmark() {
    let fixture = Fixture::new();
    let first = fixture.seal_declared_ranges();
    let original = fixture.app.material("course").unwrap().unwrap();
    fixture
        .app
        .save_playback(SavePlaybackRequest {
            request_id: "019a0000-0000-7000-8000-000000001881".into(),
            material_id: "course".into(),
            sentence_id: original.sentence_ids()[0].clone(),
            position_ms: 50,
            mode: PlaybackMode::Intensive,
            pending_mode: None,
            rate: 1.0,
            now_ms: 100,
        })
        .unwrap();
    fixture.apply_grounded_cleanup();
    let blocked_root = fixture.root.join("blocked");
    std::fs::write(&blocked_root, b"owned deterministic media IO failure").unwrap();
    let request = || AttachAudioRequest {
        request_id: "019a0000-0000-7000-8000-000000001882".into(),
        material_id: "course".into(),
        source_path: None,
        workspace_dir: blocked_root.to_string_lossy().into_owned(),
        ffmpeg_path: None,
        ffprobe_path: None,
        source_media_path: None,
    };
    assert!(attach_audio_request(&fixture.app, request(), 101).is_err());
    assert_eq!(fixture.app.media_assets("course").unwrap().unwrap(), first);
    std::fs::remove_file(&blocked_root).unwrap();
    // Same UUID/input after the local IO repair, with no model/provider present.
    let rebuilt = attach_audio_request(&fixture.app, request(), 102).unwrap();
    assert_ne!(first.rendered_sha256, rebuilt.rendered_sha256);
    assert_eq!(first.acoustic_boundaries, rebuilt.acoustic_boundaries);
    assert_eq!(
        first.acoustic_media_identity,
        rebuilt.acoustic_media_identity
    );
    assert_eq!(fixture.app.material("course").unwrap().unwrap(), original);
    assert_eq!(
        rebuilt.contract.source_pcm_samples,
        rebuilt.contract.rendered_pcm_samples
    );
    assert_eq!(rebuilt.contract.mute_spans.spans.len(), 1);
    let after = attach_audio_request(&fixture.app, request(), 103).unwrap();
    assert_eq!(after, rebuilt);
    let fixture_root = fixture.root.clone();
    drop(fixture);
    let stores = SqliteStores::open(fixture_root.join("state.sqlite")).unwrap();
    let app = assemble(WiringSpec {
        stores,
        provider: Arc::new(UnconfiguredProvider),
    });
    assert_eq!(app.media_assets("course").unwrap().unwrap(), rebuilt);
    let playback = app.playback("course", PlaybackIntent::Snapshot {}).unwrap();
    assert_eq!(
        (playback.start_ms, playback.end_ms, playback.position_ms),
        (0, 1000, 50)
    );
    assert!(!playback.playing);
    drop(app);
    assert_eq!(fixture_root.parent(), Some(std::env::temp_dir().as_path()));
    std::fs::remove_dir_all(fixture_root).unwrap();
}

#[test]
fn different_pcm_or_original_word_evidence_does_not_inherit_ranges() {
    for changed_pcm in [true, false] {
        let fixture = Fixture::new();
        let first = fixture.seal_declared_ranges();
        if changed_pcm {
            // Same rate/frames/timeline and same input path, different real sample.
            let mut bytes = std::fs::read(&fixture.pcm).unwrap();
            bytes[44] ^= 1;
            std::fs::write(&fixture.pcm, bytes).unwrap();
        } else {
            // The cue envelope remains identical; even an interior word clock
            // change must invalidate the old acoustic evidence version.
            let mut material = fixture.app.material("course").unwrap().unwrap();
            material.raw.cues[0].words[0].end_ms = 390;
            material.linear.cues[0].words[0].end_ms = 390;
            material.sentences[0].words[0].end_ms = 390;
            fixture.materials.put(&material).unwrap();
        }
        // Exercise the existing media reuse fast path as well: it must not
        // bypass evidence invalidation just because the mute plan is unchanged.
        let pcm_hash = file_sha256(&fixture.pcm, &ProcessControl::default()).unwrap();
        crate::alignment::attach_text_media(
            &fixture.app,
            &linewise_app::contract::CommandResult {
                material_id: "course".into(),
                sentence_count: 1,
            },
            &fixture.pcm,
            &pcm_hash,
            &fixture.pcm,
            &fixture.root.join("media"),
        )
        .unwrap();
        let rebuilt = fixture.app.media_assets("course").unwrap().unwrap();
        assert!(first.acoustic_boundaries.is_some());
        assert!(rebuilt.acoustic_boundaries.is_none());
        assert!(rebuilt.acoustic_media_identity.is_none());
        let root = fixture.root.clone();
        drop(fixture);
        assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn legacy_unbound_ranges_are_not_promoted_to_verified_identity_on_rerender() {
    let fixture = Fixture::new();
    let mut legacy = fixture.seal_declared_ranges();
    legacy.acoustic_media_identity = None;
    fixture.app.register_media(&legacy).unwrap();
    let rebuilt = fixture.render();
    assert!(rebuilt.acoustic_boundaries.is_none());
    assert!(rebuilt.acoustic_media_identity.is_none());
    let root = fixture.root.clone();
    drop(fixture);
    assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn legacy_media_json_bytes_stay_unchanged_when_identity_is_absent() {
    let old = br#"{"source_media_path":null,"material_id":"c","raw_audio_path":"raw.wav","clean_audio_path":"clean.wav","rendered_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","contract":{"source_pcm_samples":16000,"rendered_pcm_samples":16000,"sample_rate_hz":16000,"mute_spans":{"spans":[]}}}"#;
    let media: MediaAssets = serde_json::from_slice(old).unwrap();
    assert!(media.acoustic_media_identity.is_none());
    assert_eq!(serde_json::to_vec(&media).unwrap(), old);
}
