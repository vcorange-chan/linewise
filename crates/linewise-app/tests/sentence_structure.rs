//! Private SQLite and synthetic PCM only; no network, model or real user files.
use linewise_app::{
    sentence_structure::{
        AdjustStructureRequest, PreviewStructureRequest, SaveStructureRequest, StructureAction,
        StructureReference,
    },
    App,
};
use linewise_core::{
    cachekey::content_hash,
    execution::{Material, MediaAssets},
    mute::{MuteSpans, ProcessedAudioContract},
    ports::MaterialRepo,
    sentence_playback_bounds::BoundaryDirection,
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
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
fn reference(f: &Fixture, index: usize, action: StructureAction) -> StructureReference {
    StructureReference {
        material_id: f.material.material_id.clone(),
        sentence_id: f.material.sentence_ids()[index].clone(),
        action,
        split_char: (action == StructureAction::Split).then_some(6),
    }
}
fn uuid(n: u8) -> String {
    format!("019a0000-0000-7000-8000-0000000091{n:02}")
}
#[test]
fn split_preserves_source_evidence_and_only_unchanged_review_state_without_duplicate_course() {
    let f = Fixture::new();
    let db = rusqlite::Connection::open(f.root.join("private.sqlite")).unwrap();
    for id in f.material.sentence_ids() {
        db.execute("INSERT INTO srs_records(sentence_id,stability,difficulty,lapses,reps,last_review_at,due_at,updated_at) VALUES(?1,2,5,0,3,100,2000,100)",[id]).unwrap();
    }
    let view = f
        .app
        .sentence_structure_draft(reference(&f, 0, StructureAction::Split))
        .unwrap();
    assert_eq!(view.raw_parts, vec!["First ", "sentence."]);
    let t = view.draft.split_ms.unwrap();
    let adjusted = f
        .app
        .adjust_sentence_structure(AdjustStructureRequest {
            draft: view.draft.clone(),
            direction: BoundaryDirection::Earlier,
        })
        .unwrap();
    assert_eq!(adjusted.draft.split_ms, Some(t - 300));
    let preview = f
        .app
        .preview_sentence_structure(PreviewStructureRequest {
            draft: view.draft.clone(),
            part: 0,
        })
        .unwrap();
    assert_eq!(preview.candidate.end_ms, t);
    let request = SaveStructureRequest {
        request_id: uuid(1),
        draft: view.draft,
        translations: vec!["第一部分".into(), String::new()],
        confirmed: true,
        now_ms: 100,
    };
    let result = f.app.save_sentence_structure(request.clone()).unwrap();
    assert_eq!(result.sentences.len(), 3);
    assert_eq!(f.app.library().unwrap().len(), 1);
    assert_eq!(f.app.library().unwrap()[0].material_id, result.material_id);
    let revised = f.materials.get(&result.material_id).unwrap().unwrap();
    assert_eq!(revised.raw, f.material.raw);
    assert_eq!(revised.linear, f.material.linear);
    assert_eq!(
        revised
            .sentences
            .iter()
            .map(|s| s.raw_text.as_str())
            .collect::<String>(),
        f.material
            .sentences
            .iter()
            .map(|s| s.raw_text.as_str())
            .collect::<String>()
    );
    assert_eq!(
        revised.sentences[0].start_ms,
        f.material.sentences[0].start_ms
    );
    assert_eq!(revised.sentences[1].end_ms, f.material.sentences[0].end_ms);
    assert!(revised.sentences[0].words.is_empty());
    assert_eq!(result.sentences[0].playback_bounds.unwrap().end_ms, t);
    assert_eq!(result.sentences[1].playback_bounds.unwrap().start_ms, t);
    assert_eq!(result.sentences[0].translation.as_deref(), Some("第一部分"));
    assert!(result.sentences[1].translation.is_none());
    assert!(f.materials.get(&f.material.material_id).unwrap().is_some());
    let schedule: Option<u32> = db
        .query_row(
            "SELECT reps FROM srs_records WHERE sentence_id=?1",
            [&result.sentences[2].sentence_id],
            |r| r.get(0),
        )
        .ok();
    assert_eq!(schedule, Some(3));
    for s in &result.sentences[..2] {
        let count: u32 = db
            .query_row(
                "SELECT COUNT(*) FROM srs_records WHERE sentence_id=?1",
                [&s.sentence_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 0);
    }
    let queue = f.app.review_queue(2000).unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].sentence_id, result.sentences[2].sentence_id);
    assert_eq!(
        f.app.save_sentence_structure(request).unwrap().material_id,
        result.material_id
    );
    assert_eq!(f.app.library().unwrap().len(), 1);
    let playable = f
        .app
        .playback(
            &result.material_id,
            linewise_app::playback::PlaybackIntent::Snapshot {},
        )
        .unwrap();
    assert!(playable.audio_path.is_some());
    assert_eq!(
        f.materials.media_assets(&f.material.material_id).unwrap(),
        Some(f.media.clone())
    );
}
#[test]
fn merge_and_delete_current_revision_removes_hidden_ancestors_and_never_revives_old_course() {
    let f = Fixture::new();
    let draft = f
        .app
        .sentence_structure_draft(reference(&f, 0, StructureAction::Split))
        .unwrap()
        .draft;
    let first_request = SaveStructureRequest {
        request_id: uuid(2),
        draft,
        translations: vec![String::new(), String::new()],
        confirmed: true,
        now_ms: 100,
    };
    let first = f
        .app
        .save_sentence_structure(first_request.clone())
        .unwrap();
    let draft = f
        .app
        .sentence_structure_draft(StructureReference {
            material_id: first.material_id.clone(),
            sentence_id: first.sentences[0].sentence_id.clone(),
            action: StructureAction::MergeNext,
            split_char: None,
        })
        .unwrap()
        .draft;
    let merged = f
        .app
        .save_sentence_structure(SaveStructureRequest {
            request_id: uuid(3),
            draft,
            translations: vec!["重新匹配的译文".into()],
            confirmed: true,
            now_ms: 101,
        })
        .unwrap();
    assert_eq!(
        f.app
            .save_sentence_structure(first_request.clone())
            .unwrap()
            .material_id,
        merged.material_id
    );
    assert_eq!(merged.sentences.len(), 2);
    assert_eq!(
        merged.sentences[0].raw_text,
        f.material.sentences[0].raw_text
    );
    assert_eq!(f.app.library().unwrap().len(), 1);
    let mut independent = f.material.clone();
    independent.material_id = "independent-course".into();
    f.materials.put(&independent).unwrap();
    let mut shared = f.media.clone();
    shared.material_id = independent.material_id.clone();
    f.materials.save_media_assets(&shared).unwrap();
    f.app
        .remove_my_course(linewise_core::course_deletion::RemoveMyCourseRequest {
            request_id: uuid(4),
            material_id: merged.material_id.clone(),
            now_ms: 200,
        })
        .unwrap();
    assert_eq!(f.app.library().unwrap().len(), 1);
    assert_eq!(
        f.app.library().unwrap()[0].material_id,
        "independent-course"
    );
    assert!(f.root.join("raw.wav").exists());
    assert!(f.root.join("clean.wav").exists());
    for id in [
        &merged.material_id,
        &first.material_id,
        &f.material.material_id,
    ] {
        assert!(f.materials.get(id).unwrap().is_none());
        assert!(f.materials.media_assets(id).unwrap().is_none());
    }
    assert!(f.app.review_queue(3000).unwrap().is_empty());
    assert!(f
        .app
        .sentence_structure_draft(reference(&f, 0, StructureAction::Split))
        .is_err());
    assert!(f.app.save_sentence_structure(first_request).is_err());
}
#[test]
fn stale_draft_unconfirmed_empty_or_nonadjacent_selection_cannot_commit() {
    let f = Fixture::new();
    assert!(f
        .app
        .sentence_structure_draft(reference(&f, 1, StructureAction::MergeNext))
        .is_err());
    for pos in [0, 2, 15, usize::MAX] {
        let mut r = reference(&f, 0, StructureAction::Split);
        r.split_char = Some(pos);
        assert!(f.app.sentence_structure_draft(r).is_err());
    }
    let mut draft = f
        .app
        .sentence_structure_draft(reference(&f, 0, StructureAction::Split))
        .unwrap()
        .draft;
    let request = SaveStructureRequest {
        request_id: uuid(5),
        draft: draft.clone(),
        translations: vec![String::new(), String::new()],
        confirmed: false,
        now_ms: 100,
    };
    assert!(f.app.save_sentence_structure(request).is_err());
    draft.binding_hash = "stale".into();
    assert!(f
        .app
        .save_sentence_structure(SaveStructureRequest {
            request_id: uuid(6),
            draft,
            translations: vec![String::new(), String::new()],
            confirmed: true,
            now_ms: 100
        })
        .is_err());
    assert_eq!(f.app.library().unwrap().len(), 1);
}

#[test]
fn processing_course_is_read_only_for_structure_without_cancelling_the_job() {
    let f = Fixture::new();
    let db = rusqlite::Connection::open(f.root.join("private.sqlite")).unwrap();
    let job = uuid(7);
    db.execute(
        "INSERT INTO processing_jobs(request_id,command,state) VALUES(?1,x'7b7d','queued')",
        [&job],
    )
    .unwrap();
    db.execute(
        "INSERT INTO processing_job_metadata(request_id,material_id) VALUES(?1,?2)",
        rusqlite::params![job, f.material.material_id],
    )
    .unwrap();
    let error = f
        .app
        .sentence_structure_draft(reference(&f, 0, StructureAction::Split))
        .unwrap_err()
        .to_string();
    assert!(error.contains("制课会继续"));
    let state: String = db
        .query_row(
            "SELECT state FROM processing_jobs WHERE request_id=?1",
            [job],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(state, "queued");
    assert_eq!(f.app.library().unwrap().len(), 1);
}
#[test]
fn changed_mute_plan_requires_explicit_audio_prepare_and_never_plays_a_mismatched_track() {
    use linewise_core::{
        edit_script::{EditOp, EditOpKind, EditScript, Reason, Span},
        execution::SentenceAnalysis,
        timing::{WordSpan, WordSpanRange},
    };
    let mut f = Fixture::new();
    f.material.sentences[0].raw_text = "Um sentence.".into();
    f.material.sentences[0].words = vec![
        WordSpan {
            start_ms: 1000,
            end_ms: 1200,
            text: "Um".into(),
            confidence: Some(1.0),
        },
        WordSpan {
            start_ms: 1300,
            end_ms: 2000,
            text: "sentence.".into(),
            confidence: Some(1.0),
        },
    ];
    f.material.raw.cues[0].text = "Um sentence.".into();
    f.material.raw.cues[0].words = f.material.sentences[0].words.clone();
    f.material.linear = f.material.raw.clone();
    f.materials.put(&f.material).unwrap();
    let script = EditScript {
        schema_version: 2,
        ops: vec![
            EditOp {
                op: EditOpKind::Delete,
                src_span: Span { start: 0, end: 3 },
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
                src_span: Span { start: 3, end: 12 },
                new_text: None,
                ts: None,
                grounded: None,
                reason: None,
            },
        ],
    };
    f.materials
        .save_analysis(&SentenceAnalysis {
            word_timing_policy: None,
            sentence_id: f.material.sentence_ids()[0].clone(),
            script: Some(script.clone()),
            target_language: "zh".into(),
            translation: "旧整句译文".into(),
            translation_source_hash: Some(content_hash(b"sentence.")),
            fallback_reason: None,
        })
        .unwrap();
    f.media.contract.mute_spans =
        linewise_core::mute::plan_mute(&f.material.sentences[0], &script, 50)
            .unwrap()
            .mute_spans;
    assert!(!f.media.contract.mute_spans.spans.is_empty());
    f.materials.save_media_assets(&f.media).unwrap();
    let before = f
        .app
        .playback(
            &f.material.material_id,
            linewise_app::playback::PlaybackIntent::Snapshot {},
        )
        .unwrap();
    assert!(before.audio_path.is_some());
    let mut r = reference(&f, 0, StructureAction::Split);
    r.split_char = Some(3);
    let view = f.app.sentence_structure_draft(r).unwrap();
    assert!(view.audio_requires_prepare);
    assert!(view.notice.contains("重新准备音频"));
    assert_eq!(view.translation_references, vec!["旧整句译文"]);
    let revised = f
        .app
        .save_sentence_structure(SaveStructureRequest {
            request_id: uuid(8),
            draft: view.draft,
            translations: vec![String::new(), String::new()],
            confirmed: true,
            now_ms: 100,
        })
        .unwrap();
    let playback = f
        .app
        .playback(
            &revised.material_id,
            linewise_app::playback::PlaybackIntent::Play {},
        )
        .unwrap();
    assert!(playback.audio_path.is_none());
    assert!(!playback.playing);
    assert_eq!(
        f.materials
            .media_assets(&revised.material_id)
            .unwrap()
            .unwrap()
            .contract
            .mute_spans,
        f.media.contract.mute_spans
    );
    assert_eq!(
        f.materials
            .analysis(&f.material.sentence_ids()[0])
            .unwrap()
            .unwrap()
            .script,
        Some(script)
    );
    assert_eq!(
        f.materials.get(&f.material.material_id).unwrap().unwrap(),
        f.material
    );
}

#[test]
fn pending_empty_material_is_not_an_empty_course_and_keeps_its_separate_reading_draft() {
    let f = Fixture::new();
    let mut pending = f.material.clone();
    pending.material_id = "pending-window".into();
    pending.sentences.clear();
    f.materials.put(&pending).unwrap();
    assert_eq!(f.app.library().unwrap().len(), 1);
    f.materials
        .put_reading(&linewise_core::execution::ReadingDraft {
            material_id: pending.material_id.clone(),
            source_hash: pending.source_hash,
            processing_fingerprint: pending.processing_fingerprint,
            language: "en".into(),
            raw_text: "完整阅读稿".into(),
            sentences: vec!["完整阅读稿".into()],
            reason: linewise_core::execution::ReadingReason::SentenceSource,
        })
        .unwrap();
    let library = f.app.library().unwrap();
    assert_eq!(library.len(), 2);
    assert!(
        library
            .iter()
            .find(|c| c.material_id == pending.material_id)
            .unwrap()
            .reading_only
    );
}
#[test]
fn same_cue_ordinals_keep_unchanged_learning_attached_to_the_right_sentence() {
    let mut f = Fixture::new();
    f.material.sentences[1].first_cue_index = 0;
    f.material.sentences[1].last_cue_index = 0;
    f.material.raw.cues[0].end_ms = 3200;
    f.material.raw.cues[0].text = "First sentence.Second sentence.".into();
    f.material.raw.cues.truncate(1);
    f.material.linear = f.material.raw.clone();
    f.materials.put(&f.material).unwrap();
    let db = rusqlite::Connection::open(f.root.join("private.sqlite")).unwrap();
    db.execute("INSERT INTO srs_records(sentence_id,stability,difficulty,lapses,reps,last_review_at,due_at,updated_at) VALUES(?1,2,5,0,7,100,2000,100)",[&f.material.sentence_ids()[1]]).unwrap();
    let draft = f
        .app
        .sentence_structure_draft(reference(&f, 0, StructureAction::Split))
        .unwrap()
        .draft;
    let revised = f
        .app
        .save_sentence_structure(SaveStructureRequest {
            request_id: uuid(9),
            draft,
            translations: vec![String::new(), String::new()],
            confirmed: true,
            now_ms: 100,
        })
        .unwrap();
    assert!(revised.sentences[1].sentence_id.ends_with(":0-0:1"));
    assert!(revised.sentences[2].sentence_id.ends_with(":0-0:2"));
    assert_eq!(revised.sentences[2].raw_text, "Second sentence.");
    let stores = linewise_storage::SqliteStores::open(f.root.join("private.sqlite")).unwrap();
    let reopened = App::new(stores, Arc::new(UnconfiguredProvider));
    assert_eq!(reopened.library().unwrap().len(), 1);
    let queue = reopened.review_queue(2000).unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].sentence_id, revised.sentences[2].sentence_id);
    let reps: u32 = db
        .query_row(
            "SELECT reps FROM srs_records WHERE sentence_id=?1",
            [&queue[0].sentence_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(reps, 7);
}
