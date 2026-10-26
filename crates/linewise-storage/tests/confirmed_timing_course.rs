use linewise_core::{
    cachekey::content_hash,
    execution::{Material, MediaAssets, ReadingDraft, ReadingReason, SentenceAnalysis},
    mute::{MuteSpans, ProcessedAudioContract},
    offline_sentences::SentenceEnding,
    ports::{
        IdemBegin, StorageError, StoreBundle, TimingCoursePublicationMutation,
        TimingCoursePublicationReceipt,
    },
    sentence_timing_confirmation::{
        ConfirmSentenceTimingRequest, SentenceTimingConfirmation, TimingConfirmationMutation,
        TimingDecision, TimingReviewBinding, CONFIRMATION_RECIPE,
    },
    sentence_timing_course::{self, CreateSentenceTimingCourseRequest},
    sentence_timing_review::{self, ReviewSentence, ReviewWord, REVIEW_RECIPE},
    Sentence, SplitFidelity, Subtitle, SubtitleCue,
};
use linewise_storage::SqliteStores;
use rusqlite::{params, Connection};
use std::path::PathBuf;

fn database() -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/confirmed-timing-course-storage");
    std::fs::create_dir_all(&directory).unwrap();
    directory.join(format!(
        "{}-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}
fn uuid(index: u64) -> String {
    format!("019a0000-0000-7000-8000-{index:012}")
}
fn save_decision(stores: &StoreBundle, confirmation: SentenceTimingConfirmation) {
    let mutation = TimingConfirmationMutation {
        fingerprint: confirmation.request.fingerprint().unwrap(),
        result: serde_json::to_vec(&confirmation).unwrap(),
        confirmation,
    };
    stores
        .materials
        .commit_sentence_timing_confirmation(&mutation)
        .unwrap();
}
fn fixture(
    stores: &StoreBundle,
    selected: &[usize],
) -> (ReadingDraft, TimingCoursePublicationMutation) {
    let texts = vec![
        "A soft cat. ".to_owned(),
        "The next one. ".to_owned(),
        "A third phrase.".to_owned(),
    ];
    let draft = ReadingDraft {
        material_id: content_hash(texts.concat().as_bytes()),
        source_hash: content_hash(texts.concat().as_bytes()),
        processing_fingerprint: content_hash(b"original strict recipe"),
        language: "en".into(),
        raw_text: texts.concat(),
        sentences: texts.clone(),
        reason: ReadingReason::AlignmentFailed,
    };
    stores.materials.put_reading(&draft).unwrap();
    let binding = TimingReviewBinding {
        source_request_id: uuid(9_501),
        report_sha256: content_hash(b"original saved evaluation"),
        pcm_sha256: content_hash(b"unchanged WAV container"),
        sentences_sha256: content_hash(&serde_json::to_vec(&texts).unwrap()),
        review_recipe: REVIEW_RECIPE.into(),
    };
    let words = (0..9)
        .map(|index| ReviewWord {
            word_index: index,
            start_ms: 100 + index as u64 * 100,
            end_ms: 150 + index as u64 * 100,
            confidence: if index % 3 == 1 { 0.25 } else { 0.9 },
        })
        .collect::<Vec<_>>();
    let sentences = texts
        .iter()
        .enumerate()
        .map(|(index, text)| ReviewSentence {
            source_sentence_index: index,
            source_start: 0,
            source_end: text.len(),
            text: text.clone(),
            ending: SentenceEnding::TerminalPunctuation,
            word_start: index * 3,
            word_end: index * 3 + 3,
        })
        .collect::<Vec<_>>();
    let review = sentence_timing_review::evaluate(&sentences, &words, 2_000).unwrap();
    let history = review
        .sentences
        .iter()
        .enumerate()
        .map(|(index, candidate)| SentenceTimingConfirmation {
            request: ConfirmSentenceTimingRequest {
                request_id: uuid(9_510 + index as u64),
                binding: binding.clone(),
                sentence_index: index,
                start_ms: candidate.start_ms,
                end_ms: candidate.end_ms,
                decision: TimingDecision::Accept,
                listened: true,
                now_ms: 100,
            },
            confirmation_recipe: CONFIRMATION_RECIPE.into(),
            word_timing_verified: false,
        })
        .collect::<Vec<_>>();
    for confirmation in &history {
        save_decision(stores, confirmation.clone());
    }
    let request = CreateSentenceTimingCourseRequest {
        request_id: uuid(9_520),
        binding: binding.clone(),
        confirmation_request_ids: selected
            .iter()
            .map(|index| history[*index].request.request_id.clone())
            .collect(),
        now_ms: 200,
    };
    let plan = sentence_timing_course::plan(&request, &binding, &review, &history).unwrap();
    let cues = plan
        .sentences
        .iter()
        .enumerate()
        .map(|(index, candidate)| SubtitleCue {
            id: index as u64,
            start_ms: candidate.start_ms,
            end_ms: candidate.end_ms,
            end_estimated: false,
            text: candidate.text.clone(),
            words: vec![],
        })
        .collect();
    let sentences = plan
        .sentences
        .iter()
        .enumerate()
        .map(|(index, candidate)| Sentence {
            id: index as u64,
            first_cue_index: index as u32,
            last_cue_index: index as u32,
            start_ms: candidate.start_ms,
            end_ms: candidate.end_ms,
            raw_text: candidate.text.clone(),
            words: vec![],
            fidelity: SplitFidelity::Evidenced,
        })
        .collect();
    let raw = Subtitle {
        lang: "en".into(),
        cues,
    };
    let material = Material {
        material_id: plan.identity.clone(),
        source_hash: draft.source_hash.clone(),
        processing_fingerprint: plan.identity.clone(),
        raw: raw.clone(),
        linear: raw,
        sentences,
    };
    let analyses = material
        .sentence_ids()
        .into_iter()
        .map(|sentence_id| SentenceAnalysis {
            word_timing_policy: None,
            sentence_id,
            translation_source_hash: None,
            script: None,
            target_language: String::new(),
            translation: String::new(),
            fallback_reason: Some("Sentence listened; word timing unverified".into()),
        })
        .collect();
    let media = MediaAssets {
        acoustic_media_identity: None,
        acoustic_boundaries: None,
        source_media_path: None,
        material_id: material.material_id.clone(),
        raw_audio_path: "private-source.wav".into(),
        clean_audio_path: "private-source.wav".into(),
        rendered_sha256: binding.pcm_sha256.clone(),
        contract: ProcessedAudioContract {
            source_pcm_samples: 32_000,
            rendered_pcm_samples: 32_000,
            sample_rate_hz: 16_000,
            mute_spans: MuteSpans::default(),
        },
    };
    let expected_confirmations = history
        .into_iter()
        .filter(|record| selected.contains(&record.request.sentence_index))
        .collect();
    let receipt = TimingCoursePublicationReceipt {
        request: request.clone(),
        plan: plan.clone(),
        material_id: material.material_id.clone(),
    };
    let mutation = TimingCoursePublicationMutation {
        request,
        plan,
        expected_confirmations,
        material,
        analyses,
        media,
        result: serde_json::to_vec(&receipt).unwrap(),
    };
    (draft, mutation)
}
fn retarget(mutation: &mut TimingCoursePublicationMutation, index: u64) {
    mutation.request.request_id = uuid(index);
    mutation.request.now_ms += 1;
    mutation.result = serde_json::to_vec(&TimingCoursePublicationReceipt {
        request: mutation.request.clone(),
        plan: mutation.plan.clone(),
        material_id: mutation.material.material_id.clone(),
    })
    .unwrap();
}
fn old_evidence(sql: &Connection) -> Vec<Vec<Vec<u8>>> {
    [
        "SELECT CAST(json AS BLOB) FROM reading_drafts ORDER BY material_id",
        "SELECT record FROM sentence_timing_confirmations ORDER BY seq",
    ]
    .into_iter()
    .map(|text| {
        let mut query = sql.prepare(text).unwrap();
        let rows = query.query_map([], |row| row.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    })
    .collect()
}
fn published_counts(sql: &Connection) -> (i64, i64, i64, i64, i64) {
    sql.query_row("SELECT (SELECT COUNT(*) FROM materials),(SELECT COUNT(*) FROM sentences),(SELECT COUNT(*) FROM sentence_analysis),(SELECT COUNT(*) FROM material_media),(SELECT COUNT(*) FROM processing_commands)",[],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?))).unwrap()
}
fn reject_latest(
    stores: &StoreBundle,
    mutation: &TimingCoursePublicationMutation,
    index: usize,
    new_id: u64,
) {
    let history = stores
        .materials
        .sentence_timing_confirmations(&mutation.request.binding.source_request_id)
        .unwrap();
    let mut rejected = history
        .into_iter()
        .find(|record| record.request.sentence_index == index)
        .unwrap();
    rejected.request.request_id = uuid(new_id);
    rejected.request.decision = TimingDecision::Reject;
    rejected.request.listened = false;
    rejected.request.now_ms = 50;
    save_decision(stores, rejected);
}

#[test]
fn selected_course_is_separate_and_cold_replay_preserves_the_historical_publication() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let (draft, mut mutation) = fixture(&stores, &[0, 2]);
    let sql = Connection::open(&path).unwrap();
    let before = old_evidence(&sql);
    let original = stores
        .materials
        .commit_confirmed_timing_course(&mutation)
        .unwrap();
    assert_eq!(original, mutation.result);
    assert_eq!(published_counts(&sql), (1, 2, 2, 1, 1));
    assert_eq!(old_evidence(&sql), before);
    assert_eq!(
        stores.materials.get_reading(&draft.material_id).unwrap(),
        Some(draft.clone())
    );
    assert_eq!(
        stores
            .materials
            .get(&mutation.material.material_id)
            .unwrap(),
        Some(mutation.material.clone())
    );
    assert_eq!(
        stores
            .materials
            .media_assets(&mutation.material.material_id)
            .unwrap(),
        Some(mutation.media.clone())
    );
    assert_ne!(mutation.material.material_id, draft.material_id);
    assert!(!mutation.plan.complete_source_coverage);
    assert_eq!(mutation.plan.source_sentence_count, 3);
    assert!(mutation
        .material
        .sentences
        .iter()
        .all(|sentence| sentence.words.is_empty()));
    assert!(mutation
        .material
        .raw
        .cues
        .iter()
        .all(|cue| cue.words.is_empty()));
    assert!(stores.queue.overview().unwrap().jobs.is_empty());
    reject_latest(&stores, &mutation, 0, 9_530);
    drop(stores);
    let reopened = SqliteStores::open(&path).unwrap();
    // Replaying is a historical fact even after a newer explicit rejection.
    mutation.expected_confirmations.clear();
    mutation.media.raw_audio_path = "removed source WAV".into();
    assert_eq!(
        reopened
            .materials
            .commit_confirmed_timing_course(&mutation)
            .unwrap(),
        original
    );
    assert_eq!(published_counts(&sql), (1, 2, 2, 1, 1));
    assert_eq!(
        reopened.materials.get_reading(&draft.material_id).unwrap(),
        Some(draft)
    );
}

#[test]
fn only_the_selected_current_confirmations_control_the_publication_cas() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let (_, mutation) = fixture(&stores, &[0]);
    let sql = Connection::open(&path).unwrap();
    reject_latest(&stores, &mutation, 1, 9_531);
    stores
        .materials
        .commit_confirmed_timing_course(&mutation)
        .unwrap();
    let before = published_counts(&sql);
    let mut stale = mutation;
    retarget(&mut stale, 9_532);
    reject_latest(&stores, &stale, 0, 9_533);
    assert!(matches!(
        stores.materials.commit_confirmed_timing_course(&stale),
        Err(StorageError::Conflict(_))
    ));
    assert_eq!(published_counts(&sql), before);
    let completed: i64 = sql
        .query_row(
            "SELECT COUNT(*) FROM idempotency_keys WHERE key=?1",
            [&stale.request.request_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(completed, 0);
}

#[test]
fn failure_of_the_last_permanent_receipt_rolls_back_every_published_row() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let (_, mutation) = fixture(&stores, &[0, 1, 2]);
    let sql = Connection::open(&path).unwrap();
    let original = old_evidence(&sql);
    sql.execute_batch("CREATE TRIGGER fail_timing_publication BEFORE INSERT ON processing_commands BEGIN SELECT RAISE(ABORT,'controlled final receipt failure'); END;").unwrap();
    assert!(stores
        .materials
        .commit_confirmed_timing_course(&mutation)
        .is_err());
    assert_eq!(published_counts(&sql), (0, 0, 0, 0, 0));
    assert_eq!(old_evidence(&sql), original);
    let envelopes: i64 = sql
        .query_row(
            "SELECT COUNT(*) FROM idempotency_keys WHERE key=?1",
            [&mutation.request.request_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(envelopes, 0);
    sql.execute_batch("DROP TRIGGER fail_timing_publication")
        .unwrap();
    stores
        .materials
        .commit_confirmed_timing_course(&mutation)
        .unwrap();
    assert_eq!(published_counts(&sql), (1, 3, 3, 1, 1));
    assert!(mutation.plan.complete_source_coverage);
}

#[test]
fn permanent_scope_and_existing_learned_content_cannot_be_replaced() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let (_, mut mutation) = fixture(&stores, &[0]);
    let sql = Connection::open(&path).unwrap();
    let original = stores
        .materials
        .commit_confirmed_timing_course(&mutation)
        .unwrap();
    let key = mutation.request.request_id.clone();
    let fingerprint = mutation.request.fingerprint().unwrap();
    assert_eq!(
        stores
            .idempotency
            .begin(&key, &fingerprint, 200_000_000)
            .unwrap(),
        IdemBegin::Replayed(original)
    );
    assert!(stores
        .idempotency
        .begin(&key, "changed input", 200_000_000)
        .is_err());
    assert!(stores
        .idempotency
        .begin_processing(&key, &fingerprint, "foreign service", None, 200_000_000)
        .is_err());
    assert!(stores
        .idempotency
        .begin_file_command(&key, &content_hash(b"foreign file"), 200_000_000)
        .is_err());
    let sentence_id = mutation.material.sentence_ids()[0].clone();
    sql.execute(
        "INSERT INTO practice_events(event_id,material_id,sentence_id,json) VALUES(?1,?2,?3,?4)",
        params![
            uuid(9_541),
            mutation.material.material_id,
            sentence_id,
            "original practice evidence"
        ],
    )
    .unwrap();
    let expected_material = stores
        .materials
        .get(&mutation.material.material_id)
        .unwrap();
    let expected_media = stores
        .materials
        .media_assets(&mutation.material.material_id)
        .unwrap();
    retarget(&mut mutation, 9_542);
    stores
        .materials
        .commit_confirmed_timing_course(&mutation)
        .unwrap();
    assert_eq!(published_counts(&sql), (1, 1, 1, 1, 2));
    retarget(&mut mutation, 9_543);
    mutation.media.raw_audio_path = "different source.wav".into();
    mutation.media.clean_audio_path = "different source.wav".into();
    assert!(matches!(
        stores.materials.commit_confirmed_timing_course(&mutation),
        Err(StorageError::Conflict(_))
    ));
    assert_eq!(published_counts(&sql), (1, 1, 1, 1, 2));
    assert_eq!(
        stores
            .materials
            .get(&mutation.material.material_id)
            .unwrap(),
        expected_material
    );
    assert_eq!(
        stores
            .materials
            .media_assets(&mutation.material.material_id)
            .unwrap(),
        expected_media
    );
    let practice: String = sql
        .query_row(
            "SELECT json FROM practice_events WHERE event_id=?1",
            [uuid(9_541)],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(practice, "original practice evidence");
}

#[test]
fn wrong_plan_media_or_result_and_corrupt_receipts_are_never_repaired_into_success() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let (_, mut mutation) = fixture(&stores, &[0]);
    let sql = Connection::open(&path).unwrap();
    let original_result = mutation.result.clone();
    mutation.result = b"different response".to_vec();
    assert!(stores
        .materials
        .commit_confirmed_timing_course(&mutation)
        .is_err());
    mutation.result = original_result;
    mutation.media.clean_audio_path = "modified.wav".into();
    assert!(stores
        .materials
        .commit_confirmed_timing_course(&mutation)
        .is_err());
    mutation.media.clean_audio_path = mutation.media.raw_audio_path.clone();
    mutation.plan.complete_source_coverage = true;
    assert!(stores
        .materials
        .commit_confirmed_timing_course(&mutation)
        .is_err());
    mutation.plan.complete_source_coverage = false;
    assert_eq!(published_counts(&sql), (0, 0, 0, 0, 0));
    stores
        .materials
        .commit_confirmed_timing_course(&mutation)
        .unwrap();
    sql.execute(
        "UPDATE processing_commands SET result=?1 WHERE request_id=?2",
        params![
            b"corrupt saved publication".as_slice(),
            mutation.request.request_id
        ],
    )
    .unwrap();
    let before = published_counts(&sql);
    assert!(stores
        .materials
        .commit_confirmed_timing_course(&mutation)
        .is_err());
    assert_eq!(published_counts(&sql), before);
    let retained: Vec<u8> = sql
        .query_row(
            "SELECT result FROM processing_commands WHERE request_id=?1",
            [&mutation.request.request_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(retained, b"corrupt saved publication");
}

#[test]
fn read_only_publication_lookup_keeps_historical_scope_and_never_creates_or_repairs() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let (_, mutation) = fixture(&stores, &[0]);
    let sql = Connection::open(&path).unwrap();
    let before = old_evidence(&sql);
    assert!(stores
        .materials
        .get_confirmed_timing_course(&mutation.request)
        .unwrap()
        .is_none());
    assert_eq!(published_counts(&sql), (0, 0, 0, 0, 0));
    assert_eq!(old_evidence(&sql), before);
    let original = stores
        .materials
        .commit_confirmed_timing_course(&mutation)
        .unwrap();
    reject_latest(&stores, &mutation, 0, 9_551);
    let current = old_evidence(&sql);
    assert_eq!(
        stores
            .materials
            .get_confirmed_timing_course(&mutation.request)
            .unwrap(),
        Some(original.clone())
    );
    assert_eq!(old_evidence(&sql), current);
    let mut changed = mutation.request.clone();
    changed.now_ms += 1;
    assert!(matches!(
        stores.materials.get_confirmed_timing_course(&changed),
        Err(StorageError::Conflict(_))
    ));
    changed.request_id = "not-a-uuid".into();
    assert!(stores
        .materials
        .get_confirmed_timing_course(&changed)
        .is_err());
    let counts = published_counts(&sql);
    sql.execute(
        "UPDATE processing_commands SET result=?1 WHERE request_id=?2",
        params![
            b"invalid saved receipt".as_slice(),
            mutation.request.request_id
        ],
    )
    .unwrap();
    assert!(stores
        .materials
        .get_confirmed_timing_course(&mutation.request)
        .is_err());
    assert_eq!(published_counts(&sql), counts);
    let retained: Vec<u8> = sql
        .query_row(
            "SELECT result FROM processing_commands WHERE request_id=?1",
            [&mutation.request.request_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(retained, b"invalid saved receipt");
    assert_eq!(old_evidence(&sql), current);
}
