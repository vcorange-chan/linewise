use async_trait::async_trait;
use linewise_app::{
    audio_import::ProcessAudioRequest,
    contract::{CommandResult, Event},
    offline_audio::{
        offline_sentence_readiness, plan_english_sentences, OfflineAudioExecution,
        OfflineAudioMode, OfflineSentenceReadiness,
    },
    text_import::{TextAlignmentResponse, TextAlignmentStatus},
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
    atomic::{AtomicBool, AtomicUsize, Ordering},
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
fn missing_optional_ctc_retains_a_marked_coarse_block_and_reuses_recorded_asr() {
    let raw = track(vec![cue(0, 0, 4000, "One sentence. Next sentence.")]);
    let (mut app, text, asr) = fixture(raw.clone());
    for now in [100, 101] {
        let result = run(&mut app, asr.clone(), now).unwrap();
        let material = app.material(&result.material_id).unwrap().unwrap();
        assert_eq!(material.raw, raw);
        assert_eq!(material.sentences.len(), 1);
        assert_eq!(
            material.sentences[0].raw_text,
            "One sentence. Next sentence."
        );
        assert_eq!(
            (material.sentences[0].start_ms, material.sentences[0].end_ms),
            (0, 4000)
        );
        assert_eq!(
            material.sentences[0].fidelity,
            linewise_core::SplitFidelity::Degraded
        );
        assert!(material.sentences[0].words.is_empty());
    }
    assert!(!app.events_since(0).iter().any(|e| matches!(
        e.event,
        Event::TaskStageChanged {
            stage: Stage::Refill,
            ..
        }
    )));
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

struct LocalAlignment {
    calls: AtomicUsize,
    preflights: AtomicUsize,
    missing: AtomicBool,
    response: TextAlignmentResponse,
    failure: Option<ProviderError>,
    expected_sentences: Vec<String>,
    journal: Arc<dyn CheckpointRepo>,
    task: Mutex<String>,
    requests: Mutex<Vec<linewise_app::text_import::LocalAlignmentRequest>>,
}
impl LocalAlignment {
    fn new(journal: Arc<dyn CheckpointRepo>, response: TextAlignmentResponse) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            preflights: AtomicUsize::new(0),
            missing: AtomicBool::new(false),
            response,
            failure: None,
            expected_sentences: vec!["Hello world.".into(), " Next we test.".into()],
            journal,
            task: Mutex::new(String::new()),
            requests: Mutex::new(Vec::new()),
        }
    }
}
#[async_trait]
impl RawProvider for LocalAlignment {
    fn identity(&self) -> &str {
        "native-ctc:unchanged-config-path:quality-v1"
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn preflight_fresh_local(&self, _: &[u8]) -> Result<(), ProviderError> {
        self.preflights.fetch_add(1, Ordering::SeqCst);
        if self.missing.load(Ordering::SeqCst) {
            return Err(ProviderError::NotSent {
                cause: linewise_providers::NotSentCause::InvalidInput {
                    detail: "ctc_model_missing".into(),
                },
            });
        }
        Ok(())
    }
    async fn send(&self, task: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.task.lock().unwrap() = task.into();
        let request: linewise_app::text_import::LocalAlignmentRequest =
            serde_json::from_slice(request).unwrap();
        assert_eq!(request.operation, "align_text");
        assert_eq!(request.audio_path, "private-native.wav");
        assert_eq!(request.source_hash, content_hash(b"native-pcm"));
        assert_eq!(request.sentences, self.expected_sentences);
        self.requests.lock().unwrap().push(request);
        if let Some(failure) = &self.failure {
            return Err(failure.clone());
        }
        Ok(serde_json::to_vec(&self.response).unwrap())
    }
    fn decode_response(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
        assert_eq!(
            self.journal
                .raw_response(&self.task.lock().unwrap())
                .unwrap()
                .as_deref(),
            Some(raw)
        );
        Ok(raw.to_vec())
    }
}
fn coarse_track() -> Subtitle {
    track(vec![cue(7, 100, 2000, "Hello world. Next we test.")])
}
fn aligned_reply() -> TextAlignmentResponse {
    let mut evidence = evidenced_cue();
    for word in &mut evidence.words {
        word.confidence = Some(0.9);
    }
    let mut first = cue(0, 100, 900, "Hello world.");
    first.words = evidence.words[..2].to_vec();
    let mut second = cue(1, 1100, 2000, " Next we test.");
    second.words = evidence.words[2..].to_vec();
    TextAlignmentResponse {
        status: TextAlignmentStatus::Aligned,
        subtitle: Some(track(vec![first, second])),
        reason: None,
        acoustic_boundaries: None,
    }
}
fn alignment_context(alignment: Option<Arc<dyn RawProvider>>) -> OfflineAudioExecution {
    OfflineAudioExecution {
        mode: OfflineAudioMode::EnglishSentencesV1,
        alignment,
    }
}
fn run_alignment(
    app: &mut App,
    asr: Arc<LocalAsr>,
    alignment: Option<Arc<dyn RawProvider>>,
    now: i64,
) -> Result<CommandResult, AppError> {
    futures::executor::block_on(app.process_audio_offline_with_alignment(
        request(),
        asr,
        alignment_context(alignment),
        now,
    ))
}

#[test]
fn readiness_distinguishes_missing_timing_without_rewriting_sentence_candidates() {
    let OfflineSentenceReadiness::NeedsAlignment(need) =
        offline_sentence_readiness(&coarse_track()).unwrap()
    else {
        panic!("coarse internal cut must require alignment");
    };
    assert_eq!(need.cue_id, 7);
    assert_eq!(need.sentences, ["Hello world.", " Next we test."]);
    assert_eq!(
        need.endings,
        [
            SentenceEnding::TerminalPunctuation,
            SentenceEnding::TerminalPunctuation
        ]
    );
    assert!(matches!(
        offline_sentence_readiness(&track(vec![evidenced_cue()])).unwrap(),
        OfflineSentenceReadiness::Ready(_)
    ));
}

#[test]
fn reliable_whisper_boundaries_do_not_preflight_or_dispatch_configured_ctc() {
    let (mut app, text, asr) = fixture(track(vec![evidenced_cue()]));
    let alignment = Arc::new(LocalAlignment::new(asr.journal.clone(), aligned_reply()));
    alignment.missing.store(true, Ordering::SeqCst);
    let result = run_alignment(&mut app, asr.clone(), Some(alignment.clone()), 100).unwrap();
    assert_eq!(result.sentence_count, 2);
    assert_eq!(alignment.preflights.load(Ordering::SeqCst), 0);
    assert_eq!(alignment.calls.load(Ordering::SeqCst), 0);
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(text.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn added_ctc_context_reuses_original_asr_task_and_stores_only_derived_alignment() {
    let original = coarse_track();
    let (mut app, text, asr) = fixture(original.clone());
    // Seed an already recorded ASR through the ordinary executor, without
    // creating a material under a different processing context.
    let input = request();
    let logical = serde_json::to_vec(&serde_json::json!({
        "operation":"transcribe_audio",
        "audio_path":format!("linewise-local-v1:sha256:{}",input.source_hash),
        "source_hash":input.source_hash,"language":input.language,
    }))
    .unwrap();
    let asr_task =
        content_hash(format!("{}:{}", asr.identity(), content_hash(&logical)).as_bytes());
    let _: Subtitle = futures::executor::block_on(linewise_app::executor::execute(
        &*asr.journal,
        &*asr,
        &asr_task,
        &logical,
    ))
    .unwrap();
    let raw_wire = asr.journal.raw_response(&asr_task).unwrap();
    let alignment = Arc::new(LocalAlignment::new(asr.journal.clone(), aligned_reply()));
    let mut next = request();
    next.idempotency_key = "019a0000-0000-7000-8000-000000000072".into();
    let result = futures::executor::block_on(app.process_audio_offline_with_alignment(
        next.clone(),
        asr.clone(),
        alignment_context(Some(alignment.clone())),
        101,
    ))
    .unwrap();
    let material = app.material(&result.material_id).unwrap().unwrap();
    assert_eq!(material.raw, original);
    assert_eq!(material.linear, aligned_reply().subtitle.unwrap());
    assert_eq!(material.sentences.len(), 2);
    assert_eq!(asr.journal.raw_response(&asr_task).unwrap(), raw_wire);
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(alignment.calls.load(Ordering::SeqCst), 1);
    assert_eq!(text.calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        futures::executor::block_on(app.process_audio_offline_with_alignment(
            next,
            asr.clone(),
            alignment_context(Some(alignment.clone())),
            102,
        ))
        .unwrap(),
        result
    );
    assert_eq!(alignment.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn alignment_rejects_external_adapter_before_asr_dispatch() {
    let (mut app, text, asr) = fixture(coarse_track());
    let external = spy("external-alignment");
    let error = run_alignment(&mut app, asr.clone(), Some(external.clone()), 100).unwrap_err();
    assert!(error
        .to_string()
        .contains("trusted local alignment adapter"));
    assert_eq!(asr.calls.load(Ordering::SeqCst), 0);
    assert_eq!(external.calls.load(Ordering::SeqCst), 0);
    assert_eq!(text.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn incomplete_rewritten_or_invalid_alignment_never_publishes_material() {
    let original = aligned_reply();
    let mut rewritten = original.clone();
    rewritten.subtitle.as_mut().unwrap().cues[0].text = "Changed fact.".into();
    let mut partial = original.clone();
    partial.subtitle.as_mut().unwrap().cues[1].words.pop();
    let mut overlap = original.clone();
    overlap.subtitle.as_mut().unwrap().cues[1].start_ms = 800;
    let mut missing_sentence = original;
    missing_sentence.subtitle.as_mut().unwrap().cues.pop();
    for response in [rewritten, partial, overlap, missing_sentence] {
        let (mut app, text, asr) = fixture(coarse_track());
        let alignment = Arc::new(LocalAlignment::new(asr.journal.clone(), response));
        for now in [100, 101] {
            assert!(run_alignment(&mut app, asr.clone(), Some(alignment.clone()), now).is_err());
        }
        assert!(app
            .material(&request().origin_hash.unwrap())
            .unwrap()
            .is_none());
        assert_eq!(alignment.calls.load(Ordering::SeqCst), 1);
        assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
        assert_eq!(text.calls.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn ctc_failure_cold_reopen_reuses_saved_asr_and_retains_failed_response() {
    for saved_failure in [false, true] {
        let root = std::env::temp_dir().join(format!(
            "linewise-app-offline-ctc-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let db = root.join("private.sqlite");
        let stores = SqliteStores::open(&db).unwrap();
        let text = spy("no-cloud");
        let asr = Arc::new(LocalAsr {
            identity: "native-whisper-gpu:model-sha256:recipe-v1",
            calls: AtomicUsize::new(0),
            raw: coarse_track(),
            journal: stores.checkpoints.clone(),
            task: Mutex::new(String::new()),
        });
        let response = if saved_failure {
            TextAlignmentResponse {
                status: TextAlignmentStatus::Failed,
                subtitle: None,
                reason: Some("existing CTC quality rejection remains a failure".into()),
                acoustic_boundaries: None,
            }
        } else {
            aligned_reply()
        };
        let alignment = Arc::new(LocalAlignment::new(
            stores.checkpoints.clone(),
            response.clone(),
        ));
        alignment.missing.store(!saved_failure, Ordering::SeqCst);
        let mut app = App::new(stores, text.clone());
        let initial = run_alignment(&mut app, asr.clone(), Some(alignment.clone()), 100);
        if saved_failure {
            assert_eq!(initial.unwrap().sentence_count, 1);
        } else {
            assert!(initial.is_err());
        }
        assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
        let asr_task = asr.task.lock().unwrap().clone();
        let ctc_task = alignment.task.lock().unwrap().clone();
        let asr_wire = asr.journal.raw_response(&asr_task).unwrap();
        let ctc_wire = if saved_failure {
            alignment.journal.raw_response(&ctc_task).unwrap()
        } else {
            None
        };
        drop(app);
        drop(asr);
        drop(alignment);
        let stores = SqliteStores::open(&db).unwrap();
        let asr = Arc::new(LocalAsr {
            identity: "native-whisper-gpu:model-sha256:recipe-v1",
            calls: AtomicUsize::new(0),
            raw: coarse_track(),
            journal: stores.checkpoints.clone(),
            task: Mutex::new(asr_task.clone()),
        });
        let alignment = Arc::new(LocalAlignment::new(stores.checkpoints.clone(), response));
        *alignment.task.lock().unwrap() = ctc_task.clone();
        let mut reopened = App::new(stores, text.clone());
        let result = run_alignment(&mut reopened, asr.clone(), Some(alignment.clone()), 101);
        if saved_failure {
            assert_eq!(result.unwrap().sentence_count, 1);
            assert_eq!(alignment.calls.load(Ordering::SeqCst), 0);
            assert_eq!(alignment.journal.raw_response(&ctc_task).unwrap(), ctc_wire);
            let material = reopened
                .material(&request().origin_hash.unwrap())
                .unwrap()
                .unwrap();
            assert_eq!(material.raw, coarse_track());
            assert_eq!(
                material.sentences[0].fidelity,
                linewise_core::SplitFidelity::Degraded
            );
            assert!(material.sentences[0].words.is_empty());
        } else {
            assert_eq!(result.unwrap().sentence_count, 2);
            assert_eq!(alignment.calls.load(Ordering::SeqCst), 1);
        }
        assert_eq!(asr.calls.load(Ordering::SeqCst), 0);
        assert_eq!(asr.journal.raw_response(&asr_task).unwrap(), asr_wire);
        assert_eq!(text.calls.load(Ordering::SeqCst), 0);
        drop(reopened);
        drop(asr);
        drop(alignment);
        drop(text);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn aligned_material_tail_failure_keeps_no_early_receipt_and_retries_without_models() {
    let original = coarse_track();
    let (mut app, text, asr) = fixture(original.clone());
    let alignment = Arc::new(LocalAlignment::new(asr.journal.clone(), aligned_reply()));
    let error =
        futures::executor::block_on(app.process_audio_offline_with_alignment_and_completion(
            request(),
            asr.clone(),
            alignment_context(Some(alignment.clone())),
            100,
            |app, result| {
                assert_eq!(app.material(&result.material_id)?.unwrap().raw, original);
                Err(AppError::Invalid("media completion not yet durable".into()))
            },
        ))
        .unwrap_err();
    assert!(error
        .to_string()
        .contains("media completion not yet durable"));
    assert!(!app
        .events_since(0)
        .iter()
        .any(|event| matches!(event.event, Event::MaterialReady { .. })));
    let repaired = AtomicUsize::new(0);
    let result =
        futures::executor::block_on(app.process_audio_offline_with_alignment_and_completion(
            request(),
            asr.clone(),
            alignment_context(Some(alignment.clone())),
            101,
            |app, result| {
                assert_eq!(app.material(&result.material_id)?.unwrap().raw, original);
                repaired.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        ))
        .unwrap();
    assert_eq!(result.sentence_count, 2);
    assert_eq!(repaired.load(Ordering::SeqCst), 1);
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(alignment.calls.load(Ordering::SeqCst), 1);
    assert_eq!(text.calls.load(Ordering::SeqCst), 0);
    let mode = OfflineAudioMode::EnglishSentencesV1;
    assert_eq!(
        mode.processing_identity_with_alignment(asr.identity(), None),
        mode.processing_identity(asr.identity())
    );
}

fn failed_alignment(status: TextAlignmentStatus) -> TextAlignmentResponse {
    TextAlignmentResponse {
        status,
        subtitle: None,
        reason: Some("ctc_evidence_below_threshold".into()),
        acoustic_boundaries: None,
    }
}

#[test]
fn known_ctc_failure_preserves_only_the_connected_coarse_block_and_original_words() {
    for status in [
        TextAlignmentStatus::Failed,
        TextAlignmentStatus::Unsupported,
    ] {
        let mut opening = cue(11, 0, 900, "Reliable opening.");
        opening.words = vec![
            WordSpan {
                start_ms: 100,
                end_ms: 350,
                text: "Reliable".into(),
                confidence: Some(0.92),
            },
            WordSpan {
                start_ms: 400,
                end_ms: 800,
                text: "opening".into(),
                confidence: None,
            },
        ];
        let mut middle = cue(12, 1000, 3000, "Difficult first. Difficult second.");
        // Partial source evidence must remain in raw, but cannot authorize an
        // internal cut or leak into the derived coarse block's word features.
        middle.words = vec![WordSpan {
            start_ms: 1100,
            end_ms: 1400,
            text: "Difficult".into(),
            confidence: Some(0.8),
        }];
        let mut ending = cue(13, 3100, 4000, "Reliable ending.");
        ending.words = vec![
            WordSpan {
                start_ms: 3200,
                end_ms: 3500,
                text: "Reliable".into(),
                confidence: Some(0.95),
            },
            WordSpan {
                start_ms: 3600,
                end_ms: 3900,
                text: "ending".into(),
                confidence: Some(0.96),
            },
        ];
        let original = track(vec![opening.clone(), middle, ending.clone()]);
        let (mut app, text, asr) = fixture(original.clone());
        let mut adapter = LocalAlignment::new(asr.journal.clone(), failed_alignment(status));
        adapter.expected_sentences = [
            "Reliable opening.",
            " Difficult first.",
            " Difficult second.",
            " Reliable ending.",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let alignment = Arc::new(adapter);
        let result = run_alignment(&mut app, asr.clone(), Some(alignment.clone()), 100).unwrap();
        let material = app.material(&result.material_id).unwrap().unwrap();
        assert_eq!(material.raw, original);
        assert_eq!(material.sentences.len(), 3);
        assert_eq!(material.sentences[0].words, opening.words);
        assert_eq!(material.sentences[2].words, ending.words);
        assert_eq!(
            material.sentences[0].fidelity,
            linewise_core::SplitFidelity::Evidenced
        );
        assert_eq!(
            material.sentences[2].fidelity,
            linewise_core::SplitFidelity::Evidenced
        );
        let coarse = &material.sentences[1];
        assert_eq!(coarse.raw_text, " Difficult first. Difficult second.");
        assert_eq!((coarse.start_ms, coarse.end_ms), (1000, 3000));
        assert!(coarse.words.is_empty());
        assert_eq!(coarse.fidelity, linewise_core::SplitFidelity::Degraded);
        assert_eq!(
            material
                .sentences
                .iter()
                .map(|sentence| sentence.raw_text.as_str())
                .collect::<String>(),
            "Reliable opening. Difficult first. Difficult second. Reliable ending."
        );
        assert!(app.course(&result.material_id).unwrap().sentences[1]
            .fallback_reason
            .as_ref()
            .unwrap()
            .contains("粗块"));
        assert_eq!(alignment.calls.load(Ordering::SeqCst), 1);
        assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
        assert_eq!(text.calls.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn known_ctc_failure_connects_only_candidates_without_an_independent_cut() {
    let original = track(vec![
        cue(0, 0, 1000, "Opening. Bad first"),
        cue(1, 1100, 3000, "continues. Another. End."),
    ]);
    let (mut app, _, asr) = fixture(original.clone());
    let mut adapter = LocalAlignment::new(
        asr.journal.clone(),
        failed_alignment(TextAlignmentStatus::Failed),
    );
    adapter.expected_sentences = ["Opening.", " Bad first continues.", " Another.", " End."]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let result = run_alignment(&mut app, asr, Some(Arc::new(adapter)), 100).unwrap();
    let material = app.material(&result.material_id).unwrap().unwrap();
    assert_eq!(material.raw, original);
    assert_eq!(material.sentences.len(), 1);
    assert_eq!(
        material.sentences[0].raw_text,
        "Opening. Bad first continues. Another. End."
    );
    assert_eq!(
        (material.sentences[0].start_ms, material.sentences[0].end_ms),
        (0, 3000)
    );
    assert_eq!(
        material.sentences[0].fidelity,
        linewise_core::SplitFidelity::Degraded
    );
}

#[test]
fn coarse_fallback_requires_a_reliable_outer_end_and_rejects_false_failure_evidence() {
    let mut false_failure = failed_alignment(TextAlignmentStatus::Failed);
    false_failure.subtitle = aligned_reply().subtitle;
    for (estimated, response) in [
        (true, failed_alignment(TextAlignmentStatus::Failed)),
        (false, false_failure),
    ] {
        let mut original = coarse_track();
        original.cues[0].end_estimated = estimated;
        let (mut app, _, asr) = fixture(original);
        let alignment = Arc::new(LocalAlignment::new(asr.journal.clone(), response));
        for now in [100, 101] {
            assert!(run_alignment(&mut app, asr.clone(), Some(alignment.clone()), now).is_err());
        }
        assert!(app
            .material(&request().origin_hash.unwrap())
            .unwrap()
            .is_none());
        assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
        assert_eq!(alignment.calls.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn unknown_ctc_result_and_cancellation_do_not_become_a_successful_coarse_course() {
    for failure in [
        ProviderError::Ambiguous {
            task_ref: "unknown-native-exit".into(),
        },
        ProviderError::Cancelled,
    ] {
        let (mut app, _, asr) = fixture(coarse_track());
        let mut adapter = LocalAlignment::new(
            asr.journal.clone(),
            failed_alignment(TextAlignmentStatus::Failed),
        );
        let cancelled = matches!(failure, ProviderError::Cancelled);
        adapter.failure = Some(failure);
        let alignment = Arc::new(adapter);
        for now in [100, 101] {
            assert!(run_alignment(&mut app, asr.clone(), Some(alignment.clone()), now).is_err());
        }
        assert!(app
            .material(&request().origin_hash.unwrap())
            .unwrap()
            .is_none());
        // Existing trusted-local cancellation permits an explicit user retry;
        // unknown native outcomes never permit another dispatch.
        assert_eq!(
            alignment.calls.load(Ordering::SeqCst),
            if cancelled { 2 } else { 1 }
        );
        assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn coarse_material_media_failure_reuses_both_saved_models_before_completion() {
    let original = coarse_track();
    let (mut app, _, asr) = fixture(original.clone());
    let alignment = Arc::new(LocalAlignment::new(
        asr.journal.clone(),
        failed_alignment(TextAlignmentStatus::Failed),
    ));
    let first =
        futures::executor::block_on(app.process_audio_offline_with_alignment_and_completion(
            request(),
            asr.clone(),
            alignment_context(Some(alignment.clone())),
            100,
            |_, _| Err(AppError::Invalid("retained media not durable yet".into())),
        ));
    assert!(first.unwrap_err().to_string().contains("not durable"));
    assert!(!app
        .events_since(0)
        .iter()
        .any(|event| matches!(event.event, Event::MaterialReady { .. })));
    let result =
        futures::executor::block_on(app.process_audio_offline_with_alignment_and_completion(
            request(),
            asr.clone(),
            alignment_context(Some(alignment.clone())),
            101,
            |app, result| {
                let material = app.material(&result.material_id)?.unwrap();
                assert_eq!(material.raw, original);
                assert_eq!(
                    material.sentences[0].fidelity,
                    linewise_core::SplitFidelity::Degraded
                );
                Ok(())
            },
        ))
        .unwrap();
    assert_eq!(result.sentence_count, 1);
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(alignment.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn pending_v1_uuid_cannot_silently_adopt_the_v2_fallback_or_dispatch_again() {
    let stores = SqliteStores::memory().unwrap();
    let text = spy("no-cloud");
    let asr = Arc::new(LocalAsr {
        identity: "native-whisper-gpu:model-sha256:recipe-v1",
        calls: AtomicUsize::new(0),
        raw: coarse_track(),
        journal: stores.checkpoints.clone(),
        task: Mutex::new(String::new()),
    });
    let alignment = Arc::new(LocalAlignment::new(
        stores.checkpoints.clone(),
        failed_alignment(TextAlignmentStatus::Failed),
    ));
    let request = request();
    // Persist exactly the old outer service identity, without running the old
    // model or inventing any successful/raw receipt for its unfinished job.
    let old_recipe = "offline-audio-native-ctc-boundaries-v1";
    let old_identity = format!(
        "{old_recipe}:{}",
        content_hash(
            [
                old_recipe,
                OfflineAudioMode::EnglishSentencesV1.recipe(),
                asr.identity(),
                alignment.identity(),
            ]
            .join("\0")
            .as_bytes()
        )
    );
    let input = format!(
        "{{\"processing_version\":1,\"source_hash\":\"{}\",\"language\":\"en\",\"duration_ms\":90000,\"asr_identity\":\"{}\",\"audio_hash\":\"{}\",\"offline_sentence_recipe\":\"{}\",\"offline_alignment_identity\":\"{}\"}}",
        request.origin_hash.as_ref().unwrap(), asr.identity(), request.source_hash,
        OfflineAudioMode::EnglishSentencesV1.recipe(), alignment.identity()
    );
    stores
        .idempotency
        .begin_processing(
            &request.idempotency_key,
            &content_hash(input.as_bytes()),
            &old_identity,
            None,
            100,
        )
        .unwrap();
    let mut app = App::new(stores, text);
    let error = run_alignment(&mut app, asr.clone(), Some(alignment.clone()), 101).unwrap_err();
    assert!(error.to_string().contains("service changed"));
    assert_eq!(asr.calls.load(Ordering::SeqCst), 0);
    assert_eq!(alignment.calls.load(Ordering::SeqCst), 0);
    assert!(app
        .material(request.origin_hash.as_ref().unwrap())
        .unwrap()
        .is_none());
}

struct AnnotatedAsr {
    calls: AtomicUsize,
    wire: Vec<u8>,
}
impl AnnotatedAsr {
    fn new(raw: &Subtitle, degraded_ids: &[u64]) -> Arc<Self> {
        let mut wire = serde_json::to_value(raw).unwrap();
        if !degraded_ids.is_empty() {
            wire["timing_degradations"] = serde_json::json!(degraded_ids.iter()
                .map(|cue_id|serde_json::json!({"cue_id":cue_id,"code":"asr.zero_width_segment_retained"}))
                .collect::<Vec<_>>());
        }
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            wire: serde_json::to_vec(&wire).unwrap(),
        })
    }
}
#[async_trait]
impl RawProvider for AnnotatedAsr {
    fn identity(&self) -> &str {
        "controlled-native-annotated-asr-v1"
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.wire.clone())
    }
}
struct EveryCueGrouping {
    calls: AtomicUsize,
    groups: Vec<Vec<usize>>,
}
#[async_trait]
impl RawProvider for EveryCueGrouping {
    fn identity(&self) -> &str {
        "controlled-group-each-cue"
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let request: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(request["operation"], "group_fragments");
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::to_vec(&serde_json::json!({"groups": self.groups})).unwrap())
    }
}
fn annotation_track() -> Subtitle {
    let mut first = cue(11, 0, 900, "Reliable opening.");
    first.words = vec![WordSpan {
        start_ms: 0,
        end_ms: 900,
        text: "Reliable opening.".into(),
        confidence: Some(0.9),
    }];
    let middle = cue(94 << 32, 1000, 3000, "Retained source.");
    let mut last = cue(13, 3100, 4000, "Reliable ending.");
    last.words = vec![WordSpan {
        start_ms: 3100,
        end_ms: 4000,
        text: "Reliable ending.".into(),
        confidence: Some(0.9),
    }];
    track(vec![first, middle, last])
}

#[test]
fn annotated_source_marks_only_affected_offline_sentence_and_keeps_raw_and_other_words() {
    let raw = annotation_track();
    let asr = AnnotatedAsr::new(&raw, &[94 << 32]);
    let mut app = App::new(SqliteStores::memory().unwrap(), spy("unused-text"));
    let result = futures::executor::block_on(app.process_audio_offline(
        request(),
        asr.clone(),
        OfflineAudioMode::EnglishSentencesV1,
        100,
    ))
    .unwrap();
    let stored = app.material(&result.material_id).unwrap().unwrap();
    assert_eq!(stored.raw, raw);
    assert_eq!(stored.sentences.len(), 3);
    assert_eq!(stored.sentences[0].words, raw.cues[0].words);
    assert_eq!(stored.sentences[2].words, raw.cues[2].words);
    assert_eq!(
        stored.sentences[0].fidelity,
        linewise_core::SplitFidelity::Evidenced
    );
    assert_eq!(
        stored.sentences[1].fidelity,
        linewise_core::SplitFidelity::Degraded
    );
    assert!(stored.sentences[1].words.is_empty());
    assert_eq!(
        stored.sentences[2].fidelity,
        linewise_core::SplitFidelity::Evidenced
    );
    assert!(app.course(&result.material_id).unwrap().sentences[1]
        .fallback_reason
        .as_ref()
        .unwrap()
        .contains("粗块"));
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
}
#[test]
fn configured_text_pipeline_uses_the_same_source_degradation_mapping_without_changing_normal_groups(
) {
    let raw = annotation_track();
    let asr = AnnotatedAsr::new(&raw, &[94 << 32]);
    let text = Arc::new(EveryCueGrouping {
        calls: AtomicUsize::new(0),
        groups: vec![vec![0], vec![1], vec![2]],
    });
    let mut app = App::new(SqliteStores::memory().unwrap(), text.clone());
    let result = futures::executor::block_on(app.process_audio_with_configured_text_services(
        request(),
        asr.clone(),
        100,
    ))
    .unwrap();
    let stored = app.material(&result.material_id).unwrap().unwrap();
    assert_eq!(stored.raw, raw);
    assert_eq!(stored.sentences.len(), 3);
    assert_eq!(
        stored.sentences[0].fidelity,
        linewise_core::SplitFidelity::Evidenced
    );
    assert_eq!(
        stored.sentences[1].fidelity,
        linewise_core::SplitFidelity::Degraded
    );
    assert!(stored.sentences[1].words.is_empty());
    assert_eq!(
        stored.sentences[2].fidelity,
        linewise_core::SplitFidelity::Evidenced
    );
    assert_eq!(text.calls.load(Ordering::SeqCst), 1);
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
}
#[test]
fn missing_ctc_coarse_result_survives_cold_reopen_and_replay_without_any_provider_calls() {
    let root = std::env::temp_dir().join(format!(
        "linewise-no-ctc-continuity-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("state.sqlite");
    let raw = track(vec![cue(1, 0, 4000, "First sentence. Second sentence.")]);
    let first_asr = AnnotatedAsr::new(&raw, &[]);
    let mut app = App::new(SqliteStores::open(&path).unwrap(), spy("unused"));
    let result = futures::executor::block_on(app.process_audio_offline(
        request(),
        first_asr.clone(),
        OfflineAudioMode::EnglishSentencesV1,
        100,
    ))
    .unwrap();
    drop(app);
    let cold_asr = AnnotatedAsr::new(&raw, &[]);
    let mut cold = App::new(
        SqliteStores::open(&path).unwrap(),
        spy("different-unused-text"),
    );
    assert_eq!(
        futures::executor::block_on(cold.process_audio_offline(
            request(),
            cold_asr.clone(),
            OfflineAudioMode::EnglishSentencesV1,
            101,
        ))
        .unwrap(),
        result
    );
    let stored = cold.material(&result.material_id).unwrap().unwrap();
    assert_eq!(stored.raw, raw);
    assert_eq!(stored.sentences.len(), 1);
    assert_eq!(
        stored.sentences[0].fidelity,
        linewise_core::SplitFidelity::Degraded
    );
    assert_eq!(
        stored.sentences[0].raw_text,
        "First sentence. Second sentence."
    );
    assert_eq!(first_asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(cold_asr.calls.load(Ordering::SeqCst), 0);
    drop(cold);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn missing_ctc_still_refuses_an_unreliable_outer_endpoint() {
    let mut source = cue(1, 0, 4000, "First sentence. Second sentence.");
    source.end_estimated = true;
    let (mut app, _, asr) = fixture(track(vec![source]));
    assert!(run(&mut app, asr, 100).is_err());
    assert!(app
        .material(request().origin_hash.as_ref().unwrap())
        .unwrap()
        .is_none());
}
#[test]
fn old_no_ctc_outer_policy_cannot_silently_adopt_current_continuity_policy() {
    for completed in [false, true] {
        let stores = SqliteStores::memory().unwrap();
        let text = spy("unused");
        let asr = Arc::new(LocalAsr {
            identity: "native-whisper-gpu:model-sha256:recipe-v1",
            calls: AtomicUsize::new(0),
            raw: coarse_track(),
            journal: stores.checkpoints.clone(),
            task: Mutex::new(String::new()),
        });
        let request = request();
        let mode = OfflineAudioMode::EnglishSentencesV1;
        let mut old = mode.recipe().as_bytes().to_vec();
        old.push(0);
        old.extend_from_slice(asr.identity().as_bytes());
        let old_identity = format!("offline-audio-v1:{}", content_hash(&old));
        let input=format!(
            "{{\"processing_version\":1,\"source_hash\":\"{}\",\"language\":\"en\",\"duration_ms\":90000,\"asr_identity\":\"{}\",\"audio_hash\":\"{}\",\"offline_sentence_recipe\":\"{}\"}}",
            request.origin_hash.as_ref().unwrap(),asr.identity(),request.source_hash,mode.recipe());
        let fingerprint = content_hash(input.as_bytes());
        stores
            .idempotency
            .begin_processing(
                &request.idempotency_key,
                &fingerprint,
                &old_identity,
                None,
                100,
            )
            .unwrap();
        let original_result = serde_json::to_vec(&CommandResult {
            material_id: "historical-result".into(),
            sentence_count: 1,
        })
        .unwrap();
        if completed {
            stores
                .idempotency
                .finish(&request.idempotency_key, &fingerprint, &original_result)
                .unwrap();
        }
        let idem = stores.idempotency.clone();
        let mut app = App::new(stores, text);
        assert!(run(&mut app, asr.clone(), 101)
            .unwrap_err()
            .to_string()
            .contains("service changed"));
        assert_eq!(asr.calls.load(Ordering::SeqCst), 0);
        let old_replay = idem
            .begin_processing(
                &request.idempotency_key,
                &fingerprint,
                &old_identity,
                None,
                102,
            )
            .unwrap();
        if completed {
            assert_eq!(
                old_replay,
                linewise_core::ports::IdemBegin::Replayed(original_result)
            );
        } else {
            assert_eq!(old_replay, linewise_core::ports::IdemBegin::InProgress);
        }
    }
}

#[test]
fn configured_group_crossing_a_marked_source_is_coarse_while_other_groups_keep_words() {
    let raw = annotation_track();
    let asr = AnnotatedAsr::new(&raw, &[94 << 32]);
    let text = Arc::new(EveryCueGrouping {
        calls: AtomicUsize::new(0),
        groups: vec![vec![0, 1], vec![2]],
    });
    let mut app = App::new(SqliteStores::memory().unwrap(), text.clone());
    let result = futures::executor::block_on(app.process_audio_with_configured_text_services(
        request(),
        asr.clone(),
        100,
    ))
    .unwrap();
    let stored = app.material(&result.material_id).unwrap().unwrap();
    assert_eq!(stored.raw, raw);
    assert_eq!(stored.sentences.len(), 2);
    assert_eq!(
        stored.sentences[0].raw_text,
        "Reliable opening. Retained source."
    );
    assert_eq!(
        (stored.sentences[0].start_ms, stored.sentences[0].end_ms),
        (0, 3000)
    );
    assert_eq!(
        stored.sentences[0].fidelity,
        linewise_core::SplitFidelity::Degraded
    );
    assert!(stored.sentences[0].words.is_empty());
    assert_eq!(
        stored.sentences[1].fidelity,
        linewise_core::SplitFidelity::Evidenced
    );
    assert_eq!(stored.sentences[1].words, raw.cues[2].words);
    assert_eq!(text.calls.load(Ordering::SeqCst), 1);
}
#[test]
fn source_degradation_and_original_code_remain_durable_across_cold_reopen() {
    let root = std::env::temp_dir().join(format!(
        "linewise-source-continuity-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("state.sqlite");
    let raw = annotation_track();
    let asr = AnnotatedAsr::new(&raw, &[94 << 32]);
    let stores = SqliteStores::open(&path).unwrap();
    let journal = stores.checkpoints.clone();
    let mut app = App::new(stores, spy("unused-text"));
    let result = futures::executor::block_on(app.process_audio_offline(
        request(),
        asr.clone(),
        OfflineAudioMode::EnglishSentencesV1,
        100,
    ))
    .unwrap();
    let input = request();
    let execution = serde_json::to_vec(&linewise_app::audio_import::LocalAsrRequest {
        operation: "transcribe_audio".into(),
        audio_path: input.audio_path,
        source_hash: input.source_hash,
        language: input.language,
    })
    .unwrap();
    let task = linewise_app::local_request_identity_candidates(asr.identity(), &execution)
        .unwrap()
        .last()
        .unwrap()
        .0
        .clone();
    let original_wire = journal.raw_response(&task).unwrap().unwrap();
    assert_eq!(original_wire, asr.wire);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&original_wire).unwrap()["timing_degradations"]
            [0]["code"],
        "asr.zero_width_segment_retained"
    );
    drop(app);
    drop(journal);
    let stores = SqliteStores::open(&path).unwrap();
    let journal = stores.checkpoints.clone();
    let cold_asr = AnnotatedAsr::new(&raw, &[94 << 32]);
    let mut cold = App::new(stores, spy("unused-text-after-reopen"));
    assert_eq!(
        futures::executor::block_on(cold.process_audio_offline(
            request(),
            cold_asr.clone(),
            OfflineAudioMode::EnglishSentencesV1,
            101,
        ))
        .unwrap(),
        result
    );
    let stored = cold.material(&result.material_id).unwrap().unwrap();
    assert_eq!(stored.raw, raw);
    assert_eq!(
        stored.sentences[1].fidelity,
        linewise_core::SplitFidelity::Degraded
    );
    assert!(stored.sentences[1].words.is_empty());
    assert_eq!(stored.sentences[0].words, raw.cues[0].words);
    assert_eq!(stored.sentences[2].words, raw.cues[2].words);
    assert_eq!(journal.raw_response(&task).unwrap().unwrap(), original_wire);
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(cold_asr.calls.load(Ordering::SeqCst), 0);
    drop(cold);
    drop(journal);
    std::fs::remove_dir_all(root).unwrap();
}
