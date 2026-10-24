//! Shared English TXT policy contracts. All alignment time ranges are controlled
//! fixtures, not claims of real CTC/model or physical playback acceptance.
use async_trait::async_trait;
use linewise_app::{
    contract::{CommandResult, Event},
    text_import::{
        LocalAlignmentRequest, OfflineTextPolicy, ProcessTextRequest, TextAlignmentResponse,
        TextAlignmentStatus,
    },
    App, AppError,
};
use linewise_core::{
    cachekey::content_hash,
    execution::{Checkpoint, ReadingReason},
    offline_sentences::SentenceEnding,
    ports::{CheckpointRepo, StorageError},
    SplitFidelity, Subtitle, SubtitleCue, WordSpan,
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
    id: &'static str,
    calls: AtomicUsize,
    identity_reads: AtomicUsize,
}
#[async_trait]
impl RawProvider for TextSpy {
    fn identity(&self) -> &str {
        self.identity_reads.fetch_add(1, Ordering::SeqCst);
        self.id
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        panic!("offline TXT must never dispatch a text provider")
    }
}
fn spy(id: &'static str) -> Arc<TextSpy> {
    Arc::new(TextSpy {
        id,
        calls: AtomicUsize::new(0),
        identity_reads: AtomicUsize::new(0),
    })
}
#[derive(Clone, Copy)]
enum Reply {
    Aligned,
    Failed,
    Unsupported,
    Invalid,
    Ambiguous,
    Cancelled,
    NotSent,
}
struct Alignment {
    id: &'static str,
    reply: Reply,
    cue_duration: u64,
    calls: AtomicUsize,
    requests: Mutex<Vec<LocalAlignmentRequest>>,
    journal: Arc<dyn CheckpointRepo>,
    task: Mutex<String>,
    wire: Mutex<Vec<u8>>,
}
impl Alignment {
    fn new(id: &'static str, reply: Reply, journal: Arc<dyn CheckpointRepo>) -> Arc<Self> {
        Arc::new(Self {
            id,
            reply,
            cue_duration: 1000,
            calls: AtomicUsize::new(0),
            requests: Mutex::new(Vec::new()),
            journal,
            task: Mutex::new(String::new()),
            wire: Mutex::new(Vec::new()),
        })
    }
}
#[async_trait]
impl RawProvider for Alignment {
    fn identity(&self) -> &str {
        self.id
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.task.lock().unwrap() = task.into();
        let request: LocalAlignmentRequest = serde_json::from_slice(bytes).unwrap();
        self.requests.lock().unwrap().push(request.clone());
        match self.reply {
            Reply::Ambiguous => {
                return Err(ProviderError::Ambiguous {
                    task_ref: task.into(),
                })
            }
            Reply::Cancelled => return Err(ProviderError::Cancelled),
            Reply::NotSent => {
                return Err(ProviderError::NotSent {
                    cause: linewise_providers::NotSentCause::InvalidInput {
                        detail: "controlled native unavailable".into(),
                    },
                })
            }
            _ => (),
        }
        let wire = if matches!(self.reply, Reply::Invalid) {
            b"{saved-invalid-response".to_vec()
        } else {
            let (status, subtitle, reason) = match self.reply {
                Reply::Aligned => {
                    let cues = request
                        .sentences
                        .iter()
                        .enumerate()
                        .map(|(index, text)| {
                            let start = 100 + index as u64 * (self.cue_duration + 100);
                            let tokens = text.split_whitespace().collect::<Vec<_>>();
                            let step = self.cue_duration / tokens.len() as u64;
                            SubtitleCue {
                                id: index as u64,
                                start_ms: start,
                                end_ms: start + self.cue_duration,
                                end_estimated: false,
                                text: text.clone(),
                                words: tokens
                                    .into_iter()
                                    .enumerate()
                                    .map(|(index, token)| WordSpan {
                                        start_ms: start + index as u64 * step,
                                        end_ms: start + (index as u64 + 1) * step,
                                        text: token.into(),
                                        confidence: Some(0.9),
                                    })
                                    .collect(),
                            }
                        })
                        .collect();
                    (
                        TextAlignmentStatus::Aligned,
                        Some(Subtitle {
                            lang: request.language.clone(),
                            cues,
                        }),
                        None,
                    )
                }
                Reply::Unsupported => (
                    TextAlignmentStatus::Unsupported,
                    None,
                    Some("characters_not_in_installed_model".into()),
                ),
                _ => (
                    TextAlignmentStatus::Failed,
                    None,
                    Some("ctc_evidence_below_threshold".into()),
                ),
            };
            serde_json::to_vec(&TextAlignmentResponse {
                status,
                subtitle,
                reason,
                acoustic_boundaries: None,
            })
            .unwrap()
        };
        *self.wire.lock().unwrap() = wire.clone();
        Ok(wire)
    }
    fn decode_response(&self, wire: &[u8]) -> Result<Vec<u8>, String> {
        assert_eq!(
            self.journal
                .raw_response(&self.task.lock().unwrap())
                .unwrap()
                .as_deref(),
            Some(wire)
        );
        Ok(wire.to_vec())
    }
}
fn input(text: &str) -> ProcessTextRequest {
    ProcessTextRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000000073".into(),
        source: text.as_bytes().to_vec(),
        language: "en".into(),
        audio_path: Some("owned-private.wav".into()),
        audio_hash: Some(content_hash(b"controlled-pcm")),
        audio_duration_ms: Some(200_000),
    }
}
fn run(
    app: &mut App,
    request: ProcessTextRequest,
    alignment: Option<Arc<dyn RawProvider>>,
    now: i64,
) -> Result<CommandResult, AppError> {
    futures::executor::block_on(app.process_offline_text(request, alignment, now))
}
#[test]
fn local_plan_keeps_abbreviations_numbers_whitespace_and_explicit_unfinished_tail() {
    let original = "  Dr. Smith has 3.14 units.\nNext we use e.g. copper. Then we are going to\t ";
    let policy = OfflineTextPolicy::EnglishOfflineSentencesV1;
    let plan = policy.sentence_plan(original);
    assert_eq!(plan.sentences.concat(), original);
    assert_eq!(
        plan.sentences,
        [
            "  Dr. Smith has 3.14 units.",
            "\nNext we use e.g. copper.",
            " Then we are going to\t "
        ]
    );
    assert_eq!(
        plan.endings,
        [
            SentenceEnding::TerminalPunctuation,
            SentenceEnding::TerminalPunctuation,
            SentenceEnding::UnpunctuatedTail
        ]
    );
    let stores = SqliteStores::memory().unwrap();
    let journal = stores.checkpoints.clone();
    let text = spy("cloud-text-must-not-be-read");
    let mut app = App::new(stores, text.clone());
    let identity_reads = text.identity_reads.load(Ordering::SeqCst);
    let alignment = Alignment::new("native-alignment-v1", Reply::Aligned, journal);
    let result = run(&mut app, input(original), Some(alignment.clone()), 100).unwrap();
    let material = app.material(&result.material_id).unwrap().unwrap();
    assert_eq!(
        material
            .raw
            .cues
            .iter()
            .map(|cue| cue.text.as_str())
            .collect::<String>(),
        original
    );
    assert_eq!(
        material
            .sentences
            .iter()
            .map(|sentence| sentence.raw_text.as_str())
            .collect::<Vec<_>>(),
        plan.sentences
    );
    assert_eq!(material.sentences[0].fidelity, SplitFidelity::Evidenced);
    assert_eq!(material.sentences[2].fidelity, SplitFidelity::Degraded);
    assert!(material.sentences[2].words.is_empty());
    assert!(!material.raw.cues[2].words.is_empty());
    assert!(!material.linear.cues[2].words.is_empty());
    assert!(app
        .course(&result.material_id)
        .unwrap()
        .sentences
        .iter()
        .all(|sentence| sentence.translation.is_none()));
    assert_eq!(
        alignment.requests.lock().unwrap()[0].sentences,
        plan.sentences
    );
    assert_eq!(alignment.calls.load(Ordering::SeqCst), 1);
    assert_eq!(text.calls.load(Ordering::SeqCst), 0);
    assert_eq!(text.identity_reads.load(Ordering::SeqCst), identity_reads);
}
#[test]
fn long_locally_confirmed_sentence_is_not_split_again_by_legacy_limits() {
    let source = format!(
        "{}and it finally ends.",
        "This remains one sentence with full original meaning ".repeat(12)
    );
    let stores = SqliteStores::memory().unwrap();
    let text = spy("unused");
    let mut alignment = Alignment::new(
        "native-alignment-v1",
        Reply::Aligned,
        stores.checkpoints.clone(),
    );
    Arc::get_mut(&mut alignment).unwrap().cue_duration = 90_000;
    let mut app = App::new(stores, text.clone());
    let result = run(&mut app, input(&source), Some(alignment), 100).unwrap();
    let material = app.material(&result.material_id).unwrap().unwrap();
    assert_eq!(material.sentences.len(), 1);
    assert_eq!(material.sentences[0].raw_text, source);
    assert_eq!(
        (material.sentences[0].start_ms, material.sentences[0].end_ms),
        (100, 90_100)
    );
    assert_eq!(text.calls.load(Ordering::SeqCst), 0);
}
#[test]
fn missing_audio_or_alignment_saves_full_local_reading_without_any_service_calls() {
    for audio in [false, true] {
        let stores = SqliteStores::memory().unwrap();
        let materials = stores.materials.clone();
        let alignment = Alignment::new(
            "native-alignment-v1",
            Reply::Aligned,
            stores.checkpoints.clone(),
        );
        let text = spy("unused");
        let mut app = App::new(stores, text.clone());
        let mut request = input("  First sentence.\nUnfinished tail  ");
        if !audio {
            request.audio_path = None;
            request.audio_hash = None;
            request.audio_duration_ms = None;
        }
        let result = run(
            &mut app,
            request,
            if audio { None } else { Some(alignment.clone()) },
            100,
        )
        .unwrap();
        let reading = materials.get_reading(&result.material_id).unwrap().unwrap();
        assert_eq!(reading.raw_text, "  First sentence.\nUnfinished tail  ");
        assert_eq!(
            reading.sentences,
            ["  First sentence.", "\nUnfinished tail  "]
        );
        assert_eq!(
            reading.reason,
            if audio {
                ReadingReason::AlignmentUnavailable
            } else {
                ReadingReason::MissingAudio
            }
        );
        assert!(app.course(&result.material_id).unwrap().reading_only);
        assert_eq!(alignment.calls.load(Ordering::SeqCst), 0);
        assert_eq!(text.calls.load(Ordering::SeqCst), 0);
    }
}
#[test]
fn changed_text_service_replays_but_changed_alignment_or_audio_conflicts_without_dispatch() {
    let stores = SqliteStores::memory().unwrap();
    let journal = stores.checkpoints.clone();
    let original = spy("text-before");
    let mut app = App::new(stores, original.clone());
    let alignment = Alignment::new("native-alignment-v1", Reply::Aligned, journal.clone());
    let request = input("One complete sentence.");
    let result = run(&mut app, request.clone(), Some(alignment.clone()), 100).unwrap();
    let before = app.material(&result.material_id).unwrap().unwrap();
    let replacement = spy("text-after");
    app.replace_provider(replacement.clone());
    let reads = replacement.identity_reads.load(Ordering::SeqCst);
    assert_eq!(
        run(&mut app, request.clone(), Some(alignment.clone()), 101).unwrap(),
        result
    );
    assert_eq!(replacement.identity_reads.load(Ordering::SeqCst), reads);
    let changed = Alignment::new("native-alignment-v2", Reply::Aligned, journal);
    assert!(run(&mut app, request.clone(), Some(changed.clone()), 102).is_err());
    let mut changed_audio = request;
    changed_audio.audio_hash = Some(content_hash(b"other-pcm"));
    assert!(run(&mut app, changed_audio, Some(alignment.clone()), 103).is_err());
    assert_eq!(app.material(&result.material_id).unwrap().unwrap(), before);
    assert_eq!(alignment.calls.load(Ordering::SeqCst), 1);
    assert_eq!(changed.calls.load(Ordering::SeqCst), 0);
    assert_eq!(original.calls.load(Ordering::SeqCst), 0);
    assert_eq!(replacement.calls.load(Ordering::SeqCst), 0);
}
#[test]
fn media_tail_must_complete_before_receipt_and_retry_uses_saved_material_without_realigning() {
    let stores = SqliteStores::memory().unwrap();
    let text = spy("unused");
    let alignment = Alignment::new(
        "native-alignment-v1",
        Reply::Aligned,
        stores.checkpoints.clone(),
    );
    let mut app = App::new(stores, text);
    let request = input("One complete sentence.");
    let error = futures::executor::block_on(app.process_offline_text_with_completion(
        request.clone(),
        Some(alignment.clone()),
        100,
        |app, result| {
            assert!(app.material(&result.material_id)?.is_some());
            Err(AppError::Invalid(
                "controlled media tail not finished".into(),
            ))
        },
    ))
    .unwrap_err();
    assert!(error.to_string().contains("media tail not finished"));
    assert!(!app
        .events_since(0)
        .iter()
        .any(|event| matches!(event.event, Event::MaterialReady { .. })));
    let completed = AtomicUsize::new(0);
    let result = futures::executor::block_on(app.process_offline_text_with_completion(
        request.clone(),
        Some(alignment.clone()),
        101,
        |app, result| {
            assert!(app.material(&result.material_id)?.is_some());
            completed.fetch_add(1, Ordering::SeqCst);
            Ok(())
        },
    ))
    .unwrap();
    assert_eq!(completed.load(Ordering::SeqCst), 1);
    assert_eq!(alignment.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        run(&mut app, request, Some(alignment.clone()), 102).unwrap(),
        result
    );
    assert_eq!(alignment.calls.load(Ordering::SeqCst), 1);
}
#[test]
fn known_saved_alignment_failures_keep_reading_and_raw_on_cold_reopen_without_new_calls() {
    for (reply, reason) in [
        (Reply::Failed, ReadingReason::AlignmentFailed),
        (Reply::Unsupported, ReadingReason::AlignmentUnavailable),
    ] {
        let directory = std::env::temp_dir().join(format!(
            "linewise-offline-text-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("private.sqlite");
        let stores = SqliteStores::open(&path).unwrap();
        let journal = stores.checkpoints.clone();
        let materials = stores.materials.clone();
        let alignment = Alignment::new("native-alignment-v1", reply, journal.clone());
        let mut app = App::new(stores, spy("before"));
        let request = input("A complete sentence. Then unfinished ");
        let result = run(&mut app, request.clone(), Some(alignment.clone()), 100).unwrap();
        let reading = materials.get_reading(&result.material_id).unwrap().unwrap();
        assert_eq!(reading.reason, reason);
        assert_eq!(
            reading.raw_text,
            String::from_utf8(request.source.clone()).unwrap()
        );
        let task = alignment.task.lock().unwrap().clone();
        let wire = journal.raw_response(&task).unwrap();
        let trace = journal.trace(&task).unwrap();
        drop(app);
        drop(materials);
        drop(journal);
        let stores = SqliteStores::open(&path).unwrap();
        let journal = stores.checkpoints.clone();
        let materials = stores.materials.clone();
        let cold_alignment = Alignment::new("native-alignment-v1", reply, journal.clone());
        let mut cold = App::new(stores, spy("different-cloud-model"));
        assert_eq!(
            run(&mut cold, request, Some(cold_alignment.clone()), 101).unwrap(),
            result
        );
        assert_eq!(cold_alignment.calls.load(Ordering::SeqCst), 0);
        assert_eq!(alignment.calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            materials.get_reading(&result.material_id).unwrap().unwrap(),
            reading
        );
        assert_eq!(journal.raw_response(&task).unwrap(), wire);
        assert_eq!(journal.trace(&task).unwrap(), trace);
        assert!(cold.material(&result.material_id).unwrap().is_none());
    }
}
#[test]
fn a_reading_draft_from_other_processing_options_is_not_silently_replaced() {
    let stores = SqliteStores::memory().unwrap();
    let materials = stores.materials.clone();
    let alignment = Alignment::new(
        "native-alignment-v1",
        Reply::Aligned,
        stores.checkpoints.clone(),
    );
    let mut app = App::new(stores, spy("legacy-provider"));
    let mut legacy = input("One complete sentence.");
    legacy.audio_path = None;
    let old = futures::executor::block_on(app.process_text(legacy.clone(), None, 100)).unwrap();
    let reading = materials.get_reading(&old.material_id).unwrap().unwrap();
    // A completed UUID cannot be resumed as a different offline strategy.
    assert!(run(&mut app, legacy.clone(), None, 101).is_err());
    let mut offline = legacy;
    offline.idempotency_key = "019a0000-0000-7000-8000-000000000074".into();
    let error = run(&mut app, offline, Some(alignment.clone()), 102).unwrap_err();
    assert!(error.to_string().contains("explicit reprocessing required"));
    assert_eq!(
        materials.get_reading(&old.material_id).unwrap().unwrap(),
        reading
    );
    assert_eq!(alignment.calls.load(Ordering::SeqCst), 0);
}
#[test]
fn native_unknown_cancel_not_sent_and_saved_invalid_response_do_not_publish_reading_receipts() {
    for reply in [
        Reply::Ambiguous,
        Reply::Cancelled,
        Reply::NotSent,
        Reply::Invalid,
    ] {
        let stores = SqliteStores::memory().unwrap();
        let materials = stores.materials.clone();
        let journal = stores.checkpoints.clone();
        let alignment = Alignment::new("native-alignment-v1", reply, journal.clone());
        let mut app = App::new(stores, spy("unused"));
        let request = input("One complete sentence.");
        assert!(run(&mut app, request.clone(), Some(alignment.clone()), 100).is_err());
        assert!(materials
            .get_reading(&content_hash(&request.source))
            .unwrap()
            .is_none());
        assert!(!app
            .events_since(0)
            .iter()
            .any(|event| matches!(event.event, Event::MaterialReady { .. })));
        if matches!(reply, Reply::Ambiguous | Reply::Invalid) {
            assert!(run(&mut app, request.clone(), Some(alignment.clone()), 101).is_err());
            assert_eq!(alignment.calls.load(Ordering::SeqCst), 1);
        }
        if matches!(reply, Reply::Invalid) {
            assert_eq!(
                journal
                    .raw_response(&alignment.task.lock().unwrap())
                    .unwrap()
                    .as_deref(),
                Some(b"{saved-invalid-response".as_slice())
            );
        }
    }
}
struct ResponseWriteFailure(Arc<dyn CheckpointRepo>);
impl CheckpointRepo for ResponseWriteFailure {
    fn latest(&self, id: &str) -> Result<Option<Checkpoint>, StorageError> {
        self.0.latest(id)
    }
    fn save(&self, checkpoint: &Checkpoint) -> Result<(), StorageError> {
        self.0.save(checkpoint)
    }
    fn save_response(&self, _: &Checkpoint, _: &[u8]) -> Result<(), StorageError> {
        Err(StorageError::Corrupt("controlled raw write failed".into()))
    }
    fn raw_response(&self, id: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.0.raw_response(id)
    }
    fn trace(&self, id: &str) -> Result<Vec<Checkpoint>, StorageError> {
        self.0.trace(id)
    }
    fn dispatch_audit(
        &self,
        id: &str,
    ) -> Result<Vec<linewise_core::dispatch_audit::DispatchAuditEntry>, StorageError> {
        self.0.dispatch_audit(id)
    }
    fn append_dispatch_audit(
        &self,
        entry: &linewise_core::dispatch_audit::DispatchAuditEntry,
    ) -> Result<(), StorageError> {
        self.0.append_dispatch_audit(entry)
    }
}
#[test]
fn storage_failure_remains_strict_and_does_not_forge_reading_completion() {
    let mut stores = SqliteStores::memory().unwrap();
    let materials = stores.materials.clone();
    let alignment = Alignment::new(
        "native-alignment-v1",
        Reply::Failed,
        stores.checkpoints.clone(),
    );
    stores.checkpoints = Arc::new(ResponseWriteFailure(stores.checkpoints));
    let mut app = App::new(stores, spy("unused"));
    let request = input("One sentence.");
    let error = run(&mut app, request.clone(), Some(alignment), 100).unwrap_err();
    assert!(matches!(error, AppError::Storage(_)));
    assert!(materials
        .get_reading(&content_hash(&request.source))
        .unwrap()
        .is_none());
}
#[test]
fn english_policy_rejects_other_language_without_dispatch() {
    let stores = SqliteStores::memory().unwrap();
    let alignment = Alignment::new(
        "native-alignment-v1",
        Reply::Aligned,
        stores.checkpoints.clone(),
    );
    let mut app = App::new(stores, spy("unused"));
    let mut request = input("One sentence.");
    request.language = "zh".into();
    assert!(run(&mut app, request, Some(alignment.clone()), 100).is_err());
    assert_eq!(alignment.calls.load(Ordering::SeqCst), 0);
}
