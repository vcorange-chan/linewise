#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
//! Declared alignment evidence over actual queue/SQLite/media IO. No ORT/JNI.
use async_trait::async_trait;
use linewise_bootstrap::{
    alignment::TextFileRequest,
    asr_chunk_stage::ChunkSessionIo,
    native_alignment::NativeCtcConfig,
    native_audio::NativeAudioPlatform,
    native_stage::{NativeCall, NativeOutcome, NativeStagePort},
    processing_queue::ProcessingCommand,
    processing_runtime::ProcessingRuntime,
};
use linewise_core::{
    cachekey::content_hash,
    native_stage::{
        NativeAlignmentEvaluation, NativeExecutionProcesses, NativeFileRef,
        NativeProcessDeathProof, NativeProcessPlatform, NativeStageArtifact, NativeStageKey,
        NativeStageOperation, NativeStageRecord, NativeStopProof, ProcessIncarnation,
    },
    TaskLifecycle,
};
use linewise_media::process::ProcessControl;
use linewise_providers::{transport::RawProvider, ProviderError};
use std::{
    io::Write,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
};
struct Segments(Arc<AtomicUsize>);
const OFFLINE_TEXT_SOURCE: &str = "Dr. Smith explains 3.5 with several carefully chosen classroom examples so that every student can follow the complete argument and preserve the original sentence as one coherent thought without splitting it for an arbitrary display limit. Next comes practice. unfinished tail";
struct OfflineTextNoCloud(&'static str);
#[async_trait]
impl RawProvider for OfflineTextNoCloud {
    fn identity(&self) -> &str {
        self.0
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        panic!("explicit offline TXT must not dispatch a text/cloud provider")
    }
}
#[async_trait]
impl RawProvider for Segments {
    fn identity(&self) -> &str {
        "native-ctc-declared-segments-v1"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(br#"{"sentences":["Hello world."]}"#.to_vec())
    }
}
struct Native {
    decode: AtomicUsize,
    align: AtomicUsize,
    unavailable: AtomicBool,
    decode_failure: AtomicBool,
    block_media: AtomicBool,
    media_path: PathBuf,
}
impl NativeStagePort for Native {
    fn execute(&self, record: &NativeStageRecord) -> NativeCall {
        assert!(!self.unavailable.load(Ordering::SeqCst));
        if matches!(
            record.request.operation,
            NativeStageOperation::Decode { .. }
        ) && self.decode_failure.load(Ordering::SeqCst)
        {
            self.decode.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(|| ()).join().unwrap();
            return NativeCall {
                artifact: None,
                outcome: NativeOutcome::Failed,
                exit: Some(NativeStopProof::after_actual_exit(record.key.clone())),
            };
        }
        // The controlled runnable really finishes and joins before exit proof.
        let record = record.clone();
        let output = record.output_path.clone();
        let bytes = match &record.request.operation {
            NativeStageOperation::Decode { source } => {
                self.decode.fetch_add(1, Ordering::SeqCst);
                std::fs::read(&source.path).unwrap()
            }
            NativeStageOperation::Align {
                sentences,
                acoustic,
                evaluation,
                ..
            } => {
                self.align.fetch_add(1, Ordering::SeqCst);
                assert!(
                    sentences == &["Hello world."]
                        || sentences == &["Um we can hear this."]
                        || sentences == &["Hello soft world."]
                        || sentences.concat() == OFFLINE_TEXT_SOURCE
                );
                if self.block_media.swap(false, Ordering::SeqCst) {
                    std::fs::write(&self.media_path, b"controlled directory collision").unwrap();
                }
                let mut response: serde_json::Value = serde_json::from_slice(br#"{"status":"aligned","subtitle":{"lang":"en","cues":[{"id":0,"start_ms":0,"end_ms":1000,"end_estimated":false,"text":"Hello world.","words":[{"start_ms":0,"end_ms":500,"text":"Hello","confidence":1.0},{"start_ms":500,"end_ms":1000,"text":"world.","confidence":1.0}]}]},"reason":null}"#).unwrap();
                if sentences.concat() == OFFLINE_TEXT_SOURCE {
                    response = controlled_offline_text_response(sentences);
                }
                if sentences == &["Um we can hear this."] {
                    response["subtitle"]["cues"][0]["text"] = "Um we can hear this.".into();
                    response["subtitle"]["cues"][0]["words"] = serde_json::json!([
                        {"start_ms":0,"end_ms":400,"text":"Um","confidence":1.0},
                        {"start_ms":450,"end_ms":550,"text":"we","confidence":1.0},
                        {"start_ms":600,"end_ms":700,"text":"can","confidence":1.0},
                        {"start_ms":750,"end_ms":850,"text":"hear","confidence":1.0},
                        {"start_ms":900,"end_ms":1000,"text":"this.","confidence":1.0}
                    ]);
                }
                if let Some(acoustic) = acoustic {
                    let evidence_end = if sentences == &["Um we can hear this."] {
                        990
                    } else {
                        900
                    };
                    response["subtitle"]["cues"][0]["start_ms"] = 100.into();
                    response["subtitle"]["cues"][0]["end_ms"] = evidence_end.into();
                    response["subtitle"]["cues"][0]["words"][0]["start_ms"] = 100.into();
                    let last = response["subtitle"]["cues"][0]["words"]
                        .as_array()
                        .unwrap()
                        .len()
                        - 1;
                    response["subtitle"]["cues"][0]["words"][last]["end_ms"] = evidence_end.into();
                    // Declared acoustic output tests transport/persistence only.
                    // No fake ONNX inference is presented as a real model run.
                    response["acoustic_boundaries"] = serde_json::json!({
                        "recipe":"controlled-vad-contract-v1", "model_sha256":acoustic.model.sha256,
                        "policy":acoustic.policy,
                        "sentences":[{"evidence":{"start_ms":100,"end_ms":evidence_end},"playback":{"start_ms":0,"end_ms":1000},"issues":[]}]
                    });
                }
                if *evaluation == Some(NativeAlignmentEvaluation::CompleteWordsV1) {
                    controlled_complete_evaluation(&record)
                } else if matches!(
                    evaluation,
                    Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { .. })
                ) {
                    controlled_sentence_boundary_v2(&record)
                } else {
                    serde_json::to_vec(&response).unwrap()
                }
            }
            _ => panic!("not an ASR fixture"),
        };
        let bytes = std::thread::spawn(move || {
            let mut f = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(output)
                .unwrap();
            f.write_all(&bytes).unwrap();
            f.sync_all().unwrap();
            bytes
        })
        .join()
        .unwrap();
        NativeCall {
            artifact: Some(NativeStageArtifact {
                file: NativeFileRef {
                    path: record.output_path,
                    sha256: content_hash(&bytes),
                    byte_len: bytes.len() as u64,
                },
            }),
            outcome: NativeOutcome::Artifact,
            exit: Some(NativeStopProof::after_actual_exit(record.key)),
        }
    }
    fn request_cancel(&self, _: &NativeStageKey) {}
    fn wait_for_exit(&self, _: &NativeStageKey) -> NativeStopProof {
        panic!("fixture call always joins")
    }
    fn release(&self, _: &NativeStageKey) {}
}
fn controlled_offline_text_response(sentences: &[String]) -> serde_json::Value {
    let expected: Vec<_> =
        linewise_core::offline_sentences::english_sentence_spans(OFFLINE_TEXT_SOURCE)
            .into_iter()
            .map(|span| &OFFLINE_TEXT_SOURCE[span.start..span.end])
            .collect();
    assert_eq!(sentences, expected.as_slice());
    let cue_span = 1000 / sentences.len() as u64;
    let cues: Vec<_> = sentences
        .iter()
        .enumerate()
        .map(|(index, text)| {
            let tokens: Vec<_> = text.split_whitespace().collect();
            let start = index as u64 * cue_span;
            let word_span = cue_span / (tokens.len() as u64 + 1);
            assert!(word_span > 1);
            let words: Vec<_> = tokens
                .iter()
                .enumerate()
                .map(|(word, token)| {
                    serde_json::json!({
                        "text":token,"start_ms":start+word as u64*word_span,
                        "end_ms":start+(word as u64+1)*word_span-1,"confidence":1.0
                    })
                })
                .collect();
            serde_json::json!({"id":index,"start_ms":start,"end_ms":start+cue_span-1,
            "end_estimated":false,"text":text,"words":words})
        })
        .collect();
    serde_json::json!({"status":"aligned","reason":null,"subtitle":{"lang":"en","cues":cues}})
}

/// Controlled full evidence, not actual ORT output or permission to adopt it.
fn controlled_complete_evaluation(record: &NativeStageRecord) -> Vec<u8> {
    use linewise_media::ctc_evaluation::CompleteAlignmentEvaluation;
    let NativeStageOperation::Align {
        pcm,
        model,
        sentences,
        ..
    } = &record.request.operation
    else {
        unreachable!()
    };
    let vocabulary = linewise_media::ctc::Vocabulary::english(&[
        "-", "|", "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P",
        "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z", "'",
    ])
    .unwrap();
    let plan = linewise_media::ctc::TextPlan::english(sentences, &vocabulary).unwrap();
    assert!(matches!(plan.words().len(), 2 | 3));
    let ranges = if plan.words().len() == 2 {
        vec![(0u64, 20u64, 0.9), (21, 48, 0.25)]
    } else {
        vec![(0u64, 12u64, 0.9), (13, 24, 0.25), (25, 48, 0.9)]
    };
    let words: Vec<_> = plan
        .words()
        .iter()
        .zip(&ranges)
        .enumerate()
        .map(|(index, (word, (start, end, confidence)))| {
            serde_json::json!({"word_index":index,"sentence_index":word.sentence_index,
            "original":word.original,"normalized":word.normalized,
            "start_frame":start,"end_frame":end,"start_ms":2+start*20,"end_ms":2+end*20,
            "confidence":confidence})
        })
        .collect();
    let rejections: Vec<_> = ranges
        .iter()
        .enumerate()
        .filter(|(_, (_, _, c))| *c < 0.5)
        .map(|(index, (start, end, confidence))| {
            serde_json::json!({"stage":"align_section","predicate":"below_minimum_confidence",
            "word_index":index,"sentence_index":0,"section_frame_start":0,"section_frame_end":49,
            "start_frame":start,"end_frame":end,"start_ms":2+start*20,"end_ms":2+end*20,
            "confidence":confidence,"minimum_confidence":linewise_media::ctc::MIN_WORD_CONFIDENCE})
        })
        .collect();
    let report: CompleteAlignmentEvaluation = serde_json::from_value(serde_json::json!({
        "schema_version":1,"recipe":"linewise-ctc-onnx-complete-evidence-v1","historical_min_word_confidence":0.5,
        "binding":{
            "language":"en","pcm":{"sha256":pcm.sha256,"bytes":pcm.byte_len,"sample_rate_hz":16000,
                "channels":1,"frames":16000,"output_samples_16k":16000,"emission_frames":49},
            "sentences":sentences,"sentences_sha256":content_hash(&serde_json::to_vec(sentences).unwrap()),
            "model_sha256":model.sha256,
            "model_recipe_sha256":content_hash(b"declared ORT+CTC+resampler recipe"),
            "runtime_sha256":content_hash(b"controlled runtime identity, not ORT"),
            "alignment_identity":content_hash(b"controlled complete alignment identity"),
            "decoder_identity":format!("linewise-ctc-viterbi-f64-stay-advance-skip-v1:{}",content_hash(b"controlled decoder identity")),
            "resampler_recipe":linewise_media::ctc_pcm::RESAMPLER_RECIPE_ID
        },
        "sections":[{"word_start":0,"word_end":plan.words().len(),"frame_start":0,"frame_end":49,"path_log_probability":-20.0}],
        "words":words,"rejections":rejections
    })).unwrap();
    report.validate().unwrap();
    serde_json::to_vec(&serde_json::json!({
        "format":"linewise-native-alignment-evaluation-v1",
        "key":record.key,"request":record.request,
        "strict_response":{"status":"failed","subtitle":null,"reason":"ctc_evidence_below_threshold"},
        "complete_evaluation":report,"evaluation_failure":null
    })).unwrap()
}

const CONTROLLED_V2_RUNTIME_RECIPE: &[u8] = b"controlled V2 CTC+Silero+sentence recipe, not ORT";

/// Declared complete CTC and sample-lattice observation, never model evidence.
fn controlled_sentence_boundary_v2(record: &NativeStageRecord) -> Vec<u8> {
    use linewise_media::{
        ctc_evaluation::CompleteAlignmentEvaluation,
        vad_observation::{SileroObservation, VadSampleFrame, OBSERVATION_RECIPE, VAD_RECIPE},
    };
    let NativeStageOperation::Align {
        acoustic: Some(acoustic),
        evaluation: Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { policy }),
        ..
    } = &record.request.operation
    else {
        unreachable!()
    };
    let v1: serde_json::Value =
        serde_json::from_slice(&controlled_complete_evaluation(record)).unwrap();
    let complete: CompleteAlignmentEvaluation =
        serde_json::from_value(v1["complete_evaluation"].clone()).unwrap();
    let observation = SileroObservation {
        schema_version: 1,
        recipe: OBSERVATION_RECIPE.into(),
        inference_recipe: VAD_RECIPE.into(),
        model_sha256: acoustic.model.sha256.clone(),
        runtime_sha256: complete.binding.runtime_sha256.clone(),
        resampler_recipe: complete.binding.resampler_recipe.clone(),
        pcm: complete.binding.pcm.clone(),
        frames: (0..16_000u64)
            .step_by(512)
            .map(|start| VadSampleFrame {
                start_sample: start,
                end_sample: (start + 512).min(16_000),
                speech_probability: 1.0,
            })
            .collect(),
    };
    let plan = complete
        .sentence_boundaries_v2(&observation, &[], *policy)
        .unwrap();
    let ctc = serde_json::to_vec(&complete).unwrap();
    #[derive(serde::Serialize)]
    struct Report<'a> {
        recipe: &'static str,
        policy: &'a linewise_core::sentence_boundary_v2::SentenceBoundaryPolicyV2,
        complete_ctc_sha256: String,
        complete_ctc: Box<serde_json::value::RawValue>,
        observation: SileroObservation,
        plan: linewise_core::sentence_boundary_v2::SentenceBoundaryPlanV2,
        failure: Option<String>,
    }
    let report = Report {
        recipe: "linewise-native-complete-ctc-silero-sentence-report-v2",
        policy,
        complete_ctc_sha256: content_hash(&ctc),
        complete_ctc: serde_json::value::RawValue::from_string(String::from_utf8(ctc).unwrap())
            .unwrap(),
        observation,
        plan,
        failure: None,
    };
    let report = serde_json::to_vec(&report).unwrap();
    #[derive(serde::Serialize)]
    struct Envelope<'a> {
        format: &'static str,
        key: &'a NativeStageKey,
        request: &'a linewise_core::native_stage::NativeStageRequest,
        runtime_recipe_sha256: String,
        strict_response: &'a serde_json::Value,
        report_sha256: String,
        report: Box<serde_json::value::RawValue>,
    }
    serde_json::to_vec(&Envelope {
        format: "linewise-native-sentence-boundary-artifact-v2",
        key: &record.key,
        request: &record.request,
        runtime_recipe_sha256: content_hash(CONTROLLED_V2_RUNTIME_RECIPE),
        strict_response: &v1["strict_response"],
        report_sha256: content_hash(&report),
        report: serde_json::value::RawValue::from_string(String::from_utf8(report).unwrap())
            .unwrap(),
    })
    .unwrap()
}

struct Platform(Arc<Native>);
impl NativeAudioPlatform for Platform {
    fn supports_alignment_evaluation(&self) -> bool {
        true
    }
    fn decode_port(&self) -> Result<Arc<dyn NativeStagePort>, String> {
        if self.0.unavailable.load(Ordering::SeqCst) {
            Err("fixture JVM unavailable".into())
        } else {
            Ok(self.0.clone())
        }
    }
    fn chunk_io(&self) -> Result<Arc<dyn ChunkSessionIo>, String> {
        Err("not an ASR fixture".into())
    }
    fn recipe_hash(&self) -> String {
        content_hash(b"unused ASR")
    }
    fn alignment_recipe_hash(&self) -> Result<String, String> {
        Ok(content_hash(b"declared ORT+CTC+resampler recipe"))
    }
    fn processes(&self) -> Result<NativeExecutionProcesses, String> {
        assert!(!self.0.unavailable.load(Ordering::SeqCst));
        let process = ProcessIncarnation {
            platform: NativeProcessPlatform::Android,
            boot_identity: "controlled-boot".into(),
            pid: 12,
            start_token: "controlled-start".into(),
        };
        Ok(NativeExecutionProcesses {
            coordinator: process.clone(),
            runner: process,
        })
    }
    fn prove_old_exit(
        &self,
        _: &NativeStageKey,
        _: &NativeExecutionProcesses,
    ) -> Option<NativeProcessDeathProof> {
        None
    }
}

struct BoundaryV2Platform(Platform);
impl NativeAudioPlatform for BoundaryV2Platform {
    fn supports_alignment_evaluation_policy(&self, _: NativeAlignmentEvaluation) -> bool {
        true
    }
    fn supports_acoustic_boundaries(&self) -> bool {
        true
    }
    fn decode_port(&self) -> Result<Arc<dyn NativeStagePort>, String> {
        self.0.decode_port()
    }
    fn chunk_io(&self) -> Result<Arc<dyn ChunkSessionIo>, String> {
        self.0.chunk_io()
    }
    fn recipe_hash(&self) -> String {
        self.0.recipe_hash()
    }
    fn alignment_recipe_hash_for(
        &self,
        evaluation: Option<NativeAlignmentEvaluation>,
    ) -> Result<String, String> {
        if self.0 .0.unavailable.load(Ordering::SeqCst) {
            return Err("controlled runtime missing".into());
        }
        if matches!(
            evaluation,
            Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { .. })
        ) {
            Ok(content_hash(CONTROLLED_V2_RUNTIME_RECIPE))
        } else {
            self.0.alignment_recipe_hash()
        }
    }
    fn processes(&self) -> Result<NativeExecutionProcesses, String> {
        self.0.processes()
    }
    fn prove_old_exit(
        &self,
        key: &NativeStageKey,
        processes: &NativeExecutionProcesses,
    ) -> Option<NativeProcessDeathProof> {
        self.0.prove_old_exit(key, processes)
    }
}

struct HostDecoder(Platform);
impl NativeAudioPlatform for HostDecoder {
    fn supports_acoustic_boundaries(&self) -> bool {
        true
    }
    fn uses_host_source_decoder(&self) -> bool {
        true
    }
    fn decode_port(&self) -> Result<Arc<dyn NativeStagePort>, String> {
        self.0.decode_port()
    }
    fn chunk_io(&self) -> Result<Arc<dyn ChunkSessionIo>, String> {
        self.0.chunk_io()
    }
    fn recipe_hash(&self) -> String {
        self.0.recipe_hash()
    }
    fn alignment_recipe_hash(&self) -> Result<String, String> {
        self.0.alignment_recipe_hash()
    }
    fn processes(&self) -> Result<NativeExecutionProcesses, String> {
        self.0.processes()
    }
    fn prove_old_exit(
        &self,
        _: &NativeStageKey,
        _: &NativeExecutionProcesses,
    ) -> Option<NativeProcessDeathProof> {
        None
    }
}

#[test]
fn absent_host_decode_preserves_original_native_command_json_bytes() {
    let original = br#"{"model_path":"model.onnx","job_root":"jobs"}"#;
    let config: NativeCtcConfig = serde_json::from_slice(original).unwrap();
    assert!(config.decode.is_none());
    assert!(config.evaluation.is_none());
    assert_eq!(serde_json::to_vec(&config).unwrap(), original);
}

#[test]
fn host_wav_alignment_uses_shared_app_and_media_without_native_decode_or_python() {
    run_host_wav_alignment(false);
}
#[test]
fn acoustic_ranges_persist_without_changing_words_samples_or_mode_stream() {
    run_host_wav_alignment(true);
}
fn run_host_wav_alignment(acoustic: bool) {
    let root = folder();
    let text = root.join("source.txt");
    let audio = root.join("source.wav");
    let model = root.join("model.onnx");
    std::fs::write(&text, b"Hello world.").unwrap();
    wave(&audio);
    std::fs::write(&model, b"controlled alignment identity, not model weights").unwrap();
    let vad = root.join("silero.onnx");
    std::fs::write(&vad, b"controlled VAD identity, not model weights").unwrap();
    let jobs = root.join("jobs");
    std::fs::create_dir(&jobs).unwrap();
    let native = Arc::new(Native {
        decode: AtomicUsize::new(0),
        align: AtomicUsize::new(0),
        unavailable: AtomicBool::new(false),
        decode_failure: AtomicBool::new(true),
        block_media: AtomicBool::new(false),
        media_path: jobs.join("media"),
    });
    let provider = Arc::new(Segments(Arc::new(AtomicUsize::new(0))));
    let app = linewise_bootstrap::assemble(
        linewise_bootstrap::defaults::sqlite(root.join("state.sqlite"), provider.clone()).unwrap(),
    );
    let mut runtime = ProcessingRuntime::start_suspended_with_native(
        app,
        "host-ctc-control".into(),
        Arc::new(HostDecoder(Platform(native.clone()))),
    )
    .unwrap();
    let handle = runtime.handle();
    futures::executor::block_on(handle.replace_provider(provider)).unwrap();
    let command = ProcessingCommand::NativeTextFile {
        request: TextFileRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000001840".into(),
            source_path: text,
            language: "en".into(),
            audio_path: Some(audio),
        },
        config: NativeCtcConfig {
            evaluation: None,
            acoustic: acoustic.then(|| linewise_bootstrap::native_alignment::NativeVadConfig {
                model_path: vad,
                policy: Default::default(),
            }),
            model_path: model,
            job_root: jobs,
            decode: None,
        },
    };
    let id = command.request_id().to_owned();
    handle
        .enqueue(command, 100, &ProcessControl::default())
        .unwrap();
    let done = futures::executor::block_on(handle.wait(&id)).unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    assert_eq!(native.decode.load(Ordering::SeqCst), 0);
    assert_eq!(native.align.load(Ordering::SeqCst), 1);
    let result: serde_json::Value = serde_json::from_slice(done.result.as_ref().unwrap()).unwrap();
    let app_guard = futures::executor::block_on(handle.lock_app()).unwrap();
    let material = result["material_id"].as_str().unwrap();
    assert!(!app_guard.course(material).unwrap().reading_only);
    let assets = app_guard.media_assets(material).unwrap().unwrap();
    assert_eq!(
        assets.contract.source_pcm_samples,
        assets.contract.rendered_pcm_samples
    );
    if acoustic {
        let original = app_guard.material(material).unwrap().unwrap();
        assert_eq!(original.sentences[0].start_ms, 100);
        assert_eq!(original.sentences[0].end_ms, 900);
        assert_eq!(original.sentences[0].words[0].start_ms, 100);
        assert!(assets.acoustic_boundaries.is_some());
        let identity = assets.acoustic_media_identity.as_ref().unwrap();
        assert_eq!(
            identity.material_evidence_hash,
            content_hash(&serde_json::to_vec(&original).unwrap())
        );
        assert_eq!(
            identity.pcm_sha256,
            linewise_media::checksum::file_sha256(
                std::path::Path::new(&assets.raw_audio_path),
                &ProcessControl::default()
            )
            .unwrap()
        );
        let rerendered = linewise_bootstrap::media::attach_pcm(
            &app_guard,
            material,
            std::path::Path::new(&assets.raw_audio_path),
            &root.join("rerendered-media"),
            &ProcessControl::default(),
        )
        .unwrap();
        assert_eq!(rerendered.acoustic_boundaries, assets.acoustic_boundaries);
        assert_eq!(
            rerendered.acoustic_media_identity,
            assets.acoustic_media_identity
        );
        assert_eq!(native.align.load(Ordering::SeqCst), 1);
        let snapshot = app_guard
            .playback(
                material,
                linewise_app::playback::PlaybackIntent::Snapshot {},
            )
            .unwrap();
        assert_eq!((snapshot.start_ms, snapshot.end_ms), (0, 1000));
        let changed = app_guard
            .playback(
                material,
                linewise_app::playback::PlaybackIntent::Mode {
                    mode: linewise_core::playback::PlaybackMode::Intensive,
                },
            )
            .unwrap();
        assert_eq!(snapshot.audio_path, changed.audio_path);
        assert_eq!(snapshot.position_ms, changed.position_ms);
        assert!(!changed.playing);
        let bookmark = app_guard
            .save_playback(linewise_app::playback::SavePlaybackRequest {
                request_id: "019a0000-0000-7000-8000-000000001849".into(),
                material_id: material.into(),
                sentence_id: snapshot.sentence_id.clone(),
                position_ms: 50,
                mode: linewise_core::playback::PlaybackMode::Intensive,
                pending_mode: None,
                rate: 1.0,
                now_ms: 200,
            })
            .unwrap();
        assert_eq!(bookmark.position_ms, 50);
    } else {
        assert!(assets.acoustic_boundaries.is_none());
    }
    drop(app_guard);
    runtime.shutdown().unwrap();
    drop(handle);
    drop(runtime);
    if acoustic {
        let restarted = linewise_bootstrap::assemble(
            linewise_bootstrap::defaults::sqlite(
                root.join("state.sqlite"),
                Arc::new(Segments(Arc::new(AtomicUsize::new(0)))),
            )
            .unwrap(),
        );
        let restored = restarted
            .playback(
                material,
                linewise_app::playback::PlaybackIntent::Snapshot {},
            )
            .unwrap();
        assert_eq!((restored.start_ms, restored.end_ms), (0, 1000));
        assert_eq!(restored.position_ms, 50);
        assert!(restarted
            .media_assets(material)
            .unwrap()
            .unwrap()
            .acoustic_media_identity
            .is_some());
        assert!(!restored.playing);
        assert_eq!(
            restarted.material(material).unwrap().unwrap().sentences[0].start_ms,
            100
        );
        assert_eq!(native.align.load(Ordering::SeqCst), 1);
        drop(restarted);
    }
    assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
    std::fs::remove_dir_all(root).unwrap();
}
fn folder() -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!(
        "native-ctc-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&p).unwrap();
    p
}

struct PrepareResponses(std::sync::Mutex<Vec<String>>);
#[async_trait]
impl RawProvider for PrepareResponses {
    fn identity(&self) -> &str {
        "declared-native-prepare-v1"
    }
    async fn send(&self, _: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let value: serde_json::Value = serde_json::from_slice(request).unwrap();
        let operation = value["operation"].as_str().unwrap();
        self.0.lock().unwrap().push(operation.into());
        Ok(match operation {
            "group_fragments" => br#"{"sentences":["Um we can hear this."]}"#.to_vec(),
            "rewrite_sentence" => br#"{"schema_version":2,"ops":[{"op":"delete","src_span":{"start":0,"end":3},"new_text":null,"ts":null,"grounded":null,"reason":"filler"},{"op":"keep","src_span":{"start":3,"end":20},"new_text":null,"ts":null,"grounded":null,"reason":null}]}"#.to_vec(),
            "verify_equivalence" => br#"{"verdict":"pass"}"#.to_vec(),
            "translate" => br#"{"translation":"Declared translation."}"#.to_vec(),
            _ => panic!("unexpected integration operation {operation}"),
        })
    }
}
type SavedNativePrepareEvidence = (Vec<(String, Vec<u8>)>, Vec<Vec<u8>>);
type ReviewQueryEvidence = Vec<(&'static str, Vec<Vec<u8>>)>;
fn saved_review_query_evidence(db: &std::path::Path) -> ReviewQueryEvidence {
    let connection = rusqlite::Connection::open(db).unwrap();
    [
        ("raw", "SELECT bytes FROM raw_responses ORDER BY hash"),
        ("raw_hashes", "SELECT CAST(hash AS BLOB) FROM raw_responses ORDER BY hash"),
        ("native_records", "SELECT record FROM native_stages ORDER BY request_id,stage_id,attempt"),
        ("native_hashes", "SELECT CAST(record_hash AS BLOB) FROM native_stages ORDER BY request_id,stage_id,attempt"),
        ("native_raw", "SELECT raw FROM native_stages WHERE raw IS NOT NULL ORDER BY request_id,stage_id,attempt"),
        ("native_raw_hashes", "SELECT CAST(raw_hash AS BLOB) FROM native_stages WHERE raw_hash IS NOT NULL ORDER BY request_id,stage_id,attempt"),
        ("alignment_bindings", "SELECT binding FROM native_alignment_models WHERE binding IS NOT NULL ORDER BY request_id"),
        ("checkpoints", "SELECT CAST(json AS BLOB) FROM checkpoints ORDER BY task_id,ordinal"),
        ("dispatch", "SELECT CAST(task_id || ':' || request_hash AS BLOB) FROM task_dispatch ORDER BY task_id"),
        ("audit", "SELECT CAST(json AS BLOB) FROM dispatch_attempt_audit ORDER BY task_id,ordinal"),
        ("processing_results", "SELECT result FROM processing_commands WHERE result IS NOT NULL ORDER BY request_id"),
        ("file_results", "SELECT result FROM file_commands WHERE result IS NOT NULL ORDER BY request_id"),
        ("job_commands", "SELECT command FROM processing_jobs ORDER BY enqueue_seq"),
        ("job_results", "SELECT result FROM processing_jobs WHERE result IS NOT NULL ORDER BY enqueue_seq"),
        ("materials", "SELECT CAST(json AS BLOB) FROM materials ORDER BY material_id"),
        ("reading_drafts", "SELECT CAST(json AS BLOB) FROM reading_drafts ORDER BY material_id"),
    ].into_iter().map(|(name, sql)| {
        let mut query = connection.prepare(sql).unwrap();
        let rows = query.query_map([], |row| row.get(0)).unwrap();
        (name, rows.map(Result::unwrap).collect())
    }).collect()
}
fn alignment_review_query(
    handle: &linewise_bootstrap::processing_runtime::ProcessingHandle,
    id: &str,
) -> serde_json::Value {
    let json = serde_json::json!({"queue_alignment_review":{"request_id":id}}).to_string();
    serde_json::from_str(
        &linewise_bootstrap::processing_api::command(handle, &json)
            .unwrap()
            .unwrap(),
    )
    .unwrap()
}
fn saved_native_prepare_evidence(db: &std::path::Path) -> SavedNativePrepareEvidence {
    let connection = rusqlite::Connection::open(db).unwrap();
    let mut raw = connection
        .prepare("SELECT hash,bytes FROM raw_responses ORDER BY hash")
        .unwrap();
    let raw = raw
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut stages = connection
        .prepare("SELECT record FROM native_stages ORDER BY stage_id")
        .unwrap();
    let stages = stages
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    (raw, stages)
}

#[test]
fn integrated_prepare_cleanup_media_failure_and_cold_resume_preserve_saved_native_acoustics() {
    let root = folder();
    let db = root.join("state.sqlite");
    let text = root.join("source.txt");
    let audio = root.join("source.wav");
    let model = root.join("model.onnx");
    let vad = root.join("silero.onnx");
    std::fs::write(&text, b"Um we can hear this.").unwrap();
    wave(&audio);
    std::fs::write(&model, b"declared CTC identity, not weights").unwrap();
    std::fs::write(&vad, b"declared VAD identity, not weights").unwrap();
    let jobs = root.join("jobs");
    std::fs::create_dir(&jobs).unwrap();
    let native = Arc::new(Native {
        decode: AtomicUsize::new(0),
        align: AtomicUsize::new(0),
        unavailable: AtomicBool::new(false),
        decode_failure: AtomicBool::new(false),
        block_media: AtomicBool::new(false),
        media_path: jobs.join("media"),
    });
    let responses = Arc::new(PrepareResponses(std::sync::Mutex::new(vec![])));
    let app = linewise_bootstrap::assemble(
        linewise_bootstrap::defaults::sqlite(&db, responses.clone()).unwrap(),
    );
    let mut runtime = ProcessingRuntime::start_suspended_with_native(
        app,
        "integrated-native-first".into(),
        Arc::new(HostDecoder(Platform(native.clone()))),
    )
    .unwrap();
    let handle = runtime.handle();
    futures::executor::block_on(handle.replace_provider(responses.clone())).unwrap();
    let import_id = "019a0000-0000-7000-8000-000000001891";
    handle
        .enqueue(
            ProcessingCommand::NativeTextFile {
                request: TextFileRequest {
                    idempotency_key: import_id.into(),
                    source_path: text.clone(),
                    language: "en".into(),
                    audio_path: Some(audio.clone()),
                },
                config: NativeCtcConfig {
                    evaluation: None,
                    model_path: model.clone(),
                    job_root: jobs,
                    decode: None,
                    acoustic: Some(linewise_bootstrap::native_alignment::NativeVadConfig {
                        model_path: vad.clone(),
                        policy: Default::default(),
                    }),
                },
            },
            100,
            &ProcessControl::default(),
        )
        .unwrap();
    let imported = futures::executor::block_on(handle.wait(import_id)).unwrap();
    assert_eq!(
        imported.state,
        TaskLifecycle::Completed,
        "{:?}",
        imported.failure
    );
    let result: serde_json::Value =
        serde_json::from_slice(imported.result.as_ref().unwrap()).unwrap();
    let material_id = result["material_id"].as_str().unwrap().to_owned();
    let (original_assets, original_material) = {
        let app = futures::executor::block_on(handle.lock_app()).unwrap();
        let material = app.material(&material_id).unwrap().unwrap();
        let assets = app.media_assets(&material_id).unwrap().unwrap();
        assert!(assets.acoustic_boundaries.is_some());
        assert!(assets.acoustic_media_identity.is_some());
        app.save_playback(linewise_app::playback::SavePlaybackRequest {
            request_id: "019a0000-0000-7000-8000-000000001892".into(),
            material_id: material_id.clone(),
            sentence_id: material.sentence_ids()[0].clone(),
            position_ms: 50,
            mode: linewise_core::playback::PlaybackMode::Intensive,
            pending_mode: None,
            rate: 1.0,
            now_ms: 101,
        })
        .unwrap();
        (assets, material)
    };
    let raw = PathBuf::from(&original_assets.raw_audio_path);
    let raw_bytes = std::fs::read(&raw).unwrap();
    std::fs::write(
        &raw,
        b"owned deterministic media failure after semantic results",
    )
    .unwrap();
    let prepare_id = "019a0000-0000-7000-8000-000000001893";
    let prepare = ProcessingCommand::Prepare {
        translation_recipe: None,
        request: linewise_app::preparation::PrepareCourseRequest {
            text_batch_recipe: None,
            batch_review: None,
            request_id: prepare_id.into(),
            material_id: material_id.clone(),
            target_language: "zh".into(),
        },
    };
    handle
        .enqueue(prepare.clone(), 102, &ProcessControl::default())
        .unwrap();
    let failed = futures::executor::block_on(handle.wait(prepare_id)).unwrap();
    assert_eq!(failed.state, TaskLifecycle::NeedsManual);
    assert_eq!(
        failed.failure.as_ref().unwrap().code,
        "media.preparation_failed"
    );
    {
        let app = futures::executor::block_on(handle.lock_app()).unwrap();
        let course = app.course(&material_id).unwrap();
        assert_eq!(
            course.sentences[0].clean_text, "we can hear this.",
            "{:?}",
            course.sentences[0].fallback_reason
        );
        assert_eq!(
            course.sentences[0].translation.as_deref(),
            Some("Declared translation.")
        );
        assert!(!app.audio_plan(&material_id).unwrap().spans.is_empty());
        assert_eq!(
            app.media_assets(&material_id).unwrap().unwrap(),
            original_assets
        );
    }
    let calls = responses.0.lock().unwrap().clone();
    assert_eq!(
        calls,
        [
            "group_fragments",
            "rewrite_sentence",
            "verify_equivalence",
            "translate"
        ]
    );
    let evidence = saved_native_prepare_evidence(&db);
    assert_eq!(native.align.load(Ordering::SeqCst), 1);
    assert_eq!(native.decode.load(Ordering::SeqCst), 0);
    runtime.shutdown().unwrap();
    drop(handle);
    drop(runtime);
    std::fs::write(&raw, &raw_bytes).unwrap();
    for source in [&text, &audio, &model, &vad] {
        std::fs::remove_file(source).unwrap();
    }
    native.unavailable.store(true, Ordering::SeqCst);
    let app = linewise_bootstrap::assemble(
        linewise_bootstrap::defaults::sqlite(&db, responses.clone()).unwrap(),
    );
    let mut runtime = ProcessingRuntime::start_suspended_with_native(
        app,
        "integrated-native-reopen".into(),
        Arc::new(HostDecoder(Platform(native.clone()))),
    )
    .unwrap();
    let handle = runtime.handle();
    futures::executor::block_on(handle.replace_provider(responses.clone())).unwrap();
    let current = handle.get(prepare_id).unwrap().unwrap();
    handle.resume(prepare_id, current.revision).unwrap();
    let done = futures::executor::block_on(handle.wait(prepare_id)).unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    {
        let app = futures::executor::block_on(handle.lock_app()).unwrap();
        let rebuilt = app.media_assets(&material_id).unwrap().unwrap();
        assert_eq!(
            original_assets.acoustic_boundaries,
            rebuilt.acoustic_boundaries
        );
        assert_eq!(
            original_assets.acoustic_media_identity,
            rebuilt.acoustic_media_identity
        );
        assert_ne!(original_assets.rendered_sha256, rebuilt.rendered_sha256);
        assert_eq!(std::fs::read(&rebuilt.raw_audio_path).unwrap(), raw_bytes);
        assert_eq!(
            rebuilt.contract.source_pcm_samples,
            rebuilt.contract.rendered_pcm_samples
        );
        assert!(!rebuilt.contract.mute_spans.spans.is_empty());
        linewise_media::wav::verify_rendered(
            std::path::Path::new(&rebuilt.clean_audio_path),
            &rebuilt.contract,
            &ProcessControl::default(),
        )
        .unwrap();
        assert_eq!(
            app.material(&material_id).unwrap().unwrap(),
            original_material
        );
        let bookmark = app
            .playback(
                &material_id,
                linewise_app::playback::PlaybackIntent::Snapshot {},
            )
            .unwrap();
        assert_eq!(
            (bookmark.start_ms, bookmark.end_ms, bookmark.position_ms),
            (0, 1000, 50)
        );
        assert!(!bookmark.playing);
    }
    assert_eq!(saved_native_prepare_evidence(&db), evidence);
    assert_eq!(*responses.0.lock().unwrap(), calls);
    assert_eq!(native.align.load(Ordering::SeqCst), 1);
    assert_eq!(native.decode.load(Ordering::SeqCst), 0);
    assert_eq!(
        handle
            .enqueue(prepare, 103, &ProcessControl::default())
            .unwrap(),
        done
    );
    assert_eq!(*responses.0.lock().unwrap(), calls);
    runtime.shutdown().unwrap();
    drop(handle);
    drop(runtime);
    assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
    std::fs::remove_dir_all(root).unwrap();
}
fn wave(path: &std::path::Path) {
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&32036u32.to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&16000u32.to_le_bytes());
    b.extend_from_slice(&32000u32.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&32000u32.to_le_bytes());
    for _ in 0..16000 {
        b.extend_from_slice(&1200i16.to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}
#[test]
fn native_txt_saved_raw_and_media_tail_resume_without_model_source_or_jvm() {
    let root = folder();
    let db = root.join("state.sqlite");
    let text = root.join("source.txt");
    let audio = root.join("source.wav");
    let model = root.join("model.onnx");
    std::fs::write(&text, b"Hello world.").unwrap();
    wave(&audio);
    std::fs::write(&model, b"explicit identity fixture, not ONNX weights").unwrap();
    let jobs = root.join("alignment");
    std::fs::create_dir(&jobs).unwrap();
    let native = Arc::new(Native {
        decode: AtomicUsize::new(0),
        align: AtomicUsize::new(0),
        unavailable: AtomicBool::new(false),
        decode_failure: AtomicBool::new(false),
        block_media: AtomicBool::new(true),
        media_path: jobs.join("media"),
    });
    let segments = Arc::new(AtomicUsize::new(0));
    let app = linewise_bootstrap::assemble(
        linewise_bootstrap::defaults::sqlite(&db, Arc::new(Segments(segments.clone()))).unwrap(),
    );
    let mut runtime = ProcessingRuntime::start_suspended_with_native(
        app,
        "native-ctc-controlled".into(),
        Arc::new(Platform(native.clone())),
    )
    .unwrap();
    let handle = runtime.handle();
    futures::executor::block_on(handle.replace_provider(Arc::new(Segments(segments.clone()))))
        .unwrap();
    let command = ProcessingCommand::NativeTextFile {
        request: TextFileRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000001811".into(),
            source_path: text.clone(),
            language: "en".into(),
            audio_path: Some(audio.clone()),
        },
        config: NativeCtcConfig {
            evaluation: None,
            acoustic: None,
            model_path: model.clone(),
            job_root: jobs,
            decode: None,
        },
    };
    let id = command.request_id().to_owned();
    handle
        .enqueue(command.clone(), 100, &ProcessControl::default())
        .unwrap();
    let first = futures::executor::block_on(handle.wait(&id)).unwrap();
    assert_eq!(first.state, TaskLifecycle::NeedsManual);
    assert!(handle.overview().unwrap().jobs[0].requires_native_runtime);
    assert_eq!(native.align.load(Ordering::SeqCst), 1);
    assert_eq!(native.decode.load(Ordering::SeqCst), 1);
    assert_eq!(segments.load(Ordering::SeqCst), 1);
    let conn = rusqlite::Connection::open(&db).unwrap();
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM materials", [], |r| r.get::<_, u64>(0))
            .unwrap(),
        1,
        "the controlled failure must occur after timed Material is stored"
    );
    for table in ["processing_commands", "file_commands"] {
        assert_eq!(
            conn.query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE result IS NOT NULL"),
                [],
                |r| r.get::<_, u64>(0),
            )
            .unwrap(),
            0,
            "media failure must not publish a completed business receipt"
        );
    }
    let raw: Vec<(String, Vec<u8>)> = {
        let mut q = conn
            .prepare("SELECT hash,bytes FROM raw_responses ORDER BY hash")
            .unwrap();
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        rows.map(Result::unwrap).collect()
    };
    assert!(raw.len() >= 2);
    let stages: Vec<Vec<u8>> = {
        let mut q = conn
            .prepare("SELECT record FROM native_stages ORDER BY stage_id")
            .unwrap();
        q.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(stages.len(), 2);
    assert!(stages.iter().all(|bytes| {
        serde_json::from_slice::<NativeStageRecord>(bytes)
            .unwrap()
            .state
            == linewise_core::native_stage::NativeStageState::Stopped
    }));
    runtime.shutdown().unwrap();
    drop(handle);
    drop(runtime);
    for p in [&text, &audio, &model, &native.media_path] {
        std::fs::remove_file(p).unwrap();
    }
    native.unavailable.store(true, Ordering::SeqCst);
    let app = linewise_bootstrap::assemble(
        linewise_bootstrap::defaults::sqlite(&db, Arc::new(Segments(segments.clone()))).unwrap(),
    );
    let mut runtime = ProcessingRuntime::start_suspended_with_native(
        app,
        "native-ctc-reopened".into(),
        Arc::new(Platform(native.clone())),
    )
    .unwrap();
    let handle = runtime.handle();
    futures::executor::block_on(handle.replace_provider(Arc::new(Segments(segments.clone()))))
        .unwrap();
    let reopened = handle.get(&id).unwrap().unwrap();
    assert_eq!(reopened.state, TaskLifecycle::NeedsManual);
    handle.resume(&id, reopened.revision).unwrap();
    let done = futures::executor::block_on(handle.wait(&id)).unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed);
    let result: serde_json::Value = serde_json::from_slice(done.result.as_ref().unwrap()).unwrap();
    let material = result["material_id"].as_str().unwrap();
    {
        let app = futures::executor::block_on(handle.lock_app()).unwrap();
        let assets = app.media_assets(material).unwrap().unwrap();
        assert!(std::path::Path::new(&assets.raw_audio_path).is_file());
        assert!(std::path::Path::new(&assets.clean_audio_path).is_file());
        assert!(
            linewise_bootstrap::native_alignment_report::saved_evaluation(
                app.native_stage_repo().as_ref(),
                &id,
            )
            .unwrap()
            .is_none(),
            "legacy strict-only artifact must not trigger a report inference"
        );
    }
    let review_before = saved_review_query_evidence(&db);
    assert_eq!(
        alignment_review_query(&handle, &id),
        serde_json::json!({
            "request_id":id,"status":"not_available","report_sha256":null,
            "pcm_sha256":null,"sentences_sha256":null,"review":null,"confirmations":[]
        })
    );
    assert_eq!(saved_review_query_evidence(&db), review_before);
    assert_eq!(native.align.load(Ordering::SeqCst), 1);
    assert_eq!(native.decode.load(Ordering::SeqCst), 1);
    assert_eq!(segments.load(Ordering::SeqCst), 1);
    let after: Vec<(String, Vec<u8>)> = {
        let mut q = conn
            .prepare("SELECT hash,bytes FROM raw_responses ORDER BY hash")
            .unwrap();
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        rows.map(Result::unwrap).collect()
    };
    assert_eq!(raw, after);
    let stages_after: Vec<Vec<u8>> = {
        let mut q = conn
            .prepare("SELECT record FROM native_stages ORDER BY stage_id")
            .unwrap();
        q.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(
        stages, stages_after,
        "recovery preserves original stopped provenance"
    );
    assert_eq!(
        handle
            .enqueue(command, 200, &ProcessControl::default())
            .unwrap(),
        done
    );
    runtime.shutdown().unwrap();
}
struct OfflineTextFixture {
    root: PathBuf,
    request: TextFileRequest,
    config: NativeCtcConfig,
    native: Arc<Native>,
}
impl OfflineTextFixture {
    fn new(source: &str, id: &str) -> Self {
        let root = folder();
        let text = root.join("source.txt");
        let audio = root.join("source.wav");
        let model = root.join("model.onnx");
        std::fs::write(&text, source).unwrap();
        wave(&audio);
        std::fs::write(&model, b"controlled offline TXT identity, not weights").unwrap();
        let jobs = root.join("alignment");
        std::fs::create_dir(&jobs).unwrap();
        Self {
            native: Arc::new(Native {
                decode: AtomicUsize::new(0),
                align: AtomicUsize::new(0),
                unavailable: AtomicBool::new(false),
                decode_failure: AtomicBool::new(false),
                block_media: AtomicBool::new(false),
                media_path: jobs.join("media"),
            }),
            request: TextFileRequest {
                idempotency_key: id.into(),
                source_path: text,
                language: "en".into(),
                audio_path: Some(audio),
            },
            config: NativeCtcConfig {
                model_path: model,
                job_root: jobs,
                decode: None,
                acoustic: None,
                evaluation: None,
            },
            root,
        }
    }
    fn app(&self, identity: &'static str) -> linewise_app::App {
        linewise_bootstrap::assemble(
            linewise_bootstrap::defaults::sqlite(
                self.root.join("state.sqlite"),
                Arc::new(OfflineTextNoCloud(identity)),
            )
            .unwrap(),
        )
    }
    fn command(&self) -> ProcessingCommand {
        ProcessingCommand::OfflineNativeTextFile {
            request: self.request.clone(),
            config: self.config.clone(),
        }
    }
    fn start(
        &self,
        app: linewise_app::App,
        identity: &'static str,
    ) -> (
        ProcessingRuntime,
        linewise_bootstrap::processing_runtime::ProcessingHandle,
    ) {
        let runtime = ProcessingRuntime::start_suspended_with_native(
            app,
            "offline-native-text-fixture".into(),
            Arc::new(Platform(self.native.clone())),
        )
        .unwrap();
        let handle = runtime.handle();
        futures::executor::block_on(
            handle.replace_provider(Arc::new(OfflineTextNoCloud(identity))),
        )
        .unwrap();
        (runtime, handle)
    }
}

#[test]
fn offline_native_txt_preserves_long_english_sentences_and_ignores_text_registry_changes() {
    let id = "019a0000-0000-7000-8000-000000001870";
    let fixture = OfflineTextFixture::new(OFFLINE_TEXT_SOURCE, id);
    let app = fixture.app("offline-text-registry-a");
    let admitted = linewise_bootstrap::processing_queue::QueueIngress::from_app(&app)
        .with_native_platform(Arc::new(Platform(fixture.native.clone())))
        .enqueue(fixture.command(), 100, &ProcessControl::default())
        .unwrap();
    let (mut runtime, handle) = fixture.start(app, "offline-text-registry-b");
    let done = futures::executor::block_on(handle.wait(id)).unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    assert_eq!(
        done.command.service_identity,
        admitted.command.service_identity
    );
    let result: serde_json::Value = serde_json::from_slice(done.result.as_ref().unwrap()).unwrap();
    let app = futures::executor::block_on(handle.lock_app()).unwrap();
    let material_id = result["material_id"].as_str().unwrap();
    let material = app.material(material_id).unwrap().unwrap();
    assert_eq!(
        material
            .raw
            .cues
            .iter()
            .map(|cue| cue.text.as_str())
            .collect::<String>(),
        OFFLINE_TEXT_SOURCE
    );
    assert_eq!(material.sentences.len(), 3);
    assert!(
        material.sentences[0].raw_text.len() > 180,
        "this must exercise the old character-split limit"
    );
    assert!(material.sentences[0]
        .raw_text
        .starts_with("Dr. Smith explains 3.5"));
    assert_eq!(material.sentences[1].raw_text, " Next comes practice.");
    assert_eq!(material.sentences[2].raw_text, " unfinished tail");
    assert_eq!(
        material.sentences[2].fidelity,
        linewise_core::SplitFidelity::Degraded
    );
    assert!(material.sentences[2].words.is_empty());
    assert_eq!(
        material
            .sentences
            .iter()
            .map(|sentence| sentence.raw_text.as_str())
            .collect::<String>(),
        OFFLINE_TEXT_SOURCE
    );
    let course = app.course(material_id).unwrap();
    assert!(!course.reading_only);
    assert!(course.sentences[2].fallback_reason.is_some());
    assert!(app.media_assets(material_id).unwrap().is_some());
    drop(app);
    let raw_before = saved_native_prepare_evidence(&fixture.root.join("state.sqlite"));
    futures::executor::block_on(
        handle.replace_provider(Arc::new(OfflineTextNoCloud("offline-text-registry-c"))),
    )
    .unwrap();
    assert_eq!(
        handle
            .enqueue(fixture.command(), 200, &ProcessControl::default())
            .unwrap(),
        done
    );
    let configured = ProcessingCommand::NativeTextFile {
        request: fixture.request.clone(),
        config: fixture.config.clone(),
    };
    assert!(
        handle
            .enqueue(configured, 201, &ProcessControl::default())
            .is_err(),
        "the same UUID cannot switch text processing modes"
    );
    let mut changed_config = fixture.command();
    if let ProcessingCommand::OfflineNativeTextFile { config, .. } = &mut changed_config {
        config.evaluation = Some(NativeAlignmentEvaluation::CompleteWordsV1);
    }
    assert!(
        handle
            .enqueue(changed_config, 202, &ProcessControl::default())
            .is_err(),
        "recipe-only service identity must still preserve the exact original config"
    );
    assert_eq!(
        saved_native_prepare_evidence(&fixture.root.join("state.sqlite")),
        raw_before
    );
    assert_eq!(fixture.native.decode.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.native.align.load(Ordering::SeqCst), 1);
    runtime.shutdown().unwrap();
}

#[test]
fn offline_native_txt_reading_fallback_preserves_source_and_does_not_replace_old_draft() {
    for scenario in ["no_audio", "no_model", "known_alignment_failure"] {
        let id = "019a0000-0000-7000-8000-000000001871";
        let mut fixture = OfflineTextFixture::new("Hello world.", id);
        match scenario {
            "no_audio" => fixture.request.audio_path = None,
            "no_model" => std::fs::remove_file(&fixture.config.model_path).unwrap(),
            "known_alignment_failure" => {
                fixture.config.evaluation = Some(NativeAlignmentEvaluation::CompleteWordsV1)
            }
            _ => unreachable!(),
        }
        let (mut runtime, handle) =
            fixture.start(fixture.app("offline-no-cloud-a"), "offline-no-cloud-b");
        handle
            .enqueue(fixture.command(), 100, &ProcessControl::default())
            .unwrap();
        let done = futures::executor::block_on(handle.wait(id)).unwrap();
        assert_eq!(
            done.state,
            TaskLifecycle::Completed,
            "{scenario}: {:?}",
            done.failure
        );
        let result: serde_json::Value =
            serde_json::from_slice(done.result.as_ref().unwrap()).unwrap();
        let material_id = result["material_id"].as_str().unwrap();
        let stores =
            linewise_storage::SqliteStores::open(fixture.root.join("state.sqlite")).unwrap();
        let reading = stores.materials.get_reading(material_id).unwrap().unwrap();
        assert_eq!(reading.raw_text, "Hello world.");
        assert_eq!(reading.sentences.concat(), "Hello world.");
        let app = futures::executor::block_on(handle.lock_app()).unwrap();
        assert!(app.course(material_id).unwrap().reading_only);
        assert!(app.media_assets(material_id).unwrap().is_none());
        drop(app);
        assert_eq!(
            fixture.native.align.load(Ordering::SeqCst),
            usize::from(scenario == "known_alignment_failure")
        );
        runtime.shutdown().unwrap();
    }
    let fixture = OfflineTextFixture::new("Hello world.", "019a0000-0000-7000-8000-000000001872");
    let mut app = fixture.app("historical-text-registry");
    let legacy = futures::executor::block_on(app.process_text(
        linewise_app::text_import::ProcessTextRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000001873".into(),
            source: b"Hello world.".to_vec(),
            language: "en".into(),
            audio_path: None,
            audio_hash: None,
            audio_duration_ms: None,
        },
        None,
        100,
    ))
    .unwrap();
    let stores = linewise_storage::SqliteStores::open(fixture.root.join("state.sqlite")).unwrap();
    let old = stores
        .materials
        .get_reading(&legacy.material_id)
        .unwrap()
        .unwrap();
    let old_bytes = serde_json::to_vec(&old).unwrap();
    let connection = rusqlite::Connection::open(fixture.root.join("state.sqlite")).unwrap();
    let receipt: Vec<u8> = connection
        .query_row(
            "SELECT result FROM processing_commands WHERE result IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let (mut runtime, handle) = fixture.start(app, "offline-different-text-registry");
    handle
        .enqueue(fixture.command(), 200, &ProcessControl::default())
        .unwrap();
    let rejected =
        futures::executor::block_on(handle.wait(&fixture.request.idempotency_key)).unwrap();
    assert_ne!(
        rejected.state,
        TaskLifecycle::Completed,
        "a new recipe must not replace a historical draft implicitly"
    );
    assert_eq!(
        serde_json::to_vec(
            &stores
                .materials
                .get_reading(&legacy.material_id)
                .unwrap()
                .unwrap()
        )
        .unwrap(),
        old_bytes
    );
    let retained: Vec<u8> = connection
        .query_row(
            "SELECT result FROM processing_commands WHERE result IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(retained, receipt);
    assert_eq!(fixture.native.align.load(Ordering::SeqCst), 0);
    runtime.shutdown().unwrap();
}

#[test]
fn offline_native_txt_media_tail_cold_resume_reuses_raw_without_model_or_text_provider() {
    let id = "019a0000-0000-7000-8000-000000001874";
    let fixture = OfflineTextFixture::new(OFFLINE_TEXT_SOURCE, id);
    fixture.native.block_media.store(true, Ordering::SeqCst);
    let (mut runtime, handle) = fixture.start(fixture.app("offline-tail-a"), "offline-tail-b");
    handle
        .enqueue(fixture.command(), 100, &ProcessControl::default())
        .unwrap();
    let interrupted = futures::executor::block_on(handle.wait(id)).unwrap();
    assert_eq!(interrupted.state, TaskLifecycle::NeedsManual);
    assert_eq!(fixture.native.decode.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.native.align.load(Ordering::SeqCst), 1);
    let db = fixture.root.join("state.sqlite");
    let original_raw = saved_native_prepare_evidence(&db);
    let connection = rusqlite::Connection::open(&db).unwrap();
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM materials", [], |row| row
                .get::<_, u64>(0))
            .unwrap(),
        1
    );
    for table in ["processing_commands", "file_commands"] {
        assert_eq!(
            connection
                .query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE result IS NOT NULL"),
                    [],
                    |row| row.get::<_, u64>(0)
                )
                .unwrap(),
            0
        );
    }
    runtime.shutdown().unwrap();
    drop(handle);
    drop(runtime);
    for path in [
        &fixture.request.source_path,
        fixture.request.audio_path.as_ref().unwrap(),
        &fixture.config.model_path,
        &fixture.native.media_path,
    ] {
        std::fs::remove_file(path).unwrap();
    }
    fixture.native.unavailable.store(true, Ordering::SeqCst);
    let (mut runtime, handle) = fixture.start(fixture.app("offline-tail-c"), "offline-tail-d");
    let current = handle.get(id).unwrap().unwrap();
    handle.resume(id, current.revision).unwrap();
    let done = futures::executor::block_on(handle.wait(id)).unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    assert_eq!(fixture.native.decode.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.native.align.load(Ordering::SeqCst), 1);
    assert_eq!(saved_native_prepare_evidence(&db), original_raw);
    let result: serde_json::Value = serde_json::from_slice(done.result.as_ref().unwrap()).unwrap();
    let app = futures::executor::block_on(handle.lock_app()).unwrap();
    let material_id = result["material_id"].as_str().unwrap();
    assert!(!app.course(material_id).unwrap().reading_only);
    let assets = app.media_assets(material_id).unwrap().unwrap();
    assert!(std::path::Path::new(&assets.raw_audio_path).is_file());
    assert!(std::path::Path::new(&assets.clean_audio_path).is_file());
    drop(app);
    assert_eq!(
        handle
            .enqueue(fixture.command(), 300, &ProcessControl::default())
            .unwrap(),
        done
    );
    runtime.shutdown().unwrap();
}

fn boundary_v2_fixture(id: &str) -> OfflineTextFixture {
    let mut fixture = OfflineTextFixture::new("Hello soft world.", id);
    let acoustic = fixture.root.join("silero.onnx");
    std::fs::write(&acoustic, b"controlled Silero identity, not weights").unwrap();
    fixture.config.acoustic = Some(linewise_bootstrap::native_alignment::NativeVadConfig {
        model_path: acoustic,
        policy: Default::default(),
    });
    fixture.config.evaluation = Some(NativeAlignmentEvaluation::SentenceBoundariesV2 {
        policy: Default::default(),
    });
    fixture
}

fn start_boundary_v2(
    fixture: &OfflineTextFixture,
) -> (
    ProcessingRuntime,
    linewise_bootstrap::processing_runtime::ProcessingHandle,
) {
    let runtime = ProcessingRuntime::start_suspended_with_native(
        fixture.app("no-cloud-v2"),
        "boundary-v2-declared-evidence".into(),
        Arc::new(BoundaryV2Platform(Platform(fixture.native.clone()))),
    )
    .unwrap();
    let handle = runtime.handle();
    futures::executor::block_on(
        handle.replace_provider(Arc::new(OfflineTextNoCloud("no-cloud-v2"))),
    )
    .unwrap();
    (runtime, handle)
}

#[test]
fn sentence_boundaries_v2_admission_binds_policy_and_preserves_full_source_without_word_timing() {
    let id = "019a0000-0000-7000-8000-000000009301";
    let fixture = boundary_v2_fixture(id);
    let app = fixture.app("no-cloud-v2");
    let ingress = linewise_bootstrap::processing_queue::QueueIngress::from_app(&app)
        .with_native_platform(Arc::new(BoundaryV2Platform(Platform(
            fixture.native.clone(),
        ))));
    let accepted = ingress
        .enqueue(fixture.command(), 100, &ProcessControl::default())
        .unwrap();
    let policy = linewise_core::sentence_boundary_v2::SentenceBoundaryPolicyV2::default();
    assert_eq!(
        accepted.command.service_identity,
        linewise_app::text_import::OfflineTextPolicy::EnglishSentenceBoundariesV2 { policy }
            .processing_identity()
    );
    let mut changed = fixture.command();
    if let ProcessingCommand::OfflineNativeTextFile { config, .. } = &mut changed {
        config.evaluation = Some(NativeAlignmentEvaluation::SentenceBoundariesV2 {
            policy: linewise_core::sentence_boundary_v2::SentenceBoundaryPolicyV2 {
                preferred_margin_ms: 101,
                ..policy
            },
        });
    }
    let before = saved_native_prepare_evidence(&fixture.root.join("state.sqlite"));
    assert!(ingress
        .enqueue(changed, 101, &ProcessControl::default())
        .is_err());
    assert_eq!(fixture.native.align.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.native.decode.load(Ordering::SeqCst), 0);
    assert_eq!(
        saved_native_prepare_evidence(&fixture.root.join("state.sqlite")),
        before
    );
    drop(ingress);
    let mut runtime = ProcessingRuntime::start_suspended_with_native(
        app,
        "boundary-v2-declared-evidence".into(),
        Arc::new(BoundaryV2Platform(Platform(fixture.native.clone()))),
    )
    .unwrap();
    let handle = runtime.handle();
    futures::executor::block_on(
        handle.replace_provider(Arc::new(OfflineTextNoCloud("no-cloud-v2"))),
    )
    .unwrap();
    let done = futures::executor::block_on(handle.wait(id)).unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    let result: serde_json::Value = serde_json::from_slice(done.result.as_ref().unwrap()).unwrap();
    let app = futures::executor::block_on(handle.lock_app()).unwrap();
    let material = app
        .material(result["material_id"].as_str().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(material.sentences.len(), 1);
    assert_eq!(material.sentences[0].raw_text, "Hello soft world.");
    assert!(material.sentences[0].words.is_empty());
    let course = app.course(&material.material_id).unwrap();
    let coverage = course.source_coverage.unwrap();
    assert!(coverage.complete_source_coverage);
    assert!(!coverage.word_timing_verified);
    assert!(
        app.course(&coverage.source_reading_id)
            .unwrap()
            .reading_only
    );
    let media = app.media_assets(&material.material_id).unwrap().unwrap();
    assert_eq!(media.raw_audio_path, media.clean_audio_path);
    assert!(media.contract.mute_spans.spans.is_empty());
    assert!(
        linewise_bootstrap::native_alignment_report::saved_evaluation(
            app.native_stage_repo().as_ref(),
            id
        )
        .unwrap()
        .is_none()
    );
    drop(app);
    assert_eq!(fixture.native.align.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.native.decode.load(Ordering::SeqCst), 1);
    runtime.shutdown().unwrap();
}

#[test]
fn sentence_boundaries_v2_saved_raw_cold_resume_precedes_missing_live_models_and_runtime() {
    let id = "019a0000-0000-7000-8000-000000009302";
    let fixture = boundary_v2_fixture(id);
    let (mut runtime, handle) = start_boundary_v2(&fixture);
    let db = fixture.root.join("state.sqlite");
    let connection = rusqlite::Connection::open(&db).unwrap();
    connection.execute_batch("CREATE TRIGGER boundary_v2_fail BEFORE INSERT ON course_provenance BEGIN SELECT RAISE(ABORT,'controlled V2 publication failure'); END;").unwrap();
    handle
        .enqueue(fixture.command(), 100, &ProcessControl::default())
        .unwrap();
    let stopped = futures::executor::block_on(handle.wait(id)).unwrap();
    assert_eq!(stopped.state, TaskLifecycle::NeedsManual);
    assert_eq!(fixture.native.align.load(Ordering::SeqCst), 1);
    let original = saved_native_prepare_evidence(&db);
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM materials", [], |r| r.get::<_, u64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM reading_drafts", [], |r| r
                .get::<_, u64>(0))
            .unwrap(),
        0
    );
    runtime.shutdown().unwrap();
    drop(handle);
    drop(runtime);
    connection
        .execute_batch("DROP TRIGGER boundary_v2_fail;")
        .unwrap();
    std::fs::remove_file(&fixture.config.model_path).unwrap();
    std::fs::remove_file(&fixture.config.acoustic.as_ref().unwrap().model_path).unwrap();
    std::fs::remove_file(&fixture.request.source_path).unwrap();
    std::fs::remove_file(fixture.request.audio_path.as_ref().unwrap()).unwrap();
    fixture.native.unavailable.store(true, Ordering::SeqCst);
    let (mut runtime, handle) = start_boundary_v2(&fixture);
    let interrupted = handle.get(id).unwrap().unwrap();
    handle.resume(id, interrupted.revision).unwrap();
    let done = futures::executor::block_on(handle.wait(id)).unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    assert_eq!(saved_native_prepare_evidence(&db), original);
    assert_eq!(fixture.native.align.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.native.decode.load(Ordering::SeqCst), 1);
    assert_eq!(
        handle
            .enqueue(fixture.command(), 300, &ProcessControl::default())
            .unwrap(),
        done
    );
    runtime.shutdown().unwrap();
}

#[test]
fn sentence_boundaries_v2_missing_capability_keeps_complete_reading_without_native_execution() {
    for scenario in [
        "no_audio",
        "no_model",
        "no_vad",
        "unsupported_platform",
        "admitted_model_disappears",
    ] {
        let id = "019a0000-0000-7000-8000-000000009303";
        let mut fixture = boundary_v2_fixture(id);
        match scenario {
            "no_audio" => fixture.request.audio_path = None,
            "no_model" => std::fs::remove_file(&fixture.config.model_path).unwrap(),
            "no_vad" => fixture.config.acoustic = None,
            "unsupported_platform" => (),
            "admitted_model_disappears" => {
                let app = fixture.app("no-cloud-v2");
                linewise_bootstrap::processing_queue::QueueIngress::from_app(&app)
                    .with_native_platform(Arc::new(BoundaryV2Platform(Platform(
                        fixture.native.clone(),
                    ))))
                    .enqueue(fixture.command(), 100, &ProcessControl::default())
                    .unwrap();
                std::fs::remove_file(&fixture.config.model_path).unwrap();
            }
            _ => unreachable!(),
        }
        let (mut runtime, handle) = if scenario == "unsupported_platform" {
            fixture.start(fixture.app("no-cloud-v2"), "no-cloud-v2")
        } else {
            start_boundary_v2(&fixture)
        };
        handle
            .enqueue(fixture.command(), 100, &ProcessControl::default())
            .unwrap();
        let done = futures::executor::block_on(handle.wait(id)).unwrap();
        assert_eq!(
            done.state,
            TaskLifecycle::Completed,
            "{scenario}: {:?}",
            done.failure
        );
        let result: serde_json::Value =
            serde_json::from_slice(done.result.as_ref().unwrap()).unwrap();
        let app = futures::executor::block_on(handle.lock_app()).unwrap();
        let course = app.course(result["material_id"].as_str().unwrap()).unwrap();
        assert!(course.reading_only, "{scenario}");
        assert_eq!(
            course
                .sentences
                .iter()
                .map(|sentence| sentence.raw_text.as_str())
                .collect::<String>(),
            "Hello soft world."
        );
        drop(app);
        assert_eq!(fixture.native.align.load(Ordering::SeqCst), 0);
        assert_eq!(
            fixture.native.decode.load(Ordering::SeqCst),
            usize::from(scenario == "admitted_model_disappears")
        );
        runtime.shutdown().unwrap();
    }
}

struct EvaluationFixture {
    root: PathBuf,
    command: ProcessingCommand,
    native: Arc<Native>,
    segments: Arc<AtomicUsize>,
    runtime: ProcessingRuntime,
}
fn evaluation_fixture(id: &str) -> EvaluationFixture {
    let root = folder();
    let text = root.join("source.txt");
    let audio = root.join("source.wav");
    let model = root.join("model.onnx");
    std::fs::write(&text, b"Hello world.").unwrap();
    wave(&audio);
    std::fs::write(&model, b"controlled evaluation model identity, not weights").unwrap();
    let jobs = root.join("alignment");
    std::fs::create_dir(&jobs).unwrap();
    let native = Arc::new(Native {
        decode: AtomicUsize::new(0),
        align: AtomicUsize::new(0),
        unavailable: AtomicBool::new(false),
        decode_failure: AtomicBool::new(false),
        block_media: AtomicBool::new(false),
        media_path: jobs.join("media"),
    });
    let segments = Arc::new(AtomicUsize::new(0));
    let provider = Arc::new(Segments(segments.clone()));
    let app = linewise_bootstrap::assemble(
        linewise_bootstrap::defaults::sqlite(root.join("state.sqlite"), provider.clone()).unwrap(),
    );
    let runtime = ProcessingRuntime::start_suspended_with_native(
        app,
        "complete-evidence-fixture".into(),
        Arc::new(Platform(native.clone())),
    )
    .unwrap();
    futures::executor::block_on(runtime.handle().replace_provider(provider)).unwrap();
    EvaluationFixture {
        root,
        native,
        segments,
        runtime,
        command: ProcessingCommand::NativeTextFile {
            request: TextFileRequest {
                idempotency_key: id.into(),
                source_path: text,
                language: "en".into(),
                audio_path: Some(audio),
            },
            config: NativeCtcConfig {
                model_path: model,
                job_root: jobs,
                decode: None,
                acoustic: None,
                evaluation: Some(NativeAlignmentEvaluation::CompleteWordsV1),
            },
        },
    }
}

#[test]
fn complete_evaluation_is_bound_and_saved_without_adopting_failed_strict_timing() {
    let id = "019a0000-0000-7000-8000-000000001860";
    let mut fixture = evaluation_fixture(id);
    let handle = fixture.runtime.handle();
    handle
        .enqueue(fixture.command.clone(), 100, &ProcessControl::default())
        .unwrap();
    let done = futures::executor::block_on(handle.wait(id)).unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    let result: serde_json::Value = serde_json::from_slice(done.result.as_ref().unwrap()).unwrap();
    let app = futures::executor::block_on(handle.lock_app()).unwrap();
    let material = result["material_id"].as_str().unwrap();
    let course = app.course(material).unwrap();
    assert!(
        course.reading_only,
        "complete evidence never upgrades strict failure to a playable course"
    );
    assert!(course
        .sentences
        .iter()
        .all(|sentence| sentence.start_ms.is_none() && sentence.end_ms.is_none()));
    assert!(app.media_assets(material).unwrap().is_none());
    let stages = app.native_stage_repo();
    let binding = stages.alignment_model(id).unwrap().unwrap();
    assert_eq!(
        binding.evaluation,
        Some(NativeAlignmentEvaluation::CompleteWordsV1)
    );
    let records = stages.list_for_job(id).unwrap();
    let record = records
        .iter()
        .find(|record| matches!(record.request.operation, NativeStageOperation::Align { .. }))
        .unwrap();
    assert!(matches!(
        record.request.operation,
        NativeStageOperation::Align {
            evaluation: Some(NativeAlignmentEvaluation::CompleteWordsV1),
            ..
        }
    ));
    let saved = linewise_bootstrap::native_alignment_report::saved_evaluation(stages.as_ref(), id)
        .unwrap()
        .unwrap();
    saved.report.validate().unwrap();
    assert_eq!(saved.report.words.len(), 2);
    assert_eq!(saved.report.rejections.len(), 1);
    assert_eq!(saved.report.words[1].confidence, 0.25);
    assert_eq!(saved.key, record.key);
    assert_eq!(saved.artifact, record.artifact.as_ref().unwrap().file);
    let raw = std::fs::read(&saved.artifact.path).unwrap();
    assert_eq!(content_hash(&raw), saved.artifact.sha256);
    #[derive(serde::Deserialize)]
    struct SavedReportProbe {
        complete_evaluation: Box<serde_json::value::RawValue>,
    }
    let probe: SavedReportProbe = serde_json::from_slice(&raw).unwrap();
    assert_eq!(
        saved.report_sha256,
        content_hash(probe.complete_evaluation.get().as_bytes())
    );
    let envelope: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(envelope["strict_response"]["status"], "failed");
    assert_eq!(
        envelope["complete_evaluation"]["words"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    drop(app);
    let db = fixture.root.join("state.sqlite");
    let query_before = saved_review_query_evidence(&db);
    let job_before = linewise_bootstrap::processing_api::command(
        &handle,
        &serde_json::json!({"queue_get":{"request_id":id}}).to_string(),
    )
    .unwrap()
    .unwrap();
    let review = alignment_review_query(&handle, id);
    assert_eq!(review["request_id"], id);
    assert_eq!(review["status"], "available");
    assert_eq!(review["report_sha256"], saved.report_sha256);
    assert_eq!(review["pcm_sha256"], saved.report.binding.pcm.sha256);
    assert_eq!(
        review["sentences_sha256"],
        saved.report.binding.sentences_sha256
    );
    assert_eq!(review["review"]["word_count"], 2);
    assert_eq!(review["review"]["low_word_count"], 1);
    assert_eq!(
        review["review"]["recipe"],
        linewise_core::sentence_timing_review::REVIEW_RECIPE
    );
    assert_eq!(review["review"]["sentences"].as_array().unwrap().len(), 1);
    assert!(review["review"]["sentences"]
        .as_array()
        .unwrap()
        .iter()
        .all(|candidate| candidate["production_accepted"] == false
            && candidate["human_listening_performed"] == false));
    assert_eq!(saved_review_query_evidence(&db), query_before);
    let job_after = linewise_bootstrap::processing_api::command(
        &handle,
        &serde_json::json!({"queue_get":{"request_id":id}}).to_string(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(job_after, job_before);
    assert!(
        serde_json::from_str::<serde_json::Value>(&job_after).unwrap()["requires_native_runtime"]
            .as_bool()
            .unwrap()
    );
    let connection = rusqlite::Connection::open(&db).unwrap();
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM materials", [], |row| row
                .get::<_, u64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM reading_drafts", [], |row| row
                .get::<_, u64>(0))
            .unwrap(),
        1
    );
    assert!(saved_native_prepare_evidence(&db)
        .0
        .iter()
        .any(|(_, bytes)| bytes == &raw));
    let before = saved_native_prepare_evidence(&db);
    let mut changed = fixture.command.clone();
    let ProcessingCommand::NativeTextFile { config, .. } = &mut changed else {
        unreachable!()
    };
    config.evaluation = None;
    assert!(handle
        .enqueue(changed, 200, &ProcessControl::default())
        .is_err());
    assert_eq!(
        handle
            .enqueue(fixture.command, 201, &ProcessControl::default())
            .unwrap(),
        done
    );
    assert_eq!(saved_native_prepare_evidence(&db), before);
    assert_eq!(fixture.native.decode.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.native.align.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.segments.load(Ordering::SeqCst), 1);
    fixture.runtime.shutdown().unwrap();
}

#[test]
fn complete_evaluation_query_and_replay_survive_cold_reopen_without_originals_or_native() {
    let id = "019a0000-0000-7000-8000-000000001861";
    let mut fixture = evaluation_fixture(id);
    let handle = fixture.runtime.handle();
    handle
        .enqueue(fixture.command.clone(), 100, &ProcessControl::default())
        .unwrap();
    let done = futures::executor::block_on(handle.wait(id)).unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
    let app = futures::executor::block_on(handle.lock_app()).unwrap();
    let saved = linewise_bootstrap::native_alignment_report::saved_evaluation(
        app.native_stage_repo().as_ref(),
        id,
    )
    .unwrap()
    .unwrap();
    let saved_bytes = serde_json::to_vec(&saved).unwrap();
    drop(app);
    let db = fixture.root.join("state.sqlite");
    let readonly_before = saved_review_query_evidence(&db);
    let original_review = alignment_review_query(&handle, id);
    assert_eq!(original_review["status"], "available");
    assert_eq!(saved_review_query_evidence(&db), readonly_before);
    let before = saved_native_prepare_evidence(&db);
    fixture.runtime.shutdown().unwrap();
    drop(handle);
    drop(fixture.runtime);
    for name in ["source.txt", "source.wav", "model.onnx"] {
        std::fs::remove_file(fixture.root.join(name)).unwrap();
    }
    fixture.native.unavailable.store(true, Ordering::SeqCst);
    let provider = Arc::new(Segments(fixture.segments.clone()));
    let app = linewise_bootstrap::assemble(
        linewise_bootstrap::defaults::sqlite(&db, provider.clone()).unwrap(),
    );
    let mut runtime = ProcessingRuntime::start_suspended_with_native(
        app,
        "complete-evidence-reopened".into(),
        Arc::new(Platform(fixture.native.clone())),
    )
    .unwrap();
    let handle = runtime.handle();
    futures::executor::block_on(handle.replace_provider(provider)).unwrap();
    let app = futures::executor::block_on(handle.lock_app()).unwrap();
    let stages = app.native_stage_repo();
    let restored =
        linewise_bootstrap::native_alignment_report::saved_evaluation(stages.as_ref(), id)
            .unwrap()
            .unwrap();
    assert_eq!(serde_json::to_vec(&restored).unwrap(), saved_bytes);
    drop(app);
    assert_eq!(alignment_review_query(&handle, id), original_review);
    assert_eq!(saved_review_query_evidence(&db), readonly_before);
    assert_eq!(
        handle
            .enqueue(fixture.command, 200, &ProcessControl::default())
            .unwrap(),
        done
    );
    assert_eq!(
        saved_native_prepare_evidence(&db),
        before,
        "reading the saved report must not add raw, native attempt, or alter stopped evidence"
    );
    assert_eq!(fixture.native.decode.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.native.align.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.segments.load(Ordering::SeqCst), 1);
    // The immutable SQLite raw is authoritative; deleting an output cache is
    // not permission to infer again or lose the already recorded report.
    std::fs::remove_file(&restored.artifact.path).unwrap();
    let without_cache =
        linewise_bootstrap::native_alignment_report::saved_evaluation(stages.as_ref(), id)
            .unwrap()
            .unwrap();
    assert_eq!(serde_json::to_vec(&without_cache).unwrap(), saved_bytes);
    assert_eq!(alignment_review_query(&handle, id), original_review);
    assert_eq!(saved_review_query_evidence(&db), readonly_before);
    assert_eq!(fixture.native.align.load(Ordering::SeqCst), 1);
    assert_eq!(saved_native_prepare_evidence(&db), before);
    runtime.shutdown().unwrap();
}

#[test]
fn alignment_review_query_is_read_only_validated_and_independent_of_the_app_lock() {
    let id = "019a0000-0000-7000-8000-000000001862";
    let mut fixture = evaluation_fixture(id);
    let handle = fixture.runtime.handle();
    handle
        .enqueue(fixture.command.clone(), 100, &ProcessControl::default())
        .unwrap();
    let done = futures::executor::block_on(handle.wait(id)).unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed);
    let db = fixture.root.join("state.sqlite");
    let before = saved_review_query_evidence(&db);
    let available = alignment_review_query(&handle, id);
    assert_eq!(available["status"], "available");
    let absent = "019a0000-0000-7000-8000-000000001869";
    assert!(handle.get(absent).unwrap().is_none());
    assert_eq!(
        alignment_review_query(&handle, absent),
        serde_json::json!({
            "request_id":absent,"status":"not_available","report_sha256":null,
            "pcm_sha256":null,"sentences_sha256":null,"review":null,"confirmations":[]
        })
    );
    assert!(handle.get(absent).unwrap().is_none());
    for malformed in [
        serde_json::json!({"queue_alignment_review":{}}),
        serde_json::json!({"queue_alignment_review":{"request_id":"not-a-uuid"}}),
        serde_json::json!({"queue_alignment_review":{"request_id":id,"accept":true}}),
        serde_json::json!({"queue_alignment_review":{"request_id":[id]}}),
        serde_json::json!({"queue_alignment_review":[]}),
        serde_json::json!({"queue_alignment_review_unknown":{"request_id":id}}),
        serde_json::json!({"queue_alignment_review":{"request_id":id},"queue_get":{"request_id":id}}),
    ] {
        assert!(
            linewise_bootstrap::processing_api::command(&handle, &malformed.to_string()).is_err(),
            "{malformed}"
        );
    }
    assert!(linewise_bootstrap::processing_api::command(&handle, "{bad JSON").is_err());
    assert_eq!(saved_review_query_evidence(&db), before);

    // A faulty implementation must not hang this test while waiting for App:
    // always drop its lock before joining the controlled query thread.
    let app_owner = handle.app();
    let held_app = futures::executor::block_on(app_owner.lock());
    let reader_handle = handle.clone();
    let request = serde_json::json!({"queue_alignment_review":{"request_id":id}}).to_string();
    let (sent, received) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let result = linewise_bootstrap::processing_api::command(&reader_handle, &request);
        let _ = sent.send(());
        result
    });
    let returned_while_locked = received
        .recv_timeout(std::time::Duration::from_secs(2))
        .is_ok();
    drop(held_app);
    let result = reader.join().unwrap().unwrap().unwrap();
    assert!(
        returned_while_locked,
        "saved review must not wait for an unrelated App call"
    );
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&result).unwrap(),
        available
    );
    assert_eq!(saved_review_query_evidence(&db), before);

    let app = futures::executor::block_on(handle.lock_app()).unwrap();
    let stages = app.native_stage_repo();
    let saved = linewise_bootstrap::native_alignment_report::saved_evaluation(stages.as_ref(), id)
        .unwrap()
        .unwrap();
    drop(app);
    let connection = rusqlite::Connection::open(&db).unwrap();
    let original_hash: String = connection.query_row(
        "SELECT record_hash FROM native_stages WHERE request_id=?1 AND stage_id=?2 AND attempt=?3",
        rusqlite::params![id, saved.key.stage_id, saved.key.attempt], |row| row.get(0),
    ).unwrap();
    let corrupt_hash = content_hash(b"controlled corrupt native record checksum");
    assert_eq!(connection.execute(
        "UPDATE native_stages SET record_hash=?1 WHERE request_id=?2 AND stage_id=?3 AND attempt=?4",
        rusqlite::params![corrupt_hash, id, saved.key.stage_id, saved.key.attempt],
    ).unwrap(), 1);
    assert!(
        linewise_bootstrap::processing_api::command(
            &handle,
            &serde_json::json!({"queue_alignment_review":{"request_id":id}}).to_string()
        )
        .is_err(),
        "corrupt saved identity is an error, never absent evidence or a repair request"
    );
    let mut controlled_corruption = before.clone();
    let hashes = &mut controlled_corruption
        .iter_mut()
        .find(|(name, _)| *name == "native_hashes")
        .unwrap()
        .1;
    let changed = hashes
        .iter_mut()
        .find(|hash| hash.as_slice() == original_hash.as_bytes())
        .unwrap();
    *changed = corrupt_hash.as_bytes().to_vec();
    assert_eq!(
        saved_review_query_evidence(&db),
        controlled_corruption,
        "the read endpoint must not heal the fixture or mutate old results"
    );
    // Explicit fixture restoration, never production error recovery.
    assert_eq!(connection.execute(
        "UPDATE native_stages SET record_hash=?1 WHERE request_id=?2 AND stage_id=?3 AND attempt=?4",
        rusqlite::params![original_hash, id, saved.key.stage_id, saved.key.attempt],
    ).unwrap(), 1);
    assert_eq!(saved_review_query_evidence(&db), before);
    assert_eq!(alignment_review_query(&handle, id), available);
    assert_eq!(fixture.native.decode.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.native.align.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.segments.load(Ordering::SeqCst), 1);
    fixture.runtime.shutdown().unwrap();
}

#[test]
fn legacy_python_configuration_and_textfile_json_stay_exactly_unchanged() {
    let old = serde_json::json!({"text_file":{"request":{"idempotency_key":"019a0000-0000-7000-8000-000000001812","source_path":"old.txt","language":"en","audio_path":null},"config":{"python_executable":"python.exe","model_path":"model.pth","job_root":"jobs","decode":null}}});
    let command: ProcessingCommand = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(
        serde_json::to_string(&command).unwrap(),
        r#"{"text_file":{"request":{"idempotency_key":"019a0000-0000-7000-8000-000000001812","source_path":"old.txt","language":"en","audio_path":null},"config":{"python_executable":"python.exe","model_path":"model.pth","job_root":"jobs","decode":null}}}"#
    );
    assert_eq!(serde_json::to_value(command).unwrap(), old);
    let config = serde_json::json!({"model_path":"model.onnx","job_root":"jobs","python_executable":"must-not-sneak-in"});
    assert!(serde_json::from_value::<NativeCtcConfig>(config).is_err());
}

#[test]
fn missing_model_unsupported_language_no_audio_and_stopped_decode_failure_are_real_reading_drafts()
{
    for scenario in [
        "missing_model",
        "unsupported_language",
        "missing_audio",
        "decode_failed",
    ] {
        let root = folder();
        let db = root.join("state.sqlite");
        let text = root.join("original.txt");
        let audio = root.join("original.wav");
        let model = root.join("model.onnx");
        std::fs::write(&text, b"Hello world.").unwrap();
        wave(&audio);
        if scenario != "missing_model" {
            std::fs::write(&model, b"declared model identity only").unwrap();
        }
        let jobs = root.join("alignment");
        std::fs::create_dir(&jobs).unwrap();
        let native = Arc::new(Native {
            decode: AtomicUsize::new(0),
            align: AtomicUsize::new(0),
            unavailable: AtomicBool::new(false),
            decode_failure: AtomicBool::new(scenario == "decode_failed"),
            block_media: AtomicBool::new(false),
            media_path: jobs.join("media"),
        });
        let segments = Arc::new(AtomicUsize::new(0));
        let app = linewise_bootstrap::assemble(
            linewise_bootstrap::defaults::sqlite(&db, Arc::new(Segments(segments.clone())))
                .unwrap(),
        );
        let mut runtime = ProcessingRuntime::start_suspended_with_native(
            app,
            "native-reading-fixture".into(),
            Arc::new(Platform(native.clone())),
        )
        .unwrap();
        let handle = runtime.handle();
        futures::executor::block_on(handle.replace_provider(Arc::new(Segments(segments.clone()))))
            .unwrap();
        let command = ProcessingCommand::NativeTextFile {
            request: TextFileRequest {
                idempotency_key: "019a0000-0000-7000-8000-000000001813".into(),
                source_path: text,
                language: if scenario == "unsupported_language" {
                    "zh"
                } else {
                    "en"
                }
                .into(),
                audio_path: if scenario == "missing_audio" {
                    None
                } else {
                    Some(audio)
                },
            },
            config: NativeCtcConfig {
                evaluation: None,
                acoustic: None,
                model_path: model,
                job_root: jobs,
                decode: None,
            },
        };
        let id = command.request_id().to_owned();
        handle
            .enqueue(command, 100, &ProcessControl::default())
            .unwrap();
        let done = futures::executor::block_on(handle.wait(&id)).unwrap();
        assert_eq!(done.state, TaskLifecycle::Completed, "{scenario}");
        let result: serde_json::Value =
            serde_json::from_slice(done.result.as_ref().unwrap()).unwrap();
        let material = result["material_id"].as_str().unwrap();
        let app = futures::executor::block_on(handle.lock_app()).unwrap();
        let course = app.course(material).unwrap();
        assert!(course.reading_only, "{scenario}");
        assert!(app.media_assets(material).unwrap().is_none());
        assert!(course
            .sentences
            .iter()
            .all(|s| s.start_ms.is_none() && s.end_ms.is_none()));
        drop(app);
        assert_eq!(native.align.load(Ordering::SeqCst), 0);
        assert_eq!(segments.load(Ordering::SeqCst), 0);
        assert_eq!(
            native.decode.load(Ordering::SeqCst),
            usize::from(scenario == "decode_failed")
        );
        runtime.shutdown().unwrap();
    }
}

struct FaultAtSegmentation {
    database: PathBuf,
    request_id: String,
    mode: &'static str,
    model: PathBuf,
}
#[async_trait]
impl RawProvider for FaultAtSegmentation {
    fn identity(&self) -> &str {
        "native-ctc-controlled-fault-v1"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        match self.mode {
            "unknown" => {
                let stores = linewise_storage::SqliteStores::open(&self.database).unwrap();
                let job = stores.queue.get(&self.request_id).unwrap().unwrap();
                let decoded = stores
                    .native_stages
                    .list_for_job(&self.request_id)
                    .unwrap()
                    .into_iter()
                    .find(|s| matches!(s.request.operation, NativeStageOperation::Decode { .. }))
                    .unwrap();
                let pcm = decoded.artifact.unwrap().file;
                let model = stores
                    .native_stages
                    .alignment_model(&self.request_id)
                    .unwrap()
                    .unwrap()
                    .model;
                let request = linewise_core::native_stage::NativeStageRequest::new(
                    content_hash(b"native-text-align-onnx-v1"),
                    NativeStageOperation::Align {
                        evaluation: None,
                        acoustic: None,
                        pcm,
                        model,
                        sentences: vec!["Hello world.".into()],
                        language: "en".into(),
                    },
                )
                .unwrap();
                let permit = stores
                    .native_stages
                    .permit(
                        job.worker.as_ref().unwrap(),
                        &self.request_id,
                        job.generation,
                        &request,
                        "controlled-old-unknown",
                        self.database
                            .parent()
                            .unwrap()
                            .join("unknown-output.json")
                            .to_str()
                            .unwrap(),
                    )
                    .unwrap();
                stores
                    .native_stages
                    .mark_running(&permit.key, permit.revision)
                    .unwrap();
            }
            "storage" => {
                rusqlite::Connection::open(&self.database)
                    .unwrap()
                    .execute_batch("ALTER TABLE native_stages RENAME TO native_stages_unavailable")
                    .unwrap();
            }
            "missing_model" => {
                std::fs::remove_file(&self.model).unwrap();
            }
            _ => unreachable!(),
        }
        Ok(br#"{"sentences":["Hello world."]}"#.to_vec())
    }
}
#[test]
fn unknown_alignment_and_native_storage_failure_cannot_finish_but_fresh_missing_model_is_saved_unsupported(
) {
    for mode in ["unknown", "storage", "missing_model"] {
        let root = folder();
        let db = root.join("state.sqlite");
        let text = root.join("original.txt");
        let audio = root.join("original.wav");
        let model = root.join("model.onnx");
        std::fs::write(&text, b"Hello world.").unwrap();
        wave(&audio);
        std::fs::write(&model, b"admitted identity fixture").unwrap();
        let jobs = root.join("alignment");
        std::fs::create_dir(&jobs).unwrap();
        let native = Arc::new(Native {
            decode: AtomicUsize::new(0),
            align: AtomicUsize::new(0),
            unavailable: AtomicBool::new(false),
            decode_failure: AtomicBool::new(false),
            block_media: AtomicBool::new(false),
            media_path: jobs.join("media"),
        });
        let platform: Arc<dyn NativeAudioPlatform> = Arc::new(Platform(native.clone()));
        let request = TextFileRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000001814".into(),
            source_path: text,
            language: "en".into(),
            audio_path: Some(audio),
        };
        let config = NativeCtcConfig {
            evaluation: None,
            acoustic: None,
            model_path: model.clone(),
            job_root: jobs,
            decode: None,
        };
        let semantic = Arc::new(FaultAtSegmentation {
            database: db.clone(),
            request_id: request.idempotency_key.clone(),
            mode,
            model,
        });
        let mut app = linewise_bootstrap::assemble(
            linewise_bootstrap::defaults::sqlite(&db, semantic).unwrap(),
        );
        let ingress = linewise_bootstrap::processing_queue::QueueIngress::from_app(&app)
            .with_native_platform(platform.clone());
        ingress
            .enqueue(
                ProcessingCommand::NativeTextFile {
                    request: request.clone(),
                    config: config.clone(),
                },
                100,
                &ProcessControl::default(),
            )
            .unwrap();
        let _worker = linewise_bootstrap::processing_queue::ProcessingWorker::open(
            &ingress,
            "controlled-native-failure".into(),
        )
        .unwrap();
        // Controlled repository fixture: the real worker above retains the OS
        // lock. Read its actual durable lease, rather than exposing a private
        // production getter or manufacturing a different worker/exit receipt.
        let lease = rusqlite::Connection::open(&db)
            .unwrap()
            .query_row(
                "SELECT owner_id,term FROM processing_worker WHERE singleton=1",
                [],
                |r| {
                    Ok(linewise_core::processing_queue::WorkerLease {
                        owner_id: r.get(0)?,
                        term: r.get(1)?,
                    })
                },
            )
            .unwrap();
        assert_eq!(lease.owner_id, "controlled-native-failure");
        let job = app
            .processing_queue_repo()
            .claim_next(&lease)
            .unwrap()
            .unwrap();
        let outcome =
            futures::executor::block_on(linewise_bootstrap::native_alignment::import_text(
                &mut app,
                request.clone(),
                config,
                &job,
                platform,
                101,
            ));
        let conn = rusqlite::Connection::open(&db).unwrap();
        if mode == "missing_model" {
            let result = outcome.unwrap();
            assert!(app.course(&result.material_id).unwrap().reading_only);
            let saved:i64=conn.query_row("SELECT COUNT(*) FROM raw_responses WHERE CAST(bytes AS TEXT) LIKE '%alignment_model_unavailable%'",[],|r|r.get(0)).unwrap();
            assert_eq!(saved, 1);
        } else {
            assert!(outcome.is_err(), "{mode}");
            let drafts: i64 = conn
                .query_row("SELECT COUNT(*) FROM reading_drafts", [], |r| r.get(0))
                .unwrap();
            assert_eq!(drafts, 0, "{mode}");
            for table in ["file_commands", "processing_commands", "idempotency_keys"] {
                let n: i64 = conn
                    .query_row(
                        &format!("SELECT COUNT(*) FROM {table} WHERE result IS NOT NULL"),
                        [],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert_eq!(n, 0, "{mode}/{table}");
            }
        }
        assert_eq!(native.align.load(Ordering::SeqCst), 0);
        assert_eq!(native.decode.load(Ordering::SeqCst), 1);
        let report = linewise_bootstrap::native_alignment_report::saved_evaluation(
            app.native_stage_repo().as_ref(),
            &request.idempotency_key,
        );
        if mode == "storage" {
            assert!(
                report.is_err(),
                "unavailable native storage is an error, not an absent report"
            );
        } else {
            assert!(
                report.unwrap().is_none(),
                "missing stopped alignment artifact is absence, not an instruction to retry"
            );
        }
    }
}

fn timing_query(
    handle: &linewise_bootstrap::processing_runtime::ProcessingHandle,
    value: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let json = linewise_bootstrap::processing_api::command(handle, &value.to_string())?
        .ok_or("shared command not handled")?;
    serde_json::from_str(&json).map_err(|error| error.to_string())
}
fn timing_binding(id: &str, review: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({"source_request_id":id,"report_sha256":review["report_sha256"],
        "pcm_sha256":review["pcm_sha256"],"sentences_sha256":review["sentences_sha256"],
        "review_recipe":review["review"]["recipe"]})
}

#[test]
fn alignment_audition_and_user_decisions_replay_without_mutating_the_source_course() {
    let id = "019a0000-0000-7000-8000-000000001900";
    let mut fixture = OfflineTextFixture::new("Hello soft world.", id);
    fixture.config.evaluation = Some(NativeAlignmentEvaluation::CompleteWordsV1);
    let (mut runtime, handle) =
        fixture.start(fixture.app("audition-no-cloud"), "audition-no-cloud-b");
    handle
        .enqueue(fixture.command(), 100, &ProcessControl::default())
        .unwrap();
    let done = futures::executor::block_on(handle.wait(id)).unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed);
    let before = saved_native_prepare_evidence(&fixture.root.join("state.sqlite"));
    let report = alignment_review_query(&handle, id);
    assert!(
        report["review"]["sentences"][0]["eligible_for_listening_confirmation"]
            .as_bool()
            .unwrap()
    );
    let binding = timing_binding(id, &report);
    let opened = timing_query(
        &handle,
        serde_json::json!({"queue_alignment_audition_open":{
        "binding":binding,"sentence_index":0}}),
    )
    .unwrap();
    let audition_id = opened["view"]["material_id"].as_str().unwrap().to_owned();
    assert!(audition_id.starts_with("alignment-audition:"));
    assert_eq!(opened["view"]["playing"], false);
    assert_eq!(opened["view"]["progress_dirty"], false);
    let playing = timing_query(
        &handle,
        serde_json::json!({"queue_alignment_audition_intent":{
        "audition_id":audition_id,"intent":{"play":{}}}}),
    )
    .unwrap();
    assert_eq!(playing["playing"], true);
    let ended=timing_query(&handle,serde_json::json!({"queue_alignment_audition_intent":{
        "audition_id":audition_id,"intent":{"ended":{"generation":playing["generation"],"play_until_ms":playing["play_until_ms"]}}}})).unwrap();
    assert_eq!(ended["playing"], false);
    assert_eq!(ended["progress_dirty"], false);
    let again = timing_query(
        &handle,
        serde_json::json!({"queue_alignment_audition_select":{
        "audition_id":audition_id,"sentence_index":0}}),
    )
    .unwrap();
    assert_eq!(again["playing"], false);
    assert_eq!(again["position_ms"], opened["view"]["start_ms"]);
    assert!(timing_query(
        &handle,
        serde_json::json!({"queue_alignment_audition_intent":{
        "audition_id":audition_id,"intent":{"mode":{"mode":"continuous"}}}})
    )
    .is_err());
    assert_eq!(
        saved_native_prepare_evidence(&fixture.root.join("state.sqlite")),
        before
    );
    let candidate = &report["review"]["sentences"][0];
    let mut request = serde_json::json!({
        "request_id":"019a0000-0000-7000-8000-000000001901","binding":binding,
        "sentence_index":0,"start_ms":candidate["start_ms"],"end_ms":candidate["end_ms"],
        "decision":"accept","listened":false,"now_ms":100
    });
    assert!(timing_query(
        &handle,
        serde_json::json!({"queue_confirm_alignment_timing":{"request":request}})
    )
    .is_err());
    request["listened"] = true.into();
    let accepted = timing_query(
        &handle,
        serde_json::json!({"queue_confirm_alignment_timing":{"request":request}}),
    )
    .unwrap();
    assert_eq!(accepted["word_timing_verified"], false);
    assert_eq!(
        timing_query(
            &handle,
            serde_json::json!({"queue_confirm_alignment_timing":{"request":request}})
        )
        .unwrap(),
        accepted
    );
    let mut changed = request.clone();
    changed["end_ms"] = 900.into();
    assert!(timing_query(
        &handle,
        serde_json::json!({"queue_confirm_alignment_timing":{"request":changed}})
    )
    .is_err());
    let mut rejected = request.clone();
    rejected["request_id"] = "019a0000-0000-7000-8000-000000001902".into();
    rejected["decision"] = "reject".into();
    rejected["listened"] = false.into();
    rejected["now_ms"] = 99.into();
    let rejected_receipt = timing_query(
        &handle,
        serde_json::json!({"queue_confirm_alignment_timing":{"request":rejected}}),
    )
    .unwrap();
    assert_eq!(
        alignment_review_query(&handle, id)["confirmations"],
        serde_json::json!([rejected_receipt])
    );
    for _ in 0..2 {
        timing_query(
            &handle,
            serde_json::json!({"queue_alignment_audition_close":{"audition_id":audition_id}}),
        )
        .unwrap();
    }
    assert!(timing_query(
        &handle,
        serde_json::json!({"queue_alignment_audition_intent":{
        "audition_id":audition_id,"intent":{"play":{}}}})
    )
    .is_err());
    assert_eq!(handle.get(id).unwrap().unwrap(), done);
    let app = futures::executor::block_on(handle.lock_app()).unwrap();
    let result: serde_json::Value = serde_json::from_slice(done.result.as_ref().unwrap()).unwrap();
    assert!(
        app.course(result["material_id"].as_str().unwrap())
            .unwrap()
            .reading_only
    );
    let saved = linewise_bootstrap::native_alignment_report::saved_evaluation(
        app.native_stage_repo().as_ref(),
        id,
    )
    .unwrap()
    .unwrap();
    let pcm = saved.pcm.path.clone();
    drop(app);
    runtime.shutdown().unwrap();
    drop(handle);
    drop(runtime);
    for path in [
        &fixture.request.source_path,
        fixture.request.audio_path.as_ref().unwrap(),
        &fixture.config.model_path,
    ] {
        std::fs::remove_file(path).unwrap();
    }
    std::fs::remove_file(pcm).unwrap();
    fixture.native.unavailable.store(true, Ordering::SeqCst);
    let (mut runtime, handle) =
        fixture.start(fixture.app("audition-reopened"), "audition-reopened-b");
    assert_eq!(
        timing_query(
            &handle,
            serde_json::json!({"queue_confirm_alignment_timing":{"request":request}})
        )
        .unwrap(),
        accepted
    );
    assert_eq!(
        alignment_review_query(&handle, id)["confirmations"],
        serde_json::json!([rejected_receipt])
    );
    assert!(timing_query(
        &handle,
        serde_json::json!({"queue_alignment_audition_open":{"binding":binding,"sentence_index":0}})
    )
    .is_err());
    assert_eq!(fixture.native.align.load(Ordering::SeqCst), 1);
    assert_eq!(
        saved_native_prepare_evidence(&fixture.root.join("state.sqlite")),
        before
    );
    runtime.shutdown().unwrap();
}

#[test]
fn changed_pcm_disables_audition_without_losing_report_or_allowing_weak_edge_acceptance() {
    let id = "019a0000-0000-7000-8000-000000001910";
    let mut fixture = evaluation_fixture(id);
    let handle = fixture.runtime.handle();
    handle
        .enqueue(fixture.command.clone(), 100, &ProcessControl::default())
        .unwrap();
    let done = futures::executor::block_on(handle.wait(id)).unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed);
    let before = saved_native_prepare_evidence(&fixture.root.join("state.sqlite"));
    let report = alignment_review_query(&handle, id);
    let binding = timing_binding(id, &report);
    assert_eq!(
        report["review"]["sentences"][0]["eligible_for_listening_confirmation"],
        false
    );
    let app = futures::executor::block_on(handle.lock_app()).unwrap();
    let saved = linewise_bootstrap::native_alignment_report::saved_evaluation(
        app.native_stage_repo().as_ref(),
        id,
    )
    .unwrap()
    .unwrap();
    drop(app);
    let mut bytes = std::fs::read(&saved.pcm.path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(&saved.pcm.path, bytes).unwrap();
    assert!(timing_query(
        &handle,
        serde_json::json!({"queue_alignment_audition_open":{"binding":binding,"sentence_index":0}})
    )
    .is_err());
    assert_eq!(alignment_review_query(&handle, id), report);
    let candidate = &report["review"]["sentences"][0];
    let mut request = serde_json::json!({"request_id":"019a0000-0000-7000-8000-000000001911",
        "binding":binding,"sentence_index":0,"start_ms":candidate["start_ms"],"end_ms":candidate["end_ms"],
        "decision":"accept","listened":true,"now_ms":100});
    assert!(timing_query(
        &handle,
        serde_json::json!({"queue_confirm_alignment_timing":{"request":request}})
    )
    .is_err());
    request["decision"] = "reject".into();
    request["listened"] = false.into();
    let rejected = timing_query(
        &handle,
        serde_json::json!({"queue_confirm_alignment_timing":{"request":request}}),
    )
    .unwrap();
    assert_eq!(rejected["request"], request);
    assert_eq!(handle.get(id).unwrap().unwrap(), done);
    assert_eq!(fixture.native.align.load(Ordering::SeqCst), 1);
    assert_eq!(
        saved_native_prepare_evidence(&fixture.root.join("state.sqlite")),
        before
    );
    fixture.runtime.shutdown().unwrap();
}

#[test]
fn confirmed_course_publication_uses_saved_evidence_and_replays_after_files_are_missing() {
    use linewise_app::playback::PlaybackIntent;
    let id = "019a0000-0000-7000-8000-000000001920";
    let mut fixture = OfflineTextFixture::new("Hello soft world.", id);
    fixture.config.evaluation = Some(NativeAlignmentEvaluation::CompleteWordsV1);
    let (mut runtime, handle) =
        fixture.start(fixture.app("publish-no-cloud"), "publish-no-cloud-b");
    handle
        .enqueue(fixture.command(), 100, &ProcessControl::default())
        .unwrap();
    let done = futures::executor::block_on(handle.wait(id)).unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed);
    let original: serde_json::Value =
        serde_json::from_slice(done.result.as_ref().unwrap()).unwrap();
    let before = saved_native_prepare_evidence(&fixture.root.join("state.sqlite"));
    let review = alignment_review_query(&handle, id);
    let binding = timing_binding(id, &review);
    let candidate = &review["review"]["sentences"][0];
    let accept_id = "019a0000-0000-7000-8000-000000001921";
    let request = serde_json::json!({"request_id":"019a0000-0000-7000-8000-000000001922",
        "binding":binding,"confirmation_request_ids":[accept_id],"now_ms":102});
    let create = |request: &serde_json::Value| serde_json::json!({"queue_create_alignment_course":{"request":request}});
    assert!(timing_query(&handle, create(&request)).is_err());
    timing_query(
        &handle,
        serde_json::json!({"queue_confirm_alignment_timing":{"request":{
        "request_id":accept_id,"binding":binding,"sentence_index":0,
        "start_ms":candidate["start_ms"],"end_ms":candidate["end_ms"],
        "decision":"accept","listened":true,"now_ms":101}}}),
    )
    .unwrap();
    let published = timing_query(&handle, create(&request)).unwrap();
    let material_id = published["material_id"].as_str().unwrap().to_owned();
    assert_ne!(material_id, original["material_id"].as_str().unwrap());
    assert_eq!(published["plan"]["complete_source_coverage"], true);
    assert_eq!(
        published["plan"]["sentences"][0]["production_accepted"],
        false
    );
    assert_eq!(timing_query(&handle, create(&request)).unwrap(), published);
    let app = futures::executor::block_on(handle.lock_app()).unwrap();
    assert!(
        app.course(original["material_id"].as_str().unwrap())
            .unwrap()
            .reading_only
    );
    let course = app.course(&material_id).unwrap();
    assert!(!course.reading_only);
    assert_eq!(course.sentences[0].raw_text, "Hello soft world.");
    assert!(course.sentences[0]
        .raw_text_spans
        .iter()
        .all(|span| span.start_ms.is_none() && span.end_ms.is_none()));
    let initial = app
        .playback(&material_id, PlaybackIntent::Snapshot {})
        .unwrap();
    assert!(initial.audio_path.is_some());
    app.playback(
        &material_id,
        PlaybackIntent::Mode {
            mode: linewise_core::playback::PlaybackMode::Intensive,
        },
    )
    .unwrap();
    let playing = app.playback(&material_id, PlaybackIntent::Play {}).unwrap();
    assert!(playing.playing);
    let stopped = app
        .playback(
            &material_id,
            PlaybackIntent::Ended {
                generation: playing.generation,
                play_until_ms: playing.play_until_ms.unwrap(),
            },
        )
        .unwrap();
    assert!(!stopped.playing);
    let saved = linewise_bootstrap::native_alignment_report::saved_evaluation(
        app.native_stage_repo().as_ref(),
        id,
    )
    .unwrap()
    .unwrap();
    let pcm = saved.pcm.path;
    drop(app);
    assert_eq!(handle.get(id).unwrap().unwrap(), done);
    assert_eq!(
        saved_native_prepare_evidence(&fixture.root.join("state.sqlite")),
        before
    );
    let pcm_before = std::fs::read(&pcm).unwrap();
    let removed = timing_query(
        &handle,
        serde_json::json!({"queue_delete":{
            "request_id":id,"expected_revision":done.revision
        }}),
    )
    .unwrap();
    assert_eq!(removed["deleted"], true);
    assert_eq!(removed["cleanup_pending"], 0);
    assert!(
        removed["retained_files"].as_u64().unwrap() > 0,
        "the course-referenced PCM must be an actually protected cleanup candidate"
    );
    assert!(handle.get(id).unwrap().is_none());
    assert_eq!(std::fs::read(&pcm).unwrap(), pcm_before);
    for source in [
        &fixture.request.source_path,
        fixture.request.audio_path.as_ref().unwrap(),
        &fixture.config.model_path,
    ] {
        assert!(
            source.is_file(),
            "task removal must not delete external sources or models"
        );
    }
    let app = futures::executor::block_on(handle.lock_app()).unwrap();
    assert_eq!(app.library().unwrap().len(), 2);
    assert!(!app.course(&material_id).unwrap().reading_only);
    assert!(app
        .playback(&material_id, PlaybackIntent::Snapshot {})
        .unwrap()
        .audio_path
        .is_some());
    drop(app);
    runtime.shutdown().unwrap();
    drop(handle);
    drop(runtime);
    for path in [
        &fixture.request.source_path,
        fixture.request.audio_path.as_ref().unwrap(),
        &fixture.config.model_path,
    ] {
        std::fs::remove_file(path).unwrap();
    }
    std::fs::remove_file(pcm).unwrap();
    fixture.native.unavailable.store(true, Ordering::SeqCst);
    let (mut runtime, handle) = fixture.start(fixture.app("publish-reopen"), "publish-reopen-b");
    assert_eq!(timing_query(&handle, create(&request)).unwrap(), published);
    let app = futures::executor::block_on(handle.lock_app()).unwrap();
    assert!(!app.course(&material_id).unwrap().reading_only);
    assert!(
        app.course(original["material_id"].as_str().unwrap())
            .unwrap()
            .reading_only
    );
    drop(app);
    assert_eq!(fixture.native.align.load(Ordering::SeqCst), 1);
    assert_eq!(
        saved_native_prepare_evidence(&fixture.root.join("state.sqlite")),
        before
    );
    runtime.shutdown().unwrap();
}
