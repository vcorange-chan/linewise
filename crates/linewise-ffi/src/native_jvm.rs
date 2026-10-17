//! Private synchronous JVM transport. A returned call/exception is NOT a native
//! stop proof: the shared stage driver must validate a trusted cleanup receipt.
use jni::{
    objects::{GlobalRef, JClass, JString, JValue},
    JNIEnv, JavaVM,
};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JvmTransportError {
    Unavailable,
    JavaException,
    InvalidRequest,
    InvalidReturn,
}
impl From<jni::errors::Error> for JvmTransportError {
    fn from(_: jni::errors::Error) -> Self {
        Self::Unavailable
    }
}

/// Only a global class reference and JavaVM cross threads. Each native thread
/// obtains its own scoped JNIEnv and local frame; no Activity reference is held.
pub struct JvmStageBridge {
    vm: JavaVM,
    class: GlobalRef,
}
impl JvmStageBridge {
    pub fn from_class(env: &mut JNIEnv<'_>, class: JClass<'_>) -> Result<Self, JvmTransportError> {
        Ok(Self {
            vm: env.get_java_vm()?,
            class: env.new_global_ref(class)?,
        })
    }
    fn clear_exception(env: &mut JNIEnv<'_>, fallback: JvmTransportError) -> JvmTransportError {
        if env.exception_check().unwrap_or(false) {
            // Do not extract exception bodies: they may contain paths/content.
            let _ = env.exception_clear();
            JvmTransportError::JavaException
        } else {
            fallback
        }
    }
    pub fn execute(&self, permit_json: &str) -> Result<String, JvmTransportError> {
        let mut env = self.vm.attach_current_thread()?;
        let response = env.with_local_frame(16, |env| {
            let input = env.new_string(permit_json)?;
            let value = env.call_static_method(
                <&JClass>::from(self.class.as_obj()),
                "executeStage",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(input.as_ref())],
            )?;
            let value = value.l()?;
            if value.is_null() {
                return Err(JvmTransportError::InvalidReturn);
            }
            let value = JString::from(value);
            let result: String = env.get_string(&value)?.into();
            Ok(result)
        });
        response.map_err(|failure| Self::clear_exception(&mut env, failure))
    }
    /// The opaque key is encoded once by Rust. Kotlin uses these exact bytes
    /// for execute/cancel/release and never recreates a parallel identity rule.
    pub fn execute_stage(
        &self,
        record: &linewise_core::native_stage::NativeStageRecord,
    ) -> Result<String, JvmTransportError> {
        let stage_key_json =
            serde_json::to_string(&record.key).map_err(|_| JvmTransportError::InvalidRequest)?;
        self.execute(
            &serde_json::json!({"version":1,"stage_key_json":stage_key_json,"record":record})
                .to_string(),
        )
    }
    /// This only requests cancellation; callers must still wait for execute and
    /// trusted native cleanup. It deliberately returns no "stopped" boolean.
    pub fn request_cancel(&self, stage_key_json: &str) -> Result<(), JvmTransportError> {
        self.control("cancelStage", stage_key_json)
    }
    /// Only after the synchronous call and its cancel forwarder have joined may
    /// an adapter discard the broker's deduplication/cancellation tombstone.
    /// This acknowledgement is not accepted as an execution-stop receipt.
    pub fn release(&self, stage_key_json: &str) -> Result<(), JvmTransportError> {
        self.control("releaseStage", stage_key_json)
    }
    fn control(&self, method: &str, stage_key_json: &str) -> Result<(), JvmTransportError> {
        let mut env = self.vm.attach_current_thread()?;
        let response = env.with_local_frame(16, |env| {
            let key = env.new_string(stage_key_json)?;
            env.call_static_method(
                <&JClass>::from(self.class.as_obj()),
                method,
                "(Ljava/lang/String;)V",
                &[JValue::Object(key.as_ref())],
            )?;
            Ok(())
        });
        response.map_err(|failure| Self::clear_exception(&mut env, failure))
    }
}

fn registered() -> &'static Mutex<Option<Arc<JvmStageBridge>>> {
    static BRIDGE: OnceLock<Mutex<Option<Arc<JvmStageBridge>>>> = OnceLock::new();
    BRIDGE.get_or_init(|| Mutex::new(None))
}
pub fn bridge() -> Option<Arc<JvmStageBridge>> {
    registered().lock().ok()?.clone()
}
fn register(env: &mut JNIEnv<'_>, class: JClass<'_>) -> Result<(), JvmTransportError> {
    let mut registry = registered()
        .lock()
        .map_err(|_| JvmTransportError::Unavailable)?;
    if let Some(current) = registry.as_ref() {
        if env.is_same_object(current.class.as_obj(), &class)? {
            return Ok(());
        }
        // Activity recreation reuses this class. A different class loader must
        // not replace a bridge retained by a currently executing stage.
        return Err(JvmTransportError::Unavailable);
    }
    *registry = Some(Arc::new(JvmStageBridge::from_class(env, class)?));
    Ok(())
}

/// Kotlin registers its own class once. No model, source file or network is
/// touched here; execution remains an explicit shared-worker operation.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_linewise_media_NativeStageRunner_registerNative(
    mut env: JNIEnv<'_>,
    class: JClass<'_>,
) -> jni::sys::jboolean {
    match register(&mut env, class) {
        Ok(()) => jni::sys::JNI_TRUE,
        Err(failure) => {
            let _ = JvmStageBridge::clear_exception(&mut env, failure);
            jni::sys::JNI_FALSE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires explicit installed JDK; launches a real host JVM, not Android/JNI model acceptance"]
    fn synchronous_jvm_call_retains_ownership_through_cancel_and_clears_exceptions() {
        let home = std::path::PathBuf::from(std::env::var_os("LINEWISE_JVM_TEST_HOME").unwrap());
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let classes = root.join("../../target/native-jvm-tests").join(format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&classes).unwrap();
        let status = std::process::Command::new(home.join(if cfg!(windows) {
            "bin/javac.exe"
        } else {
            "bin/javac"
        }))
        .args(["-encoding", "UTF-8", "-d"])
        .arg(&classes)
        .arg(root.join("tests/fixtures/NativeStageFixture.java"))
        .status()
        .unwrap();
        assert!(status.success());
        let classpath = format!("-Djava.class.path={}", classes.display());
        let args = jni::InitArgsBuilder::new()
            .version(jni::JNIVersion::V8)
            .option("-Xcheck:jni")
            .option(&classpath)
            .build()
            .unwrap();
        let vm = JavaVM::with_libjvm(args, || {
            Ok(home.join(if cfg!(windows) {
                "bin/server/jvm.dll"
            } else {
                "lib/server/libjvm.so"
            }))
        })
        .unwrap();
        let bridge = {
            let mut env = vm.attach_current_thread().unwrap();
            let class = env.find_class("NativeStageFixture").unwrap();
            register(&mut env, class).unwrap();
            let class = env.find_class("NativeStageFixture").unwrap();
            register(&mut env, class).unwrap();
            super::bridge().unwrap()
        };
        let running = bridge.clone();
        let call = std::thread::spawn(move || running.execute("block"));
        let mut env = vm.attach_current_thread().unwrap();
        assert!(env
            .call_static_method("NativeStageFixture", "awaitEntered", "()Z", &[])
            .unwrap()
            .z()
            .unwrap());
        bridge.request_cancel("same-original-stage-key").unwrap();
        assert_eq!(
            bridge.release("same-original-stage-key"),
            Err(JvmTransportError::JavaException)
        );
        assert!(
            !call.is_finished(),
            "cancel notification was mistaken for native completion"
        );
        assert_eq!(
            env.call_static_method("NativeStageFixture", "activeCount", "()I", &[])
                .unwrap()
                .i()
                .unwrap(),
            1
        );
        env.call_static_method("NativeStageFixture", "release", "()V", &[])
            .unwrap();
        assert_eq!(call.join().unwrap().unwrap(), "complete-response");
        bridge.release("same-original-stage-key").unwrap();
        assert_eq!(
            env.call_static_method("NativeStageFixture", "activeCount", "()I", &[])
                .unwrap()
                .i()
                .unwrap(),
            0
        );
        assert_eq!(
            bridge.execute("throw"),
            Err(JvmTransportError::JavaException)
        );
        for _ in 0..20 {
            assert_eq!(
                bridge.execute("完整 👩‍💻 e\u{301}"),
                Ok("完整 👩‍💻 e\u{301}".into())
            );
        }
        assert!(!env.exception_check().unwrap());
        // The process owns its host JVM until test executable exit. No native
        // app JavaVM is destroyed by production transport or this fixture.
    }
}
