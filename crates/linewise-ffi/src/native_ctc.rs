//! Private JNI transport for the shared ORT alignment runtime. No queue,
//! subtitle validation, retry policy or Android lifecycle authority lives here.
use linewise_media::ctc_onnx::CtcCancellation;
#[cfg(target_os = "android")]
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
#[cfg(target_os = "android")]
static REGISTRY: OnceLock<Registry> = OnceLock::new();
#[cfg(target_os = "android")]
fn registry() -> &'static Registry {
    REGISTRY.get_or_init(Registry::default)
}

#[cfg(target_os = "android")]
mod android {
    use super::*;
    use jni::{
        objects::{JClass, JString},
        sys::{jboolean, jbyteArray, jlong},
        JNIEnv,
    };
    use linewise_media::ctc_onnx::{inspect_model, OnnxCtcConfig, OnnxCtcError, OnnxCtcRuntime};
    use std::path::{Path, PathBuf};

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
        let result = (|| {
            let path = text(&mut env, path)?;
            let hash = text(&mut env, hash)?;
            linewise_media::ctc_onnx::bind_android_runtime(Path::new(&path), &hash)
                .map_err(|_| "ctc_runtime_binding_failed")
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
            let result = OnnxCtcRuntime::open(&config, &cancel).and_then(|runtime| {
                runtime.align_segments_raw(&pcm, &sentences, &language, &cancel)
            });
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
