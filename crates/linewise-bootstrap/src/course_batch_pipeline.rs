//! Bounded file-ASR/current-text overlap inside the existing owned queue job.
//! Leaves, raw journals, file envelope, business receipt and cancellation all
//! reuse their existing protocols. Active playback always keeps whole media.
#[path = "local_recorded_stream.rs"]
mod local_stream;
use local_stream::RecordedSource;
#[path = "semantic_source_window.rs"]
mod semantic_source_window;
use semantic_source_window::SourceBuffer;
#[path = "cloud_asr_producer.rs"]
mod cloud_asr_producer;
use cloud_asr_producer::{InputPrefetch, SealedInputProducer};
use futures::FutureExt;

use linewise_app::{
    audio_import::{
        AudioBatchTranscriber, LocalAsrRequest, ProcessAudioRequest, RecordedAudioBatch,
    },
    cancellation::CancellationToken,
    contract::CommandResult,
    App, AppError, AudioBatchWindowIssue, BuiltAudioBatchMaterial,
};
use linewise_core::{
    cachekey::content_hash,
    course_batch_publication::{CourseBatchAppendMutation, CourseBatchPreparedMedia},
    course_batches::{
        course_batch_prefix, BatchPosition, CourseBatchPlan, CourseBatchPolicy, CourseBatchStage,
        MeasuredStageProgress, ProgressBasis, ProgressUnit, StageActivity, StageProgressSink,
    },
    execution::{Material, MaterialReviewSnapshot, MediaAssets, SentenceAnalysis, SentenceChoice},
    mute::{MuteSpans, ProcessedAudioContract},
    processing_queue::ProcessingJob,
    SplitFidelity, Subtitle,
};
use linewise_media::{
    checksum::file_sha256,
    frame_slice::{self, AudioLayer, FrameRange, FrameSliceReport},
    process::ProcessControl,
    wav,
};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    thread::JoinHandle,
};

#[derive(Default)]
struct Counters {
    recognized: AtomicU64,
    uploaded: AtomicU64,
    received: AtomicU64,
    text_done: AtomicU64,
}
struct BatchSink {
    target: Arc<dyn StageProgressSink>,
    counters: Arc<Counters>,
    start_ms: u64,
    end_ms: u64,
    source_ms: u64,
    batch: BatchPosition,
}
impl BatchSink {
    fn normalized(&self, mut m: MeasuredStageProgress) -> MeasuredStageProgress {
        m.batch = Some(self.batch.clone());
        if m.stage == CourseBatchStage::Upload {
            let local = m.total.filter(|total| *total > 0).map_or(0, |total| {
                self.end_ms
                    .saturating_sub(self.start_ms)
                    .saturating_mul(m.completed)
                    .checked_div(total)
                    .unwrap_or(0)
            });
            let uploaded = self.start_ms.saturating_add(local).min(self.end_ms);
            self.counters.uploaded.fetch_max(uploaded, Ordering::AcqRel);
            m.completed = self.counters.uploaded.load(Ordering::Acquire);
            m.total = Some(self.source_ms);
            m.unit = ProgressUnit::AudioMs;
            m.basis = ProgressBasis::WholeSource;
            if m.status == StageActivity::Completed && m.completed < self.source_ms {
                m.status = StageActivity::Running;
            }
        } else if m.stage == CourseBatchStage::Asr {
            m.completed = self.counters.recognized.load(Ordering::Acquire);
            m.total = Some(self.source_ms);
            m.unit = ProgressUnit::AudioMs;
            m.basis = ProgressBasis::WholeSource;
        }
        m
    }
}
impl StageProgressSink for BatchSink {
    fn current_batch(&self, _: CourseBatchStage) -> Option<BatchPosition> {
        Some(self.batch.clone())
    }
    fn report_text_stream(&self, mut update: linewise_core::text_stream::TextStreamUpdate) {
        update.snapshot.batch = Some(self.batch.clone());
        self.target.report_text_stream(update);
    }

    fn report(&self, m: MeasuredStageProgress) {
        self.target.report(self.normalized(m));
    }
    fn report_committed(&self, m: MeasuredStageProgress) {
        self.target.report_committed(self.normalized(m));
    }
    fn persistence_failure_count(&self) -> u64 {
        self.target.persistence_failure_count()
    }
}
#[allow(clippy::too_many_arguments)]
fn report(
    sink: &Option<Arc<dyn StageProgressSink>>,
    stage: CourseBatchStage,
    status: StageActivity,
    completed: u64,
    total: u64,
    basis: ProgressBasis,
    unit: ProgressUnit,
    index: u64,
    count: u64,
) {
    report_with_policy(
        sink, stage, status, completed, total, basis, unit, index, count, false,
    );
}
#[allow(clippy::too_many_arguments)]
fn report_committed(
    sink: &Option<Arc<dyn StageProgressSink>>,
    stage: CourseBatchStage,
    status: StageActivity,
    completed: u64,
    total: u64,
    basis: ProgressBasis,
    unit: ProgressUnit,
    index: u64,
    count: u64,
) {
    report_with_policy(
        sink, stage, status, completed, total, basis, unit, index, count, true,
    );
}
#[allow(clippy::too_many_arguments)]
fn report_with_policy(
    sink: &Option<Arc<dyn StageProgressSink>>,
    stage: CourseBatchStage,
    status: StageActivity,
    completed: u64,
    total: u64,
    basis: ProgressBasis,
    unit: ProgressUnit,
    index: u64,
    count: u64,
    committed: bool,
) {
    if let Some(sink) = sink {
        let measurement = MeasuredStageProgress {
            stage,
            status,
            basis,
            unit,
            completed,
            total: Some(total),
            batch: Some(BatchPosition {
                index,
                total: count,
            }),
        };
        if committed {
            sink.report_committed(measurement)
        } else {
            sink.report(measurement)
        }
    }
}

/// A saved complete source is not the text consumer's resume batch.
fn report_complete_asr(sink: &Option<Arc<dyn StageProgressSink>>, duration_ms: u64) {
    if let Some(sink) = sink {
        sink.report_committed(MeasuredStageProgress {
            stage: CourseBatchStage::Asr,
            status: StageActivity::Completed,
            basis: ProgressBasis::WholeSource,
            unit: ProgressUnit::AudioMs,
            completed: duration_ms,
            total: Some(duration_ms),
            batch: None,
        });
    }
}
struct BatchInput {
    recorded: RecordedAudioBatch,
    next_start_ms: u64,
    coarse_tail: bool,
}
struct Prefetch {
    receiver: Option<futures_channel::oneshot::Receiver<Result<BatchInput, AppError>>>,
    thread: Option<JoinHandle<()>>,
    cancel: CancellationToken,
}
impl Prefetch {
    async fn receive(mut self) -> Result<BatchInput, AppError> {
        let result = self
            .receiver
            .take()
            .expect("prefetch receiver")
            .await
            .map_err(|_| AppError::Invalid("batch ASR worker interrupted".into()));
        let joined = self.thread.take().expect("prefetch thread").join();
        if joined.is_err() {
            return Err(AppError::Invalid(
                "batch ASR worker exited unexpectedly".into(),
            ));
        }
        result?
    }
}
impl Drop for Prefetch {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            self.cancel.cancel();
            let _ = thread.join();
        }
    }
}
#[derive(Clone)]
struct InputSpec {
    pcm: PathBuf,
    pcm_hash: String,
    folder: PathBuf,
    language: String,
    start_ms: u64,
    end_ms: u64,
    index: u64,
    count: u64,
    source_ms: u64,
    transcriber: AudioBatchTranscriber,
    replay_only: bool,
    complete_delivery: bool,
    cancel: CancellationToken,
    progress: Option<Arc<dyn StageProgressSink>>,
    counters: Arc<Counters>,
}
fn start(spec: InputSpec) -> Result<Prefetch, AppError> {
    let (send, receiver) = futures_channel::oneshot::channel();
    let cancel = spec.cancel.clone();
    let thread = std::thread::Builder::new()
        .name("linewise-course-batch-asr".into())
        .spawn(move || {
            let result = futures::executor::block_on(async {
                let logical = sealed_request(&spec)?;
                recognize_input(&spec, logical, true).await
            });
            let _ = send.send(result);
        })
        .map_err(|_| AppError::Invalid("cannot start batch ASR worker".into()))?;
    Ok(Prefetch {
        receiver: Some(receiver),
        thread: Some(thread),
        cancel,
    })
}
fn sealed_request(spec: &InputSpec) -> Result<LocalAsrRequest, AppError> {
    let control = ProcessControl::from_shared_cancel(spec.cancel.shared_flag());
    let (path, hash) = slice_input(spec, &control)?;
    Ok(LocalAsrRequest {
        operation: "transcribe_audio".into(),
        audio_path: path.to_string_lossy().into_owned(),
        source_hash: hash,
        language: spec.language.clone(),
    })
}
async fn recognize_input(
    spec: &InputSpec,
    logical: LocalAsrRequest,
    observe: bool,
) -> Result<BatchInput, AppError> {
    let mut recorded = if spec.replay_only {
        spec.transcriber
            .replay_saved(logical, spec.end_ms - spec.start_ms)
            .await?
    } else {
        spec.transcriber
            .transcribe(logical, spec.end_ms - spec.start_ms)
            .await?
    };
    // Complete original bytes are durable before any cancellation gate
    // or projection. Mapping never edits the saved vendor response.
    for cue in &mut recorded.subtitle.cues {
        cue.start_ms += spec.start_ms;
        cue.end_ms += spec.start_ms;
        for word in &mut cue.words {
            word.start_ms += spec.start_ms;
            word.end_ms += spec.start_ms;
        }
    }
    for range in &mut recorded.degraded_ranges {
        range.start += spec.start_ms;
        range.end += spec.start_ms;
    }
    let prefix = course_batch_prefix(
        &recorded.subtitle,
        spec.complete_delivery || spec.index + 1 == spec.count,
        spec.end_ms,
    )
    .map_err(|error| AppError::Invalid(error.into()))?;
    recorded.subtitle.cues.truncate(prefix.cue_count);
    if observe {
        spec.counters
            .recognized
            .fetch_max(spec.end_ms, Ordering::AcqRel);
        let received = spec
            .counters
            .received
            .fetch_add(recorded.subtitle.cues.len() as u64, Ordering::AcqRel)
            + recorded.subtitle.cues.len() as u64;
        report_committed(
            &spec.progress,
            CourseBatchStage::Asr,
            if spec.index + 1 == spec.count {
                StageActivity::Completed
            } else {
                StageActivity::Running
            },
            spec.counters.recognized.load(Ordering::Acquire),
            spec.source_ms,
            ProgressBasis::WholeSource,
            ProgressUnit::AudioMs,
            spec.index,
            spec.count,
        );
        // Sealed cloud deliveries have their own ASR batch coordinates.
        // Only the business consumer owns the concurrent text row.
        if !spec.complete_delivery {
            report(
                &spec.progress,
                CourseBatchStage::Text,
                StageActivity::Running,
                spec.counters.text_done.load(Ordering::Acquire),
                received,
                ProgressBasis::ReceivedInput,
                ProgressUnit::Items,
                spec.index,
                spec.count,
            );
        }
    }
    Ok(BatchInput {
        recorded,
        next_start_ms: prefix.next_start_ms,
        coarse_tail: prefix.coarse_tail,
    })
}
fn slice_input(spec: &InputSpec, control: &ProcessControl) -> Result<(PathBuf, String), AppError> {
    let invalid = |error: linewise_media::MediaError| {
        if control.is_cancelled() {
            AppError::Cancelled
        } else {
            AppError::Invalid(error.to_string())
        }
    };
    std::fs::create_dir_all(&spec.folder).map_err(|error| AppError::Invalid(error.to_string()))?;
    let info = wav::inspect(&spec.pcm).map_err(invalid)?;
    let range =
        FrameRange::from_ms(spec.start_ms, spec.end_ms, info.sample_rate_hz).map_err(invalid)?;
    let path = spec.folder.join(if spec.complete_delivery {
        // A new business/text configuration cannot change the same sealed ASR
        // clip's path. Actual frame coordinates avoid index/reread collisions.
        format!("frames-{}-{}.wav", range.start_frame, range.end_frame)
    } else {
        format!("{}-{}-{}.wav", spec.index, spec.start_ms, spec.end_ms)
    });
    let manifest = path.with_extension("json");
    if manifest.is_file() && path.is_file() {
        let bytes =
            std::fs::read(&manifest).map_err(|error| AppError::Invalid(error.to_string()))?;
        let saved: FrameSliceReport = serde_json::from_slice(&bytes)
            .map_err(|_| AppError::Invalid("batch audio manifest invalid".into()))?;
        if saved.range != range || saved.source_sha256 != spec.pcm_hash {
            return Err(AppError::Invalid("batch audio identity changed".into()));
        }
        frame_slice::verify(&spec.pcm, &path, &saved, control).map_err(invalid)?;
        return Ok((path, saved.clip_sha256));
    }
    // A crash before the manifest never makes the partial file a completed
    // input. Retain it separately; create_new never overwrites an active file.
    if path.exists() {
        std::fs::rename(
            &path,
            path.with_extension(format!("interrupted-{}.wav", unique_stamp())),
        )
        .map_err(|error| AppError::Invalid(error.to_string()))?;
    }
    let saved = frame_slice::slice(
        &spec.pcm,
        &path,
        range,
        AudioLayer::Raw,
        &spec.pcm_hash,
        control,
    )
    .map_err(invalid)?;
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&manifest)
        .map_err(|error| AppError::Invalid(error.to_string()))?;
    output
        .write_all(
            &serde_json::to_vec(&saved).map_err(|error| AppError::Invalid(error.to_string()))?,
        )
        .map_err(|error| AppError::Invalid(error.to_string()))?;
    output
        .sync_all()
        .map_err(|error| AppError::Invalid(error.to_string()))?;
    Ok((path, saved.clip_sha256))
}
fn unique_stamp() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}
fn seal_copy(source: &Path, target: &Path, control: &ProcessControl) -> Result<String, AppError> {
    let err = |error: std::io::Error| AppError::Invalid(error.to_string());
    let hash =
        file_sha256(source, control).map_err(|error| AppError::Invalid(error.to_string()))?;
    if target.is_file() {
        if file_sha256(target, control).map_err(|error| AppError::Invalid(error.to_string()))?
            == hash
        {
            return Ok(hash);
        }
        return Err(AppError::Invalid("sealed original media changed".into()));
    }
    let temporary = target.with_extension(format!("{}.partial", unique_stamp()));
    let mut input = std::fs::File::open(source).map_err(err)?;
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(err)?;
    let result = (|| {
        let mut buffer = [0u8; 65536];
        loop {
            if control.is_cancelled() {
                return Err(AppError::Cancelled);
            }
            let n = input.read(&mut buffer).map_err(err)?;
            if n == 0 {
                break;
            }
            output.write_all(&buffer[..n]).map_err(err)?;
        }
        output.sync_all().map_err(err)?;
        Ok(())
    })();
    drop(output);
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
        return result.map(|_| hash);
    }
    if file_sha256(&temporary, control).map_err(|error| AppError::Invalid(error.to_string()))?
        != hash
    {
        return Err(AppError::Invalid("copied original media differs".into()));
    }
    std::fs::rename(&temporary, target).map_err(err)?;
    Ok(hash)
}
fn original_media(
    pcm: &Path,
    source: &Path,
    root: &Path,
    plan: &CourseBatchPlan,
    cancel: &CancellationToken,
) -> Result<MediaAssets, AppError> {
    let folder = root.join("batch-original").join(
        plan.course_id()
            .map_err(|error| AppError::Invalid(error.into()))?,
    );
    std::fs::create_dir_all(&folder).map_err(|error| AppError::Invalid(error.to_string()))?;
    let control = ProcessControl::from_shared_cancel(cancel.shared_flag());
    let raw = folder.join("raw.wav");
    let rendered_sha256 = seal_copy(pcm, &raw, &control)?;
    let info = wav::inspect(&raw).map_err(|error| AppError::Invalid(error.to_string()))?;
    let extension = source
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let source_media_path =
        if ["mp4", "mkv", "webm", "mov", "avi", "m4v"].contains(&extension.as_str()) {
            let video = folder.join(format!("source.{extension}"));
            seal_copy(source, &video, &control)?;
            Some(video.to_string_lossy().into_owned())
        } else {
            None
        };
    Ok(MediaAssets {
        acoustic_media_identity: None,
        acoustic_boundaries: None,
        source_media_path,
        material_id: plan
            .course_id()
            .map_err(|error| AppError::Invalid(error.into()))?,
        raw_audio_path: raw.to_string_lossy().into_owned(),
        clean_audio_path: raw.to_string_lossy().into_owned(),
        rendered_sha256,
        contract: ProcessedAudioContract {
            source_pcm_samples: info.frames,
            rendered_pcm_samples: info.frames,
            sample_rate_hz: info.sample_rate_hz,
            mute_spans: MuteSpans::default(),
        },
    })
}
fn append_prefix(prefix: Material, next: Material, coarse_tail: bool) -> Material {
    linewise_core::text_batch::compose_prefix(prefix, next, coarse_tail)
}
fn window_notice(
    issues: &[AudioBatchWindowIssue],
    start_ms: u64,
    end_ms: u64,
    base: Option<String>,
) -> Option<String> {
    let mut reasons = base.into_iter().collect::<Vec<_>>();
    for issue in issues {
        if start_ms < issue.end_ms && issue.start_ms < end_ms {
            reasons.push(issue.review_notice());
        }
    }
    (!reasons.is_empty()).then(|| reasons.join("\n"))
}
fn note_sentence_policy(
    analyses: &mut [SentenceAnalysis],
    sentences: &[linewise_core::Sentence],
    policy: Option<linewise_core::offline_sentences::SentenceUnitPolicy>,
) {
    if policy.is_none() {
        return;
    }
    for (analysis, sentence) in analyses.iter_mut().zip(sentences) {
        if sentence.fidelity == SplitFidelity::Degraded {
            let notice =
                "句级原文原声范围已保留供学习；内部安全切点或完整句界证据待核对，未按长度强拆。";
            analysis.fallback_reason = Some(match analysis.fallback_reason.take() {
                Some(old) => format!("{old}\n{notice}"),
                None => notice.into(),
            });
        }
    }
}
/// Translate a durable original prefix under the same claimed parent. The
/// shared preparation layer records cleanup candidates but never adopts them
/// ahead of a matching immutable processed audio version.
async fn prepare_prefix(
    app: &App,
    prefix: &Material,
    plan: &CourseBatchPlan,
    job: &ProcessingJob,
) -> Result<(), AppError> {
    let Some(spec) = &plan.preparation else {
        return Ok(());
    };
    if spec.batch_review.is_some()
        || spec.text_batch_recipe.is_some()
        || prefix.sentences.is_empty()
    {
        return Ok(());
    }
    let prefix_hash = content_hash(
        &serde_json::to_vec(prefix).map_err(|error| AppError::Invalid(error.to_string()))?,
    );
    let worker = job
        .worker
        .clone()
        .ok_or_else(|| AppError::Invalid("batch job has no owner".into()))?;
    app.prepare_course_batch_prefix(prefix, spec, |update| {
        app.check_cancelled()?;
        let outcome = app.publish_course_batch_analyses(
            &linewise_core::course_batch_publication::CourseBatchAnalysisMutation {
                parent_request_id: job.command.request_id.clone(),
                worker: worker.clone(),
                generation: job.generation,
                material_id: prefix.material_id.clone(),
                expected_prefix_hash: prefix_hash.clone(),
                updates: vec![update],
            },
        )?;
        Ok(!outcome.updated_sentence_ids.is_empty())
    })
    .await?;
    Ok(())
}

/// New opt-in batches remain unpublished until their own processing/review and
/// matching whole-source media are ready. Prior batches are CAS-only inputs;
/// they are never passed back through text providers.
async fn prepare_batch_append(
    app: &mut App,
    mutation: &mut CourseBatchAppendMutation,
    keep_original: bool,
) -> Result<(), AppError> {
    let Some(spec) = mutation
        .plan
        .preparation
        .as_ref()
        .filter(|s| s.batch_review.is_some() || s.text_batch_recipe.is_some())
    else {
        return Ok(());
    };
    app.check_cancelled()?;
    let expected_prefix = app.course_batch_snapshot(&mutation.next_material.material_id)?;
    let old_sentences = expected_prefix
        .as_ref()
        .map_or(0, |s| s.material.sentences.len());
    let old_raw = expected_prefix
        .as_ref()
        .map_or(0, |s| s.material.raw.cues.len());
    let old_linear = expected_prefix
        .as_ref()
        .map_or(0, |s| s.material.linear.cues.len());
    let expected_media = app
        .media_assets(&mutation.next_material.material_id)?
        .or_else(|| mutation.initial_media.clone())
        .ok_or_else(|| AppError::Invalid("prepared batch has no retained media".into()))?;
    if mutation.next_material.sentences.len() < old_sentences
        || mutation.next_material.raw.cues.len() < old_raw
        || mutation.next_material.linear.cues.len() < old_linear
        || mutation.new_analyses.len() != mutation.next_material.sentences.len() - old_sentences
    {
        return Err(AppError::Invalid(
            "prepared batch suffix identity changed".into(),
        ));
    }
    let next_media = if keep_original || mutation.new_analyses.is_empty() {
        // An explicit original-content decision authorizes no new text call.
        // The old successful prefix still keeps its selected clean audio.
        for analysis in &mut mutation.new_analyses {
            analysis.target_language = spec.target_language.clone();
        }
        expected_media.clone()
    } else {
        let mut suffix = mutation.next_material.clone();
        // Stable sentence IDs include GLOBAL cue coordinates. Keep the full
        // immutable cue context but prepare only the new sentence list.
        suffix.sentences = suffix.sentences.split_off(old_sentences);
        if suffix.sentence_ids() != mutation.next_material.sentence_ids()[old_sentences..] {
            return Err(AppError::Invalid(
                "prepared batch global sentence identity changed".into(),
            ));
        }
        let expected = MaterialReviewSnapshot {
            choices: suffix
                .sentence_ids()
                .into_iter()
                .map(|sentence_id| SentenceChoice {
                    sentence_id,
                    ..Default::default()
                })
                .collect(),
            material: suffix,
            analyses: mutation.new_analyses.iter().cloned().map(Some).collect(),
        };
        let candidate = app.prepare_unpublished_batch(expected, spec).await?;
        let prepared = crate::media::prepare_candidate_media_for_recipe(
            app,
            candidate,
            &expected_media,
            crate::media::CandidateMediaScope::AppendOnlyPrefix,
            &spec.target_language,
            spec.text_batch_recipe,
        )
        .await?;
        app.check_cancelled()?;
        mutation.new_analyses = prepared.candidate.analyses;
        prepared.media
    };
    mutation.prepared_media = Some(CourseBatchPreparedMedia {
        expected_prefix,
        expected_media,
        next_media,
    });
    Ok(())
}

struct PreparedPrimaryBatch {
    next_material: Material,
    analyses: Vec<SentenceAnalysis>,
    prepared_media: CourseBatchPreparedMedia,
    consumed_raw_cues: usize,
    retained_raw: Subtitle,
}
/// A new alignment selection must not alias a previously published coarse V5
/// course. Old recipes retain their exact plan identity; the ASR identity is
/// deliberately not changed by this outer processing decision.
fn semantic_alignment_processing_identity(
    job: &ProcessingJob,
    base: String,
) -> Result<String, AppError> {
    use linewise_core::semantic_audio_identity::{
        semantic_audio_processing_identity, semantic_tail_processing_identity,
    };
    use linewise_core::text_batch::BatchTextRecipe;
    let command =
        crate::processing_queue::ProcessingCommand::for_job(job).map_err(AppError::Invalid)?;
    let previous = match &command {
        crate::processing_queue::ProcessingCommand::AudioSource { request, config }
        | crate::processing_queue::ProcessingCommand::AudioPcm { request, config }
            if request
                .preparation
                .as_ref()
                .and_then(|s| s.text_batch_recipe)
                .is_some_and(|recipe| {
                    matches!(
                        recipe,
                        BatchTextRecipe::SemanticTextFirstV5
                            | BatchTextRecipe::ReferencedProcessedTextV6
                            | BatchTextRecipe::EndpointProcessedTextV7
                            | BatchTextRecipe::EndpointProcessedTextV8
                    )
                }) =>
        {
            let identity = config
                .offline_alignment
                .as_ref()
                .map(crate::native_alignment::semantic_provider_identity)
                .transpose()
                .map_err(AppError::Invalid)?;
            semantic_audio_processing_identity(&base, identity.as_deref())
                .map_err(|e| AppError::Invalid(e.into()))?
        }
        crate::processing_queue::ProcessingCommand::NativeAudioSource { .. } => {
            let selected = crate::processing_queue::native_semantic_alignment_config_for_job(job)
                .map_err(AppError::Invalid)?;
            match selected {
                None => base, // Historical native commands keep the exact old base.
                Some(config) => {
                    let provider = crate::native_alignment::semantic_provider_identity(&config)
                        .map_err(AppError::Invalid)?;
                    semantic_audio_processing_identity(&base, Some(&provider))
                        .map_err(|e| AppError::Invalid(e.into()))?
                }
            }
        }
        _ => base,
    };
    let policy =
        crate::processing_queue::semantic_tail_recipe_for_job(job).map_err(AppError::Invalid)?;
    let with_tail = semantic_tail_processing_identity(&previous, policy)
        .map_err(|e| AppError::Invalid(e.into()))?;
    let fallback = crate::processing_queue::semantic_alignment_fallback_recipe_for_job(job)
        .map_err(AppError::Invalid)?;
    linewise_core::semantic_audio_identity::semantic_alignment_fallback_processing_identity(
        &with_tail, fallback,
    )
    .map_err(|e| AppError::Invalid(e.into()))
}
/// Processing schedule/budget wrappers never alter the ASR delivery identity.
fn semantic_processing_identity(job: &ProcessingJob, base: String) -> Result<String, AppError> {
    use linewise_core::semantic_audio_identity::{
        business_batch_window_processing_identity, semantic_source_budget_processing_identity,
    };
    let previous = semantic_alignment_processing_identity(job, base)?;
    let business = crate::processing_queue::business_batch_window_recipe_for_job(job)
        .map_err(AppError::Invalid)?;
    let budget = crate::processing_queue::source_text_budget_recipe_for_job(job)
        .map_err(AppError::Invalid)?;
    let with_business = business_batch_window_processing_identity(&previous, business)
        .map_err(|e| AppError::Invalid(e.into()))?;
    let with_budget = semantic_source_budget_processing_identity(&with_business, budget)
        .map_err(|e| AppError::Invalid(e.into()))?;
    let instance =
        crate::processing_queue::course_instance_recipe_for_job(job).map_err(AppError::Invalid)?;
    linewise_core::semantic_audio_identity::course_instance_processing_identity(
        &with_budget,
        instance,
        &job.command.request_id,
    )
    .map_err(|e| AppError::Invalid(e.into()))
}
/// New cloud clip keys use only sealed PCM and the frozen ASR adapter.
/// Historical None still selects its old plan/index path separately. Reuse is
/// proved by the existing transcriber/journal, never by this folder hash alone.
fn cloud_delivery_folder_id(source_pcm_hash: &str, asr_identity: &str) -> Result<String, AppError> {
    Ok(content_hash(
        &serde_json::to_vec(&(
            "sealed-cloud-asr-safe-subwindows-v1",
            source_pcm_hash,
            asr_identity,
        ))
        .map_err(|_| AppError::Invalid("ASR delivery identity encoding failed".into()))?,
    ))
}
/// Provider-safe input duration, independent of the publication schedule.
fn cloud_delivery_plan(
    plan: &CourseBatchPlan,
    delivery_identity: String,
    new_business_window: bool,
    bytes_per_second: u64,
) -> CourseBatchPlan {
    let mut delivery = plan.clone();
    delivery.processing_identity = delivery_identity;
    let ceiling = if new_business_window {
        24_000_000u64 - 4096
    } else {
        60_000_000u64
    };
    delivery.target_window_ms = linewise_core::course_batches::DEFAULT_COURSE_BATCH_MS
        .min(ceiling.saturating_mul(1000) / bytes_per_second.max(1))
        .max(1);
    delivery
}
/// Pure coordinates only: no journal, queue or source ownership. A shorter
/// provider input ends at its business boundary even when the two durations
/// do not divide evenly (for example high-rate PCM).
#[derive(Clone, Copy)]
struct CloudDeliverySchedule {
    source_ms: u64,
    business_ms: u64,
    delivery_ms: u64,
}
impl CloudDeliverySchedule {
    fn new(business: &CourseBatchPlan, delivery: &CourseBatchPlan) -> Self {
        Self {
            source_ms: business.duration_ms,
            business_ms: business.target_window_ms,
            delivery_ms: delivery.target_window_ms,
        }
    }
    fn per_business(&self) -> u64 {
        self.business_ms.div_ceil(self.delivery_ms)
    }
    fn count(&self) -> u64 {
        self.source_ms / self.business_ms * self.per_business()
            + (self.source_ms % self.business_ms).div_ceil(self.delivery_ms)
    }
    fn end_ms(&self, index: u64) -> Result<u64, AppError> {
        if index >= self.count() {
            return Err(AppError::Invalid(
                "cloud ASR delivery index outside source".into(),
            ));
        }
        let business_start = index / self.per_business() * self.business_ms;
        Ok(
            (business_start + (index % self.per_business() + 1) * self.delivery_ms)
                .min(business_start + self.business_ms)
                .min(self.source_ms),
        )
    }
}
fn validate_semantic_pcm(
    media: &MediaAssets,
    expected_hash: &str,
    control: &ProcessControl,
) -> Result<(), AppError> {
    let path = Path::new(&media.raw_audio_path);
    let actual = file_sha256(path, control).map_err(|e| AppError::Invalid(e.to_string()))?;
    if actual != expected_hash {
        return Err(AppError::Invalid(
            "semantic alignment PCM differs from saved ASR source".into(),
        ));
    }
    let info = wav::inspect(path).map_err(|e| AppError::Invalid(e.to_string()))?;
    if info.sample_rate_hz != media.contract.sample_rate_hz
        || info.frames != media.contract.source_pcm_samples
    {
        return Err(AppError::Invalid(
            "semantic alignment PCM contract changed".into(),
        ));
    }
    Ok(())
}
fn has_primary_batch(plan: &CourseBatchPlan) -> bool {
    plan.preparation
        .as_ref()
        .is_some_and(|s| s.text_batch_recipe.is_some())
}

fn referenced_batches(plan: &CourseBatchPlan) -> bool {
    plan.preparation.as_ref().is_some_and(|spec| {
        matches!(
            spec.text_batch_recipe,
            Some(
                linewise_core::text_batch::BatchTextRecipe::ReferencedProcessedTextV6
                    | linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV7
                    | linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV8
            )
        )
    })
}
#[allow(clippy::too_many_arguments)]
async fn prepare_referenced_primary(
    app: &mut App,
    prefix: &Material,
    raw: Subtitle,
    degraded_ranges: Vec<std::ops::Range<u64>>,
    plan: &CourseBatchPlan,
    coarse_tail: bool,
    has_more_source: bool,
    initial_media: Option<&MediaAssets>,
    alignment: Option<&Arc<dyn linewise_providers::transport::RawProvider>>,
    fallback_recipe: Option<
        linewise_core::semantic_audio_identity::SemanticAlignmentFallbackRecipe,
    >,
    source_budget: Option<linewise_core::source_text_batch::SourceTextBudgetRecipe>,
    tail_recipe: Option<linewise_core::semantic_audio_identity::SemanticTailRecipe>,
    expected_pcm_hash: &str,
) -> Result<linewise_app::SemanticPrimaryTranscript, AppError> {
    let spec = plan
        .preparation
        .as_ref()
        .ok_or_else(|| AppError::Invalid("referenced preparation missing".into()))?;
    let semantic_alignment = if let Some(provider) = alignment {
        let media = app
            .media_assets(&prefix.material_id)?
            .or_else(|| initial_media.cloned())
            .ok_or_else(|| AppError::Invalid("referenced retained media missing".into()))?;
        let control = ProcessControl::from_shared_cancel(app.cancellation_token().shared_flag());
        validate_semantic_pcm(&media, expected_pcm_hash, &control)?;
        Some(linewise_app::SemanticAudioAlignment {
            acoustic_refinement: provider
                .identity()
                .starts_with("local-semantic-ctc-silero-v1:"),
            provider: provider.clone(),
            audio_path: media.raw_audio_path,
            audio_hash: expected_pcm_hash.to_owned(),
            sample_rate_hz: media.contract.sample_rate_hz,
            source_frames: media.contract.source_pcm_samples,
            fallback_recipe,
        })
    } else {
        None
    };
    app.prepare_semantic_primary_with_tail_recipe(
        linewise_app::TranscriptBatchInput {
            prefix,
            raw,
            degraded_ranges,
            spec,
            sentence_policy: plan.sentence_policy,
            coarse_tail,
        },
        has_more_source,
        semantic_alignment,
        source_budget,
        tail_recipe,
    )
    .await
}
#[allow(clippy::too_many_arguments)]
async fn prepare_primary_text_batch(
    app: &mut App,
    prefix: &Material,
    raw: Subtitle,
    degraded_ranges: Vec<std::ops::Range<u64>>,
    plan: &CourseBatchPlan,
    coarse_tail: bool,
    has_more_source: Option<bool>,
    initial_media: Option<&MediaAssets>,
    alignment: Option<&Arc<dyn linewise_providers::transport::RawProvider>>,
    fallback_recipe: Option<
        linewise_core::semantic_audio_identity::SemanticAlignmentFallbackRecipe,
    >,
    source_budget: Option<linewise_core::source_text_batch::SourceTextBudgetRecipe>,
    expected_pcm_hash: &str,
    primary: Option<linewise_app::SemanticPrimaryTranscript>,
) -> Result<PreparedPrimaryBatch, AppError> {
    let spec = plan
        .preparation
        .as_ref()
        .ok_or_else(|| AppError::Invalid("text batch preparation missing".into()))?;
    let expected_prefix = app.course_batch_snapshot(&prefix.material_id)?;
    let expected_media = app
        .media_assets(&prefix.material_id)?
        .or_else(|| initial_media.cloned())
        .ok_or_else(|| AppError::Invalid("text batch retained media missing".into()))?;
    let semantic_alignment = alignment
        .filter(|_| {
            matches!(
                spec.text_batch_recipe,
                Some(
                    linewise_core::text_batch::BatchTextRecipe::SemanticTextFirstV5
                        | linewise_core::text_batch::BatchTextRecipe::ReferencedProcessedTextV6
                        | linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV7
                        | linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV8
                )
            )
        })
        .map(|provider| {
            let control =
                ProcessControl::from_shared_cancel(app.cancellation_token().shared_flag());
            validate_semantic_pcm(&expected_media, expected_pcm_hash, &control)?;
            let audio_hash = expected_pcm_hash.to_owned();
            Ok::<_, AppError>(linewise_app::SemanticAudioAlignment {
                acoustic_refinement: provider
                    .identity()
                    .starts_with("local-semantic-ctc-silero-v1:"),
                provider: provider.clone(),
                audio_path: expected_media.raw_audio_path.clone(),
                audio_hash,
                sample_rate_hz: expected_media.contract.sample_rate_hz,
                source_frames: expected_media.contract.source_pcm_samples,
                fallback_recipe,
            })
        })
        .transpose()?;
    let input = linewise_app::TranscriptBatchInput {
        prefix,
        raw,
        degraded_ranges,
        spec,
        sentence_policy: plan.sentence_policy,
        coarse_tail,
    };
    let mut result = if let Some(primary) = primary {
        app.finish_semantic_primary(prefix, primary).await?
    } else if let Some(has_more) = has_more_source {
        app.prepare_transcript_window_with_budget(
            input,
            has_more,
            semantic_alignment,
            source_budget,
        )
        .await?
    } else {
        app.prepare_transcript_batch_with_alignment_and_budget(
            input,
            semantic_alignment,
            source_budget,
        )
        .await?
    };
    for (analysis, sentence) in result
        .candidate
        .analyses
        .iter_mut()
        .zip(&result.candidate.expected.material.sentences)
    {
        analysis.fallback_reason = window_notice(
            &result.window_issues,
            sentence.start_ms,
            sentence.end_ms,
            analysis.fallback_reason.take(),
        );
    }
    note_sentence_policy(
        &mut result.candidate.analyses,
        &result.candidate.expected.material.sentences,
        plan.sentence_policy,
    );
    let prepared = crate::media::prepare_candidate_media_for_recipe(
        app,
        result.candidate,
        &expected_media,
        crate::media::CandidateMediaScope::AppendOnlyPrefix,
        &spec.target_language,
        spec.text_batch_recipe,
    )
    .await?;
    app.check_cancelled()?;
    Ok(PreparedPrimaryBatch {
        next_material: result.next_material,
        consumed_raw_cues: result.consumed_raw_cues,
        retained_raw: result.retained_raw,
        analyses: prepared.candidate.analyses,
        prepared_media: CourseBatchPreparedMedia {
            expected_prefix,
            expected_media,
            next_media: prepared.media,
        },
    })
}
/// No new learning suffix means no new enhancement work. Only settle stages
/// already observed: absent optional services/models must not appear enabled.
fn report_no_new_stage_work(progress: &Option<Arc<dyn StageProgressSink>>, index: u64, count: u64) {
    let Some(sink) = progress else {
        return;
    };
    for stage in [
        CourseBatchStage::Verification,
        CourseBatchStage::Alignment,
        CourseBatchStage::Acoustic,
        CourseBatchStage::Cleanup,
        CourseBatchStage::Translation,
    ] {
        if sink.current_batch(stage).is_some() {
            report_committed(
                progress,
                stage,
                StageActivity::Skipped,
                0,
                0,
                ProgressBasis::ReceivedInput,
                ProgressUnit::Items,
                index,
                count,
            );
        }
    }
}

fn publish_recorded_batch(
    app: &App,
    mutation: &CourseBatchAppendMutation,
    progress: &Option<Arc<dyn StageProgressSink>>,
    consumed_cues: u64,
    received_cues: u64,
) -> Result<(), AppError> {
    app.check_cancelled()?;
    let publication = app.append_course_batch(mutation).inspect_err(|_| {
        let count = mutation.plan.batch_count().unwrap_or(0);
        if count > 0 {
            report_committed(
                progress,
                CourseBatchStage::Publish,
                StageActivity::Failed,
                mutation.batch_index,
                count,
                ProgressBasis::WholeSource,
                ProgressUnit::Batches,
                mutation.batch_index,
                count,
            );
        }
    })?;
    let index = mutation.batch_index;
    let count = mutation
        .plan
        .batch_count()
        .map_err(|e| AppError::Invalid(e.into()))?;
    let state = if index + 1 == count {
        StageActivity::Completed
    } else {
        StageActivity::Running
    };
    report_committed(
        progress,
        CourseBatchStage::Text,
        state,
        consumed_cues,
        received_cues,
        ProgressBasis::ReceivedInput,
        ProgressUnit::Items,
        index,
        count,
    );
    if mutation.new_analyses.is_empty() {
        report_no_new_stage_work(progress, index, count);
    }
    if referenced_batches(&mutation.plan) && mutation.new_analyses.is_empty() {
        // A held source window advances its durable cursor only; no learnable
        // material or prepared audio batch has been delivered yet.
        return Ok(());
    }
    // Observations reset for a resumed generation; the committed receipt does
    // not. Replaying this receipt must never manufacture another publication.
    let published = publication.receipt.published_batches;
    let publish_total = if index + 1 == count { published } else { count };
    report_committed(
        progress,
        CourseBatchStage::Publish,
        state,
        published,
        publish_total,
        ProgressBasis::WholeSource,
        ProgressUnit::Batches,
        index,
        count,
    );
    if mutation.prepared_media.is_some() {
        report_committed(
            progress,
            CourseBatchStage::Media,
            state,
            published,
            publish_total,
            ProgressBasis::WholeSource,
            ProgressUnit::Batches,
            index,
            count,
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run(
    app: &mut App,
    request: ProcessAudioRequest,
    asr: Arc<dyn linewise_providers::transport::RawProvider>,
    job: &ProcessingJob,
    policy: CourseBatchPolicy,
    media_root: &Path,
    source: &Path,
    now_ms: i64,
    alignment: Option<Arc<dyn linewise_providers::transport::RawProvider>>,
) -> Result<CommandResult, AppError> {
    app.check_cancelled()?;
    let mut plan = CourseBatchPlan::new(
        request
            .origin_hash
            .clone()
            .unwrap_or_else(|| request.source_hash.clone()),
        semantic_processing_identity(job, job.command.service_identity.clone())?,
        request.media_duration_ms,
    )
    .map_err(|error| AppError::Invalid(error.into()))?;
    // The target and recipe participate in the course business identity. The
    // parent's UUID remains the replay identity, never the plan content hash.
    plan.preparation =
        crate::processing_queue::course_preparation_for_job(job).map_err(AppError::Invalid)?;
    plan.sentence_policy =
        crate::processing_queue::audio_sentence_policy_for_job(job).map_err(AppError::Invalid)?;
    let business_window = crate::processing_queue::business_batch_window_recipe_for_job(job)
        .map_err(AppError::Invalid)?;
    plan.target_window_ms =
        linewise_core::course_batches::business_batch_window_ms(business_window);
    plan.validate()
        .map_err(|error| AppError::Invalid(error.into()))?;
    let info = wav::inspect(Path::new(&request.audio_path))
        .map_err(|error| AppError::Invalid(error.to_string()))?;
    let bytes_per_second = u64::from(info.sample_rate_hz) * u64::from(info.channels) * 2;
    let delivery_plan = cloud_delivery_plan(
        &plan,
        semantic_alignment_processing_identity(job, job.command.service_identity.clone())?,
        business_window.is_some(),
        bytes_per_second,
    );
    if business_window.is_none() {
        // Historical plans used the provider-safe delivery duration as their
        // publication window too. Keep those plan IDs and request paths exact.
        plan.target_window_ms = delivery_plan.target_window_ms;
    }
    let delivery_schedule = CloudDeliverySchedule::new(&plan, &delivery_plan);
    let delivery_count = delivery_schedule.count();
    let delivery_folder_id = if business_window.is_some() {
        cloud_delivery_folder_id(&request.source_hash, asr.identity())?
    } else {
        delivery_plan
            .id()
            .map_err(|e| AppError::Invalid(e.into()))?
    };
    let count = plan
        .batch_count()
        .map_err(|error| AppError::Invalid(error.into()))?;
    let id = plan
        .course_id()
        .map_err(|error| AppError::Invalid(error.into()))?;
    let plan_id = plan.id().map_err(|error| AppError::Invalid(error.into()))?;
    let fingerprint = content_hash(
        &serde_json::to_vec(&(
            "audio-course-batches-v1",
            policy,
            &plan,
            &request.source_hash,
            &request.language,
        ))
        .map_err(|error| AppError::Invalid(error.to_string()))?,
    );
    if let Some(result) =
        app.begin_audio_batch_import(&request.idempotency_key, &fingerprint, now_ms)?
    {
        return Ok(result);
    }
    let mut prefix = app.material(&id)?.unwrap_or(Material {
        material_id: id.clone(),
        source_hash: plan.source_hash.clone(),
        processing_fingerprint: plan_id.clone(),
        raw: Subtitle {
            cues: vec![],
            lang: request.language.clone(),
        },
        linear: Subtitle {
            cues: vec![],
            lang: request.language.clone(),
        },
        sentences: vec![],
    });
    let cursor = app.course_batch_cursor(&id)?;
    if let Some(cursor) = &cursor {
        if cursor.plan_id != plan_id {
            return Err(AppError::Invalid(
                "batch course processing identity changed".into(),
            ));
        }
        if cursor.parent_request_id != request.idempotency_key {
            if cursor.next_index == count {
                // A new explicitly admitted request can reuse the completed
                // identical course without replacing learned rows or media.
                let result = CommandResult {
                    material_id: id,
                    sentence_count: prefix.sentences.len(),
                };
                app.finish_audio_batch_import(&request.idempotency_key, &fingerprint, &result)?;
                return Ok(result);
            }
            return Err(AppError::Invalid(
                "unfinished batch course belongs to its original task; continue that task".into(),
            ));
        }
    }
    let first_index = cursor.as_ref().map_or(0, |cursor| cursor.next_index);
    let tail_recipe =
        crate::processing_queue::semantic_tail_recipe_for_job(job).map_err(AppError::Invalid)?;
    let semantic_windows = tail_recipe.is_some();
    if business_window.is_some() && !semantic_windows {
        return Err(AppError::Invalid(
            "thirty-minute cloud input requires frozen semantic tail policy".into(),
        ));
    }
    let alignment_fallback =
        crate::processing_queue::semantic_alignment_fallback_recipe_for_job(job)
            .map_err(AppError::Invalid)?;
    let source_budget = crate::processing_queue::source_text_budget_recipe_for_job(job)
        .map_err(AppError::Invalid)?;
    let cancel = app.cancellation_token();
    let progress = app.processing_progress_sink();
    let counters = Arc::new(Counters::default());
    let old_cues = prefix.raw.cues.len() as u64;
    counters.received.store(
        if semantic_windows { 0 } else { old_cues },
        Ordering::Release,
    );
    counters.text_done.store(old_cues, Ordering::Release);
    counters.recognized.store(
        cursor
            .as_ref()
            .map_or(0, |cursor| cursor.published_until_ms),
        Ordering::Release,
    );
    // Publish the known source duration before waiting for the first remote
    // batch. No fraction is invented while the provider has not returned.
    report_committed(
        &progress,
        CourseBatchStage::Asr,
        if first_index < count {
            StageActivity::Running
        } else {
            StageActivity::Completed
        },
        counters.recognized.load(Ordering::Acquire),
        plan.duration_ms,
        ProgressBasis::WholeSource,
        ProgressUnit::AudioMs,
        first_index.min(count.saturating_sub(1)),
        count,
    );
    let initial_media = if cursor.is_none() {
        Some(original_media(
            Path::new(&request.audio_path),
            source,
            media_root,
            &plan,
            &cancel,
        )?)
    } else {
        None
    };
    let base_transcriber = app.audio_batch_transcriber(asr, None);
    let base_transcriber = if plan.preparation.as_ref().is_some_and(|spec| {
        matches!(
            spec.text_batch_recipe,
            Some(
                linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV7
                    | linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV8
            )
        )
    }) {
        base_transcriber.with_recorded_duration_projection()
    } else {
        base_transcriber
    };
    let input_spec =
        |index: u64, start_ms: u64, replay_only: bool| -> Result<InputSpec, AppError> {
            let end_ms = delivery_schedule.end_ms(index)?;
            let sink: Option<Arc<dyn StageProgressSink>> = progress.as_ref().map(|target| {
                Arc::new(BatchSink {
                    target: target.clone(),
                    counters: counters.clone(),
                    start_ms,
                    end_ms,
                    source_ms: plan.duration_ms,
                    batch: BatchPosition {
                        index,
                        total: delivery_count,
                    },
                }) as Arc<dyn StageProgressSink>
            });
            Ok(InputSpec {
                pcm: request.audio_path.clone().into(),
                pcm_hash: request.source_hash.clone(),
                folder: media_root.join("batch-inputs").join(&delivery_folder_id),
                language: request.language.clone(),
                start_ms,
                end_ms,
                index,
                count: delivery_count,
                source_ms: plan.duration_ms,
                transcriber: base_transcriber.with_progress(sink),
                replay_only,
                complete_delivery: business_window.is_some(),
                cancel: cancel.clone(),
                progress: progress.clone(),
                counters: counters.clone(),
            })
        };
    let scheduling = crate::processing_queue::cloud_asr_scheduling_recipe_for_job(job)
        .map_err(AppError::Invalid)?;
    let producer = if scheduling.is_some() && first_index < count {
        let saved_prefix_end = if first_index > 0 {
            plan.window(first_index - 1)
                .map_err(|e| AppError::Invalid(e.into()))?
                .end_ms
        } else {
            0
        };
        let mut template = input_spec(0, 0, false)?;
        template.transcriber = base_transcriber.clone();
        Some(SealedInputProducer::start(
            template,
            delivery_schedule,
            saved_prefix_end,
        )?)
    } else {
        None
    };
    // Catch a consumer panic as well as ordinary failures: keep the owned job
    // alive until the producer has acknowledged actual exit, then rethrow.
    let consumed = std::panic::AssertUnwindSafe(async {
        let start_input = |index, start_ms, replay_only| -> Result<InputPrefetch, AppError> {
            let spec = input_spec(index, start_ms, replay_only)?;
            match producer.as_ref() {
                Some(producer) => Ok(producer.prefetch(spec)),
                None => start(spec).map(InputPrefetch::Legacy),
            }
        };
        let mut source_buffer = SourceBuffer::new(request.language.clone());
        let mut asr_start_ms = prefix.raw.cues.last().map_or(0, |cue| cue.end_ms);
        let mut delivery_index = first_index;
        if semantic_windows && first_index > 0 && first_index < count {
            // Reconstruct delivery and holdback from existing originals. Do not use
            // the earlier semantic publication end to schedule a different ASR clip.
            asr_start_ms = 0;
            let mut restored = 0;
            let published_window_end = plan
                .window(first_index - 1)
                .map_err(|e| AppError::Invalid(e.into()))?
                .end_ms;
            delivery_index = 0;
            while delivery_index < delivery_count
                && delivery_schedule.end_ms(delivery_index)? <= published_window_end
            {
                let input = start_input(delivery_index, asr_start_ms, true)?
                    .receive()
                    .await?;
                delivery_index += 1;
                asr_start_ms = input.next_start_ms;
                source_buffer.append(input.recorded)?;
                let n = (prefix.raw.cues.len() - restored).min(source_buffer.raw.cues.len());
                source_buffer.restore_published(&prefix.raw.cues[restored..restored + n])?;
                restored += n;
            }
            if restored != prefix.raw.cues.len() {
                return Err(AppError::Invalid(
                    "semantic published prefix exceeds saved ASR delivery".into(),
                ));
            }
        }
        if first_index < count {
            let mut pending = Some(start_input(delivery_index, asr_start_ms, false)?);
            // A crash may follow prefix publication but precede its translation.
            // Reuse recorded work while the one next ASR request is already in flight.
            prepare_prefix(app, &prefix, &plan, job).await?;
            let mut prefetched_primary: Option<
                Result<(BatchInput, Option<linewise_app::SemanticPrimaryTranscript>), AppError>,
            > = None;
            for index in first_index..count {
                app.processing_queue_repo().bind_text_failure_batch(
                    job.worker
                        .as_ref()
                        .ok_or_else(|| AppError::Invalid("batch job has no owner".into()))?,
                    &job.command.request_id,
                    job.generation,
                    index,
                )?;
                let staged = prefetched_primary.take().transpose()?;
                let input_prefetched = staged.is_some();
                let (mut input, frozen_primary) = if let Some((input, primary)) = staged {
                    (input, primary)
                } else {
                    (
                        pending
                            .take()
                            .expect("one bounded prefetch")
                            .receive()
                            .await?,
                        None,
                    )
                };
                if !input_prefetched {
                    delivery_index += 1;
                    app.check_cancelled()?;
                    if business_window.is_some() {
                        // Provider-safe ASR deliveries are not business publications.
                        // Keep each accepted original and degradation band separately.
                        source_buffer.append_borrowed(&input.recorded)?;
                        let business_end = plan
                            .window(index)
                            .map_err(|e| AppError::Invalid(e.into()))?
                            .end_ms;
                        while delivery_index < delivery_count
                            && delivery_schedule.end_ms(delivery_index - 1)? < business_end
                        {
                            input = start_input(delivery_index, input.next_start_ms, false)?
                                .receive()
                                .await?;
                            delivery_index += 1;
                            app.check_cancelled()?;
                            source_buffer.append_borrowed(&input.recorded)?;
                        }
                    }
                    // At most one next ASR delivery overlaps current text processing.
                    // Its complete original remains journaled even if the current batch fails.
                    if delivery_index < delivery_count {
                        pending = Some(start_input(delivery_index, input.next_start_ms, false)?);
                    }
                }
                if referenced_batches(&plan)
                    && (!input.recorded.subtitle.cues.is_empty()
                        || !source_buffer.raw.cues.is_empty())
                {
                    if business_window.is_none() && !input_prefetched {
                        source_buffer.append_borrowed(&input.recorded)?;
                    }
                    let mut current_context =
                        app.fork_text_batch_execution_context(BatchPosition {
                            index,
                            total: count,
                        });
                    let raw = source_buffer.raw.clone();
                    let primary = match frozen_primary {
                        Some(primary) => primary,
                        None => {
                            prepare_referenced_primary(
                                &mut current_context,
                                &prefix,
                                raw.clone(),
                                source_buffer.degraded_ranges.clone(),
                                &plan,
                                input.coarse_tail,
                                index + 1 < count,
                                initial_media.as_ref(),
                                alignment.as_ref(),
                                alignment_fallback,
                                source_budget,
                                tail_recipe,
                                &request.source_hash,
                            )
                            .await?
                        }
                    };
                    let consumed = primary.consumed_raw_cues();
                    let evidence = source_buffer.publication_evidence(if consumed == 0 {
                        source_buffer.raw.cues.len()
                    } else {
                        consumed
                    })?;
                    // Advance only this local source buffer from the primary's frozen
                    // ownership. The durable cursor advances inside ordered publication.
                    source_buffer.commit_consumed(consumed, primary.retained_raw())?;
                    if index + 1 == count && !source_buffer.raw.cues.is_empty() {
                        return Err(AppError::Invalid(
                            "referenced source tail not consumed at EOF".into(),
                        ));
                    }
                    let done = counters.text_done.load(Ordering::Acquire) + consumed as u64;
                    let speculative_prefix = prefix.clone();
                    let mut next_context = app.fork_text_batch_execution_context(BatchPosition {
                        index: index + 1,
                        total: count,
                    });
                    let complete_current = async {
                        let ready = prepare_primary_text_batch(
                            &mut current_context,
                            &prefix,
                            raw,
                            vec![],
                            &plan,
                            input.coarse_tail,
                            Some(index + 1 < count),
                            initial_media.as_ref(),
                            alignment.as_ref(),
                            alignment_fallback,
                            source_budget,
                            &request.source_hash,
                            Some(primary),
                        )
                        .await?;
                        let mutation = CourseBatchAppendMutation {
                            parent_request_id: request.idempotency_key.clone(),
                            worker: job.worker.clone().ok_or_else(|| {
                                AppError::Invalid("batch job has no owner".into())
                            })?,
                            generation: job.generation,
                            plan: plan.clone(),
                            batch_index: index,
                            expected_next_index: index,
                            next_material: ready.next_material.clone(),
                            new_analyses: ready.analyses.clone(),
                            initial_media: if index == 0 {
                                initial_media.clone()
                            } else {
                                None
                            },
                            raw_evidence: evidence,
                            local_chunk_evidence: None,
                            prepared_media: Some(ready.prepared_media.clone()),
                        };
                        publish_recorded_batch(
                            &current_context,
                            &mutation,
                            &progress,
                            done,
                            counters.received.load(Ordering::Acquire),
                        )?;
                        counters.text_done.store(done, Ordering::Release);
                        Ok::<_, AppError>(ready)
                    };
                    let next_primary = async {
                        if index + 1 >= count {
                            return Ok(None);
                        }
                        let mut next_input = pending
                            .take()
                            .ok_or_else(|| AppError::Invalid("missing next ASR delivery".into()))?
                            .receive()
                            .await?;
                        delivery_index += 1;
                        next_context.check_cancelled()?;
                        source_buffer.append_borrowed(&next_input.recorded)?;
                        if business_window.is_some() {
                            let end = plan
                                .window(index + 1)
                                .map_err(|error| AppError::Invalid(error.into()))?
                                .end_ms;
                            while delivery_index < delivery_count
                                && delivery_schedule.end_ms(delivery_index - 1)? < end
                            {
                                next_input =
                                    start_input(delivery_index, next_input.next_start_ms, false)?
                                        .receive()
                                        .await?;
                                delivery_index += 1;
                                next_context.check_cancelled()?;
                                source_buffer.append_borrowed(&next_input.recorded)?;
                            }
                        }
                        if delivery_index < delivery_count {
                            pending = Some(start_input(
                                delivery_index,
                                next_input.next_start_ms,
                                false,
                            )?);
                        }
                        // An empty business window still advances via its saved ASR
                        // originals, but must not create a text-model request.
                        let primary = if source_buffer.raw.cues.is_empty() {
                            None
                        } else {
                            Some(
                                prepare_referenced_primary(
                                    &mut next_context,
                                    &speculative_prefix,
                                    source_buffer.raw.clone(),
                                    source_buffer.degraded_ranges.clone(),
                                    &plan,
                                    next_input.coarse_tail,
                                    index + 2 < count,
                                    initial_media.as_ref(),
                                    alignment.as_ref(),
                                    alignment_fallback,
                                    source_budget,
                                    tail_recipe,
                                    &request.source_hash,
                                )
                                .await?,
                            )
                        };
                        Ok(Some((next_input, primary)))
                    };
                    let (ready, ahead) = futures::join!(
                        cloud_asr_producer::cancel_on_error(
                            complete_current,
                            producer.as_ref().map(|_| &cancel)
                        ),
                        cloud_asr_producer::cancel_on_error(
                            next_primary,
                            producer.as_ref().map(|_| &cancel)
                        )
                    );
                    let ready = ready?;
                    if index + 1 < count {
                        prefetched_primary =
                            Some(ahead.map(|value| value.expect("following business primary")));
                    }
                    prefix = ready.next_material;
                    continue;
                }
                if has_primary_batch(&plan)
                    && (!input.recorded.subtitle.cues.is_empty()
                        || business_window.is_some() && !source_buffer.raw.cues.is_empty())
                {
                    let semantic = semantic_windows;
                    let (raw, degraded_ranges, original_evidence) = if semantic {
                        if business_window.is_none() {
                            source_buffer.append(input.recorded)?;
                        }
                        (
                            source_buffer.raw.clone(),
                            source_buffer.degraded_ranges.clone(),
                            None,
                        )
                    } else {
                        (
                            input.recorded.subtitle,
                            input.recorded.degraded_ranges,
                            Some(input.recorded.evidence),
                        )
                    };
                    let ready = prepare_primary_text_batch(
                        app,
                        &prefix,
                        raw,
                        degraded_ranges,
                        &plan,
                        input.coarse_tail,
                        semantic_windows.then_some(index + 1 < count),
                        initial_media.as_ref(),
                        alignment.as_ref(),
                        alignment_fallback,
                        source_budget,
                        &request.source_hash,
                        None,
                    )
                    .await?;
                    let mutation = CourseBatchAppendMutation {
                        parent_request_id: request.idempotency_key.clone(),
                        worker: job
                            .worker
                            .clone()
                            .ok_or_else(|| AppError::Invalid("batch job has no owner".into()))?,
                        generation: job.generation,
                        plan: plan.clone(),
                        batch_index: index,
                        expected_next_index: index,
                        next_material: ready.next_material.clone(),
                        new_analyses: ready.analyses,
                        initial_media: if index == 0 {
                            initial_media.clone()
                        } else {
                            None
                        },
                        raw_evidence: if semantic {
                            source_buffer.publication_evidence(ready.consumed_raw_cues)?
                        } else {
                            vec![original_evidence.expect("whole batch evidence")]
                        },
                        local_chunk_evidence: None,
                        prepared_media: Some(ready.prepared_media),
                    };
                    let done =
                        counters.text_done.load(Ordering::Acquire) + ready.consumed_raw_cues as u64;
                    publish_recorded_batch(
                        app,
                        &mutation,
                        &progress,
                        done,
                        counters.received.load(Ordering::Acquire),
                    )?;
                    counters.text_done.store(done, Ordering::Release);
                    if semantic {
                        source_buffer
                            .commit_consumed(ready.consumed_raw_cues, &ready.retained_raw)?;
                        if index + 1 == count && !source_buffer.raw.cues.is_empty() {
                            return Err(AppError::Invalid(
                                "semantic source tail not consumed at EOF".into(),
                            ));
                        }
                    }
                    prefix = ready.next_material;
                    continue;
                }
                let added = input.recorded.subtitle.cues.len() as u64;
                let built = if input.recorded.subtitle.cues.is_empty() {
                    BuiltAudioBatchMaterial {
                        material: Material {
                            material_id: id.clone(),
                            source_hash: plan.source_hash.clone(),
                            processing_fingerprint: plan_id.clone(),
                            raw: input.recorded.subtitle.clone(),
                            linear: input.recorded.subtitle,
                            sentences: vec![],
                        },
                        window_issues: vec![],
                    }
                } else {
                    app.build_audio_batch_material_with_issues_and_policy(
                        &id,
                        &plan_id,
                        input.recorded.subtitle.clone(),
                        input.recorded.subtitle,
                        input.recorded.degraded_ranges,
                        plan.sentence_policy,
                    )
                    .await?
                };
                let window_issues = built.window_issues;
                let mut batch = built.material;
                batch.source_hash = plan.source_hash.clone();
                let old_count = prefix.sentences.len();
                prefix = append_prefix(prefix, batch, input.coarse_tail);
                let ids = prefix.sentence_ids();
                let mut analyses: Vec<SentenceAnalysis> = ids[old_count..]
                    .iter()
                    .enumerate()
                    .map(|(offset, id)| SentenceAnalysis {
                        word_timing_policy: None,
                        translation_source_hash: None,
                        sentence_id: id.clone(),
                        script: None,
                        // Empty target is an explicit not-yet-prepared placeholder;
                        // a later Prepare must still execute optional cleanup.
                        target_language: String::new(),
                        translation: String::new(),
                        fallback_reason: window_notice(
                            &window_issues,
                            prefix.sentences[old_count + offset].start_ms,
                            prefix.sentences[old_count + offset].end_ms,
                            (input.coarse_tail && old_count + offset + 1 == prefix.sentences.len())
                                .then(|| "本批末尾保留原文原声粗范围，整句接缝尚未确认".into()),
                        ),
                    })
                    .collect();
                note_sentence_policy(
                    &mut analyses,
                    &prefix.sentences[old_count..],
                    plan.sentence_policy,
                );
                app.check_cancelled()?;
                let mut mutation = CourseBatchAppendMutation {
                    parent_request_id: request.idempotency_key.clone(),
                    worker: job
                        .worker
                        .clone()
                        .ok_or_else(|| AppError::Invalid("batch job has no owner".into()))?,
                    generation: job.generation,
                    plan: plan.clone(),
                    batch_index: index,
                    expected_next_index: index,
                    next_material: prefix.clone(),
                    new_analyses: analyses,
                    initial_media: if index == 0 {
                        initial_media.clone()
                    } else {
                        None
                    },
                    raw_evidence: vec![input.recorded.evidence],
                    local_chunk_evidence: None,
                    prepared_media: None,
                };
                prepare_batch_append(app, &mut mutation, false).await?;
                app.append_course_batch(&mutation)?;
                if mutation.new_analyses.is_empty() {
                    report_no_new_stage_work(&progress, index, count);
                }
                if mutation.prepared_media.is_some() {
                    report_committed(
                        &progress,
                        CourseBatchStage::Media,
                        if index + 1 == count {
                            StageActivity::Completed
                        } else {
                            StageActivity::Running
                        },
                        index + 1,
                        count,
                        ProgressBasis::WholeSource,
                        ProgressUnit::Batches,
                        index,
                        count,
                    );
                }
                let done = counters.text_done.fetch_add(added, Ordering::AcqRel) + added;
                report_committed(
                    &progress,
                    CourseBatchStage::Text,
                    if index + 1 == count {
                        StageActivity::Completed
                    } else {
                        StageActivity::Running
                    },
                    done,
                    counters.received.load(Ordering::Acquire),
                    ProgressBasis::ReceivedInput,
                    ProgressUnit::Items,
                    index,
                    count,
                );
                report_committed(
                    &progress,
                    CourseBatchStage::Publish,
                    if index + 1 == count {
                        StageActivity::Completed
                    } else {
                        StageActivity::Running
                    },
                    index + 1,
                    count,
                    ProgressBasis::WholeSource,
                    ProgressUnit::Batches,
                    index,
                    count,
                );
                prepare_prefix(app, &prefix, &plan, job).await?;
            }
        } else {
            // The last prefix can be durable without the optional text work having
            // finished; no ASR is restarted just to finish that work on recovery.
            prepare_prefix(app, &prefix, &plan, job).await?;
        }
        if prefix.sentences.is_empty() {
            return Err(AppError::Invalid("asr.no_transcript".into()));
        }
        let result = CommandResult {
            material_id: id,
            sentence_count: prefix.sentences.len(),
        };
        Ok(result)
    })
    .catch_unwind()
    .await;
    let failed = !matches!(&consumed, Ok(Ok(_)));
    if let Some(producer) = producer {
        producer.finish(failed).await?;
    }
    let result = match consumed {
        Ok(result) => result?,
        Err(panic) => std::panic::resume_unwind(panic),
    };
    app.finish_audio_batch_import(&request.idempotency_key, &fingerprint, &result)?;
    Ok(result)
}

/// Partition a saved whole-file transcript at its original cue boundaries.
/// Unfinished trailing cues remain in the next input, never re-recognized or
/// silently dropped. A source cue spanning a window stays whole as well.
fn recorded_window_prefix(
    subtitle: &Subtitle,
    first: usize,
    end_ms: u64,
    last: bool,
) -> Result<(usize, bool), AppError> {
    let observed = if last {
        subtitle.cues.len()
    } else {
        first
            + subtitle.cues[first..]
                .iter()
                .take_while(|cue| cue.end_ms <= end_ms)
                .count()
    };
    let candidate = Subtitle {
        lang: subtitle.lang.clone(),
        cues: subtitle.cues[first..observed].to_vec(),
    };
    let prefix = course_batch_prefix(&candidate, last, end_ms)
        .map_err(|error| AppError::Invalid(error.into()))?;
    // Retain the last cue as continuation without making missing punctuation
    // block every previous usable coarse range. No artificial cut is inserted
    // inside an original cue, and a coarse prefix never claims a proven seam.
    if !last && prefix.coarse_tail {
        let coarse_end = observed.saturating_sub(1).max(first);
        Ok((coarse_end, coarse_end > first))
    } else {
        Ok((first + prefix.cue_count, prefix.coarse_tail))
    }
}

async fn build_recorded_batch(
    app: &mut App,
    id: &str,
    plan_id: &str,
    raw: Subtitle,
    degraded_ranges: Vec<std::ops::Range<u64>>,
    keep_original: bool,
    sentence_policy: Option<linewise_core::offline_sentences::SentenceUnitPolicy>,
) -> Result<BuiltAudioBatchMaterial, AppError> {
    if raw.cues.is_empty() {
        return Ok(BuiltAudioBatchMaterial {
            material: Material {
                material_id: id.into(),
                source_hash: String::new(),
                processing_fingerprint: plan_id.into(),
                raw: raw.clone(),
                linear: raw,
                sentences: vec![],
            },
            window_issues: vec![],
        });
    }
    if keep_original {
        Ok(BuiltAudioBatchMaterial {
            material: app.build_retained_audio_material(id, plan_id, raw, degraded_ranges)?,
            window_issues: vec![],
        })
    } else {
        app.build_audio_batch_material_with_issues_and_policy(
            id,
            plan_id,
            raw.clone(),
            raw,
            degraded_ranges,
            sentence_policy,
        )
        .await
    }
}
/// Finalize one recorded transcript through the existing owned queue job.
/// New configured input records ASR once; an authorized resume only reads raw.
/// Neither path creates a second queue. Publications stay ordered; at most one
/// following grouping overlaps preparation of the already durable prefix.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_recorded(
    app: &mut App,
    request: ProcessAudioRequest,
    asr: Arc<dyn linewise_providers::transport::RawProvider>,
    job: &ProcessingJob,
    resolution: Option<&linewise_core::text_failure_resolution::TextFailureResolutionRecord>,
    media_root: &Path,
    source: &Path,
    now_ms: i64,
    alignment: Option<Arc<dyn linewise_providers::transport::RawProvider>>,
) -> Result<CommandResult, AppError> {
    run_recorded_inner(
        app, request, asr, job, resolution, media_root, source, now_ms, false, alignment,
    )
    .await
}
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_live_recorded(
    app: &mut App,
    request: ProcessAudioRequest,
    asr: Arc<dyn linewise_providers::transport::RawProvider>,
    job: &ProcessingJob,
    resolution: Option<&linewise_core::text_failure_resolution::TextFailureResolutionRecord>,
    media_root: &Path,
    source: &Path,
    now_ms: i64,
    alignment: Option<Arc<dyn linewise_providers::transport::RawProvider>>,
) -> Result<CommandResult, AppError> {
    run_recorded_inner(
        app, request, asr, job, resolution, media_root, source, now_ms, true, alignment,
    )
    .await
}
#[allow(clippy::too_many_arguments)]
async fn run_recorded_inner(
    app: &mut App,
    request: ProcessAudioRequest,
    asr: Arc<dyn linewise_providers::transport::RawProvider>,
    job: &ProcessingJob,
    resolution: Option<&linewise_core::text_failure_resolution::TextFailureResolutionRecord>,
    media_root: &Path,
    source: &Path,
    now_ms: i64,
    stream_local: bool,
    alignment: Option<Arc<dyn linewise_providers::transport::RawProvider>>,
) -> Result<CommandResult, AppError> {
    use linewise_core::text_failure_resolution::{TextFailureAction, TEXT_FAILURE_RECIPE};
    app.check_cancelled()?;
    if resolution.is_some_and(|record| {
        record.request.request_id != request.idempotency_key
            || record.text_batch_recipe != TEXT_FAILURE_RECIPE
            || record.parent_service_identity != job.command.service_identity
    }) {
        return Err(AppError::Invalid(
            "text_failure.recorded_identity_changed".into(),
        ));
    }
    let sentence_policy =
        crate::processing_queue::audio_sentence_policy_for_job(job).map_err(AppError::Invalid)?;
    let frozen_preparation =
        crate::processing_queue::course_preparation_for_job(job).map_err(AppError::Invalid)?;
    let variant = frozen_preparation
        .as_ref()
        .filter(|spec| {
            matches!(
                spec.text_batch_recipe,
                Some(
                    linewise_core::text_batch::BatchTextRecipe::SemanticTextFirstV5
                        | linewise_core::text_batch::BatchTextRecipe::ReferencedProcessedTextV6
                        | linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV7
                        | linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV8
                )
            )
        })
        .map(|_| semantic_processing_identity(job, "recorded-processing".into()))
        .transpose()?;
    let (fingerprint, replay) = app
        .begin_configured_recorded_audio_recovery_with_preparation_and_variant(
            &request,
            asr.identity(),
            sentence_policy,
            frozen_preparation.as_ref(),
            variant.as_deref(),
            now_ms,
        )?;
    if let Some(result) = replay {
        return Ok(result);
    }
    let logical = LocalAsrRequest {
        operation: "transcribe_audio".into(),
        audio_path: request.audio_path.clone(),
        source_hash: request.source_hash.clone(),
        language: request.language.clone(),
    };
    let mut recorded = if stream_local {
        RecordedSource::start(
            app,
            asr,
            logical,
            request.media_duration_ms,
            &request.idempotency_key,
        )?
    } else {
        let recorded = if resolution.is_some() {
            // A saved user decision only authorizes text work, never another ASR.
            app.replay_saved_audio_batch(logical, asr, request.media_duration_ms)
                .await?
        } else {
            // A newly admitted configured-text job records ASR exactly once, then
            // publishes its transcript incrementally instead of grouping it whole.
            app.audio_batch_transcriber(asr, app.processing_progress_sink())
                .transcribe(logical, request.media_duration_ms)
                .await?
        };
        RecordedSource::complete(recorded)
    };
    let mut plan = CourseBatchPlan::new(
        request
            .origin_hash
            .clone()
            .unwrap_or_else(|| request.source_hash.clone()),
        semantic_processing_identity(
            job,
            format!("{TEXT_FAILURE_RECIPE}:{}", job.command.service_identity),
        )?,
        request.media_duration_ms,
    )
    .map_err(|error| AppError::Invalid(error.into()))?;
    plan.preparation =
        crate::processing_queue::course_preparation_for_job(job).map_err(AppError::Invalid)?;
    plan.sentence_policy =
        crate::processing_queue::audio_sentence_policy_for_job(job).map_err(AppError::Invalid)?;
    let business_window = crate::processing_queue::business_batch_window_recipe_for_job(job)
        .map_err(AppError::Invalid)?;
    plan.target_window_ms =
        linewise_core::course_batches::business_batch_window_ms(business_window);
    plan.validate()
        .map_err(|error| AppError::Invalid(error.into()))?;
    let count = plan
        .batch_count()
        .map_err(|error| AppError::Invalid(error.into()))?;
    let id = plan
        .course_id()
        .map_err(|error| AppError::Invalid(error.into()))?;
    let plan_id = plan.id().map_err(|error| AppError::Invalid(error.into()))?;
    let mut prefix = app.material(&id)?.unwrap_or(Material {
        material_id: id.clone(),
        source_hash: plan.source_hash.clone(),
        processing_fingerprint: plan_id.clone(),
        raw: Subtitle {
            cues: vec![],
            lang: request.language.clone(),
        },
        linear: Subtitle {
            cues: vec![],
            lang: request.language.clone(),
        },
        sentences: vec![],
    });
    let cursor = app.course_batch_cursor(&id)?;
    if let Some(cursor) = &cursor {
        if cursor.plan_id != plan_id || cursor.parent_request_id != request.idempotency_key {
            return Err(AppError::Invalid(
                "recorded batch course ownership changed".into(),
            ));
        }
    }
    let first_index = cursor.as_ref().map_or(0, |value| value.next_index);
    let tail_recipe =
        crate::processing_queue::semantic_tail_recipe_for_job(job).map_err(AppError::Invalid)?;
    let semantic_windows = tail_recipe.is_some();
    let alignment_fallback =
        crate::processing_queue::semantic_alignment_fallback_recipe_for_job(job)
            .map_err(AppError::Invalid)?;
    let source_budget = crate::processing_queue::source_text_budget_recipe_for_job(job)
        .map_err(AppError::Invalid)?;
    let fallback_batch = resolution
        .filter(|record| matches!(record.request.action, TextFailureAction::KeepOriginal {}))
        .map(|record| record.batch_index.unwrap_or(0));
    let cancel = app.cancellation_token();
    let progress = app.processing_progress_sink();
    if !recorded.is_live() {
        report_complete_asr(&progress, request.media_duration_ms);
    }
    let initial_media = if cursor.is_none() {
        Some(original_media(
            Path::new(&request.audio_path),
            source,
            media_root,
            &plan,
            &cancel,
        )?)
    } else {
        None
    };
    // Reconstruct completed window boundaries using only the immutable source;
    // resume never requests another ASR or replaces a previously learned prefix.
    let mut consumed = 0;
    if semantic_windows && first_index > 0 {
        let window = plan
            .window(first_index - 1)
            .map_err(|e| AppError::Invalid(e.into()))?;
        recorded.ensure(window.end_ms, first_index == count).await?;
        consumed = prefix.raw.cues.len();
        if consumed > recorded.subtitle.cues.len()
            || !semantic_source_window::same_cues(
                &prefix.raw.cues,
                &recorded.subtitle.cues[..consumed],
            )
        {
            return Err(AppError::Invalid(
                "semantic published prefix differs from saved ASR".into(),
            ));
        }
    } else {
        for index in 0..first_index {
            let window = plan
                .window(index)
                .map_err(|error| AppError::Invalid(error.into()))?;
            recorded.ensure(window.end_ms, index + 1 == count).await?;
            consumed = recorded_window_prefix(
                &recorded.subtitle,
                consumed,
                window.end_ms,
                index + 1 == count,
            )?
            .0;
        }
    }
    if prefix.raw.cues.len() != consumed {
        return Err(AppError::Invalid(
            "recorded batch prefix no longer matches source".into(),
        ));
    }
    if fallback_batch.is_none() && !prefix.sentences.is_empty() {
        app.processing_queue_repo().bind_text_failure_batch(
            job.worker
                .as_ref()
                .ok_or_else(|| AppError::Invalid("recorded batch has no worker".into()))?,
            &job.command.request_id,
            job.generation,
            first_index.min(count - 1),
        )?;
        prepare_prefix(app, &prefix, &plan, job).await?;
    }
    let mut prefetched_batch = None;
    let mut prefetched_primary = None;
    for index in first_index..count {
        app.processing_queue_repo().bind_text_failure_batch(
            job.worker
                .as_ref()
                .ok_or_else(|| AppError::Invalid("recorded batch has no worker".into()))?,
            &job.command.request_id,
            job.generation,
            index,
        )?;
        let keep_original = fallback_batch == Some(index);
        app.check_cancelled()?;
        let window = plan
            .window(index)
            .map_err(|error| AppError::Invalid(error.into()))?;
        recorded.ensure(window.end_ms, index + 1 == count).await?;
        let (next, coarse_tail) = if semantic_windows {
            // ASR punctuation is not evidence that this semantic input is EOF.
            let end = if index + 1 == count {
                recorded.subtitle.cues.len()
            } else {
                consumed
                    + recorded.subtitle.cues[consumed..]
                        .iter()
                        .take_while(|c| c.end_ms <= window.end_ms)
                        .count()
            };
            (end, false)
        } else {
            recorded_window_prefix(
                &recorded.subtitle,
                consumed,
                window.end_ms,
                index + 1 == count,
            )?
        };
        let raw = Subtitle {
            lang: recorded.subtitle.lang.clone(),
            cues: recorded.subtitle.cues[consumed..next].to_vec(),
        };
        report(
            &progress,
            CourseBatchStage::Text,
            StageActivity::Running,
            consumed as u64,
            recorded.subtitle.cues.len() as u64,
            ProgressBasis::ReceivedInput,
            ProgressUnit::Items,
            index,
            count,
        );

        if referenced_batches(&plan) && !keep_original && !raw.cues.is_empty() {
            let mut current_context = app.fork_text_batch_execution_context(BatchPosition {
                index,
                total: count,
            });
            let primary = match prefetched_primary.take() {
                Some(result) => match result? {
                    Some(primary) => primary,
                    None => {
                        prepare_referenced_primary(
                            &mut current_context,
                            &prefix,
                            raw.clone(),
                            recorded.degraded_ranges.clone(),
                            &plan,
                            coarse_tail,
                            index + 1 < count,
                            initial_media.as_ref(),
                            alignment.as_ref(),
                            alignment_fallback,
                            source_budget,
                            tail_recipe,
                            &request.source_hash,
                        )
                        .await?
                    }
                },
                None => {
                    prepare_referenced_primary(
                        &mut current_context,
                        &prefix,
                        raw.clone(),
                        recorded.degraded_ranges.clone(),
                        &plan,
                        coarse_tail,
                        index + 1 < count,
                        initial_media.as_ref(),
                        alignment.as_ref(),
                        alignment_fallback,
                        source_budget,
                        tail_recipe,
                        &request.source_hash,
                    )
                    .await?
                }
            };
            let actual_next = consumed
                .checked_add(primary.consumed_raw_cues())
                .filter(|value| *value <= next)
                .ok_or_else(|| {
                    AppError::Invalid("referenced consumer exceeds delivered ASR".into())
                })?;
            if !semantic_source_window::same_cues(
                &primary.retained_raw().cues,
                &recorded.subtitle.cues[actual_next..next],
            ) {
                return Err(AppError::Invalid(
                    "referenced retained source differs from saved ASR".into(),
                ));
            }
            let evidence = recorded.evidence.clone();
            let local_evidence = recorded.local_chunk_evidence.clone();
            let received = recorded.subtitle.cues.len() as u64;
            let speculative_prefix = prefix.clone();
            let mut next_context = app.fork_text_batch_execution_context(BatchPosition {
                index: index + 1,
                total: count,
            });
            let complete_current = async {
                let ready = prepare_primary_text_batch(
                    &mut current_context,
                    &prefix,
                    raw,
                    vec![],
                    &plan,
                    coarse_tail,
                    Some(index + 1 < count),
                    initial_media.as_ref(),
                    alignment.as_ref(),
                    alignment_fallback,
                    source_budget,
                    &request.source_hash,
                    Some(primary),
                )
                .await?;
                let mutation = CourseBatchAppendMutation {
                    parent_request_id: request.idempotency_key.clone(),
                    worker: job
                        .worker
                        .clone()
                        .ok_or_else(|| AppError::Invalid("batch job has no owner".into()))?,
                    generation: job.generation,
                    plan: plan.clone(),
                    batch_index: index,
                    expected_next_index: index,
                    next_material: ready.next_material.clone(),
                    new_analyses: ready.analyses.clone(),
                    initial_media: if index == 0 {
                        initial_media.clone()
                    } else {
                        None
                    },
                    raw_evidence: evidence,
                    local_chunk_evidence: local_evidence,
                    prepared_media: Some(ready.prepared_media.clone()),
                };
                publish_recorded_batch(
                    &current_context,
                    &mutation,
                    &progress,
                    actual_next as u64,
                    received,
                )?;
                Ok::<_, AppError>(ready)
            };
            let next_primary = async {
                if index + 1 >= count || fallback_batch == Some(index + 1) {
                    return Ok(None);
                }
                let following = plan
                    .window(index + 1)
                    .map_err(|error| AppError::Invalid(error.into()))?;
                recorded
                    .ensure(following.end_ms, index + 2 == count)
                    .await?;
                let following_end = if index + 2 == count {
                    recorded.subtitle.cues.len()
                } else {
                    actual_next
                        + recorded.subtitle.cues[actual_next..]
                            .iter()
                            .take_while(|cue| cue.end_ms <= following.end_ms)
                            .count()
                };
                let following_raw = Subtitle {
                    lang: recorded.subtitle.lang.clone(),
                    cues: recorded.subtitle.cues[actual_next..following_end].to_vec(),
                };
                if following_raw.cues.is_empty() {
                    return Ok(None);
                }
                prepare_referenced_primary(
                    &mut next_context,
                    &speculative_prefix,
                    following_raw,
                    recorded.degraded_ranges.clone(),
                    &plan,
                    false,
                    index + 2 < count,
                    initial_media.as_ref(),
                    alignment.as_ref(),
                    alignment_fallback,
                    source_budget,
                    tail_recipe,
                    &request.source_hash,
                )
                .await
                .map(Some)
            };
            // One completed primary owns the next source cursor. Verification,
            // alignment and durable publication overlap only one following primary.
            // Return its error only after that next batch has been bound by the loop.
            let (ready, ahead) = futures::join!(complete_current, next_primary);
            let ready = ready?;
            if index + 1 < count && fallback_batch != Some(index + 1) {
                prefetched_primary = Some(ahead);
            }
            prefix = ready.next_material;
            consumed = actual_next;
            continue;
        }
        if has_primary_batch(&plan) && !keep_original && !raw.cues.is_empty() {
            // Current text work owns the primary account until publication;
            // the independent native/ASR producer is still free to continue.
            let ready = prepare_primary_text_batch(
                app,
                &prefix,
                raw,
                recorded.degraded_ranges.clone(),
                &plan,
                coarse_tail,
                semantic_windows.then_some(index + 1 < count),
                initial_media.as_ref(),
                alignment.as_ref(),
                alignment_fallback,
                source_budget,
                &request.source_hash,
                None,
            )
            .await?;
            let mutation = CourseBatchAppendMutation {
                parent_request_id: request.idempotency_key.clone(),
                worker: job
                    .worker
                    .clone()
                    .ok_or_else(|| AppError::Invalid("batch job has no owner".into()))?,
                generation: job.generation,
                plan: plan.clone(),
                batch_index: index,
                expected_next_index: index,
                next_material: ready.next_material.clone(),
                new_analyses: ready.analyses,
                initial_media: if index == 0 {
                    initial_media.clone()
                } else {
                    None
                },
                raw_evidence: recorded.evidence.clone(),
                local_chunk_evidence: recorded.local_chunk_evidence.clone(),
                prepared_media: Some(ready.prepared_media),
            };
            let actual_next = consumed
                .checked_add(ready.consumed_raw_cues)
                .filter(|value| *value <= next)
                .ok_or_else(|| {
                    AppError::Invalid("semantic consumer exceeds delivered ASR".into())
                })?;
            if !semantic_source_window::same_cues(
                &ready.retained_raw.cues,
                &recorded.subtitle.cues[actual_next..next],
            ) {
                return Err(AppError::Invalid(
                    "semantic retained source differs from saved ASR".into(),
                ));
            }
            publish_recorded_batch(
                app,
                &mutation,
                &progress,
                actual_next as u64,
                recorded.subtitle.cues.len() as u64,
            )?;
            prefix = ready.next_material;
            consumed = actual_next;
            continue;
        }
        let built = match prefetched_batch.take() {
            Some(result) => result?,
            None => {
                build_recorded_batch(
                    app,
                    &id,
                    &plan_id,
                    raw,
                    recorded.degraded_ranges.clone(),
                    keep_original,
                    plan.sentence_policy,
                )
                .await?
            }
        };
        let window_issues = built.window_issues;
        let mut batch = built.material;
        batch.source_hash = plan.source_hash.clone();
        let old_count = prefix.sentences.len();
        let next_prefix = append_prefix(prefix, batch, coarse_tail);
        let ids = next_prefix.sentence_ids();
        let mut analyses: Vec<SentenceAnalysis> = ids[old_count..].iter().enumerate().map(|(offset, sentence_id)| SentenceAnalysis {
            word_timing_policy: None,
            translation_source_hash: None,
            sentence_id: sentence_id.clone(),
            script: None,
            target_language: String::new(),
            translation: String::new(),
            fallback_reason: window_notice(&window_issues,
                next_prefix.sentences[old_count+offset].start_ms,
                next_prefix.sentences[old_count+offset].end_ms,
                if keep_original {
                    Some("语义划句未完成；已按明确选择保留原文原声与原始粗范围，可继续学习，句界待核对。".into())
                } else {
                    (coarse_tail && old_count + offset + 1 == next_prefix.sentences.len())
                        .then(|| "本批末尾保留原文原声粗范围，整句接缝尚未确认".into())
                }),
        }).collect();
        note_sentence_policy(
            &mut analyses,
            &next_prefix.sentences[old_count..],
            plan.sentence_policy,
        );
        app.check_cancelled()?;
        let mut mutation = CourseBatchAppendMutation {
            parent_request_id: request.idempotency_key.clone(),
            worker: job
                .worker
                .clone()
                .ok_or_else(|| AppError::Invalid("batch job has no owner".into()))?,
            generation: job.generation,
            plan: plan.clone(),
            batch_index: index,
            expected_next_index: index,
            next_material: next_prefix.clone(),
            new_analyses: analyses,
            initial_media: if index == 0 {
                initial_media.clone()
            } else {
                None
            },
            raw_evidence: recorded.evidence.clone(),
            local_chunk_evidence: recorded.local_chunk_evidence.clone(),
            prepared_media: None,
        };
        let prepare_before_publish = plan
            .preparation
            .as_ref()
            .is_some_and(|s| s.batch_review.is_some() || s.text_batch_recipe.is_some());
        let received_cues = recorded.subtitle.cues.len() as u64;
        if prepare_before_publish && !has_primary_batch(&plan) && index + 1 < count {
            let following_window = plan
                .window(index + 1)
                .map_err(|error| AppError::Invalid(error.into()))?;
            let mut next_context = app.fork_current_text_execution_context();
            let next_grouping = async {
                recorded
                    .ensure(following_window.end_ms, index + 2 == count)
                    .await?;
                let (following_end, _) = recorded_window_prefix(
                    &recorded.subtitle,
                    next,
                    following_window.end_ms,
                    index + 2 == count,
                )?;
                let following_raw = Subtitle {
                    lang: recorded.subtitle.lang.clone(),
                    cues: recorded.subtitle.cues[next..following_end].to_vec(),
                };
                build_recorded_batch(
                    &mut next_context,
                    &id,
                    &plan_id,
                    following_raw,
                    recorded.degraded_ranges.clone(),
                    fallback_batch == Some(index + 1),
                    plan.sentence_policy,
                )
                .await
            };
            let prepare_and_publish = async {
                prepare_batch_append(app, &mut mutation, keep_original).await?;
                // The completed prefix becomes visible while next_grouping is
                // still allowed to wait for the continuing native producer.
                publish_recorded_batch(app, &mutation, &progress, next as u64, received_cues)
            };
            let (prepared, next_batch) = futures::join!(prepare_and_publish, next_grouping);
            prepared?;
            prefetched_batch = Some(next_batch);
        } else {
            prepare_batch_append(app, &mut mutation, keep_original).await?;
            publish_recorded_batch(app, &mutation, &progress, next as u64, received_cues)?;
        }
        prefix = next_prefix;
        consumed = next;
        if !keep_original && !prepare_before_publish {
            if index + 1 < count {
                let following_window = plan
                    .window(index + 1)
                    .map_err(|error| AppError::Invalid(error.into()))?;
                let mut next_context = app.fork_current_text_execution_context();
                let next_grouping = async {
                    recorded
                        .ensure(following_window.end_ms, index + 2 == count)
                        .await?;
                    let (following_end, _) = recorded_window_prefix(
                        &recorded.subtitle,
                        consumed,
                        following_window.end_ms,
                        index + 2 == count,
                    )?;
                    let following_raw = Subtitle {
                        lang: recorded.subtitle.lang.clone(),
                        cues: recorded.subtitle.cues[consumed..following_end].to_vec(),
                    };
                    build_recorded_batch(
                        &mut next_context,
                        &id,
                        &plan_id,
                        following_raw,
                        recorded.degraded_ranges.clone(),
                        fallback_batch == Some(index + 1),
                        plan.sentence_policy,
                    )
                    .await
                };
                // One original ASR producer continues independently. One next
                // text batch may wait/group while this durable prefix translates.
                let (preparation, next_batch) =
                    futures::join!(prepare_prefix(app, &prefix, &plan, job), next_grouping,);
                preparation?;
                // Preserve the actual next-batch failure until its loop has bound
                // that batch. A current-prefix failure must not be misattributed.
                prefetched_batch = Some(next_batch);
            } else {
                prepare_prefix(app, &prefix, &plan, job).await?;
            }
        }
    }
    if prefix.sentences.is_empty() {
        return Err(AppError::Invalid("asr.no_transcript".into()));
    }
    let result = CommandResult {
        material_id: id,
        sentence_count: prefix.sentences.len(),
    };
    app.finish_audio_batch_import(&request.idempotency_key, &fingerprint, &result)?;
    Ok(result)
}

#[cfg(test)]
mod recorded_windows_tests {
    use super::*;
    fn track(entries: &[(u64, u64, &str)]) -> Subtitle {
        Subtitle {
            lang: "en".into(),
            cues: entries
                .iter()
                .enumerate()
                .map(|(id, (start, end, text))| linewise_core::SubtitleCue {
                    id: id as u64,
                    start_ms: *start,
                    end_ms: *end,
                    end_estimated: false,
                    text: (*text).into(),
                    words: vec![],
                })
                .collect(),
        }
    }
    #[test]
    fn complete_prefix_carries_unfinished_original_cues_into_the_next_window() {
        let raw = track(&[
            (0, 1000, "Complete."),
            (590000, 591000, "Also complete."),
            (599000, 600000, "Unfinished thought"),
            (600000, 601000, "continued to completion."),
        ]);
        assert_eq!(
            recorded_window_prefix(&raw, 0, 600000, false).unwrap(),
            (2, false)
        );
        assert_eq!(
            recorded_window_prefix(&raw, 2, 601000, true).unwrap(),
            (4, false)
        );
        assert_eq!(raw.cues[2].text, "Unfinished thought");
    }
    #[test]
    fn missing_punctuation_keeps_a_tail_without_blocking_all_previous_coarse_ranges() {
        let raw = track(&[
            (0, 1000, "first fragment"),
            (1000, 2000, "unfinished tail"),
            (600000, 601000, "continuation"),
        ]);
        assert_eq!(
            recorded_window_prefix(&raw, 0, 600000, false).unwrap(),
            (1, true)
        );
        assert_eq!(
            recorded_window_prefix(&raw, 1, 601000, true).unwrap(),
            (3, true)
        );
    }
    #[test]
    fn a_cue_crossing_the_nominal_window_is_kept_whole_on_the_original_timeline() {
        let raw = track(&[(0, 601000, "One original coarse block.")]);
        assert_eq!(
            recorded_window_prefix(&raw, 0, 600000, false).unwrap(),
            (0, false)
        );
        assert_eq!(
            recorded_window_prefix(&raw, 0, 601000, true).unwrap(),
            (1, false)
        );
        assert_eq!((raw.cues[0].start_ms, raw.cues[0].end_ms), (0, 601000));
    }
}

#[cfg(test)]
mod committed_progress_tests {
    use super::*;
    struct Target {
        normal: AtomicU64,
        committed: AtomicU64,
        last: std::sync::Mutex<Option<MeasuredStageProgress>>,
    }
    impl StageProgressSink for Target {
        fn report(&self, _: MeasuredStageProgress) {
            self.normal.fetch_add(1, Ordering::AcqRel);
        }
        fn report_committed(&self, m: MeasuredStageProgress) {
            self.committed.fetch_add(1, Ordering::AcqRel);
            *self.last.lock().unwrap() = Some(m);
        }
    }
    #[test]
    fn empty_suffix_skips_only_stages_that_have_actually_run() {
        struct Observed(std::sync::Mutex<Vec<MeasuredStageProgress>>);
        impl StageProgressSink for Observed {
            fn current_batch(&self, stage: CourseBatchStage) -> Option<BatchPosition> {
                matches!(
                    stage,
                    CourseBatchStage::Cleanup | CourseBatchStage::Translation
                )
                .then_some(BatchPosition { index: 2, total: 4 })
            }
            fn report(&self, _: MeasuredStageProgress) {
                panic!("skip must be committed");
            }
            fn report_committed(&self, m: MeasuredStageProgress) {
                self.0.lock().unwrap().push(m);
            }
        }
        let target = Arc::new(Observed(std::sync::Mutex::new(vec![])));
        report_no_new_stage_work(&Some(target.clone() as Arc<dyn StageProgressSink>), 3, 4);
        let rows = target.0.lock().unwrap();
        assert_eq!(rows.len(), 2);
        for row in rows.iter() {
            assert!(matches!(
                row.stage,
                CourseBatchStage::Cleanup | CourseBatchStage::Translation
            ));
            assert_eq!(row.status, StageActivity::Skipped);
            assert_eq!(row.batch, Some(BatchPosition { index: 3, total: 4 }));
            assert_eq!((row.completed, row.total), (0, Some(0)));
            assert!(row.view().percent.is_none());
        }
    }
    #[test]
    fn complete_source_asr_has_no_text_resume_batch() {
        let target = Arc::new(Target {
            normal: AtomicU64::new(0),
            committed: AtomicU64::new(0),
            last: std::sync::Mutex::new(None),
        });
        let sink = Some(target.clone() as Arc<dyn StageProgressSink>);
        report_complete_asr(&sink, 4607000);
        let m = target.last.lock().unwrap().clone().unwrap();
        assert_eq!(m.completed, 4607000);
        assert_eq!(m.total, Some(4607000));
        assert!(m.batch.is_none());
        assert_eq!(m.status, StageActivity::Completed);
        assert_eq!(target.committed.load(Ordering::Acquire), 1);
    }
    #[test]
    fn batch_wrapper_preserves_committed_semantics_and_global_counts() {
        let target = Arc::new(Target {
            normal: AtomicU64::new(0),
            committed: AtomicU64::new(0),
            last: std::sync::Mutex::new(None),
        });
        let counters = Arc::new(Counters::default());
        counters.recognized.store(600000, Ordering::Release);
        let sink = BatchSink {
            target: target.clone(),
            counters,
            start_ms: 0,
            end_ms: 600000,
            source_ms: 1200000,
            batch: BatchPosition { index: 0, total: 2 },
        };
        sink.report_committed(MeasuredStageProgress {
            stage: CourseBatchStage::Asr,
            status: StageActivity::Running,
            basis: ProgressBasis::ReceivedInput,
            unit: ProgressUnit::Items,
            completed: 1,
            total: Some(1),
            batch: None,
        });
        assert_eq!(target.normal.load(Ordering::Acquire), 0);
        assert_eq!(target.committed.load(Ordering::Acquire), 1);
        let m = target.last.lock().unwrap().clone().unwrap();
        assert_eq!(m.completed, 600000);
        assert_eq!(m.total, Some(1200000));
        assert_eq!(m.unit, ProgressUnit::AudioMs);
    }
}

#[cfg(test)]
mod semantic_wiring_identity_tests {
    use super::*;
    use linewise_core::{
        course_batches::{CoursePreparationSpec, PreparationTranslationRecipe},
        processing_queue::{NewProcessingJob, ProcessingOperation},
        text_batch::BatchTextRecipe,
        TaskLifecycle,
    };

    fn job(recipe: BatchTextRecipe, model: Option<&str>) -> ProcessingJob {
        let config = crate::speech::WhisperConfig {
            executable: "worker.exe".into(),
            ffmpeg: "ffmpeg.exe".into(),
            ffprobe_path: None,
            model_dir: "models".into(),
            model: "model.bin".into(),
            job_root: "jobs".into(),
            runtime: Some(crate::speech::WhisperRuntime::WhisperCppCudaV1),
            offline_alignment: model.map(|model| crate::native_alignment::NativeCtcConfig {
                model_path: model.into(),
                job_root: "ctc-jobs".into(),
                decode: None,
                acoustic: None,
                evaluation: None,
            }),
        };
        let key = "019a0000-0000-7000-8000-000000009931";
        let command = crate::processing_queue::ProcessingCommand::AudioPcm {
            request: crate::speech::AudioFileRequest {
                preparation: Some(CoursePreparationSpec {
                    target_language: "zh".into(),
                    translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
                    batch_review: None,
                    text_batch_recipe: Some(recipe),
                }),
                sentence_policy: None,
                idempotency_key: key.into(),
                pcm_path: "audio.wav".into(),
                language: "en".into(),
            },
            config,
        };
        let payload = serde_json::to_vec(&serde_json::json!({
            "version":1,"command":command,
            "file_speech":{"kind":"local_whisper","identity":"asr"},
            "recorded_text_batch_recipe":linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE
        }))
        .unwrap();
        ProcessingJob {
            command: NewProcessingJob {
                request_id: key.into(),
                operation: ProcessingOperation::AudioPcm,
                payload_hash: content_hash(&payload),
                payload,
                service_identity: "frozen-text-and-speech".into(),
                file_envelope: None,
                created_at_ms: 1,
            },
            enqueue_seq: 1,
            state: TaskLifecycle::Active,
            stage: None,
            revision: 1,
            generation: 1,
            worker: None,
            cancel_requested: false,
            result: None,
            failure: None,
        }
    }

    #[test]
    fn new_course_instance_does_not_share_an_old_parent_plan_or_change_asr_identity() {
        let old = job(BatchTextRecipe::EndpointProcessedTextV8, None);
        let mut fresh = old.clone();
        let mut payload: serde_json::Value =
            serde_json::from_slice(&fresh.command.payload).unwrap();
        payload["course_instance_recipe"] = serde_json::json!("request_scoped_v1");
        fresh.command.payload = serde_json::to_vec(&payload).unwrap();
        fresh.command.payload_hash = content_hash(&fresh.command.payload);
        let previous = semantic_processing_identity(&old, "base".into()).unwrap();
        let next = semantic_processing_identity(&fresh, "base".into()).unwrap();
        assert_ne!(previous, next);
        assert_eq!(
            next,
            semantic_processing_identity(&fresh, "base".into()).unwrap()
        );
        assert_eq!(old.command.service_identity, fresh.command.service_identity);
        let selected: serde_json::Value = serde_json::from_slice(&fresh.command.payload).unwrap();
        assert_eq!(selected["file_speech"]["identity"], "asr");
    }

    #[test]
    fn native_v5_none_keeps_base_and_some_uses_shared_ctc_identity() {
        let desktop = job(BatchTextRecipe::SemanticTextFirstV5, None);
        let build = |model: Option<&str>| {
            let mut value: serde_json::Value =
                serde_json::from_slice(&desktop.command.payload).unwrap();
            let mut body = value["command"]["audio_pcm"].take();
            body["config"] =
                serde_json::json!({"model_path":"whisper.bin","job_root":"native-jobs"});
            if let Some(model) = model {
                body["config"]["offline_alignment"] =
                    serde_json::json!({"model_path":model,"job_root":"ctc-jobs"});
            }
            value["command"] = serde_json::json!({"native_audio_source":body});
            let mut job = desktop.clone();
            job.command.operation = ProcessingOperation::AudioSource;
            job.command.payload = serde_json::to_vec(&value).unwrap();
            job.command.payload_hash = content_hash(&job.command.payload);
            job
        };
        assert_eq!(
            semantic_processing_identity(&build(None), "base".into()).unwrap(),
            "base"
        );
        let selected = semantic_processing_identity(&build(Some("a.onnx")), "base".into()).unwrap();
        let provider = linewise_core::semantic_audio_identity::semantic_ctc_provider_identity(
            "a.onnx", "ctc-jobs",
        )
        .unwrap();
        assert_eq!(
            selected,
            linewise_core::semantic_audio_identity::semantic_audio_processing_identity(
                "base",
                Some(&provider)
            )
            .unwrap()
        );
        assert_ne!(
            selected,
            semantic_processing_identity(&build(Some("b.onnx")), "base".into()).unwrap()
        );
    }

    #[test]
    fn v5_optional_ctc_selection_changes_course_identity_without_changing_asr_selection() {
        let none = job(BatchTextRecipe::SemanticTextFirstV5, None);
        let first = job(BatchTextRecipe::SemanticTextFirstV5, Some("a.onnx"));
        let second = job(BatchTextRecipe::SemanticTextFirstV5, Some("b.onnx"));
        let identities = [&none, &first, &second]
            .map(|j| semantic_processing_identity(j, "base".into()).unwrap());
        assert_ne!(identities[0], identities[1]);
        assert_ne!(identities[1], identities[2]);
        assert_eq!(
            identities[1],
            semantic_processing_identity(&first, "base".into()).unwrap()
        );
        for j in [&none, &first, &second] {
            let value: serde_json::Value = serde_json::from_slice(&j.command.payload).unwrap();
            assert_eq!(value["file_speech"]["identity"], "asr");
        }
    }

    #[test]
    fn semantic_pcm_cannot_be_rebound_to_tampered_audio_or_frame_contract() {
        let root = std::env::temp_dir().join(format!(
            "linewise-v5-pcm-{}-{}",
            std::process::id(),
            unique_stamp()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("raw.wav");
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&40u32.to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&16000u32.to_le_bytes());
        bytes.extend_from_slice(&32000u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&4u32.to_le_bytes());
        bytes.extend_from_slice(&[0, 0, 0, 0]);
        std::fs::write(&path, &bytes).unwrap();
        let control = ProcessControl::default();
        let hash = file_sha256(&path, &control).unwrap();
        let mut media = MediaAssets {
            acoustic_media_identity: None,
            acoustic_boundaries: None,
            source_media_path: None,
            material_id: "private-fixture".into(),
            raw_audio_path: path.to_string_lossy().into_owned(),
            clean_audio_path: path.to_string_lossy().into_owned(),
            rendered_sha256: hash.clone(),
            contract: ProcessedAudioContract {
                source_pcm_samples: 2,
                rendered_pcm_samples: 2,
                sample_rate_hz: 16000,
                mute_spans: MuteSpans::default(),
            },
        };
        assert!(validate_semantic_pcm(&media, &hash, &control).is_ok());
        media.contract.sample_rate_hz = 8000;
        assert!(validate_semantic_pcm(&media, &hash, &control).is_err());
        media.contract.sample_rate_hz = 16000;
        media.contract.source_pcm_samples = 3;
        assert!(validate_semantic_pcm(&media, &hash, &control).is_err());
        media.contract.source_pcm_samples = 2;
        bytes[44] = 1;
        std::fs::write(&path, &bytes).unwrap();
        assert!(validate_semantic_pcm(&media, &hash, &control).is_err());
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&root).unwrap();
    }

    #[test]
    fn old_v4_plan_identity_is_not_upgraded_by_a_new_alignment_field() {
        let old = job(BatchTextRecipe::CueGroupsAndTextV4, Some("a.onnx"));
        assert_eq!(
            semantic_processing_identity(&old, "original-v4-plan".into()).unwrap(),
            "original-v4-plan"
        );
    }
}
#[cfg(test)]
mod business_delivery_schedule_tests {
    use super::*;
    #[test]
    fn ninety_minutes_has_three_business_windows_and_nine_safe_asr_deliveries() {
        let mut business =
            CourseBatchPlan::new("a".repeat(64), "new-processing".into(), 5_400_000).unwrap();
        business.target_window_ms = 1_800_000;
        let delivery = cloud_delivery_plan(&business, "old-processing".into(), true, 32_000);
        let schedule = CloudDeliverySchedule::new(&business, &delivery);
        assert_eq!(business.batch_count().unwrap(), 3);
        assert_eq!(schedule.count(), 9);
        let mut start = 0;
        for i in 0..schedule.count() {
            let end = schedule.end_ms(i).unwrap();
            assert!(end - start <= 600_000);
            assert!((end - start) * 32_000 / 1000 + 44 < 25_000_000);
            start = end;
        }
        assert_eq!(schedule.end_ms(2).unwrap(), 1_800_000);
        assert_eq!(schedule.end_ms(8).unwrap(), 5_400_000);
    }
    #[test]
    fn high_rate_subrequests_end_at_business_boundaries_without_exceeding_wire_limit() {
        let mut business =
            CourseBatchPlan::new("a".repeat(64), "new-processing".into(), 5_400_000).unwrap();
        business.target_window_ms = 1_800_000;
        let rate = 192_000;
        let delivery = cloud_delivery_plan(&business, "old-processing".into(), true, rate);
        let schedule = CloudDeliverySchedule::new(&business, &delivery);
        let mut start = 0;
        for i in 0..schedule.count() {
            let end = schedule.end_ms(i).unwrap();
            assert!(end > start);
            assert!((end - start) * rate / 1000 + 44 < 25_000_000);
            start = end;
        }
        assert_eq!(
            schedule.end_ms(schedule.per_business() - 1).unwrap(),
            1_800_000
        );
        assert_eq!(start, 5_400_000);
    }
    #[test]
    fn legacy_none_delivery_plan_is_exact_and_new_cloud_keys_use_only_asr_source() {
        let old = CourseBatchPlan::new("a".repeat(64), "existing-asr-processing".into(), 5_400_000)
            .unwrap();
        let mut business = old.clone();
        business.target_window_ms = 1_800_000;
        business.processing_identity = "new-business-and-budget-identity".into();
        let delivery =
            cloud_delivery_plan(&business, old.processing_identity.clone(), true, 32_000);
        assert_eq!(delivery, old);
        assert_eq!(delivery.id().unwrap(), old.id().unwrap());
        assert_ne!(business.course_id().unwrap(), old.course_id().unwrap());
        let schedule = CloudDeliverySchedule::new(&business, &delivery);
        for i in 0..old.batch_count().unwrap() {
            assert_eq!(schedule.end_ms(i).unwrap(), old.window(i).unwrap().end_ms);
        }
        let request = |plan: &CourseBatchPlan| LocalAsrRequest {
            operation: "transcribe_audio".into(),
            audio_path: format!("batch-inputs/{}/0-0-600000.wav", plan.id().unwrap()),
            source_hash: "b".repeat(64),
            language: "en".into(),
        };
        assert_eq!(
            serde_json::to_vec(&request(&old)).unwrap(),
            serde_json::to_vec(&request(&delivery)).unwrap()
        );
        let legacy = cloud_delivery_plan(&old, old.processing_identity.clone(), false, 32_000);
        assert_eq!(legacy, old);
        let stable = cloud_delivery_folder_id(&old.source_hash, "speech-only-identity").unwrap();
        let same = cloud_delivery_folder_id(&business.source_hash, "speech-only-identity").unwrap();
        assert_eq!(
            stable, same,
            "business/text/budget identity cannot change the ASR folder"
        );
        assert_ne!(
            stable,
            cloud_delivery_folder_id(&old.source_hash, "different-speech").unwrap()
        );
        assert_ne!(
            stable,
            cloud_delivery_folder_id(&"b".repeat(64), "speech-only-identity").unwrap()
        );
    }
}

#[cfg(test)]
#[path = "referenced_pipeline_tests.rs"]
mod referenced_pipeline_tests;

#[cfg(test)]
#[path = "course_batch_progress_tests.rs"]
mod cloud_delivery_progress_tests;

#[cfg(test)]
#[path = "cloud_empty_transcript_tests.rs"]
mod cloud_empty_transcript_tests;

#[cfg(test)]
#[path = "cloud_asr_producer_tests.rs"]
mod cloud_asr_producer_tests;
