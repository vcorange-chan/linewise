use linewise_core::{
    acoustic_boundary::TimeRange,
    cachekey::content_hash,
    course_deletion::{CourseRemovalMutation, RemoveMyCourseRequest},
    execution::{
        Material, MediaAssets, NativeSentenceCourseProvenance, NativeSentenceUnitCoverage,
        ReadingDraft, ReadingReason, SentenceAnalysis,
    },
    mute::{MuteSpans, ProcessedAudioContract},
    ports::{NativeSentenceCourseMutation, StorageError, StoreBundle},
    sentence_boundary_v2::{BoundaryKindV2, SENTENCE_BOUNDARY_RECIPE_V2},
    Sentence, SplitFidelity, Subtitle, SubtitleCue,
};
use linewise_storage::SqliteStores;
fn uuid(n: u64) -> String {
    format!("019a0000-0000-7000-8000-{n:012}")
}
fn database() -> std::path::PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/native-sentence-storage-tests");
    std::fs::create_dir_all(&root).unwrap();
    root.join(format!(
        "{}-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ))
}
fn fixture(stores: &StoreBundle) -> NativeSentenceCourseMutation {
    let fingerprint = content_hash(b"accepted exact V2 fingerprint");
    let reading = ReadingDraft {
        material_id: content_hash(b"full source reading"),
        source_hash: content_hash(b"One. Two."),
        processing_fingerprint: fingerprint.clone(),
        language: "en".into(),
        raw_text: "One. Two.".into(),
        sentences: vec!["One. ".into(), "Two.".into()],
        reason: ReadingReason::SentenceSource,
    };
    let id = content_hash(b"derived native V2 course");
    let raw = Subtitle {
        lang: "en".into(),
        cues: vec![SubtitleCue {
            id: 0,
            start_ms: 0,
            end_ms: 1000,
            end_estimated: false,
            text: reading.sentences[0].clone(),
            words: vec![],
        }],
    };
    let course = Material {
        material_id: id.clone(),
        source_hash: reading.source_hash.clone(),
        processing_fingerprint: fingerprint.clone(),
        raw: raw.clone(),
        linear: raw,
        sentences: vec![Sentence {
            id: 0,
            first_cue_index: 0,
            last_cue_index: 0,
            start_ms: 0,
            end_ms: 1000,
            raw_text: reading.sentences[0].clone(),
            words: vec![],
            fidelity: SplitFidelity::Evidenced,
        }],
    };
    let pcm = content_hash(b"original external PCM");
    let provenance = NativeSentenceCourseProvenance {
        recipe: SENTENCE_BOUNDARY_RECIPE_V2.into(),
        source_request_id: uuid(991),
        source_reading_id: reading.material_id.clone(),
        source_hash: reading.source_hash.clone(),
        report_sha256: content_hash(b"saved report"),
        pcm_sha256: pcm.clone(),
        sentences_sha256: content_hash(&serde_json::to_vec(&reading.sentences).unwrap()),
        duration_ms: 2000,
        source_sentence_count: 2,
        playable_source_sentence_count: 1,
        complete_source_coverage: false,
        word_timing_verified: false,
        units: vec![
            NativeSentenceUnitCoverage {
                sentence_start: 0,
                sentence_end: 1,
                course_sentence_index: Some(0),
                kind: BoundaryKindV2::ReliableCtc,
                playback: Some(TimeRange {
                    start_ms: 0,
                    end_ms: 1000,
                }),
                issues: vec![],
            },
            NativeSentenceUnitCoverage {
                sentence_start: 1,
                sentence_end: 2,
                course_sentence_index: None,
                kind: BoundaryKindV2::Unresolved,
                playback: None,
                issues: vec![],
            },
        ],
    };
    let media = MediaAssets {
        material_id: id.clone(),
        acoustic_media_identity: None,
        acoustic_boundaries: None,
        source_media_path: Some("external-original.mp4".into()),
        raw_audio_path: "external-original.wav".into(),
        clean_audio_path: "external-original.wav".into(),
        rendered_sha256: pcm,
        contract: ProcessedAudioContract {
            source_pcm_samples: 32000,
            rendered_pcm_samples: 32000,
            sample_rate_hz: 16000,
            mute_spans: MuteSpans::default(),
        },
    };
    let analysis = SentenceAnalysis {
        word_timing_policy: None,
        sentence_id: course.sentence_ids()[0].clone(),
        script: None,
        target_language: String::new(),
        translation: String::new(),
        translation_source_hash: None,
        fallback_reason: Some("句级定位可用，逐词时间未核定。".into()),
    };
    let identity = "offline-text-english-sentence-boundaries-v2:controlled-v2".to_owned();
    stores
        .idempotency
        .begin_processing(&uuid(991), &fingerprint, &identity, None, 100)
        .unwrap();
    NativeSentenceCourseMutation {
        request_id: uuid(991),
        fingerprint,
        service_identity: identity,
        reading,
        course: Some(course),
        analyses: vec![analysis],
        media: Some(media),
        provenance: Some(provenance),
        result: serde_json::to_vec(&serde_json::json!({"material_id":id,"sentence_count":1}))
            .unwrap(),
    }
}
fn remove(stores: &StoreBundle, n: u64, id: &str) {
    stores
        .materials
        .remove_my_course(&CourseRemovalMutation {
            request: RemoveMyCourseRequest {
                request_id: uuid(n),
                material_id: id.into(),
                now_ms: 200,
            },
            related_jobs: vec![],
            owned_files: vec![],
        })
        .unwrap();
}
#[test]
fn provenance_outlives_task_receipts_and_cold_reopen_and_never_uses_human_confirmations() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let m = fixture(&stores);
    let bytes = stores.materials.commit_native_sentence_course(&m).unwrap();
    assert_eq!(bytes, m.result);
    let id = m.course.as_ref().unwrap().material_id.clone();
    let expected = m.provenance.clone();
    let sql = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(
        sql.query_row(
            "SELECT COUNT(*) FROM sentence_timing_confirmations",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    assert_eq!(
        stores.materials.commit_native_sentence_course(&m).unwrap(),
        m.result
    );
    sql.execute(
        "DELETE FROM processing_commands WHERE request_id=?1",
        [&m.request_id],
    )
    .unwrap();
    sql.execute("DELETE FROM idempotency_keys WHERE key=?1", [&m.request_id])
        .unwrap();
    drop(stores);
    let cold = SqliteStores::open(&path).unwrap();
    assert_eq!(cold.materials.course_provenance(&id).unwrap(), expected);
    assert_eq!(
        cold.materials.get_reading(&m.reading.material_id).unwrap(),
        Some(m.reading)
    );
    assert!(cold.materials.get(&id).unwrap().is_some());
}
#[test]
fn reading_and_derived_course_delete_independently_and_external_originals_are_retained() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let mut m = fixture(&stores);
    let original = path.with_extension("original.wav");
    let video = path.with_extension("original.mp4");
    std::fs::write(&original, b"external source audio").unwrap();
    std::fs::write(&video, b"external source video").unwrap();
    let media = m.media.as_mut().unwrap();
    media.raw_audio_path = original.to_string_lossy().into_owned();
    media.clean_audio_path = media.raw_audio_path.clone();
    media.source_media_path = Some(video.to_string_lossy().into_owned());
    stores.materials.commit_native_sentence_course(&m).unwrap();
    let id = m.course.as_ref().unwrap().material_id.clone();
    remove(&stores, 992, &m.reading.material_id);
    assert!(stores.materials.get(&id).unwrap().is_some());
    assert!(stores.materials.course_provenance(&id).unwrap().is_some());
    assert_eq!(std::fs::read(&original).unwrap(), b"external source audio");
    assert_eq!(std::fs::read(&video).unwrap(), b"external source video");
    remove(&stores, 993, &id);
    assert!(stores.materials.course_provenance(&id).unwrap().is_none());
    assert_eq!(std::fs::read(&original).unwrap(), b"external source audio");
    assert_eq!(std::fs::read(&video).unwrap(), b"external source video");
}
#[test]
fn changed_coverage_or_service_identity_is_rejected_without_partial_rows() {
    let stores = SqliteStores::memory().unwrap();
    let mut m = fixture(&stores);
    m.provenance
        .as_mut()
        .unwrap()
        .playable_source_sentence_count = 2;
    assert!(matches!(
        stores.materials.commit_native_sentence_course(&m),
        Err(StorageError::Corrupt(_))
    ));
    assert!(stores.materials.list().unwrap().is_empty());
    assert!(stores.materials.list_reading().unwrap().is_empty());
    m.provenance
        .as_mut()
        .unwrap()
        .playable_source_sentence_count = 1;
    m.service_identity.push_str("-different");
    assert!(matches!(
        stores.materials.commit_native_sentence_course(&m),
        Err(StorageError::Conflict(_))
    ));
    assert!(stores.materials.list().unwrap().is_empty());
}

#[test]
fn unaccepted_or_completed_legacy_processing_cannot_be_used_as_v2_publication() {
    let accepted = SqliteStores::memory().unwrap();
    let mut mutation = fixture(&accepted);
    let stores = SqliteStores::memory().unwrap();
    assert!(matches!(
        stores.materials.commit_native_sentence_course(&mutation),
        Err(StorageError::Conflict(_))
    ));
    mutation.service_identity = "offline-text-english-sentences-v1:legacy".into();
    stores
        .idempotency
        .begin_processing(
            &mutation.request_id,
            &mutation.fingerprint,
            &mutation.service_identity,
            None,
            100,
        )
        .unwrap();
    stores
        .idempotency
        .finish(
            &mutation.request_id,
            &mutation.fingerprint,
            &mutation.result,
        )
        .unwrap();
    assert!(matches!(
        stores.materials.commit_native_sentence_course(&mutation),
        Err(StorageError::Conflict(_))
    ));
    assert!(stores.materials.list().unwrap().is_empty());
    assert!(stores.materials.list_reading().unwrap().is_empty());
}
#[test]
fn schema22_upgrade_only_adds_optional_course_metadata_and_retains_old_bytes() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let m = fixture(&stores);
    stores.materials.put_reading(&m.reading).unwrap();
    drop(stores);
    let sql = rusqlite::Connection::open(&path).unwrap();
    let before: String = sql
        .query_row(
            "SELECT json FROM reading_drafts WHERE material_id=?1",
            [&m.reading.material_id],
            |r| r.get(0),
        )
        .unwrap();
    sql.execute_batch("DROP TABLE manual_structure_revisions; DROP TABLE processing_text_stream_parts; DROP TABLE course_batch_publications; DROP TABLE course_batch_production; ALTER TABLE processing_job_metadata DROP COLUMN progress_json; DROP TABLE course_provenance; PRAGMA user_version=22;")
        .unwrap();
    let cold = SqliteStores::open(&path).unwrap();
    assert_eq!(
        cold.materials.get_reading(&m.reading.material_id).unwrap(),
        Some(m.reading.clone())
    );
    let after: String = sql
        .query_row(
            "SELECT json FROM reading_drafts WHERE material_id=?1",
            [&m.reading.material_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(before, after);
    assert_eq!(
        sql.pragma_query_value::<u32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        27
    );
}
