//! One caller-owned Windows job/model set. No dispatch, queue or global cache.
use linewise_core::{
    native_stage::{
        NativeAcousticAnchorKind, NativeAlignmentEvaluation, NativeStageKey, NativeStageOperation,
        NativeStageRecord,
    },
    processing_queue::{ProcessingJob, WorkerLease},
};
use linewise_media::{
    checksum::file_sha256,
    ctc_evaluation::EvaluationPcmBinding,
    ctc_onnx::{
        CtcCancellation, EvaluatedAlignmentAttempt, OnnxCtcConfig, OnnxCtcError, OnnxCtcRuntime,
    },
    process::ProcessControl,
    vad_observation::SileroObservation,
    vad_onnx::{SileroConfig, SileroRuntime},
};
use serde::Serialize;
use std::{
    io::Write,
    path::{Path, PathBuf},
    time::Instant,
};
type Result<T> = std::result::Result<T, OnnxCtcError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Owner {
    request_id: String,
    generation: u64,
    worker: WorkerLease,
}
impl Owner {
    pub(super) fn from_key(key: &NativeStageKey) -> Self {
        Self {
            request_id: key.request_id.clone(),
            generation: key.generation,
            worker: key.worker.clone(),
        }
    }
    pub(super) fn from_job(job: &ProcessingJob) -> Option<Self> {
        Some(Self {
            request_id: job.command.request_id.clone(),
            generation: job.generation,
            worker: job.worker.clone()?,
        })
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct ModelKey {
    runtime: PathBuf,
    runtime_sha256: String,
    model: PathBuf,
    model_sha256: String,
    settings: String,
}
impl ModelKey {
    fn new(
        runtime: &Path,
        model: &Path,
        model_sha256: &str,
        settings: String,
        cancel: &CtcCancellation,
    ) -> Result<Self> {
        check(cancel)?;
        let runtime = runtime.canonicalize()?;
        let runtime_sha256 = file_sha256(&runtime, &ProcessControl::default())
            .map_err(|error| OnnxCtcError::Runtime(error.to_string()))?;
        check(cancel)?;
        Ok(Self {
            runtime,
            runtime_sha256,
            model: model.canonicalize()?,
            model_sha256: model_sha256.into(),
            settings,
        })
    }
}
#[derive(Debug, Clone, Default, Serialize)]
pub struct NativeModelMetrics {
    pub model_load_count: u64,
    pub model_load_ms: u64,
    pub ctc_model_load_count: u64,
    pub silero_model_load_count: u64,
    pub ctc_runs: u64,
    pub inference_decode_ms: u64,
    pub vad_runs: u64,
    pub vad_ms: u64,
    pub cache_hit: u64,
    pub observation_cache_hit: u64,
    pub job_releases: u64,
    pub ctc_resident: bool,
    pub silero_resident: bool,
}
struct Slot<T> {
    key: Option<ModelKey>,
    value: Option<T>,
}
impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self {
            key: None,
            value: None,
        }
    }
}
impl<T> Slot<T> {
    fn matches(&self, key: &ModelKey) -> bool {
        self.key.as_ref() == Some(key) && self.value.is_some()
    }
    fn ensure(&mut self, key: ModelKey, load: impl FnOnce() -> Result<T>) -> Result<()> {
        if self.matches(&key) {
            return Ok(());
        }
        *self = Self::default();
        let value = load()?;
        self.key = Some(key);
        self.value = Some(value);
        Ok(())
    }
}
#[derive(Clone, PartialEq, Eq)]
struct ObservationKey {
    model: ModelKey,
    pcm: EvaluationPcmBinding,
    resampler: &'static str,
}
/// Generic parameters exist only so the same bounded ownership rules can be
/// exercised with drop-tracked mock sessions, without ORT/model loading.
pub(super) struct JobModels<C = OnnxCtcRuntime, V = SileroRuntime> {
    owner: Option<Owner>,
    ctc: Slot<C>,
    vad: Slot<V>,
    observation: Option<(ObservationKey, SileroObservation)>,
    metrics: NativeModelMetrics,
    metrics_path: Option<PathBuf>,
}
impl<C, V> JobModels<C, V> {
    pub(super) fn new(metrics_path: Option<PathBuf>) -> Self {
        Self {
            owner: None,
            ctc: Slot::default(),
            vad: Slot::default(),
            observation: None,
            metrics: NativeModelMetrics::default(),
            metrics_path,
        }
    }
    fn clear_loaded(&mut self) {
        self.ctc = Slot::default();
        self.vad = Slot::default();
        self.observation = None;
    }
    fn bind(&mut self, owner: Owner) {
        if self.owner.as_ref() == Some(&owner) {
            return;
        }
        if let Some(old) = self.owner.clone() {
            self.release_owner(&old);
        }
        self.metrics = NativeModelMetrics::default();
        self.owner = Some(owner);
        self.emit("job_models_begin", 0, false);
    }
    pub(super) fn release_job(&mut self, job: &ProcessingJob) {
        if let Some(owner) = Owner::from_job(job) {
            self.release_owner(&owner);
        }
    }
    fn release_owner(&mut self, owner: &Owner) {
        if self.owner.as_ref() != Some(owner) {
            return;
        }
        self.clear_loaded();
        self.metrics.job_releases += 1;
        self.emit("job_models_released", 0, false);
        self.owner = None;
    }
    pub(super) fn metrics(&self) -> NativeModelMetrics {
        let mut value = self.metrics.clone();
        value.ctc_resident = self.ctc.value.is_some();
        value.silero_resident = self.vad.value.is_some();
        value
    }
    fn emit(&self, event: &str, elapsed_ms: u64, cache_hit: bool) {
        let Some(path) = &self.metrics_path else {
            return;
        };
        let value = if event == "job_models_released" {
            serde_json::json!({"event":event,"request_id":self.owner.as_ref().map(|o|o.request_id.as_str()),"generation":self.owner.as_ref().map(|o|o.generation),"metrics":self.metrics()})
        } else {
            serde_json::json!({"event":event,"request_id":self.owner.as_ref().map(|o|o.request_id.as_str()),"generation":self.owner.as_ref().map(|o|o.generation),"elapsed_ms":elapsed_ms,"cache_hit":cache_hit})
        };
        // Developer-only metrics never replace an accepted native result.
        let _ = (|| -> std::io::Result<()> {
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)?;
            serde_json::to_writer(&mut f, &value)?;
            f.write_all(b"\n")
        })()
        .ok();
    }
    fn ctc_session(
        &mut self,
        owner: Owner,
        key: ModelKey,
        cancel: &CtcCancellation,
        load: impl FnOnce() -> Result<C>,
    ) -> Result<&mut C> {
        check(cancel)?;
        self.bind(owner);
        if self.ctc.key.as_ref().is_some_and(|old| old != &key) {
            self.clear_loaded();
        }
        let hit = self.ctc.matches(&key);
        let started = Instant::now();
        if !hit {
            self.metrics.model_load_count += 1;
            self.metrics.ctc_model_load_count += 1;
        }
        let result = self.ctc.ensure(key, load);
        let ms = millis(started);
        if hit {
            self.metrics.cache_hit += 1;
        } else {
            self.metrics.model_load_ms += ms;
        }
        self.emit("ctc_model", ms, hit);
        result?;
        Ok(self.ctc.value.as_mut().expect("loaded CTC"))
    }
    fn vad_session(
        &mut self,
        owner: Owner,
        key: ModelKey,
        cancel: &CtcCancellation,
        load: impl FnOnce() -> Result<V>,
    ) -> Result<&mut V> {
        check(cancel)?;
        self.bind(owner);
        if self.vad.key.as_ref().is_some_and(|old| old != &key) {
            self.clear_loaded();
        }
        let hit = self.vad.matches(&key);
        let started = Instant::now();
        if !hit {
            self.metrics.model_load_count += 1;
            self.metrics.silero_model_load_count += 1;
        }
        let result = self.vad.ensure(key, load);
        let ms = millis(started);
        if hit {
            self.metrics.cache_hit += 1;
        } else {
            self.metrics.model_load_ms += ms;
        }
        self.emit("silero_model", ms, hit);
        result?;
        Ok(self.vad.value.as_mut().expect("loaded Silero"))
    }
}
fn check(cancel: &CtcCancellation) -> Result<()> {
    if cancel.is_cancelled() {
        Err(OnnxCtcError::Cancelled)
    } else {
        Ok(())
    }
}
fn millis(start: Instant) -> u64 {
    start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}
fn pcm(permit: &NativeStageRecord) -> Result<&linewise_core::native_stage::NativeFileRef> {
    match &permit.request.operation {
        NativeStageOperation::Align { pcm, .. }
        | NativeStageOperation::AcousticOnly { pcm, .. } => Ok(pcm),
        _ => Err(OnnxCtcError::Invalid("ctc_onnx_invalid_stage")),
    }
}
impl JobModels {
    pub(super) fn align(
        &mut self,
        runtime: &Path,
        permit: &NativeStageRecord,
        cancel: &CtcCancellation,
    ) -> Result<EvaluatedAlignmentAttempt> {
        let NativeStageOperation::Align {
            pcm,
            model,
            evaluation,
            sentences,
            language,
            ..
        } = &permit.request.operation
        else {
            return Err(OnnxCtcError::Invalid("ctc_onnx_invalid_stage"));
        };
        let key = ModelKey::new(
            runtime,
            Path::new(&model.path),
            &model.sha256,
            // Evaluation is per invocation; only actual Session configuration
            // and the decoder recipe belong to the resident model key.
            serde_json::to_string(&(1, linewise_media::ctc_onnx::DECODER_RECIPE_VERSION))?,
            cancel,
        )?;
        let config = OnnxCtcConfig {
            runtime_library: key.runtime.clone(),
            model_path: key.model.clone(),
            expected_model_sha256: key.model_sha256.clone(),
            intra_threads: 1,
        };
        let expected_runtime = key.runtime_sha256.clone();
        let session = self.ctc_session(Owner::from_key(&permit.key), key, cancel, || {
            let session = OnnxCtcRuntime::open(&config, cancel)?;
            if session.runtime_sha256() != expected_runtime {
                return Err(OnnxCtcError::Invalid("ctc_cached_runtime_identity_changed"));
            }
            Ok(session)
        })?;
        // Model loading is recorded separately from inference/decoding.
        let infer_started = Instant::now();
        let result = match evaluation {
            Some(
                NativeAlignmentEvaluation::CompleteWordsV1
                | NativeAlignmentEvaluation::SentenceBoundariesV2 { .. },
            ) => session.align_segments_raw_evaluated_reusing(
                Path::new(&pcm.path),
                sentences,
                language,
                cancel,
            ),
            None => session
                .align_segments_raw_detailed_reusing(
                    Path::new(&pcm.path),
                    sentences,
                    language,
                    cancel,
                )
                .map(|strict| EvaluatedAlignmentAttempt {
                    strict,
                    complete_evaluation: None,
                    evaluation_failure: None,
                }),
        };
        let ms = millis(infer_started);
        self.metrics.ctc_runs += 1;
        self.metrics.inference_decode_ms += ms;
        self.emit("ctc_run", ms, false);
        result
    }
    fn with_vad<T>(
        &mut self,
        runtime: &Path,
        permit: &NativeStageRecord,
        config: &SileroConfig,
        cancel: &CtcCancellation,
        run: impl FnOnce(&mut SileroRuntime) -> Result<T>,
    ) -> Result<T> {
        let key = ModelKey::new(
            runtime,
            &config.model_path,
            &config.model_sha256,
            serde_json::to_string(&config.policy)?,
            cancel,
        )?;
        let expected_runtime = key.runtime_sha256.clone();
        let session = self.vad_session(Owner::from_key(&permit.key), key, cancel, || {
            let session = SileroRuntime::open(runtime, config, cancel)?;
            if session.runtime_sha256() != expected_runtime {
                return Err(OnnxCtcError::Invalid(
                    "silero_cached_runtime_identity_changed",
                ));
            }
            Ok(session)
        })?;
        let started = Instant::now();
        let result = run(session);
        let ms = millis(started);
        self.metrics.vad_runs += 1;
        self.metrics.vad_ms += ms;
        self.emit("silero_run", ms, false);
        result
    }
    pub(super) fn observe(
        &mut self,
        runtime: &Path,
        permit: &NativeStageRecord,
        config: &SileroConfig,
        expected: &EvaluationPcmBinding,
        cancel: &CtcCancellation,
    ) -> Result<SileroObservation> {
        check(cancel)?;
        self.bind(Owner::from_key(&permit.key));
        let model = ModelKey::new(
            runtime,
            &config.model_path,
            &config.model_sha256,
            serde_json::to_string(&config.policy)?,
            cancel,
        )?;
        let key = ObservationKey {
            model,
            pcm: expected.clone(),
            resampler: linewise_media::ctc_pcm::RESAMPLER_RECIPE_ID,
        };
        let file = pcm(permit)?;
        if let Some((old, observation)) = &self.observation {
            if old == &key {
                // Matching filenames are insufficient: revalidate the complete PCM.
                let path = Path::new(&file.path);
                let info = linewise_media::wav::inspect(path)
                    .map_err(|e| OnnxCtcError::Runtime(e.to_string()))?;
                if std::fs::metadata(path)?.len() != expected.bytes
                    || info.sample_rate_hz != expected.sample_rate_hz
                    || info.channels != expected.channels
                    || info.frames != expected.frames
                    || file_sha256(path, &ProcessControl::default())
                        .map_err(|e| OnnxCtcError::Runtime(e.to_string()))?
                        != expected.sha256
                {
                    return Err(OnnxCtcError::Invalid("silero_observation_pcm_mismatch"));
                }
                check(cancel)?;
                observation.validate().map_err(OnnxCtcError::Invalid)?;
                let result = observation.clone();
                self.metrics.observation_cache_hit += 1;
                self.emit("silero_observation", 0, true);
                return Ok(result);
            }
        }
        let observation = self.with_vad(runtime, permit, config, cancel, |session| {
            session.observe_audio(Path::new(&file.path), expected, cancel)
        })?;
        self.observation = Some((key, observation.clone()));
        Ok(observation)
    }
    pub(super) fn refine(
        &mut self,
        runtime: &Path,
        permit: &NativeStageRecord,
        config: &SileroConfig,
        subtitle: &linewise_core::Subtitle,
        kind: NativeAcousticAnchorKind,
        cancel: &CtcCancellation,
    ) -> Result<linewise_core::acoustic_boundary::AcousticBoundaries> {
        let file = pcm(permit)?;
        self.with_vad(runtime, permit, config, cancel, |session| match kind {
            NativeAcousticAnchorKind::SourceWords => {
                session.refine_audio(Path::new(&file.path), subtitle, cancel)
            }
            NativeAcousticAnchorKind::SourceEnvelopes => {
                session.refine_source_envelopes_audio(Path::new(&file.path), subtitle, cancel)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    fn owner(n: u64) -> Owner {
        Owner {
            request_id: format!("job-{n}"),
            generation: n,
            worker: WorkerLease {
                owner_id: "worker".into(),
                term: n,
            },
        }
    }
    fn key(n: u64) -> ModelKey {
        ModelKey {
            runtime: "runtime.dll".into(),
            runtime_sha256: "a".repeat(64),
            model: format!("model-{n}.onnx").into(),
            model_sha256: format!("{n:064x}"),
            settings: "policy1".into(),
        }
    }
    struct Mock(Arc<AtomicUsize>);
    impl Drop for Mock {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    #[test]
    fn one_job_loads_each_model_once_and_job_or_model_changes_drop_old_sessions() {
        let drops = Arc::new(AtomicUsize::new(0));
        let mut models: JobModels<Mock, Mock> = JobModels::new(None);
        let cancel = CtcCancellation::new();
        for _ in 0..3 {
            models
                .ctc_session(owner(1), key(1), &cancel, || Ok(Mock(drops.clone())))
                .unwrap();
        }
        for _ in 0..3 {
            models
                .vad_session(owner(1), key(2), &cancel, || Ok(Mock(drops.clone())))
                .unwrap();
        }
        assert_eq!(models.metrics().model_load_count, 2);
        assert_eq!(models.metrics().cache_hit, 4);
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        models
            .ctc_session(owner(2), key(1), &cancel, || Ok(Mock(drops.clone())))
            .unwrap();
        assert_eq!(drops.load(Ordering::SeqCst), 2);
        assert_eq!(models.metrics().model_load_count, 1);
        models.release_owner(&owner(1));
        assert!(models.metrics().ctc_resident);
        models
            .ctc_session(owner(2), key(3), &cancel, || Ok(Mock(drops.clone())))
            .unwrap();
        assert_eq!(drops.load(Ordering::SeqCst), 3);
        assert_eq!(models.metrics().ctc_model_load_count, 2);
        models.release_owner(&owner(2));
        assert_eq!(drops.load(Ordering::SeqCst), 4);
        assert!(!models.metrics().ctc_resident);
        assert!(!models.metrics().silero_resident);
        assert_eq!(models.metrics().job_releases, 1);
    }
    #[test]
    fn cancelled_stage_does_not_poison_next_token_or_leave_failed_load_cached() {
        let mut models: JobModels<usize, usize> = JobModels::new(None);
        let cancel = CtcCancellation::new();
        cancel.cancel().unwrap();
        assert!(matches!(
            models.ctc_session(owner(1), key(1), &cancel, || panic!("cancelled load")),
            Err(OnnxCtcError::Cancelled)
        ));
        let fresh = CtcCancellation::new();
        assert!(models
            .ctc_session(owner(1), key(1), &fresh, || Err(OnnxCtcError::Invalid(
                "controlled_load_failure"
            )))
            .is_err());
        assert!(!models.metrics().ctc_resident);
        assert_eq!(
            *models
                .ctc_session(owner(1), key(1), &fresh, || Ok(42))
                .unwrap(),
            42
        );
        assert_eq!(
            *models
                .ctc_session(owner(1), key(1), &CtcCancellation::new(), || panic!(
                    "cached model"
                ))
                .unwrap(),
            42
        );
        assert_eq!(models.metrics().ctc_model_load_count, 2);
    }
    #[test]
    fn metrics_write_failure_is_optional_and_model_keys_include_runtime_and_policy() {
        let impossible = std::env::temp_dir();
        let mut models: JobModels<usize, usize> = JobModels::new(Some(impossible));
        let fresh = CtcCancellation::new();
        models
            .ctc_session(owner(1), key(1), &fresh, || Ok(1))
            .unwrap();
        let mut changed = key(1);
        changed.settings = "policy2".into();
        models
            .ctc_session(owner(1), changed.clone(), &fresh, || Ok(2))
            .unwrap();
        changed.runtime_sha256 = "b".repeat(64);
        assert_eq!(
            *models
                .ctc_session(owner(1), changed, &fresh, || Ok(3))
                .unwrap(),
            3
        );
        assert_eq!(models.metrics().ctc_model_load_count, 3);
    }
}
