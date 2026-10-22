use async_trait::async_trait;
use linewise_app::{
    audio_import::ProcessAudioRequest,
    contract::{CommandResult, Event},
    offline_audio::{plan_english_sentences, OfflineAudioMode},
    App, AppError,
};
use linewise_core::{
    cachekey::content_hash, offline_sentences::SentenceEnding, ports::CheckpointRepo, Stage,
    Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    ProviderError,
};
use linewise_storage::SqliteStores;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};

struct TextSpy {
    identity: &'static str,
    calls: AtomicUsize,
}
#[async_trait]
impl RawProvider for TextSpy {
    fn identity(&self) -> &str {
        self.identity
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        panic!("offline processing must never dispatch a text service")
    }
}
struct LocalAsr {
    identity: &'static str,
    calls: AtomicUsize,
    raw: Subtitle,
    journal: Arc<dyn CheckpointRepo>,
    task: Mutex<String>,
}
#[async_trait]
impl RawProvider for LocalAsr {
    fn identity(&self) -> &str {
        self.identity
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn send(&self, task: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.task.lock().unwrap() = task.into();
        Ok(b"original-native-whisper-wire".to_vec())
    }
    fn decode_response(&self, wire: &[u8]) -> Result<Vec<u8>, String> {
        // The ordinary executor must save source bytes before any decode or
        // local sentence planning, including eventual timing rejection.
        assert_eq!(
            self.journal
                .raw_response(&self.task.lock().unwrap())
                .unwrap()
                .as_deref(),
            Some(wire)
        );
        serde_json::to_vec(&self.raw).map_err(|e| e.to_string())
    }
}
fn request() -> ProcessAudioRequest {
    ProcessAudioRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000000071".into(),
        audio_path: "private-native.wav".into(),
        source_hash: content_hash(b"native-pcm"),
        origin_hash: Some(content_hash(b"original-video")),
        language: "en".into(),
        media_duration_ms: 90_000,
    }
}
fn cue(id: u64, start_ms: u64, end_ms: u64, text: &str) -> SubtitleCue {
    SubtitleCue {
        id,
        start_ms,
        end_ms,
        end_estimated: false,
        text: text.into(),
        words: vec![],
    }
}
fn track(cues: Vec<SubtitleCue>) -> Subtitle {
    Subtitle {
        lang: "en".into(),
        cues,
    }
}
fn spy(identity: &'static str) -> Arc<TextSpy> {
    Arc::new(TextSpy {
        identity,
        calls: AtomicUsize::new(0),
    })
}
fn fixture(raw: Subtitle) -> (App, Arc<TextSpy>, Arc<LocalAsr>) {
    let stores = SqliteStores::memory().unwrap();
    let text = spy("cloud-text-before");
    let asr = Arc::new(LocalAsr {
        identity: "native-whisper-gpu:model-sha256:recipe-v1",
        calls: AtomicUsize::new(0),
        raw,
        journal: stores.checkpoints.clone(),
        task: Mutex::new(String::new()),
    });
    (App::new(stores, text.clone()), text, asr)
}
fn run(app: &mut App, asr: Arc<LocalAsr>, now: i64) -> Result<CommandResult, AppError> {
    futures::executor::block_on(app.process_audio_offline(
        request(),
        asr,
        OfflineAudioMode::EnglishSentencesV1,
        now,
    ))
}
fn evidenced_cue() -> SubtitleCue {
    let mut cue = cue(7, 100, 2000, "Hello world. Next we test.");
    cue.words = [
        (100, 400, "Hello"),
        (500, 900, "world"),
        (1100, 1300, "Next"),
        (1400, 1600, "we"),
        (1700, 2000, "test"),
    ]
    .into_iter()
    .map(|(start_ms, end_ms, text)| WordSpan {
        start_ms,
        end_ms,
        text: text.into(),
        confidence: None,
    })
    .collect();
    cue
}

#[test]
fn cross_chunk_sentences_reuse_common_storage_without_cloud_or_source_changes() {
    let raw = track(vec![
        cue(12, 0, 1500, "Um, today we"),
        cue(41, 1600, 3000, "discuss number 7."),
        cue(72, 3100, 4000, "Next we practise."),
    ]);
    let (mut app, text, asr) = fixture(raw.clone());
    let result = run(&mut app, asr.clone(), 100).unwrap();
    let material = app.material(&result.material_id).unwrap().unwrap();
    assert_eq!(result.material_id, request().origin_hash.unwrap());
    assert_eq!(material.raw, raw);
    assert_eq!(material.sentences.len(), 2);
    assert_eq!(
        material.sentences[0].raw_text,
        "Um, today we discuss number 7."
    );
    assert_eq!(material.sentences[1].raw_text, " Next we practise.");
    assert_eq!(
        (material.sentences[0].start_ms, material.sentences[0].end_ms),
        (0, 3000)
    );
    assert_eq!(text.calls.load(Ordering::SeqCst), 0);
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert!(app.events_since(0).iter().any(|event| event.event
        == Event::TaskStageChanged {
            stage: Stage::Resegment,
            percent: 100,
        }));
    assert_eq!(
        app.events_since(0).last().unwrap().event,
        Event::MaterialReady {
            material_id: result.material_id,
        }
    );
}

#[test]
fn long_confirmed_sentence_is_not_split_by_legacy_time_or_character_limits() {
    let first = "This sentence continues across several chunks ".repeat(4);
    let second = "and it keeps its complete original meaning ".repeat(4);
    let third = "until this final clause ends.";
    let raw = track(vec![
        cue(0, 0, 30_000, &first),
        cue(1, 30_000, 60_000, &second),
        cue(2, 60_000, 90_000, third),
    ]);
    let (mut app, text, asr) = fixture(raw);
    let result = run(&mut app, asr, 100).unwrap();
    let material = app.material(&result.material_id).unwrap().unwrap();
    assert_eq!(material.sentences.len(), 1);
    assert_eq!(
        material.sentences[0].raw_text,
        format!("{first}{second}{third}")
    );
    assert_eq!(
        (material.sentences[0].start_ms, material.sentences[0].end_ms),
        (0, 90_000)
    );
    assert_eq!(text.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn sentence_cuts_inside_a_cue_use_existing_word_times_and_preserve_unknown_scores() {
    let raw = track(vec![evidenced_cue()]);
    let (mut app, text, asr) = fixture(raw.clone());
    let result = run(&mut app, asr, 100).unwrap();
    let material = app.material(&result.material_id).unwrap().unwrap();
    assert_eq!(material.raw, raw);
    assert_eq!(material.sentences.len(), 2);
    assert_eq!(
        (material.sentences[0].start_ms, material.sentences[0].end_ms),
        (100, 900)
    );
    assert_eq!(
        (material.sentences[1].start_ms, material.sentences[1].end_ms),
        (1100, 2000)
    );
    assert_eq!(material.sentences[0].words, raw.cues[0].words[..2]);
    assert_eq!(material.sentences[1].words, raw.cues[0].words[2..]);
    assert!(material
        .sentences
        .iter()
        .flat_map(|sentence| &sentence.words)
        .all(|word| word.confidence.is_none()));
    assert_eq!(text.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn missing_word_times_require_ctc_and_keep_recorded_asr_for_retry() {
    let raw = track(vec![cue(0, 0, 4000, "One sentence. Next sentence.")]);
    let (mut app, text, asr) = fixture(raw);
    for now in [100, 101] {
        let error = run(&mut app, asr.clone(), now).unwrap_err();
        assert!(error.to_string().contains("requires CTC alignment"));
        assert!(app
            .material(&request().origin_hash.unwrap())
            .unwrap()
            .is_none());
    }
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(text.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn partial_mismatched_or_cross_sentence_word_evidence_cannot_support_a_cut() {
    let original = evidenced_cue();
    let mut partial = original.clone();
    partial.words.remove(3);
    let mut changed = original.clone();
    changed.words[1].text = "number".into();
    let mut spanning = original.clone();
    spanning.words = vec![WordSpan {
        start_ms: 100,
        end_ms: 2000,
        text: original.text.clone(),
        confidence: Some(0.95),
    }];
    let mut invalid_score = original.clone();
    invalid_score.words[0].confidence = Some(f32::NAN);
    for cue in [partial, changed, spanning, invalid_score] {
        let error = plan_english_sentences(&track(vec![cue])).unwrap_err();
        assert!(error.to_string().contains("requires CTC alignment"));
    }
}

#[test]
fn estimated_coarse_ends_require_alignment_instead_of_claiming_precision() {
    let mut raw = cue(0, 0, 4000, "One sentence.");
    raw.end_estimated = true;
    assert!(plan_english_sentences(&track(vec![raw]))
        .unwrap_err()
        .to_string()
        .contains("requires CTC alignment"));
}

#[test]
fn unfinished_tail_keeps_every_original_byte_and_its_ending_evidence() {
    let raw = track(vec![
        cue(0, 0, 1000, "  One sentence."),
        cue(1, 1100, 2000, "\nThen we are going to\t "),
    ]);
    let plan = plan_english_sentences(&raw).unwrap();
    assert_eq!(plan.linear.cues[0].text, "  One sentence.");
    assert_eq!(plan.linear.cues[1].text, "\nThen we are going to\t ");
    assert_eq!(
        plan.endings,
        [
            SentenceEnding::TerminalPunctuation,
            SentenceEnding::UnpunctuatedTail
        ]
    );
}

#[test]
fn changing_text_service_keeps_offline_replay_but_changing_asr_identity_conflicts() {
    let raw = track(vec![cue(0, 0, 1000, "Keep the original.")]);
    let (mut app, text_before, asr) = fixture(raw);
    let first = run(&mut app, asr.clone(), 100).unwrap();
    let events = app.events_since(0);
    let text_after = spy("cloud-text-after-different-model");
    app.replace_provider(text_after.clone());
    assert_eq!(run(&mut app, asr.clone(), 101).unwrap(), first);
    assert_eq!(app.events_since(0), events);
    let other_asr = Arc::new(LocalAsr {
        identity: "native-whisper-gpu:different-model-sha256:recipe-v1",
        calls: AtomicUsize::new(0),
        raw: asr.raw.clone(),
        journal: asr.journal.clone(),
        task: Mutex::new(String::new()),
    });
    assert!(run(&mut app, other_asr.clone(), 102).is_err());
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(other_asr.calls.load(Ordering::SeqCst), 0);
    assert_eq!(text_before.calls.load(Ordering::SeqCst), 0);
    assert_eq!(text_after.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn failed_media_tail_repairs_from_the_saved_material_before_publishing_receipt() {
    let raw = track(vec![cue(0, 0, 1000, "Keep the original.")]);
    let (mut app, text, asr) = fixture(raw.clone());
    let error = futures::executor::block_on(app.process_audio_offline_with_completion(
        request(),
        asr.clone(),
        OfflineAudioMode::EnglishSentencesV1,
        100,
        |app, result| {
            assert_eq!(app.material(&result.material_id)?.unwrap().raw, raw);
            Err(AppError::Invalid("media tail needs repair".into()))
        },
    ))
    .unwrap_err();
    assert!(error.to_string().contains("media tail needs repair"));
    assert!(!app
        .events_since(0)
        .iter()
        .any(|event| matches!(event.event, Event::MaterialReady { .. })));
    let repaired = AtomicUsize::new(0);
    let result = futures::executor::block_on(app.process_audio_offline_with_completion(
        request(),
        asr.clone(),
        OfflineAudioMode::EnglishSentencesV1,
        101,
        |app, result| {
            assert_eq!(app.material(&result.material_id)?.unwrap().raw, raw);
            repaired.fetch_add(1, Ordering::SeqCst);
            Ok(())
        },
    ))
    .unwrap();
    assert_eq!(result.sentence_count, 1);
    assert_eq!(repaired.load(Ordering::SeqCst), 1);
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(text.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn explicit_offline_entry_rejects_an_external_asr_before_dispatch() {
    let raw = track(vec![cue(0, 0, 1000, "Keep the original.")]);
    let (mut app, text, _) = fixture(raw);
    let external = spy("external-asr");
    let error = futures::executor::block_on(app.process_audio_offline(
        request(),
        external.clone(),
        OfflineAudioMode::EnglishSentencesV1,
        100,
    ))
    .unwrap_err();
    assert!(error.to_string().contains("trusted local ASR adapter"));
    assert_eq!(external.calls.load(Ordering::SeqCst), 0);
    assert_eq!(text.calls.load(Ordering::SeqCst), 0);
}

struct LegacyGrouping;
#[async_trait]
impl RawProvider for LegacyGrouping {
    fn identity(&self) -> &str {
        "legacy-grouping"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        Ok(br#"{"groups":[[0]]}"#.to_vec())
    }
}
#[test]
fn legacy_audio_keeps_its_original_fingerprint_and_cannot_replay_as_offline() {
    let raw = track(vec![cue(0, 0, 1000, "Keep the original.")]);
    let (mut app, _, asr) = fixture(raw);
    app.replace_provider(Arc::new(LegacyGrouping));
    let input = request();
    let result =
        futures::executor::block_on(app.process_audio(input.clone(), asr.clone(), 100)).unwrap();
    #[derive(serde::Serialize)]
    struct LegacyInput<'a> {
        processing_version: u32,
        source_hash: &'a str,
        language: &'a str,
        duration_ms: u64,
        asr_identity: &'a str,
        audio_hash: &'a str,
    }
    let bytes = serde_json::to_vec(&LegacyInput {
        processing_version: 1,
        source_hash: input.origin_hash.as_deref().unwrap(),
        language: &input.language,
        duration_ms: input.media_duration_ms,
        asr_identity: asr.identity(),
        audio_hash: &input.source_hash,
    })
    .unwrap();
    assert_eq!(
        app.material(&result.material_id)
            .unwrap()
            .unwrap()
            .processing_fingerprint,
        content_hash(&bytes),
    );
    assert!(run(&mut app, asr.clone(), 101).is_err());
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
}
