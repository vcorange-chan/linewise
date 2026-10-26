//! Windows CTC transport: synchronous safe ORT, immutable raw, real stack exit.
//! Queue ownership, source decoding and response acceptance stay in bootstrap.
#[path = "windows_ctc_sessions.rs"]
mod sessions;
use crate::{
    asr_chunk_stage::ChunkSessionIo,
    native_audio::NativeAudioPlatform,
    native_stage::{NativeCall, NativeOutcome, NativeStagePort},
};
use linewise_core::{
    cachekey::content_hash,
    native_stage::{
        NativeAlignmentEvaluation, NativeExecutionProcesses, NativeFileRef,
        NativeProcessDeathProof, NativeStageArtifact, NativeStageKey, NativeStageOperation,
        NativeStageRecord, NativeStopProof,
    },
};
use linewise_media::{
    checksum::file_sha256,
    ctc_onnx::{CtcCancellation, OnnxCtcError},
    process::ProcessControl,
};
use linewise_windows_process::{
    capture_current_identity, verify_execution_domain_dead, DomainDeathCheck,
};
use sessions::JobModels;
pub use sessions::NativeModelMetrics;
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
};

pub struct WindowsCtcPlatform {
    port: Arc<OnnxPort>,
}
impl WindowsCtcPlatform {
    /// Runtime is supplied by the application package, never by a model request.
    pub fn packaged() -> Result<Self, String> {
        let executable = std::env::current_exe().map_err(|_| "ctc_onnx_package_unavailable")?;
        let directory = executable.parent().ok_or("ctc_onnx_package_unavailable")?;
        Ok(Self::with_runtime(directory.join("onnxruntime.dll")))
    }
    pub fn with_runtime(runtime: PathBuf) -> Self {
        Self {
            port: Arc::new(OnnxPort {
                runtime,
                slots: Mutex::new(BTreeMap::new()),
                exited: Condvar::new(),
                models: Mutex::new(JobModels::new(
                    std::env::var_os("LINEWISE_NATIVE_METRICS_PATH").map(PathBuf::from),
                )),
            }),
        }
    }
    /// Numeric diagnostics only; never model/audio contents or filesystem paths.
    pub fn alignment_model_metrics(&self) -> NativeModelMetrics {
        self.port
            .models
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .metrics()
    }
}
impl NativeAudioPlatform for WindowsCtcPlatform {
    fn release_alignment_models(&self, job: &linewise_core::processing_queue::ProcessingJob) {
        self.port
            .models
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .release_job(job);
    }
    fn supports_alignment_evaluation(&self) -> bool {
        true
    }
    fn supports_alignment_evaluation_policy(&self, evaluation: NativeAlignmentEvaluation) -> bool {
        match evaluation {
            NativeAlignmentEvaluation::CompleteWordsV1 => true,
            NativeAlignmentEvaluation::SentenceBoundariesV2 { policy } => policy.validate().is_ok(),
        }
    }
    fn supports_acoustic_boundaries(&self) -> bool {
        true
    }
    fn uses_host_source_decoder(&self) -> bool {
        true
    }
    fn decode_port(&self) -> Result<Arc<dyn NativeStagePort>, String> {
        Ok(self.port.clone())
    }
    fn chunk_io(&self) -> Result<Arc<dyn ChunkSessionIo>, String> {
        Err("native CTC platform does not transcribe".into())
    }
    fn recipe_hash(&self) -> String {
        content_hash(b"windows-ctc-no-asr-v1")
    }
    fn alignment_recipe_hash(&self) -> Result<String, String> {
        alignment_recipe_hash(&self.port.runtime, None)
    }
    fn alignment_recipe_hash_for(
        &self,
        evaluation: Option<NativeAlignmentEvaluation>,
    ) -> Result<String, String> {
        alignment_recipe_hash(&self.port.runtime, evaluation)
    }
    fn processes(&self) -> Result<NativeExecutionProcesses, String> {
        let current =
            capture_current_identity().map_err(|_| "native process identity unavailable")?;
        Ok(NativeExecutionProcesses {
            coordinator: current.clone(),
            runner: current,
        })
    }
    fn prove_old_exit(
        &self,
        key: &NativeStageKey,
        processes: &NativeExecutionProcesses,
    ) -> Option<NativeProcessDeathProof> {
        match verify_execution_domain_dead(key, processes, false) {
            DomainDeathCheck::Proven(proof) => Some(*proof),
            DomainDeathCheck::NotProven { .. } => None,
        }
    }
}
fn alignment_recipe_hash(
    runtime_path: &Path,
    evaluation: Option<NativeAlignmentEvaluation>,
) -> Result<String, String> {
    let runtime = file_sha256(runtime_path, &ProcessControl::default())
        .map_err(|_| "ctc_onnx_packaged_runtime_unavailable")?;
    if matches!(
        evaluation,
        Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { .. })
    ) {
        return Ok(content_hash(
            &serde_json::to_vec(&(
                "windows-host-decode-ort-api22-ctc-silero-sentence-boundaries-v2",
                runtime,
                linewise_media::ctc_onnx::decoder_identity(),
                linewise_media::ctc_pcm::RESAMPLER_RECIPE_ID,
                content_hash(include_bytes!("windows_ctc_platform.rs")),
                content_hash(include_bytes!("windows_ctc_sessions.rs")),
                content_hash(include_bytes!("native_alignment.rs")),
                content_hash(include_bytes!("native_sentence_boundary_report.rs")),
                content_hash(include_bytes!("../../linewise-media/src/ctc_evaluation.rs")),
                content_hash(include_bytes!(
                    "../../linewise-media/src/vad_observation.rs"
                )),
                content_hash(include_bytes!("../../linewise-media/src/ctc_onnx.rs")),
                content_hash(include_bytes!("../../linewise-media/src/ctc_pcm.rs")),
                content_hash(include_bytes!("../../linewise-media/src/vad_onnx.rs")),
                content_hash(include_bytes!(
                    "../../linewise-core/src/sentence_boundary_v2.rs"
                )),
            ))
            .map_err(|_| "ctc_onnx_recipe_invalid")?,
        ));
    }
    Ok(content_hash(
        &serde_json::to_vec(&(
            "windows-host-decode-ort-api22-ctc-v1",
            runtime,
            linewise_media::ctc_onnx::decoder_identity(),
            linewise_media::ctc_pcm::RESAMPLER_RECIPE_ID,
            content_hash(include_bytes!("windows_ctc_platform.rs")),
            content_hash(include_bytes!("windows_ctc_sessions.rs")),
            content_hash(include_bytes!("native_alignment.rs")),
            content_hash(include_bytes!("native_alignment_report.rs")),
            content_hash(include_bytes!("../../linewise-media/src/ctc_evaluation.rs")),
            content_hash(include_bytes!("speech.rs")),
            content_hash(include_bytes!("../../linewise-media/src/ctc_onnx.rs")),
            content_hash(include_bytes!("../../linewise-media/src/ctc_pcm.rs")),
            content_hash(include_bytes!("../../linewise-media/src/vad_onnx.rs")),
            content_hash(include_bytes!(
                "../../linewise-core/src/acoustic_boundary.rs"
            )),
        ))
        .map_err(|_| "ctc_onnx_recipe_invalid")?,
    ))
}
#[derive(Default)]
struct Slot {
    cancel: Arc<CtcCancellation>,
    started: bool,
    returned: bool,
}
struct OnnxPort {
    runtime: PathBuf,
    slots: Mutex<BTreeMap<String, Slot>>,
    exited: Condvar,
    models: Mutex<JobModels>,
}
fn key(key: &NativeStageKey) -> String {
    serde_json::to_string(key).expect("native key is serializable")
}
impl OnnxPort {
    fn begin(&self, permit: &NativeStageRecord) -> Option<Arc<CtcCancellation>> {
        if !permit.key.validate() || permit.request.validate().is_err() {
            return None;
        }
        let mut slots = self.slots.lock().unwrap_or_else(|p| p.into_inner());
        let slot = slots.entry(key(&permit.key)).or_default();
        if slot.started {
            return None;
        }
        slot.started = true;
        Some(slot.cancel.clone())
    }
    fn run(
        &self,
        permit: &NativeStageRecord,
        cancel: &CtcCancellation,
    ) -> Result<NativeStageArtifact, OnnxCtcError> {
        if matches!(
            permit.request.operation,
            NativeStageOperation::AcousticOnly { .. }
        ) {
            let raw = crate::native_semantic_audio::acoustic_only_raw_with_refiner(
                permit,
                cancel,
                |_audio, config, subtitle, kind, cancel| {
                    self.models
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .refine(&self.runtime, permit, config, subtitle, kind, cancel)
                },
            )?;
            let output = Path::new(&permit.output_path);
            let part = output.with_extension("part");
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&part)?;
            file.write_all(&raw)?;
            file.sync_all()?;
            drop(file);
            std::fs::hard_link(&part, output)?;
            let _ = std::fs::remove_file(part);
            return Ok(NativeStageArtifact {
                file: NativeFileRef {
                    path: permit.output_path.clone(),
                    sha256: content_hash(&raw),
                    byte_len: raw.len() as u64,
                },
            });
        }
        let NativeStageOperation::Align {
            pcm,
            acoustic,
            evaluation,
            ..
        } = &permit.request.operation
        else {
            return Err(OnnxCtcError::Invalid("ctc_onnx_invalid_stage"));
        };
        let control = ProcessControl::default();
        if cancel.is_cancelled() {
            return Err(OnnxCtcError::Cancelled);
        }
        if std::fs::metadata(&pcm.path)?.len() != pcm.byte_len
            || file_sha256(Path::new(&pcm.path), &control)
                .map_err(|_| OnnxCtcError::Invalid("ctc_onnx_audio_unreadable"))?
                != pcm.sha256
        {
            return Err(OnnxCtcError::Invalid("ctc_onnx_audio_changed"));
        }
        let mut rejection = None;
        let sentence_boundaries_v2 = matches!(
            evaluation,
            Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { .. })
        );
        // Capture the admitted recipe before inference. Publication of a
        // completed response must not depend on a later runtime-file read.
        let runtime_recipe = if sentence_boundaries_v2 {
            Some(alignment_recipe_hash(&self.runtime, *evaluation).map_err(OnnxCtcError::Runtime)?)
        } else {
            None
        };
        let mut complete_evaluation = None;
        let evaluation_failure;
        let mut raw = match self.models.lock().unwrap_or_else(|p| p.into_inner()).align(
            &self.runtime,
            permit,
            cancel,
        ) {
            Ok(attempt) => {
                rejection = attempt.strict.evidence_rejection;
                complete_evaluation = attempt.complete_evaluation;
                evaluation_failure = attempt.evaluation_failure;
                attempt.strict.raw
            }
            Err(OnnxCtcError::Cancelled) => return Err(OnnxCtcError::Cancelled),
            Err(error @ (OnnxCtcError::Io(_) | OnnxCtcError::Runtime(_)))
                if sentence_boundaries_v2 =>
            {
                return Err(error)
            }
            Err(error) => {
                evaluation_failure = Some(error.code().into());
                serde_json::to_vec(
                    &serde_json::json!({"status":"failed","subtitle":null,"reason":error.code()}),
                )?
            }
        };
        if sentence_boundaries_v2 {
            let acoustic = acoustic
                .as_ref()
                .ok_or(OnnxCtcError::Invalid("sentence_boundary_v2_vad_missing"))?;
            // The synchronous CTC run and its RunOptions have returned. Idle
            // job-owned weights may remain; strict rejection does not suppress VAD.
            let mut observation_failure = None;
            let observation =
                if let Some(complete) = &complete_evaluation {
                    match self.models.lock().unwrap_or_else(|p|p.into_inner()).observe(
                    &self.runtime, permit,
                    &linewise_media::vad_onnx::SileroConfig {
                        model_path: acoustic.model.path.clone().into(),
                        model_sha256: acoustic.model.sha256.clone(),
                        policy: acoustic.policy,
                    },
                    &complete.binding.pcm, cancel,
                ) {
                    Ok(observation) => Some(observation),
                    Err(OnnxCtcError::Cancelled) => {
                        // CTC already completed. Retain its exact original only
                        // after observe_audio returned and its run registration exited.
                        // App still sees the cancellation and cannot publish a
                        // successful course from this incomplete observation.
                        observation_failure = Some(
                            crate::native_sentence_boundary_report::ObservationFailure::Cancelled,
                        );
                        None
                    }
                    Err(OnnxCtcError::Invalid(code))
                        if crate::native_sentence_boundary_report::optional_observation_failure(
                            code,
                        ) =>
                    {
                        observation_failure = Some(
                            crate::native_sentence_boundary_report::ObservationFailure::Unavailable(
                                code.into(),
                            ),
                        );
                        None
                    }
                    Err(error) => {
                        // Identity/read failures and unclassified native faults
                        // preserve completed CTC but cannot publish a course.
                        observation_failure = Some(
                            crate::native_sentence_boundary_report::ObservationFailure::Fatal(
                                error.code().into(),
                            ),
                        );
                        None
                    }
                }
                } else {
                    None
                };
            raw = crate::native_sentence_boundary_report::encode(
                permit,
                runtime_recipe.expect("V2 recipe captured before inference"),
                raw,
                complete_evaluation,
                observation,
                evaluation_failure,
                observation_failure,
            )
            .map_err(OnnxCtcError::Runtime)?;
        } else {
            if let Some(acoustic) = acoustic {
                // Keep the historical save-before-refine ordering. The closure
                // opens/borrows VAD only if the strict response has a subtitle.
                let config = linewise_media::vad_onnx::SileroConfig {
                    model_path: acoustic.model.path.clone().into(),
                    model_sha256: acoustic.model.sha256.clone(),
                    policy: acoustic.policy,
                };
                raw = linewise_media::vad_onnx::refine_alignment_raw_with_refiner(
                    &raw,
                    &Path::new(&permit.output_path).with_extension("ctc.json"),
                    &config,
                    |subtitle| {
                        self.models
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .refine(
                                &self.runtime,
                                permit,
                                &config,
                                subtitle,
                                linewise_core::native_stage::NativeAcousticAnchorKind::SourceWords,
                                cancel,
                            )
                    },
                )?;
            }
            if *evaluation == Some(NativeAlignmentEvaluation::CompleteWordsV1) {
                raw = crate::native_alignment_report::encode(
                    permit,
                    raw,
                    complete_evaluation,
                    evaluation_failure,
                )?;
            }
        }
        // Synchronous ORT work and RunOptions have returned before publication.
        // Idle model sessions remain owned by this job and are released by its scope.
        // Complete raw is retained even when cancellation arrived after inference.
        let output = Path::new(&permit.output_path);
        let part = output.with_extension("part");
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&part)?;
        file.write_all(&raw)?;
        file.sync_all()?;
        drop(file);
        std::fs::hard_link(&part, output)?;
        let _ = std::fs::remove_file(part);
        // Optional bounded diagnostics cannot replace a completed raw response.
        // No transcript, model/audio data or filesystem path is recorded here.
        if let Some(rejection) = rejection {
            if retain_rejection(output, &rejection).is_err() {
                eprintln!("ctc_evidence_diagnostic_write_failed");
            }
        }
        Ok(NativeStageArtifact {
            file: NativeFileRef {
                path: permit.output_path.clone(),
                sha256: content_hash(&raw),
                byte_len: raw.len() as u64,
            },
        })
    }
}
fn retain_rejection(
    output: &Path,
    rejection: &linewise_media::ctc::EvidenceRejection,
) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(output.with_extension("ctc-evidence.json"))?;
    serde_json::to_writer(&mut file, rejection)?;
    file.write_all(b"\n")?;
    file.sync_all()
}
impl NativeStagePort for OnnxPort {
    fn execute(&self, permit: &NativeStageRecord) -> NativeCall {
        let Some(cancel) = self.begin(permit) else {
            return NativeCall {
                artifact: None,
                outcome: NativeOutcome::Failed,
                exit: None,
            };
        };
        // An unexpected panic leaves ownership unresolved; it never fabricates
        // an exit receipt. Normal typed errors unwind per-run resources; the
        // queue job scope separately releases idle model allocations.
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.run(permit, &cancel)));
        let Ok(result) = result else {
            return NativeCall {
                artifact: None,
                outcome: NativeOutcome::Failed,
                exit: None,
            };
        };
        let (artifact, outcome) = match result {
            Ok(artifact) => (Some(artifact), NativeOutcome::Artifact),
            Err(OnnxCtcError::Cancelled) => (None, NativeOutcome::Cancelled),
            Err(_) => (None, NativeOutcome::Failed),
        };
        self.slots
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_mut(&key(&permit.key))
            .expect("slot retained until release")
            .returned = true;
        self.exited.notify_all();
        NativeCall {
            artifact,
            outcome,
            exit: Some(NativeStopProof::after_actual_exit(permit.key.clone())),
        }
    }
    fn request_cancel(&self, key_: &NativeStageKey) {
        let cancel = self
            .slots
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(key(key_))
            .or_default()
            .cancel
            .clone();
        let _ = cancel.cancel();
    }
    fn wait_for_exit(&self, key_: &NativeStageKey) -> NativeStopProof {
        let mut slots = self.slots.lock().unwrap_or_else(|p| p.into_inner());
        while !slots.get(&key(key_)).is_some_and(|s| s.returned) {
            slots = self.exited.wait(slots).unwrap_or_else(|p| p.into_inner());
        }
        NativeStopProof::after_actual_exit(key_.clone())
    }
    fn release(&self, key_: &NativeStageKey) {
        let mut slots = self.slots.lock().unwrap_or_else(|p| p.into_inner());
        if slots.get(&key(key_)).is_some_and(|s| s.returned) {
            slots.remove(&key(key_));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use linewise_core::{
        native_stage::{NativeStageRequest, NativeStageState},
        processing_queue::WorkerLease,
    };
    fn permit(folder: &Path) -> NativeStageRecord {
        let bytes = b"missing source is intentional in the pre-cancel control";
        let source = NativeFileRef {
            path: folder.join("missing.wav").to_string_lossy().into(),
            sha256: content_hash(bytes),
            byte_len: bytes.len() as u64,
        };
        let request = NativeStageRequest::new(
            content_hash(b"control"),
            NativeStageOperation::Align {
                evaluation: None,
                acoustic: None,
                pcm: source.clone(),
                model: source,
                sentences: vec!["Hello world.".into()],
                language: "en".into(),
            },
        )
        .unwrap();
        NativeStageRecord {
            key: NativeStageKey {
                request_id: "019a0000-0000-7000-8000-000000001841".into(),
                worker: WorkerLease {
                    owner_id: "host-ctc-control".into(),
                    term: 1,
                },
                generation: 1,
                stage_id: request.stage_id.clone(),
                attempt: 1,
                request_hash: request.request_hash.clone(),
                broker_session: "control".into(),
            },
            request,
            output_path: folder.join("result.json").to_string_lossy().into(),
            state: NativeStageState::Running,
            revision: 1,
            cancel_requested: false,
            artifact: None,
            stop: None,
        }
    }
    #[test]
    fn cancellation_before_dispatch_is_not_exit_until_synchronous_call_returns() {
        let platform = WindowsCtcPlatform::with_runtime("missing-runtime.dll".into());
        let record = permit(Path::new("nonexistent-ctc-control"));
        platform.port.request_cancel(&record.key);
        assert!(
            !platform
                .port
                .slots
                .lock()
                .unwrap()
                .get(&key(&record.key))
                .unwrap()
                .returned
        );
        let result = platform.port.execute(&record);
        assert_eq!(result.outcome, NativeOutcome::Cancelled);
        assert!(result.artifact.is_none());
        assert_eq!(result.exit.unwrap().key(), &record.key);
        assert_eq!(platform.port.wait_for_exit(&record.key).key(), &record.key);
        platform.port.release(&record.key);
        assert!(platform.port.slots.lock().unwrap().is_empty());
    }
    #[test]
    fn cancellation_does_not_wait_for_the_model_session_mutex() {
        let platform = WindowsCtcPlatform::with_runtime("missing-runtime.dll".into());
        let record = permit(Path::new("nonexistent-ctc-control"));
        let held_models = platform.port.models.lock().unwrap();
        // Same-thread cancellation would deadlock if it acquired models.
        platform.port.request_cancel(&record.key);
        assert!(platform.port.slots.lock().unwrap()[&key(&record.key)]
            .cancel
            .is_cancelled());
        drop(held_models);
    }
    #[test]
    fn inspection_of_invalid_model_does_not_load_the_packaged_runtime() {
        let file =
            std::env::temp_dir().join(format!("native-ctc-inspect-{}.onnx", std::process::id()));
        std::fs::write(&file, b"invalid ONNX container").unwrap();
        let reply = crate::native_alignment::inspection_command(
            &serde_json::json!({"inspect_alignment_model":{"path":file}}),
        );
        assert!(reply.unwrap_err().starts_with("ctc_onnx_"));
        assert!(crate::native_alignment::inspection_command(
            &serde_json::json!({"queue_snapshot":{}})
        )
        .unwrap()
        .is_none());
        std::fs::remove_file(file).unwrap();
    }
}
