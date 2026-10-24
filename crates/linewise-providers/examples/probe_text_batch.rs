//! Developer-only, ONE real joint request. Root supplies credentials in the
//! environment. Existing --output (even empty after an unknown send) refuses reuse.
//! Usage (--features http): --request JSON --config JSON --output NEW_RAW_FILE.
//! `valid` means envelope/schema/complete cue ownership/fixed groups, not semantic
//! translation quality, script evidence acceptance, media adoption or GUI success.
#[cfg(not(feature = "http"))]
fn main() {
    eprintln!("probe_text_batch requires --features http");
    std::process::exit(2);
}
#[cfg(feature = "http")]
fn main() {
    if let Err(error) = probe::run() {
        eprintln!("probe_text_batch failed: {error}");
        std::process::exit(2);
    }
}
#[cfg(feature = "http")]
mod probe {
    use linewise_core::text_batch::{
        validate_item_indices, TextBatchOperation, TranscriptBatchRequest, TranscriptBatchResponse,
        MAX_INPUT_BYTES,
    };
    use linewise_providers::{
        config::{EnvSecrets, ProviderConfig},
        http::HttpRegistry,
        transport::RawProvider,
    };
    use serde_json::{json, Value};
    use std::{fs, io::Write, path::PathBuf, sync::Arc, time::Instant};

    fn reserve_output(path: &PathBuf) -> Result<fs::File, &'static str> {
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|_| "output_must_be_new_no_automatic_resend")?;
        file.sync_all()
            .map_err(|_| "output_reservation_not_durable")?;
        Ok(file)
    }
    fn valid(request: &TranscriptBatchRequest, response: &TranscriptBatchResponse) -> bool {
        if response.schema_version != 1
            || response.groups.is_empty()
            || response
                .groups
                .iter()
                .any(|group| group.cue_indices.is_empty())
        {
            return false;
        }
        let flat: Vec<_> = response
            .groups
            .iter()
            .flat_map(|group| group.cue_indices.iter().copied())
            .collect();
        let owned = validate_item_indices(flat.iter().copied(), request.cues.len())
            .is_ok_and(|missing| missing.is_empty());
        let ordered = flat.into_iter().eq(0..request.cues.len());
        let fixed = request.fixed_groups.as_ref().is_none_or(|groups| {
            groups
                .iter()
                .eq(response.groups.iter().map(|group| &group.cue_indices))
        });
        let translations = response.groups.iter().all(|group| {
            if request.target_language.is_empty() {
                group.translation.is_none()
            } else {
                group
                    .translation
                    .as_ref()
                    .is_some_and(|text| !text.trim().is_empty())
            }
        });
        owned && ordered && fixed && translations
    }
    pub fn run() -> Result<(), &'static str> {
        let mut args = std::env::args_os().skip(1);
        let (mut request_path, mut config_path, mut output_path) = (None, None, None);
        while let Some(flag) = args.next() {
            let slot = match flag.to_str() {
                Some("--request") => &mut request_path,
                Some("--config") => &mut config_path,
                Some("--output") => &mut output_path,
                _ => return Err("unknown_argument"),
            };
            if slot.is_some() {
                return Err("duplicate_argument");
            }
            *slot = Some(PathBuf::from(args.next().ok_or("argument_path_required")?));
        }
        let request_path = request_path.ok_or("request_required")?;
        let config_path = config_path.ok_or("config_required")?;
        let output_path = output_path.ok_or("output_required")?;
        let input: Value =
            serde_json::from_slice(&fs::read(request_path).map_err(|_| "request_unreadable")?)
                .map_err(|_| "request_invalid_json")?;
        // Match production serialization. Pretty-file whitespace must not consume
        // the domain request budget; never relax the adapter's MAX_INPUT_BYTES.
        let request = serde_json::to_vec(&input).map_err(|_| "request_encode_failed")?;
        if request.len() > MAX_INPUT_BYTES {
            return Err("compact_request_exceeds_production_budget");
        }
        let typed: TranscriptBatchRequest =
            serde_json::from_value(input).map_err(|_| "request_schema_invalid")?;
        if typed.operation != TextBatchOperation::ProcessTranscriptBatchV1
            || typed.schema_version != 1
        {
            return Err("joint_v1_request_required");
        }
        let config: ProviderConfig =
            serde_json::from_slice(&fs::read(config_path).map_err(|_| "config_unreadable")?)
                .map_err(|_| "config_invalid_json")?;
        let provider =
            HttpRegistry::new(config, Arc::new(EnvSecrets)).map_err(|_| "config_invalid")?;
        if !provider
            .text_batch_capability(!typed.target_language.is_empty())
            .is_some_and(|cap| cap.joint)
        {
            return Err("joint_service_configuration_required");
        }
        // Durable one-attempt reservation before network; never overwrite old raw
        // evidence or reuse the path after timeout/crash. No retry loop here.
        let mut output = reserve_output(&output_path)?;
        let started = Instant::now();
        let task = format!(
            "probe-text-batch:{}",
            linewise_core::cachekey::content_hash(&request)
        );
        let result = futures::executor::block_on(provider.send_detailed(&task, &request));
        let raw = match result {
            Ok(raw) => raw,
            Err(_) => {
                println!(
                    "{}",
                    json!({"send_calls":1,"cue_count":typed.cues.len(),"compact_request_bytes":request.len(),"raw_bytes":0,"raw_saved":false,"group_count":0,"elapsed_seconds":started.elapsed().as_secs_f64(),"valid":false})
                );
                return Err("send_failed_output_reserved_do_not_resend");
            }
        };
        output
            .write_all(&raw)
            .and_then(|()| output.sync_all())
            .map_err(|_| "raw_save_failed_do_not_resend")?;
        // Only after raw is durable may the production envelope decoder run.
        let response = provider
            .decode_response_for(&request, &raw)
            .ok()
            .and_then(|content| serde_json::from_slice::<TranscriptBatchResponse>(&content).ok());
        let is_valid = response
            .as_ref()
            .is_some_and(|response| valid(&typed, response));
        println!(
            "{}",
            json!({"send_calls":1,"cue_count":typed.cues.len(),"compact_request_bytes":request.len(),"raw_bytes":raw.len(),"raw_saved":true,"group_count":response.as_ref().map_or(0,|value|value.groups.len()),"elapsed_seconds":started.elapsed().as_secs_f64(),"valid":is_valid})
        );
        if is_valid {
            Ok(())
        } else {
            Err("saved_response_invalid_no_retry")
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        fn request() -> TranscriptBatchRequest {
            serde_json::from_value(json!({"operation":"process_transcript_batch_v1","recipe":"cue_groups_and_text_v1","schema_version":1,"language":"en","target_language":"","window":{"parent_request_hash":"test","start":0,"end":3,"pending_tail_count":1,"source_complete":false},"context_before":[],"context_after":[],"cues":[{"index":0,"text":"Hello","words":[]},{"index":1,"text":"world.","words":[]},{"index":2,"text":"The unfinished","words":[]}]})).unwrap()
        }
        fn response(groups: Value) -> TranscriptBatchResponse {
            serde_json::from_value(json!({"schema_version":1,"groups":groups})).unwrap()
        }
        #[test]
        fn missing_tail_duplicate_unknown_or_reordered_cues_never_count_as_valid() {
            let input = request();
            assert!(valid(
                &input,
                &response(
                    json!([{"cue_indices":[0,1],"script":null,"translation":null},{"cue_indices":[2],"script":null,"translation":null}])
                )
            ));
            for indices in [vec![0, 1], vec![0, 1, 1, 2], vec![0, 1, 3], vec![1, 0, 2]] {
                assert!(!valid(
                    &input,
                    &response(json!([{"cue_indices":indices,"script":null,"translation":null}]))
                ));
            }
        }
        #[test]
        fn known_course_fixed_groups_cannot_be_regrouped() {
            let mut input = request();
            input.fixed_groups = Some(vec![vec![0], vec![1], vec![2]]);
            assert!(!valid(
                &input,
                &response(json!([{"cue_indices":[0,1,2],"script":null,"translation":null}]))
            ));
        }
        #[test]
        fn one_attempt_output_reservation_never_overwrites_prior_evidence() {
            let path = std::env::temp_dir().join(format!(
                "linewise-probe-{}-{}.raw",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let mut file = reserve_output(&path).unwrap();
            file.write_all(b"prior-evidence").unwrap();
            file.sync_all().unwrap();
            drop(file);
            assert!(reserve_output(&path).is_err());
            assert_eq!(fs::read(&path).unwrap(), b"prior-evidence");
            fs::remove_file(path).unwrap();
        }
    }
}
