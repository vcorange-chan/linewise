//! Private JNI transport for the shared ORT alignment runtime. No queue,
//! subtitle validation, retry policy or Android lifecycle authority lives here.
use linewise_media::ctc_onnx::CtcCancellation;
#[cfg(any(target_os = "android", test))]
use linewise_media::{
    ctc_onnx::{OnnxCtcConfig, OnnxCtcError, OnnxCtcRuntime},
    vad_onnx::{refine_alignment_raw, SileroConfig},
};
#[cfg(any(target_os = "android", test))]
use std::path::{Path, PathBuf};
#[cfg(any(target_os = "android", test))]
use std::sync::OnceLock;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Slot {
    cancel: Arc<CtcCancellation>,
    started: bool,
    running: bool,
    returned: bool,
}
#[derive(Default)]
struct Registry(Mutex<BTreeMap<i64, Slot>>);
impl Registry {
    fn begin(&self, job: i64) -> Result<Arc<CtcCancellation>, &'static str> {
        if job <= 0 {
            return Err("ctc_invalid_job");
        }
        let mut slots = self.0.lock().map_err(|_| "ctc_registry_unavailable")?;
        let slot = slots.entry(job).or_default();
        if slot.started {
            return Err("ctc_duplicate_job");
        }
        slot.started = true;
        slot.running = true;
        Ok(slot.cancel.clone())
    }
    fn cancel(&self, job: i64) -> Result<(), &'static str> {
        if job <= 0 {
            return Err("ctc_invalid_job");
        }
        let cancel = {
            let mut slots = self.0.lock().map_err(|_| "ctc_registry_unavailable")?;
            slots.entry(job).or_default().cancel.clone()
        };
        cancel.cancel().map_err(|_| "ctc_cancel_failed")
    }
    fn finish(&self, job: i64) -> Result<(), &'static str> {
        let mut slots = self.0.lock().map_err(|_| "ctc_registry_unavailable")?;
        let slot = slots.get_mut(&job).ok_or("ctc_unknown_job")?;
        if !slot.running {
            return Err("ctc_job_not_running");
        }
        slot.running = false;
        slot.returned = true;
        Ok(())
    }
    fn release(&self, job: i64, invoked: bool) -> Result<(), &'static str> {
        if job <= 0 {
            return Err("ctc_invalid_job");
        }
        let mut slots = self.0.lock().map_err(|_| "ctc_registry_unavailable")?;
        match slots.get(&job) {
            Some(slot)
                if slot.running || (invoked && !slot.returned) || (!invoked && slot.started) =>
            {
                return Err("ctc_exit_unconfirmed")
            }
            None if invoked => return Err("ctc_exit_unconfirmed"),
            _ => {}
        }
        slots.remove(&job);
        Ok(())
    }
}
#[cfg(any(target_os = "android", test))]
static REGISTRY: OnceLock<Registry> = OnceLock::new();
#[cfg(any(target_os = "android", test))]
fn registry() -> &'static Registry {
    REGISTRY.get_or_init(Registry::default)
}

/// Shared native orchestration, also compiled by host controls. The CTC session
/// is consumed before the optional VAD session starts; cancellation/exit remain
/// owned by the caller's existing single registry slot.
#[cfg(any(target_os = "android", test))]
fn alignment_raw(
    config: &OnnxCtcConfig,
    pcm: &Path,
    sentences: &[String],
    language: &str,
    acoustic: Option<&(SileroConfig, PathBuf)>,
    cancel: &CtcCancellation,
) -> Result<Vec<u8>, OnnxCtcError> {
    let raw = OnnxCtcRuntime::open(config, cancel)?
        .align_segments_raw(pcm, sentences, language, cancel)?;
    match acoustic {
        Some((vad, evidence)) => {
            refine_alignment_raw(&config.runtime_library, vad, pcm, &raw, evidence, cancel)
        }
        None => Ok(raw),
    }
}

/// Only the explicit complete-words JNI path accepts this original Rust
/// permit. None keeps the old argument/return transport unchanged.
#[cfg(any(target_os = "android", test))]
fn complete_words_permit(
    json: &str,
    model: &Path,
    model_hash: &str,
    pcm: &Path,
    language: &str,
    sentences: &[String],
) -> Result<linewise_core::native_stage::NativeStageRecord, &'static str> {
    use linewise_core::native_stage::{
        NativeAlignmentEvaluation, NativeStageOperation, NativeStageRecord, NativeStageState,
    };
    if json.len() > 16 * 1024 * 1024 {
        return Err("ctc_invalid_complete_permit");
    }
    let permit: NativeStageRecord =
        serde_json::from_str(json).map_err(|_| "ctc_invalid_complete_permit")?;
    permit
        .validate()
        .map_err(|_| "ctc_invalid_complete_permit")?;
    if let NativeStageOperation::AcousticOnly {
        pcm: declared_pcm,
        acoustic,
        subtitle_json,
        ..
    } = &permit.request.operation
    {
        if !matches!(
            permit.state,
            NativeStageState::Permitted | NativeStageState::Running | NativeStageState::Cancelling
        ) || Path::new(&declared_pcm.path) != pcm
            || Path::new(&acoustic.model.path) != model
            || acoustic.model.sha256 != model_hash
            || language != "und"
            || sentences != std::slice::from_ref(subtitle_json)
        {
            return Err("silero_permit_changed");
        }
        return Ok(permit);
    }
    let NativeStageOperation::Align {
        pcm: declared_pcm,
        model: declared_model,
        language: declared_language,
        sentences: declared_sentences,
        evaluation:
            Some(
                NativeAlignmentEvaluation::CompleteWordsV1
                | NativeAlignmentEvaluation::SentenceBoundariesV2 { .. },
            ),
        ..
    } = &permit.request.operation
    else {
        return Err("ctc_complete_policy_changed");
    };
    if !matches!(
        permit.state,
        NativeStageState::Permitted | NativeStageState::Running | NativeStageState::Cancelling
    ) || Path::new(&declared_pcm.path) != pcm
        || Path::new(&declared_model.path) != model
        || declared_model.sha256 != model_hash
        || declared_language != language
        || declared_sentences != sentences
    {
        return Err("ctc_complete_permit_changed");
    }
    Ok(permit)
}
#[cfg(any(target_os = "android", test))]
fn complete_alignment_raw(
    config: &OnnxCtcConfig,
    pcm: &Path,
    sentences: &[String],
    language: &str,
    acoustic: Option<&(SileroConfig, PathBuf)>,
    cancel: &CtcCancellation,
    permit: &linewise_core::native_stage::NativeStageRecord,
) -> Result<Vec<u8>, OnnxCtcError> {
    use linewise_core::native_stage::NativeStageOperation;
    if cancel.is_cancelled() {
        return Err(OnnxCtcError::Cancelled);
    }
    if matches!(
        permit.request.operation,
        NativeStageOperation::AcousticOnly { .. }
    ) {
        return linewise_bootstrap::native_semantic_audio::acoustic_only_raw(
            &config.runtime_library,
            permit,
            cancel,
        );
    }
    let NativeStageOperation::Align {
        pcm: declared,
        model,
        ..
    } = &permit.request.operation
    else {
        return Err(OnnxCtcError::Invalid("ctc_complete_permit_changed"));
    };
    if std::fs::metadata(&config.model_path)?.len() != model.byte_len {
        return Err(OnnxCtcError::Invalid("ctc_onnx_model_changed"));
    }
    if std::fs::metadata(pcm)?.len() != declared.byte_len
        || linewise_media::checksum::file_sha256(
            pcm,
            &linewise_media::process::ProcessControl::default(),
        )
        .map_err(|_| OnnxCtcError::Invalid("ctc_onnx_audio_unreadable"))?
            != declared.sha256
    {
        return Err(OnnxCtcError::Invalid("ctc_onnx_audio_changed"));
    }
    if cancel.is_cancelled() {
        return Err(OnnxCtcError::Cancelled);
    }
    // Consume the shared ORT session before optional VAD opens. Every report
    // remains bound to this unchanged source PCM/model/text and original permit.
    let attempt = OnnxCtcRuntime::open(config, cancel)
        .and_then(|session| session.align_segments_raw_evaluated(pcm, sentences, language, cancel));
    let (mut strict, report, failure) = match attempt {
        Ok(attempt) => (
            attempt.strict.raw,
            attempt.complete_evaluation,
            attempt.evaluation_failure,
        ),
        Err(OnnxCtcError::Cancelled) => return Err(OnnxCtcError::Cancelled),
        Err(error) => (
            serde_json::to_vec(
                &serde_json::json!({"status":"failed","subtitle":null,"reason":error.code()}),
            )?,
            None,
            Some(error.code().into()),
        ),
    };
    if matches!(
        permit.request.operation,
        linewise_core::native_stage::NativeStageOperation::Align {
            evaluation: Some(
                linewise_core::native_stage::NativeAlignmentEvaluation::SentenceBoundariesV2 { .. }
            ),
            ..
        }
    ) {
        // The original Rust permit binds the acoustic model, not JVM arguments.
        return linewise_bootstrap::native_semantic_audio::encode_sentence_boundaries(
            permit,
            crate::android_audio_platform::sentence_boundaries_recipe_hash(),
            &config.runtime_library,
            pcm,
            strict,
            report,
            failure,
            cancel,
        )
        .map_err(OnnxCtcError::Runtime);
    }
    if let Some((vad, evidence)) = acoustic {
        strict =
            refine_alignment_raw(&config.runtime_library, vad, pcm, &strict, evidence, cancel)?;
    }
    linewise_bootstrap::native_semantic_audio::encode_complete_words(
        permit, strict, report, failure,
    )
    .map_err(OnnxCtcError::Json)
}

#[cfg(any(target_os = "android", test))]
fn acoustic_transport(
    json: &str,
    evidence: &str,
) -> Result<Option<(SileroConfig, PathBuf)>, &'static str> {
    if json.is_empty() {
        return Ok(None);
    }
    if json.len() > 64 * 1024 || evidence.is_empty() || evidence.len() > 32 * 1024 {
        return Err("ctc_invalid_acoustic_transport");
    }
    let value: linewise_core::native_stage::NativeAcousticConfig =
        serde_json::from_str(json).map_err(|_| "ctc_invalid_acoustic_transport")?;
    if !value.model.validate() || value.policy.validate().is_err() {
        return Err("ctc_invalid_acoustic_transport");
    }
    Ok(Some((
        SileroConfig {
            model_path: PathBuf::from(value.model.path),
            model_sha256: value.model.sha256,
            policy: value.policy,
        },
        PathBuf::from(evidence),
    )))
}

// Host controls type-check this exact JNI argument/return transport too. They
// never call these exports or load a model; Android's AAR binding stays gated.
#[cfg(any(target_os = "android", test))]
mod android {
    use super::*;
    use jni::{
        objects::{JClass, JString},
        sys::{jboolean, jbyteArray, jlong},
        JNIEnv,
    };
    use linewise_media::ctc_onnx::inspect_model;

    fn text(env: &mut JNIEnv<'_>, input: JString<'_>) -> Result<String, &'static str> {
        env.get_string(&input)
            .map(Into::into)
            .map_err(|_| "ctc_invalid_transport")
    }
    fn error(env: &mut JNIEnv<'_>, code: &'static str) {
        // Exception bodies contain stable codes, never model paths or text.
        if !env.exception_check().unwrap_or(true) {
            let _ = env.throw_new("java/lang/IllegalStateException", code);
        }
    }
    fn failed(code: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({"status":"failed", "subtitle":null,"reason":code}))
            .expect("constant alignment response is serializable")
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_linewise_media_LocalCtc_bindRuntimeNative(
        mut env: JNIEnv<'_>,
        _: JClass<'_>,
        path: JString<'_>,
        hash: JString<'_>,
    ) {
        let result: Result<(), &'static str> = (|| {
            let path = text(&mut env, path)?;
            let hash = text(&mut env, hash)?;
            #[cfg(target_os = "android")]
            {
                linewise_media::ctc_onnx::bind_android_runtime(Path::new(&path), &hash)
                    .map_err(|_| "ctc_runtime_binding_failed")
            }
            #[cfg(not(target_os = "android"))]
            {
                let _ = (path, hash);
                Err("ctc_runtime_binding_unavailable")
            }
        })();
        if let Err(code) = result {
            error(&mut env, code);
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_linewise_media_LocalCtc_inspectNative(
        mut env: JNIEnv<'_>,
        _: JClass<'_>,
        path: JString<'_>,
    ) -> jboolean {
        let valid = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let path = text(&mut env, path)?;
            Ok::<_, &'static str>(inspect_model(Path::new(&path), None).is_ok())
        }))
        .ok()
        .and_then(Result::ok)
        .unwrap_or(false);
        if valid {
            jni::sys::JNI_TRUE
        } else {
            jni::sys::JNI_FALSE
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_linewise_media_LocalCtc_cancelNative(
        mut env: JNIEnv<'_>,
        _: JClass<'_>,
        job: jlong,
    ) {
        if let Err(code) = registry().cancel(job) {
            error(&mut env, code);
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_linewise_media_LocalCtc_releaseNative(
        mut env: JNIEnv<'_>,
        _: JClass<'_>,
        job: jlong,
        invoked: jboolean,
    ) {
        if let Err(code) = registry().release(job, invoked != 0) {
            error(&mut env, code);
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_linewise_media_LocalCtc_alignCompleteWordsNative(
        mut env: JNIEnv<'_>,
        _: JClass<'_>,
        job: jlong,
        runtime: JString<'_>,
        model: JString<'_>,
        model_hash: JString<'_>,
        pcm: JString<'_>,
        language: JString<'_>,
        sentences: JString<'_>,
        acoustic: JString<'_>,
        ctc_evidence: JString<'_>,
        record_json: JString<'_>,
    ) -> jbyteArray {
        let cancel = match registry().begin(job) {
            Ok(cancel) => cancel,
            Err(code) => {
                error(&mut env, code);
                return std::ptr::null_mut();
            }
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let runtime = PathBuf::from(text(&mut env, runtime)?);
            let model = PathBuf::from(text(&mut env, model)?);
            let model_hash = text(&mut env, model_hash)?;
            let pcm = PathBuf::from(text(&mut env, pcm)?);
            let language = text(&mut env, language)?;
            let sentences_json = text(&mut env, sentences)?;
            let acoustic = text(&mut env, acoustic)?;
            let evidence = text(&mut env, ctc_evidence)?;
            let record_json = text(&mut env, record_json)?;
            if sentences_json.len() > 16 * 1024 * 1024 {
                return Err("ctc_invalid_transport");
            }
            let sentences: Vec<String> =
                serde_json::from_str(&sentences_json).map_err(|_| "ctc_invalid_transport")?;
            if sentences.is_empty() || sentences.iter().any(|s| s.is_empty()) {
                return Err("ctc_invalid_transport");
            }
            let permit = complete_words_permit(
                &record_json,
                &model,
                &model_hash,
                &pcm,
                &language,
                &sentences,
            )?;
            // Acoustic transport must be the same optional policy in the permit.
            if let linewise_core::native_stage::NativeStageOperation::Align {
                acoustic: expected,
                ..
            } = &permit.request.operation
            {
                let supplied: Option<linewise_core::native_stage::NativeAcousticConfig> =
                    if acoustic.is_empty() {
                        None
                    } else {
                        Some(
                            serde_json::from_str(&acoustic)
                                .map_err(|_| "ctc_invalid_acoustic_transport")?,
                        )
                    };
                if expected != &supplied {
                    return Err("ctc_complete_acoustic_changed");
                }
            }
            let acoustic = acoustic_transport(&acoustic, &evidence)?;
            let config = OnnxCtcConfig {
                runtime_library: runtime,
                model_path: model,
                expected_model_sha256: model_hash,
                intra_threads: 1,
            };
            match complete_alignment_raw(
                &config,
                &pcm,
                &sentences,
                &language,
                acoustic.as_ref(),
                &cancel,
                &permit,
            ) {
                Ok(raw) => Ok(raw),
                Err(OnnxCtcError::Cancelled) => Err("cancelled"),
                Err(error) => Err(error.code()),
            }
        }));
        let result = match result {
            Ok(result) => {
                if let Err(code) = registry().finish(job) {
                    error(&mut env, code);
                    return std::ptr::null_mut();
                }
                result
            }
            Err(_) => {
                error(&mut env, "ctc_cleanup_unconfirmed");
                return std::ptr::null_mut();
            }
        };
        match result {
            Ok(raw) => env
                .byte_array_from_slice(&raw)
                .map(|a| a.into_raw())
                .unwrap_or(std::ptr::null_mut()),
            Err(code) => {
                error(&mut env, code);
                std::ptr::null_mut()
            }
        }
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_linewise_media_LocalCtc_alignNative(
        mut env: JNIEnv<'_>,
        _: JClass<'_>,
        job: jlong,
        runtime: JString<'_>,
        model: JString<'_>,
        model_hash: JString<'_>,
        pcm: JString<'_>,
        language: JString<'_>,
        sentences: JString<'_>,
        acoustic: JString<'_>,
        ctc_evidence: JString<'_>,
    ) -> jbyteArray {
        let cancel = match registry().begin(job) {
            Ok(cancel) => cancel,
            Err(code) => {
                error(&mut env, code);
                return std::ptr::null_mut();
            }
        };
        // A panic/unknown cleanup deliberately leaves the slot unconfirmed. A
        // Kotlin watcher join or exception class cannot turn it into exit proof.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let runtime = PathBuf::from(text(&mut env, runtime)?);
            let model = PathBuf::from(text(&mut env, model)?);
            let model_hash = text(&mut env, model_hash)?;
            let pcm = PathBuf::from(text(&mut env, pcm)?);
            let language = text(&mut env, language)?;
            let sentences = text(&mut env, sentences)?;
            let acoustic = text(&mut env, acoustic)?;
            let ctc_evidence = text(&mut env, ctc_evidence)?;
            let acoustic = acoustic_transport(&acoustic, &ctc_evidence)?;
            if sentences.len() > 16 * 1024 * 1024 {
                return Err("ctc_invalid_transport");
            }
            let sentences: Vec<String> =
                serde_json::from_str(&sentences).map_err(|_| "ctc_invalid_transport")?;
            if sentences.is_empty() || sentences.iter().any(|s| s.is_empty()) {
                return Err("ctc_invalid_transport");
            }
            if cancel.is_cancelled() {
                return Err("cancelled");
            }
            let config = OnnxCtcConfig {
                runtime_library: runtime,
                model_path: model,
                expected_model_sha256: model_hash,
                intra_threads: 4,
            };
            let result = alignment_raw(
                &config,
                &pcm,
                &sentences,
                &language,
                acoustic.as_ref(),
                &cancel,
            );
            match result {
                Ok(raw) => Ok(raw),
                Err(OnnxCtcError::Cancelled) => Err("cancelled"),
                Err(failure) => Ok(failed(failure.code())),
            }
        }));
        let result = match result {
            Ok(result) => {
                if let Err(code) = registry().finish(job) {
                    error(&mut env, code);
                    return std::ptr::null_mut();
                }
                result
            }
            Err(_) => {
                error(&mut env, "ctc_cleanup_unconfirmed");
                return std::ptr::null_mut();
            }
        };
        match result {
            Ok(raw) => env
                .byte_array_from_slice(&raw)
                .map(|array| array.into_raw())
                .unwrap_or(std::ptr::null_mut()),
            Err(code) => {
                error(&mut env, code);
                std::ptr::null_mut()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn complete_permit_fixture(
        evaluation: Option<linewise_core::native_stage::NativeAlignmentEvaluation>,
    ) -> linewise_core::native_stage::NativeStageRecord {
        use linewise_core::{
            cachekey::content_hash, native_stage::*, processing_queue::WorkerLease,
        };
        let request = NativeStageRequest::new(
            content_hash(b"android-complete-scope"),
            NativeStageOperation::Align {
                pcm: NativeFileRef {
                    path: "declared-pcm-not-read".into(),
                    sha256: "b".repeat(64),
                    byte_len: 1,
                },
                model: NativeFileRef {
                    path: "declared-model-not-loaded".into(),
                    sha256: "a".repeat(64),
                    byte_len: 1,
                },
                acoustic: None,
                sentences: vec!["Original text.".into()],
                language: "en-US".into(),
                evaluation,
            },
        )
        .unwrap();
        NativeStageRecord {
            key: NativeStageKey {
                request_id: "019a0000-0000-7000-8000-000000009941".into(),
                worker: WorkerLease {
                    owner_id: "android-complete-fixture".into(),
                    term: 1,
                },
                generation: 1,
                stage_id: request.stage_id.clone(),
                attempt: 1,
                request_hash: request.request_hash.clone(),
                broker_session: "controlled".into(),
            },
            request,
            output_path: "owned/result.json".into(),
            state: NativeStageState::Running,
            revision: 1,
            cancel_requested: false,
            artifact: None,
            stop: None,
        }
    }
    fn check_complete_permit(
        json: &str,
    ) -> Result<linewise_core::native_stage::NativeStageRecord, &'static str> {
        complete_words_permit(
            json,
            Path::new("declared-model-not-loaded"),
            &"a".repeat(64),
            Path::new("declared-pcm-not-read"),
            "en-US",
            &["Original text.".into()],
        )
    }
    #[test]
    fn acoustic_only_permit_uses_actual_asr_anchors_and_cancels_before_ctc_or_silero_io() {
        use linewise_core::native_stage::*;
        let mut permit = complete_permit_fixture(None);
        let subtitle = serde_json::json!({"lang":"en","cues":[{"id":0,"start_ms":100,"end_ms":500,"text":"Hello.","words":[{"text":"Hello.","start_ms":100,"end_ms":500,"confidence":null}]}]}).to_string();
        let NativeStageOperation::Align { pcm, model, .. } = permit.request.operation else {
            unreachable!()
        };
        permit.request = NativeStageRequest::new(
            permit.key.stage_id.clone(),
            NativeStageOperation::AcousticOnly {
                pcm,
                acoustic: NativeAcousticConfig {
                    model,
                    policy: Default::default(),
                },
                subtitle_json: subtitle.clone(),
                anchor_kind: NativeAcousticAnchorKind::SourceWords,
            },
        )
        .unwrap();
        permit.key.request_hash = permit.request.request_hash.clone();
        let parsed = complete_words_permit(
            &serde_json::to_string(&permit).unwrap(),
            Path::new("declared-model-not-loaded"),
            &"a".repeat(64),
            Path::new("declared-pcm-not-read"),
            "und",
            &[subtitle],
        )
        .unwrap();
        assert_eq!(parsed, permit);
        let cancel = CtcCancellation::default();
        cancel.cancel().unwrap();
        assert!(matches!(
            complete_alignment_raw(
                &OnnxCtcConfig {
                    runtime_library: "not-loaded".into(),
                    model_path: "not-loaded".into(),
                    expected_model_sha256: "a".repeat(64),
                    intra_threads: 1,
                },
                Path::new("not-read"),
                &[],
                "und",
                None,
                &cancel,
                &permit
            ),
            Err(OnnxCtcError::Cancelled)
        ));
    }
    #[test]
    fn complete_transport_requires_explicit_policy_and_exact_original_permit() {
        use linewise_core::native_stage::NativeAlignmentEvaluation;
        let permit = complete_permit_fixture(Some(NativeAlignmentEvaluation::CompleteWordsV1));
        let json = serde_json::to_string(&permit).unwrap();
        assert_eq!(check_complete_permit(&json).unwrap(), permit);
        let none = complete_permit_fixture(None);
        assert_eq!(
            check_complete_permit(&serde_json::to_string(&none).unwrap()).unwrap_err(),
            "ctc_complete_policy_changed"
        );
        let mut unknown = serde_json::to_value(&permit).unwrap();
        unknown["request"]["operation"]["evaluation"] = serde_json::json!("future_unknown");
        assert_eq!(
            check_complete_permit(&unknown.to_string()).unwrap_err(),
            "ctc_invalid_complete_permit"
        );
        assert_eq!(
            complete_words_permit(
                &json,
                Path::new("different-model"),
                &"a".repeat(64),
                Path::new("declared-pcm-not-read"),
                "en-US",
                &["Original text.".into()]
            )
            .unwrap_err(),
            "ctc_complete_permit_changed"
        );
        assert_eq!(
            complete_words_permit(
                &json,
                Path::new("declared-model-not-loaded"),
                &"a".repeat(64),
                Path::new("changed-audio"),
                "en-US",
                &["Original text.".into()]
            )
            .unwrap_err(),
            "ctc_complete_permit_changed"
        );
        assert!(complete_words_permit(
            &json,
            Path::new("declared-model-not-loaded"),
            &"a".repeat(64),
            Path::new("declared-pcm-not-read"),
            "en-US",
            &["Different original.".into()]
        )
        .is_err());
        let mut broken = permit;
        broken.key.request_hash = "f".repeat(64);
        assert_eq!(
            check_complete_permit(&serde_json::to_string(&broken).unwrap()).unwrap_err(),
            "ctc_invalid_complete_permit"
        );
    }
    #[test]
    fn complete_artifact_envelope_keeps_original_key_request_and_strict_bytes() {
        let permit = complete_permit_fixture(Some(
            linewise_core::native_stage::NativeAlignmentEvaluation::CompleteWordsV1,
        ));
        let strict = serde_json::json!({"status":"failed","subtitle":null,"reason":"characters_not_in_installed_model"});
        let raw = linewise_bootstrap::native_semantic_audio::encode_complete_words(
            &permit,
            serde_json::to_vec(&strict).unwrap(),
            None,
            Some("characters_not_in_installed_model".into()),
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(value["format"], "linewise-native-alignment-evaluation-v1");
        assert_eq!(value["key"], serde_json::to_value(&permit.key).unwrap());
        assert_eq!(
            value["request"],
            serde_json::to_value(&permit.request).unwrap()
        );
        assert_eq!(value["strict_response"], strict);
        assert!(value["complete_evaluation"].is_null());
    }
    #[test]
    fn cancelled_complete_words_transport_never_opens_model_or_pcm() {
        let permit = complete_permit_fixture(Some(
            linewise_core::native_stage::NativeAlignmentEvaluation::CompleteWordsV1,
        ));
        let cancel = CtcCancellation::default();
        cancel.cancel().unwrap();
        let config = OnnxCtcConfig {
            runtime_library: PathBuf::from("not-opened-runtime"),
            model_path: PathBuf::from("declared-model-not-loaded"),
            expected_model_sha256: "a".repeat(64),
            intra_threads: 1,
        };
        assert!(matches!(
            complete_alignment_raw(
                &config,
                Path::new("declared-pcm-not-read"),
                &["Original text.".into()],
                "en-US",
                None,
                &cancel,
                &permit
            ),
            Err(OnnxCtcError::Cancelled)
        ));
    }
    #[test]
    fn optional_acoustic_transport_preserves_policy_and_rejects_incomplete_identity() {
        assert!(acoustic_transport("", "").unwrap().is_none());
        let value = serde_json::json!({
            "model": {"path":"声学.onnx", "sha256":"a".repeat(64), "byte_len":1},
            "policy": {"minimum_padding_ms":50, "preferred_padding_ms":100,
                "maximum_padding_ms":150, "minimum_quiet_ms":32, "speech_threshold_milli":500}
        });
        let text = value.to_string();
        let (config, evidence) = acoustic_transport(&text, "owned/ctc.json")
            .unwrap()
            .unwrap();
        assert_eq!(config.model_path, PathBuf::from("声学.onnx"));
        assert_eq!(config.model_sha256, "a".repeat(64));
        assert_eq!(config.policy.preferred_padding_ms, 100);
        assert_eq!(evidence, PathBuf::from("owned/ctc.json"));
        assert!(acoustic_transport(&text, "").is_err());
        assert!(acoustic_transport("{\"model\":{}}", "owned/ctc.json").is_err());
        let mut invalid = value;
        invalid["policy"]["preferred_padding_ms"] = serde_json::json!(200);
        assert!(acoustic_transport(&invalid.to_string(), "owned/ctc.json").is_err());
    }
    #[test]
    fn cancelled_native_alignment_never_opens_ctc_or_optional_vad() {
        let cancel = CtcCancellation::default();
        cancel.cancel().unwrap();
        let config = OnnxCtcConfig {
            runtime_library: PathBuf::from("not-opened-runtime"),
            model_path: PathBuf::from("not-opened-ctc"),
            expected_model_sha256: "a".repeat(64),
            intra_threads: 1,
        };
        let acoustic = (
            SileroConfig {
                model_path: PathBuf::from("not-opened-vad"),
                model_sha256: "b".repeat(64),
                policy: Default::default(),
            },
            PathBuf::from("not-created-evidence"),
        );
        assert!(matches!(
            alignment_raw(
                &config,
                Path::new("not-opened-audio"),
                &["Original text.".into()],
                "en-US",
                Some(&acoustic),
                &cancel
            ),
            Err(OnnxCtcError::Cancelled)
        ));
    }
    #[test]
    fn cancellation_tombstone_survives_until_actual_return_and_release() {
        let registry = Registry::default();
        registry.cancel(1).unwrap();
        let cancel = registry.begin(1).unwrap();
        assert!(cancel.is_cancelled());
        assert!(registry.release(1, true).is_err());
        assert!(registry.begin(1).is_err());
        registry.finish(1).unwrap();
        assert!(registry.begin(1).is_err());
        registry.release(1, true).unwrap();
        assert!(registry.0.lock().unwrap().is_empty());
    }
    #[test]
    fn notification_is_not_exit_and_other_job_keeps_its_cancellation_state() {
        let registry = Registry::default();
        let a = registry.begin(1).unwrap();
        let b = registry.begin(2).unwrap();
        registry.cancel(1).unwrap();
        assert!(a.is_cancelled());
        assert!(!b.is_cancelled());
        assert!(registry.release(1, true).is_err());
        assert!(registry.release(2, false).is_err());
        registry.finish(1).unwrap();
        registry.release(1, true).unwrap();
        registry.finish(2).unwrap();
        registry.release(2, true).unwrap();
    }
    #[test]
    fn only_explicit_no_call_can_release_an_unknown_or_unstarted_job() {
        let registry = Registry::default();
        assert!(registry.release(9, true).is_err());
        registry.release(9, false).unwrap();
        registry.cancel(9).unwrap();
        registry.release(9, false).unwrap();
        assert!(registry.begin(0).is_err());
        assert!(registry.cancel(-1).is_err());
    }
}
