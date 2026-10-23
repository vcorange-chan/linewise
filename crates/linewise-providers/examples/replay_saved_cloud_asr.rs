//! Developer-only saved ElevenLabs response decoder. Never sends a request or
//! loads credentials. Usage: RAW_FILE LANGUAGE [PRIVATE_NORMALIZED_OUTPUT].
#[cfg(not(feature = "http"))]
fn main() {
    eprintln!("saved ASR replay requires --features http");
    std::process::exit(2);
}

#[cfg(feature = "http")]
fn main() {
    if let Err(error) = replay::run() {
        eprintln!("saved ASR replay failed: {error}");
        std::process::exit(2);
    }
}

#[cfg(feature = "http")]
mod replay {
    use linewise_core::{cachekey::content_hash, validate_subtitle, Subtitle};
    use linewise_providers::{
        cloud_asr::{cloud_asr_provider, CloudAsrConfig, CloudAsrKind},
        config::{Secret, SecretResolver},
        ProviderError,
    };
    use serde_json::json;
    use std::{fs, io::Write, sync::Arc};

    struct NoCredentials;
    impl SecretResolver for NoCredentials {
        fn resolve(&self, _: &str) -> Result<Secret, ProviderError> {
            panic!("saved-response decoding must not resolve credentials");
        }
    }

    pub fn run() -> Result<(), String> {
        let mut args = std::env::args_os().skip(1);
        let raw_path = args.next().ok_or("raw_file_required")?;
        let language = args
            .next()
            .and_then(|arg| arg.into_string().ok())
            .ok_or("language_required")?;
        let output_path = args.next();
        if args.next().is_some() {
            return Err("too_many_arguments".into());
        }
        let raw = fs::read(raw_path).map_err(|_| "saved_raw_unreadable")?;
        let source: serde_json::Value =
            serde_json::from_slice(&raw).map_err(|_| "saved_raw_invalid_json")?;
        let original_text = source["text"].as_str().ok_or("saved_text_missing")?;
        let source_words = source["words"].as_array().ok_or("saved_words_missing")?;
        let input = serde_json::to_vec(&json!({
            "operation":"transcribe_audio", "audio_path":"saved-response-only.wav",
            "source_hash":"0".repeat(64), "language":language
        }))
        .map_err(|_| "request_encode_failed")?;
        let provider = cloud_asr_provider(
            CloudAsrConfig {
                provider: CloudAsrKind::ElevenLabs,
                endpoint: "https://example.invalid/saved-response-only".into(),
                model: "scribe_v2".into(),
                credential_ref: "never-resolve-saved-response".into(),
                timeout_ms: 1000,
            },
            Arc::new(NoCredentials),
        )?;
        let normalized = provider.decode_response_for(&input, &raw)?;
        let subtitle: Subtitle =
            serde_json::from_slice(&normalized).map_err(|_| "normalized_schema_invalid")?;
        validate_subtitle(&subtitle).map_err(|_| "normalized_timing_invalid")?;
        let transcript = subtitle
            .cues
            .iter()
            .map(|cue| cue.text.as_str())
            .collect::<String>();
        if transcript != original_text {
            return Err("normalized_transcript_changed".into());
        }
        if let Some(output_path) = output_path {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(output_path)
                .map_err(|_| "private_output_must_be_new")?;
            file.write_all(&normalized)
                .and_then(|()| file.sync_all())
                .map_err(|_| "private_output_write_failed")?;
        }
        println!(
            "{}",
            json!({
                "raw_bytes":raw.len(), "raw_sha256":content_hash(&raw),
                "normalized_sha256":content_hash(&normalized),
                "source_word_entries":source_words.iter().filter(|word|word["type"]=="word").count(),
                "transcript_characters":transcript.chars().count(),
                "transcript_sha256":content_hash(transcript.as_bytes()),
                "transcript_exactly_preserved":true,
                "cue_count":subtitle.cues.len(),
                "cues_without_word_evidence":subtitle.cues.iter().filter(|cue|cue.words.is_empty()).count(),
                "retained_word_evidence_spans":subtitle.cues.iter().map(|cue|cue.words.len()).sum::<usize>(),
                "core_subtitle_validated":true, "send_calls":0, "credential_reads":0
            })
        );
        Ok(())
    }
}
