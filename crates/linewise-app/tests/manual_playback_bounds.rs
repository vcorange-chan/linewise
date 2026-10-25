//! Actual private SQLite/owned full PCM; no native device, network or model.
use linewise_app::{
    manual_playback_bounds::{
        AdjustSentenceBoundaryRequest, SaveSentenceBoundaryRequest, SentenceBoundaryDraft,
        SentenceBoundaryReference,
    },
    playback::PlaybackIntent,
    workspace::WorkspaceCommand,
    App, AppError,
};
use linewise_core::{
    cachekey::content_hash,
    execution::{Material, MediaAssets, SentenceChoice},
    mute::{MuteSpans, ProcessedAudioContract},
    playback::PlaybackMode,
    ports::{MaterialRepo, StorageError},
    sentence_playback_bounds::{BoundaryDirection, BoundaryEdge},
    Subtitle, SubtitleCue,
};
use linewise_providers::transport::UnconfiguredProvider;
use std::{path::PathBuf, sync::Arc};
struct Fixture {
    root: PathBuf,
    app: App,
    materials: Arc<dyn MaterialRepo>,
    material: Material,
    media: MediaAssets,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "linewise-manual-boundary-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![
                SubtitleCue {
                    id: 0,
                    start_ms: 1000,
                    end_ms: 2000,
                    text: "First sentence.".into(),
                    words: vec![],
                    end_estimated: false,
                },
                SubtitleCue {
                    id: 1,
                    start_ms: 2200,
                    end_ms: 3200,
                    text: "Second sentence.".into(),
                    words: vec![],
                    end_estimated: false,
                },
            ],
        };
        let material = Material {
            material_id: "manual-course".into(),
            source_hash: content_hash(b"source bytes"),
            processing_fingerprint: content_hash(b"same recipe"),
            sentences: linewise_core::segment_cues(&raw.cues, &[vec![0], vec![1]]).unwrap(),
            linear: raw.clone(),
            raw,
        };
        let samples = 80000u32;
        let mut pcm = b"RIFF".to_vec();
        pcm.extend_from_slice(&(36 + samples * 2).to_le_bytes());
        pcm.extend_from_slice(b"WAVEfmt ");
        pcm.extend_from_slice(&16u32.to_le_bytes());
        pcm.extend_from_slice(&1u16.to_le_bytes());
        pcm.extend_from_slice(&1u16.to_le_bytes());
        pcm.extend_from_slice(&16000u32.to_le_bytes());
        pcm.extend_from_slice(&32000u32.to_le_bytes());
        pcm.extend_from_slice(&2u16.to_le_bytes());
        pcm.extend_from_slice(&16u16.to_le_bytes());
        pcm.extend_from_slice(b"data");
        pcm.extend_from_slice(&(samples * 2).to_le_bytes());
        for _ in 0..samples {
            pcm.extend_from_slice(&1234i16.to_le_bytes());
        }
        std::fs::write(root.join("raw.wav"), &pcm).unwrap();
        std::fs::write(root.join("clean.wav"), &pcm).unwrap();
        let media = MediaAssets {
            acoustic_media_identity: None,
            acoustic_boundaries: None,
            source_media_path: None,
            material_id: material.material_id.clone(),
            raw_audio_path: root.join("raw.wav").to_string_lossy().into_owned(),
            clean_audio_path: root.join("clean.wav").to_string_lossy().into_owned(),
            rendered_sha256: content_hash(&pcm),
            contract: ProcessedAudioContract {
                source_pcm_samples: u64::from(samples),
                rendered_pcm_samples: u64::from(samples),
                sample_rate_hz: 16000,
                mute_spans: MuteSpans::default(),
            },
        };
        let stores = linewise_storage::SqliteStores::open(root.join("private.sqlite")).unwrap();
        let materials = stores.materials.clone();
        materials.put(&material).unwrap();
        materials.save_media_assets(&media).unwrap();
        let app = App::new(stores, Arc::new(UnconfiguredProvider));
        Self {
            root,
            app,
            materials,
            material,
            media,
        }
    }
    fn reference(&self) -> SentenceBoundaryReference {
        SentenceBoundaryReference {
            material_id: self.material.material_id.clone(),
            sentence_id: self.material.sentence_ids()[0].clone(),
        }
    }
    fn changed(&self) -> SentenceBoundaryDraft {
        let draft = self
            .app
            .sentence_boundary_draft(self.reference())
            .unwrap()
            .draft;
        let draft = self
            .app
            .adjust_sentence_boundary(AdjustSentenceBoundaryRequest {
                draft,
                edge: BoundaryEdge::Start,
                direction: BoundaryDirection::Earlier,
            })
            .unwrap()
            .draft;
        self.app
            .adjust_sentence_boundary(AdjustSentenceBoundaryRequest {
                draft,
                edge: BoundaryEdge::End,
                direction: BoundaryDirection::Later,
            })
            .unwrap()
            .draft
    }
    fn save(&self, draft: SentenceBoundaryDraft, ordinal: u8) -> SaveSentenceBoundaryRequest {
        SaveSentenceBoundaryRequest {
            request_id: format!("019a0000-0000-7000-8000-0000000090{ordinal:02}"),
            draft,
            now_ms: 100,
        }
    }
}
#[test]
fn saving_reopening_and_actual_playback_ab_bookmark_use_manual_ranges_without_changing_evidence() {
    let f = Fixture::new();
    let connection = rusqlite::Connection::open(f.root.join("private.sqlite")).unwrap();
    connection.execute("INSERT INTO srs_records(sentence_id,stability,difficulty,lapses,reps,last_review_at,due_at,updated_at) VALUES(?1,1,5,0,1,100,2000,100)",[&f.reference().sentence_id]).unwrap();
    drop(connection);
    let before = f
        .materials
        .review_snapshot(&f.material.material_id)
        .unwrap()
        .unwrap();
    let id = &f.material.material_id;
    f.app
        .playback(
            id,
            PlaybackIntent::Select {
                sentence_id: f.reference().sentence_id,
            },
        )
        .unwrap();
    f.app
        .playback(id, PlaybackIntent::Seek { position_ms: 1500 })
        .unwrap();
    let running = f.app.playback(id, PlaybackIntent::Play {}).unwrap();
    let changed = f.changed();
    assert_eq!((changed.start_ms, changed.end_ms), (700, 2300));
    assert!(!f
        .app
        .adjust_sentence_boundary(AdjustSentenceBoundaryRequest {
            draft: changed.clone(),
            edge: BoundaryEdge::End,
            direction: BoundaryDirection::Later
        })
        .unwrap()
        .warnings
        .is_empty());
    f.app.save_sentence_boundary(f.save(changed, 1)).unwrap();
    assert_eq!(
        f.materials.list().unwrap().len(),
        1,
        "range-only save must not fork an already learned course"
    );
    let connection = rusqlite::Connection::open(f.root.join("private.sqlite")).unwrap();
    let learned: (f64, u64) = connection
        .query_row(
            "SELECT stability,reps FROM srs_records WHERE sentence_id=?1",
            [&f.reference().sentence_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(learned, (1.0, 1));
    drop(connection);

    let view = f.app.playback(id, PlaybackIntent::Snapshot {}).unwrap();
    assert_eq!(view.position_ms, 1500);
    assert!(view.playing);
    assert_eq!(view.mode, PlaybackMode::Continuous);
    assert_ne!(view.generation, running.generation);
    let stale = f
        .app
        .playback(
            id,
            PlaybackIntent::Clock {
                generation: running.generation,
                position_ms: 4900,
            },
        )
        .unwrap();
    assert_eq!(stale.position_ms, 1500);
    f.app
        .playback(
            id,
            PlaybackIntent::Mode {
                mode: PlaybackMode::Intensive,
            },
        )
        .unwrap();
    let now = f.app.playback(id, PlaybackIntent::Play {}).unwrap();
    assert_eq!(now.play_until_ms, Some(2300));
    assert_eq!(
        now.audio_path.as_deref(),
        Some(f.media.clean_audio_path.as_str())
    );
    assert!(f
        .app
        .playback(
            id,
            PlaybackIntent::Loop {
                start_ms: Some(1800),
                end_ms: Some(2250)
            }
        )
        .is_ok());
    f.app
        .playback(
            id,
            PlaybackIntent::Loop {
                start_ms: None,
                end_ms: None,
            },
        )
        .unwrap();
    let bookmark = f
        .app
        .save_playback(linewise_app::playback::SavePlaybackRequest {
            request_id: "019a0000-0000-7000-8000-000000009088".into(),
            material_id: id.clone(),
            sentence_id: f.reference().sentence_id,
            position_ms: 2250,
            mode: PlaybackMode::Intensive,
            pending_mode: None,
            rate: 1.0,
            now_ms: 100,
        })
        .unwrap();
    assert_eq!(
        bookmark.position_ms, 2250,
        "the adjusted tail is valid saved playback, not clamped to the original end"
    );
    let second = f.material.sentence_ids()[1].clone();
    let draft = f
        .app
        .sentence_boundary_draft(SentenceBoundaryReference {
            material_id: id.clone(),
            sentence_id: second.clone(),
        })
        .unwrap()
        .draft;
    let draft = f
        .app
        .adjust_sentence_boundary(AdjustSentenceBoundaryRequest {
            draft,
            edge: BoundaryEdge::Start,
            direction: BoundaryDirection::Earlier,
        })
        .unwrap()
        .draft;
    f.app.save_sentence_boundary(f.save(draft, 8)).unwrap();
    f.app
        .playback(
            id,
            PlaybackIntent::Select {
                sentence_id: second.clone(),
            },
        )
        .unwrap();
    f.app
        .playback(
            id,
            PlaybackIntent::Mode {
                mode: PlaybackMode::Intensive,
            },
        )
        .unwrap();
    let selected = f.app.playback(id, PlaybackIntent::Play {}).unwrap();
    let overlap = f
        .app
        .playback(
            id,
            PlaybackIntent::Clock {
                generation: selected.generation,
                position_ms: 1950,
            },
        )
        .unwrap();
    assert_eq!(
        overlap.sentence_id, second,
        "clock in an expanded overlapping head must retain the explicitly selected sentence"
    );
    assert!(overlap.playing);
    assert_eq!(overlap.start_ms, 1900);
    let after = f.materials.review_snapshot(id).unwrap().unwrap();
    assert_eq!(after.material, before.material);
    assert_eq!(after.analyses, before.analyses);
    assert_eq!(f.app.media_assets(id).unwrap(), Some(f.media.clone()));
    let cold = App::new(
        linewise_storage::SqliteStores::open(f.root.join("private.sqlite")).unwrap(),
        Arc::new(UnconfiguredProvider),
    );
    let course = cold.course(id).unwrap();
    assert_eq!(
        (course.sentences[0].start_ms, course.sentences[0].end_ms),
        (Some(1000), Some(2000))
    );
    assert_eq!(course.sentences[0].playback_bounds.unwrap().end_ms, 2300);
    let selected = cold
        .playback(
            id,
            PlaybackIntent::Select {
                sentence_id: f.reference().sentence_id,
            },
        )
        .unwrap();
    assert_eq!(selected.seek_ms, Some(700));
    let seek = cold
        .playback(id, PlaybackIntent::Seek { position_ms: 750 })
        .unwrap();
    assert!(
        seek.position_in_sentence,
        "slider mapping must use the adjusted head"
    );

    cold.playback(
        id,
        PlaybackIntent::Mode {
            mode: PlaybackMode::Intensive,
        },
    )
    .unwrap();
    let play = cold.playback(id, PlaybackIntent::Play {}).unwrap();
    assert_eq!(play.play_until_ms, Some(2300));
    let end = cold
        .playback(
            id,
            PlaybackIntent::Ended {
                generation: play.generation,
                play_until_ms: 2300,
            },
        )
        .unwrap();
    assert!(!end.playing);
    assert_eq!(end.position_ms, 2300);
    assert_eq!(
        std::fs::read(&f.media.raw_audio_path).unwrap().len(),
        160044,
        "extended range is in the same full original PCM, not a clipped sentence file"
    );
}
#[test]
fn audition_uses_extended_raw_range_and_close_preserves_the_main_course_state() {
    let f = Fixture::new();
    let id = &f.material.material_id;
    f.app
        .playback(
            id,
            PlaybackIntent::Select {
                sentence_id: f.reference().sentence_id,
            },
        )
        .unwrap();
    f.app
        .playback(id, PlaybackIntent::Seek { position_ms: 1500 })
        .unwrap();
    f.app.playback(id, PlaybackIntent::Pause {}).unwrap();
    let main = f.app.playback(id, PlaybackIntent::Snapshot {}).unwrap();
    let before = serde_json::to_value(&main).unwrap();
    let preview = f.app.preview_sentence_boundary(f.changed()).unwrap();
    assert!(!preview.view.playing);
    assert!(!preview.view.progress_dirty);
    assert_eq!(
        preview.view.audio_path.as_deref(),
        Some(f.media.raw_audio_path.as_str())
    );
    assert_eq!(preview.view.play_until_ms, Some(2300));
    let reader = f.app.playback_reader();
    let played = reader
        .command_if_cached(&preview.view.material_id, PlaybackIntent::Play {})
        .unwrap()
        .unwrap();
    assert!(played.playing);
    assert_eq!(played.play_until_ms, Some(2300));
    reader
        .close_alignment_audition(&preview.view.material_id)
        .unwrap();
    assert!(reader
        .command_if_cached(
            &preview.view.material_id,
            PlaybackIntent::Clock {
                generation: played.generation,
                position_ms: 2300
            }
        )
        .unwrap()
        .is_none());
    assert_eq!(
        serde_json::to_value(f.app.playback(id, PlaybackIntent::Snapshot {}).unwrap()).unwrap(),
        before
    );
    assert!(f
        .materials
        .sentence_choice(&f.reference().sentence_id)
        .unwrap()
        .is_none());
}
#[test]
fn uuid_replay_cannot_restore_old_ranges_over_a_newer_save_or_accept_changed_input() {
    let f = Fixture::new();
    let first = f.save(f.changed(), 2);
    f.app.save_sentence_boundary(first.clone()).unwrap();
    let restored = f
        .app
        .review_sentence(linewise_app::review::ReviewRequest {
            request_id: "019a0000-0000-7000-8000-000000009086".into(),
            material_id: f.material.material_id.clone(),
            sentence_id: f.reference().sentence_id,
            action: linewise_app::review::ReviewAction::Restore,
            now_ms: 100,
        })
        .unwrap();
    assert_eq!(
        restored.sentences[0].playback_bounds.unwrap().end_ms,
        2300,
        "ordinary text restore preserves the independent user playback overlay"
    );

    let current = f.app.sentence_boundary_draft(f.reference()).unwrap().draft;
    let next = f
        .app
        .adjust_sentence_boundary(AdjustSentenceBoundaryRequest {
            draft: current,
            edge: BoundaryEdge::End,
            direction: BoundaryDirection::Later,
        })
        .unwrap()
        .draft;
    f.app.save_sentence_boundary(f.save(next, 3)).unwrap();
    let replay = f.app.save_sentence_boundary(first.clone()).unwrap();
    assert_eq!(replay.record.bounds.playback.end_ms, 2300);
    assert_eq!(replay.boundary.draft.end_ms, 2600);
    assert_eq!(
        replay.course.sentences[0].playback_bounds.unwrap().end_ms,
        2600
    );
    let mut changed = first;
    changed.now_ms += 1;
    assert!(matches!(
        f.app.save_sentence_boundary(changed),
        Err(AppError::Storage(StorageError::Conflict(_)))
    ));
}
#[test]
fn stale_source_and_concurrent_choice_are_rejected_and_media_edges_are_clamped() {
    let f = Fixture::new();
    let draft = f.changed();
    f.materials
        .save_sentence_choice(&SentenceChoice {
            sentence_id: f.reference().sentence_id,
            restored: true,
            ..Default::default()
        })
        .unwrap();
    assert!(matches!(
        f.app.save_sentence_boundary(f.save(draft, 4)),
        Err(AppError::Storage(StorageError::Conflict(_)))
    ));
    let draft = f.app.sentence_boundary_draft(f.reference()).unwrap().draft;
    let mut source = f.material.clone();
    source.source_hash = content_hash(b"replaced source");
    let c = rusqlite::Connection::open(f.root.join("private.sqlite")).unwrap();
    c.execute(
        "UPDATE materials SET source_hash=?2,json=?3 WHERE material_id=?1",
        rusqlite::params![
            source.material_id,
            source.source_hash,
            serde_json::to_string(&source).unwrap()
        ],
    )
    .unwrap();
    assert!(matches!(
        f.app.save_sentence_boundary(f.save(draft, 5)),
        Err(AppError::Storage(StorageError::Conflict(_)))
    ));
    let mut draft = f.app.sentence_boundary_draft(f.reference()).unwrap().draft;
    draft.start_ms = 100;
    draft.end_ms = 4900;
    let view = f
        .app
        .adjust_sentence_boundary(AdjustSentenceBoundaryRequest {
            draft,
            edge: BoundaryEdge::End,
            direction: BoundaryDirection::Later,
        })
        .unwrap();
    assert_eq!(view.draft.end_ms, 5000);
    assert!(!view.adjustments.end.later);
    let view = f
        .app
        .adjust_sentence_boundary(AdjustSentenceBoundaryRequest {
            draft: view.draft,
            edge: BoundaryEdge::Start,
            direction: BoundaryDirection::Earlier,
        })
        .unwrap();
    assert_eq!(view.draft.start_ms, 0);
    assert!(!view.adjustments.start.earlier);
    let mut invalid = view.draft;
    invalid.end_ms = 5001;
    assert!(f.app.preview_sentence_boundary(invalid).is_err());
}
#[test]
fn public_workspace_commands_and_course_deletion_clean_the_user_choice_and_receipt() {
    let f = Fixture::new();
    let encoded =
        serde_json::to_string(&WorkspaceCommand::SentenceBoundaryDraft(f.reference())).unwrap();
    let view: serde_json::Value =
        serde_json::from_str(&f.app.workspace_command(&encoded).unwrap()).unwrap();
    assert_eq!(view["step_ms"], 300);
    assert!(view["draft"]["expected_choice"]
        .get("playback_bounds")
        .is_none());
    let saved = f.save(f.changed(), 6);
    f.app.save_sentence_boundary(saved.clone()).unwrap();
    f.app
        .remove_my_course(linewise_core::course_deletion::RemoveMyCourseRequest {
            request_id: "019a0000-0000-7000-8000-000000009099".into(),
            material_id: f.material.material_id.clone(),
            now_ms: 101,
        })
        .unwrap();
    assert!(f.materials.get(&f.material.material_id).unwrap().is_none());
    assert!(f
        .materials
        .sentence_choice(&f.reference().sentence_id)
        .unwrap()
        .is_none());
    assert!(f.app.save_sentence_boundary(saved).is_err());
}
#[test]
fn old_none_choice_json_bytes_are_unchanged() {
    let choice = SentenceChoice {
        sentence_id: "s".into(),
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_string(&choice).unwrap(),
        r#"{"sentence_id":"s","restored":false,"adopted_ungrounded":false}"#
    );
}

#[test]
fn storage_rechecks_choice_cas_in_the_same_transaction_as_the_range_and_receipt() {
    let f = Fixture::new();
    let draft = f.changed();
    let old_choice = draft.expected_choice.clone();
    f.app.save_sentence_boundary(f.save(draft, 7)).unwrap();
    let stores = linewise_storage::SqliteStores::open(f.root.join("private.sqlite")).unwrap();
    let request_id = "019a0000-0000-7000-8000-000000009077".to_string();
    let fingerprint = content_hash(b"stale storage mutation");
    stores
        .idempotency
        .begin(&request_id, &fingerprint, 101)
        .unwrap();
    let result = stores.materials.commit_sentence_playback_bounds(
        &linewise_core::ports::SentencePlaybackBoundsMutation {
            request_id,
            fingerprint,
            material_id: f.material.material_id.clone(),
            expected_source_hash: f.material.source_hash.clone(),
            expected_sentence: f.material.sentences[0].clone(),
            expected_choice: old_choice,
            expected_media: f.media.clone(),
            bounds: linewise_core::sentence_playback_bounds::UserPlaybackBounds {
                source_hash: f.material.source_hash.clone(),
                source_text_hash: content_hash(f.material.sentences[0].raw_text.as_bytes()),
                evidence: linewise_core::acoustic_boundary::TimeRange {
                    start_ms: 1000,
                    end_ms: 2000,
                },
                playback: linewise_core::acoustic_boundary::TimeRange {
                    start_ms: 500,
                    end_ms: 2500,
                },
            },
        },
    );
    assert!(matches!(result, Err(StorageError::Conflict(_))));
    assert_eq!(
        f.app
            .sentence_boundary_draft(f.reference())
            .unwrap()
            .draft
            .end_ms,
        2300
    );
}
