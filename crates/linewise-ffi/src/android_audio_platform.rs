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
fn android_asr_recipe_hash() -> String {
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

// Historical v2 compatibility inputs, captured before adding explicit full-word
// transport. These are NOT the SHA values of the newly modified current files.
const LEGACY_ALIGNMENT_COMPAT_INPUTS_V2: [&str; 5] = [
    "3282b68fd3ca3e66d5bab8bfc9125da1729a15b2e5953533adbc9b41aa8c8f53", // native_ctc.rs
    "efb97521d1f71c6c5872f6d77f6688b1bd5ee177ea79df941d6215eb16b897a7", // LocalCtc.kt
    "eced3c406af51a251ec868ae6f73038ae857b0feef9c5ff8b79daa5885687070", // NativeStageRunner.kt
    "08d9fc1f5280b1b86c108e98e058b9fa1fd730c287f8444df6e432936a3a27d6", // NativeStageWire.kt
    "d2e909425f6f0861cb5ced7d3abb4dab6016792e84d681f842a04f6f3d56e400", // NativeStageCoordinator.kt
];
fn legacy_alignment_recipe_hash() -> String {
    let sources = [
        content_hash(include_bytes!("../../linewise-media/src/ctc.rs")),
        content_hash(include_bytes!("../../linewise-media/src/ctc_pcm.rs")),
        content_hash(include_bytes!("../../linewise-media/src/ctc_onnx.rs")),
        content_hash(include_bytes!("../../linewise-media/src/vad_onnx.rs")),
        content_hash(include_bytes!("../../linewise-core/src/acoustic_boundary.rs")),
        LEGACY_ALIGNMENT_COMPAT_INPUTS_V2[0].into(),
        LEGACY_ALIGNMENT_COMPAT_INPUTS_V2[1].into(),
        content_hash(include_bytes!("../../linewise-media/android/src/main/kotlin/dev/linewise/media/LocalSpeechCall.kt")),
        LEGACY_ALIGNMENT_COMPAT_INPUTS_V2[2].into(),
        LEGACY_ALIGNMENT_COMPAT_INPUTS_V2[3].into(),
        LEGACY_ALIGNMENT_COMPAT_INPUTS_V2[4].into(),
        content_hash(include_bytes!("../../../apps/linewise_app/android/app/src/main/kotlin/dev/linewise/linewise_app/NativeMediaChannel.kt")),
        content_hash(include_bytes!("../../../apps/linewise_app/android/app/build.gradle.kts")),
    ];
    content_hash(
        &serde_json::to_vec(&(
            "android-ort1.22.0-api22-ctc-original-txt-optional-silero-v2",
            "official-aar-sha256:04a4617a9c797cf49225595e45b5546081cb34c86ac817581141577d3b7dbfe2",
            linewise_media::ctc_onnx::decoder_identity(),
            linewise_media::ctc_pcm::RESAMPLER_RECIPE_ID,
            sources,
        ))
        .expect("static legacy alignment inputs"),
    )
}
fn complete_words_recipe_hash() -> String {
    let current = [
        content_hash(include_bytes!("native_ctc.rs")),
        content_hash(include_bytes!("../../linewise-media/android/src/main/kotlin/dev/linewise/media/LocalCtc.kt")),
        content_hash(include_bytes!("../../linewise-media/android/src/main/kotlin/dev/linewise/media/NativeStageRunner.kt")),
        content_hash(include_bytes!("../../linewise-media/android/src/main/kotlin/dev/linewise/media/NativeStageWire.kt")),
        content_hash(include_bytes!("../../linewise-media/android/src/main/kotlin/dev/linewise/media/NativeStageCoordinator.kt")),
        content_hash(include_bytes!("../../linewise-bootstrap/src/native_semantic_audio.rs")),
    ];
    content_hash(
        &serde_json::to_vec(&(
            "android-ort1.22-complete-words-permit-envelope-v1",
            legacy_alignment_recipe_hash(),
            current,
        ))
        .expect("static complete-word alignment inputs"),
    )
}

pub(crate) fn sentence_boundaries_recipe_hash() -> String {
    content_hash(
        &serde_json::to_vec(&(
            "android-ort1.22-complete-ctc-silero-sentence-boundaries-v2",
            complete_words_recipe_hash(),
            content_hash(include_bytes!(
                "../../linewise-bootstrap/src/native_sentence_boundary_report.rs"
            )),
            content_hash(include_bytes!("../../linewise-media/src/vad_onnx.rs")),
        ))
        .expect("static V2 alignment inputs"),
    )
}

impl NativeAudioPlatform for AndroidAudioPlatform {
    fn supports_alignment_evaluation_policy(
        &self,
        evaluation: linewise_core::native_stage::NativeAlignmentEvaluation,
    ) -> bool {
        cfg!(target_os = "android")
            && match evaluation {
                linewise_core::native_stage::NativeAlignmentEvaluation::CompleteWordsV1 => true,
                linewise_core::native_stage::NativeAlignmentEvaluation::SentenceBoundariesV2 {
                    policy,
                } => policy.validate().is_ok(),
            }
    }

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
        android_asr_recipe_hash()
    }
    fn alignment_recipe_hash(&self) -> Result<String, String> {
        #[cfg(target_os = "android")]
        {
            Ok(legacy_alignment_recipe_hash())
        }
        #[cfg(not(target_os = "android"))]
        Err("Android native alignment runtime is unavailable".into())
    }
    fn supports_alignment_evaluation(&self) -> bool {
        cfg!(target_os = "android")
    }
    fn alignment_recipe_hash_for(
        &self,
        evaluation: Option<linewise_core::native_stage::NativeAlignmentEvaluation>,
    ) -> Result<String, String> {
        use linewise_core::native_stage::NativeAlignmentEvaluation;
        match evaluation {
            None => self.alignment_recipe_hash(),
            Some(NativeAlignmentEvaluation::CompleteWordsV1) => {
                #[cfg(target_os = "android")]
                {
                    Ok(complete_words_recipe_hash())
                }
                #[cfg(not(target_os = "android"))]
                Err("Android native alignment runtime is unavailable".into())
            }
            Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { .. }) => {
                #[cfg(target_os = "android")]
                {
                    Ok(sentence_boundaries_recipe_hash())
                }
                #[cfg(not(target_os = "android"))]
                Err("Android native alignment runtime is unavailable".into())
            }
        }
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

#[cfg(test)]
mod alignment_recipe_tests {
    use super::*;
    #[test]
    fn old_none_alignment_recipe_keeps_its_exact_compatibility_inputs() {
        assert_eq!(
            legacy_alignment_recipe_hash(),
            "fb7560bd71a2a3c49ee896565c70fc45dfcd40a7461ccd8d011603bf08e490e8"
        );
        assert_ne!(complete_words_recipe_hash(), legacy_alignment_recipe_hash());
    }
    #[test]
    fn asr_recipe_tracks_shared_native_source_changes() {
        assert_eq!(
            android_asr_recipe_hash(),
            "5a48b2b96a63b3bd3e142cf843bc0bd8fc4042e0ff9b009414141c12925c8a69"
        );
        // Android output stays on its legacy branch, but a changed native
        // source digest must never impersonate an old unfinished JNI session.
        assert_ne!(android_asr_recipe_hash(), "9ba84d8b0e5b808b2fd9ce1a526b392c5b5367ef11dd856f31c28a5156ca707c");
    }
}
