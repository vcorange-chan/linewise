//! Android-specific process observations and registered private JVM IO only.
use crate::{
    native_chunk_adapter::AndroidChunkSessionIo, native_jvm,
    native_stage_adapter::AndroidNativeStagePort,
};
use linewise_bootstrap::{
    asr_chunk_stage::ChunkSessionIo, native_audio::NativeAudioPlatform,
    native_stage::NativeStagePort,
};
use linewise_core::{
    cachekey::content_hash,
    native_stage::{
        NativeExecutionProcesses, NativeProcessDeathProof, NativeProcessPlatform, NativeStageKey,
        ProcessIncarnation,
    },
};
use std::sync::Arc;
pub struct AndroidAudioPlatform;
fn boot() -> Result<String, String> {
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map_err(|_| "Android boot identity unavailable")?
        .trim()
        .to_owned();
    if boot.len() != 36 || !boot.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return Err("Android boot identity invalid".into());
    }
    Ok(boot)
}
fn start(stat: &str) -> Option<&str> {
    stat.rsplit_once(") ")?
        .1
        .split_whitespace()
        .nth(19)
        .filter(|s| {
            s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u64>().ok().is_some_and(|n| n > 0)
        })
}
fn current() -> Result<NativeExecutionProcesses, String> {
    let boot = boot()?;
    let stat = std::fs::read_to_string("/proc/self/stat")
        .map_err(|_| "Android process identity unavailable")?;
    let identity = ProcessIncarnation {
        platform: NativeProcessPlatform::Android,
        boot_identity: boot,
        pid: std::process::id(),
        start_token: start(&stat)
            .ok_or("Android process start unavailable")?
            .into(),
    };
    Ok(NativeExecutionProcesses {
        coordinator: identity.clone(),
        runner: identity,
    })
}
impl NativeAudioPlatform for AndroidAudioPlatform {
    fn supports_acoustic_boundaries(&self) -> bool {
        cfg!(target_os = "android")
    }
    fn decode_port(&self) -> Result<Arc<dyn NativeStagePort>, String> {
        AndroidNativeStagePort::registered()
            .map(|p| Arc::new(p) as Arc<dyn NativeStagePort>)
            .ok_or("Android processing service is not ready".into())
    }
    fn chunk_io(&self) -> Result<Arc<dyn ChunkSessionIo>, String> {
        native_jvm::bridge()
            .map(|b| Arc::new(AndroidChunkSessionIo::from_bridge(b)) as Arc<dyn ChunkSessionIo>)
            .ok_or("Android processing service is not ready".into())
    }
    fn recipe_hash(&self) -> String {
        let sources = [
            content_hash(include_bytes!(
                "../../linewise-media/android/src/main/cpp/local_whisper.cpp"
            )),
            content_hash(include_bytes!(
                "../../linewise-media/android/src/main/cpp/native_session.hpp"
            )),
            content_hash(include_bytes!(
                "../../linewise-media/native-whisper/shared_engine.hpp"
            )),
            content_hash(include_bytes!(
                "../../linewise-media/android/src/main/cpp/native_response.hpp"
            )),
            content_hash(include_bytes!(
                "../../linewise-media/android/src/main/cpp/native_publish.hpp"
            )),
            content_hash(include_bytes!(
                "../../linewise-media/android/CMakeLists.txt"
            )),
            content_hash(include_bytes!(
                "../../linewise-media/android/build_whisper.py"
            )),
        ];
        content_hash(
            &serde_json::to_vec(&(
                "android-whisper.cpp-d1be6fde11ac6e0407606b4e42fe72d34add8037-independent-original-pcm30s-v1",
                // The default JNI package has no decoder-init overlay.
                Option::<&str>::None,
                sources,
            ))
            .unwrap(),
        )
    }
    fn alignment_recipe_hash(&self) -> Result<String, String> {
        #[cfg(target_os = "android")]
        {
            let sources = [
                content_hash(include_bytes!("../../linewise-media/src/ctc.rs")),
                content_hash(include_bytes!("../../linewise-media/src/ctc_pcm.rs")),
                content_hash(include_bytes!("../../linewise-media/src/ctc_onnx.rs")),
                content_hash(include_bytes!("../../linewise-media/src/vad_onnx.rs")),
                content_hash(include_bytes!("../../linewise-core/src/acoustic_boundary.rs")),
                content_hash(include_bytes!("native_ctc.rs")),
                content_hash(include_bytes!("../../linewise-media/android/src/main/kotlin/dev/linewise/media/LocalCtc.kt")),
                content_hash(include_bytes!("../../linewise-media/android/src/main/kotlin/dev/linewise/media/LocalSpeechCall.kt")),
                content_hash(include_bytes!("../../linewise-media/android/src/main/kotlin/dev/linewise/media/NativeStageRunner.kt")),
                content_hash(include_bytes!("../../linewise-media/android/src/main/kotlin/dev/linewise/media/NativeStageWire.kt")),
                content_hash(include_bytes!("../../linewise-media/android/src/main/kotlin/dev/linewise/media/NativeStageCoordinator.kt")),
                content_hash(include_bytes!("../../../apps/linewise_app/android/app/src/main/kotlin/dev/linewise/linewise_app/NativeMediaChannel.kt")),
                content_hash(include_bytes!("../../../apps/linewise_app/android/app/build.gradle.kts")),
            ];
            Ok(content_hash(&serde_json::to_vec(&(
                "android-ort1.22.0-api22-ctc-original-txt-optional-silero-v2",
                "official-aar-sha256:04a4617a9c797cf49225595e45b5546081cb34c86ac817581141577d3b7dbfe2",
                linewise_media::ctc_onnx::decoder_identity(),
                linewise_media::ctc_pcm::RESAMPLER_RECIPE_ID,
                sources,
            )).map_err(|_| "invalid native alignment recipe")?))
        }
        #[cfg(not(target_os = "android"))]
        Err("Android native alignment runtime is unavailable".into())
    }
    fn processes(&self) -> Result<NativeExecutionProcesses, String> {
        if native_jvm::bridge().is_none() {
            return Err("Android processing service is not ready".into());
        }
        current()
    }
    fn prove_old_exit(
        &self,
        key: &NativeStageKey,
        processes: &NativeExecutionProcesses,
    ) -> Option<NativeProcessDeathProof> {
        if processes.validate().is_err()
            || processes.coordinator.platform != NativeProcessPlatform::Android
            || processes.coordinator != processes.runner
        {
            return None;
        }
        let now = boot().ok()?;
        let old = &processes.coordinator;
        let dead = if now != old.boot_identity {
            true
        } else {
            let directory = std::path::PathBuf::from(format!("/proc/{}", old.pid));
            match std::fs::read_to_string(directory.join("stat")) {
                Ok(stat) => start(&stat).is_some_and(|start| start != old.start_token),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    std::fs::metadata(directory)
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                }
                _ => false,
            }
        };
        dead.then(|| {
            NativeProcessDeathProof::after_verifying_entire_execution_domain_dead(
                key.clone(),
                processes.clone(),
            )
        })
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn proc_start_uses_field22_after_the_last_command_parenthesis() {
        let mut fields = vec!["S".to_owned()];
        for n in 4..=22 {
            fields.push(n.to_string());
        }
        let stat = format!("123 (worker (with spaces)) {}", fields.join(" "));
        assert_eq!(super::start(&stat), Some("22"));
        assert_eq!(super::start("123 broken"), None);
        assert_eq!(super::start("123 (worker) S 1"), None);
    }
}
