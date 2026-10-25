//! Developer-only, ONE real joint request. Root supplies credentials in the
//! environment. Existing --output (even empty after an unknown send) refuses reuse.
//! Usage (--features http): --request JSON --config JSON --output NEW_RAW_FILE.
//! Offline: --decode-saved RAW --operation review_batch (no config, secret or send).
//! `valid` means envelope/schema/complete cue ownership/fixed groups, not semantic
//! translation quality, script evidence acceptance, media adoption or GUI success.
//! For V3/V4, valid/grouping_valid keep valid grouping even when optional fields fail;
//! inspect auxiliary_fields_valid and separate error/missing counts.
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
    use linewise_core::source_text_batch::ReviewSourceTextBatchRequest;
    use linewise_core::source_text_batch::{
        validate_source_text_response, SourceTextBatchRequest, SourceTextBatchResponse,
        SourceTextPlan,
    };
    use linewise_core::text_batch::{
        validate_item_indices, BatchTextRecipe, TextBatchOperation, TranscriptBatchRequest,
        TranscriptBatchResponse, TranscriptBatchResponseV3, MAX_INPUT_BYTES,
    };
    use linewise_providers::{
        config::{EnvSecrets, Operation, ProviderConfig, Secret, SecretResolver},
        http::HttpRegistry,
        transport::RawProvider,
        ProviderError,
    };
    use serde_json::{json, Value};
    use std::{ffi::OsString, fs, io::Write, path::PathBuf, sync::Arc, time::Instant};

    struct NoCredentials;
    impl SecretResolver for NoCredentials {
        fn resolve(&self, _: &str) -> Result<Secret, ProviderError> {
            panic!("offline decoding must never read credentials");
        }
    }
    fn saved_summary(raw: &[u8], operation: &str) -> Result<Value, &'static str> {
        let operation = Operation::parse(operation).map_err(|_| "offline_operation_invalid")?;
        if !operation.is_text_batch() && operation != Operation::ReviewBatch {
            return Err("offline_operation_must_be_versioned_batch");
        }
        let provider = HttpRegistry::new(ProviderConfig::default(), Arc::new(NoCredentials))
            .map_err(|_| "offline_empty_registry_failed")?;
        let request = serde_json::to_vec(&json!({"operation":operation}))
            .map_err(|_| "offline_request_encode_failed")?;
        let decoded = provider
            .decode_response_for(&request, raw)
            .map_err(|_| "offline_saved_decode_failed")?;
        let value: Value =
            serde_json::from_slice(&decoded).map_err(|_| "offline_decoded_json_invalid")?;
        let object = value
            .as_object()
            .ok_or("offline_decoded_json_must_be_object")?;
        // Only protocol field names are printable. An untrusted unknown key
        // could itself contain source text; count it without disclosing it.
        let keys: Vec<_> = object
            .keys()
            .filter(|key| {
                [
                    "schema_version",
                    "corrections",
                    "groups",
                    "items",
                    "sentences",
                ]
                .contains(&key.as_str())
            })
            .collect();
        Ok(
            json!({"mode":"decode_saved","raw_bytes":raw.len(),"raw_sha256":linewise_core::cachekey::content_hash(raw),"decoded_bytes":decoded.len(),"decoded_sha256":linewise_core::cachekey::content_hash(&decoded),"json_keys":keys,"unknown_key_count":object.len()-keys.len(),"corrections_count":value["corrections"].as_array().map(Vec::len),"sentences_count":value["sentences"].as_array().map(Vec::len),"json_valid":true,"send_calls":0,"credential_reads":0,"business_adoption_checked":false}),
        )
    }
    fn decode_saved(path: &PathBuf, operation: &str) -> Result<(), &'static str> {
        let raw = fs::read(path).map_err(|_| "offline_saved_raw_unreadable")?;
        let mut summary = saved_summary(&raw, operation)?;
        if fs::read(path).map_err(|_| "offline_saved_raw_recheck_failed")? != raw {
            return Err("offline_saved_raw_changed_during_decode");
        }
        summary["raw_hash_unchanged"] = json!(true);
        println!("{summary}");
        Ok(())
    }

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
    fn valid_partition(
        request: &TranscriptBatchRequest,
        schema_version: u32,
        groups: &[Vec<usize>],
    ) -> bool {
        if schema_version != 1 || groups.is_empty() || groups.iter().any(Vec::is_empty) {
            return false;
        }
        let flat: Vec<_> = groups.iter().flatten().copied().collect();
        let owned = validate_item_indices(flat.iter().copied(), request.cues.len())
            .is_ok_and(|missing| missing.is_empty());
        let ordered = flat.into_iter().eq(0..request.cues.len());
        let fixed = request
            .fixed_groups
            .as_ref()
            .is_none_or(|fixed| fixed.as_slice() == groups);
        owned && ordered && fixed
    }
    fn valid(request: &TranscriptBatchRequest, response: &TranscriptBatchResponse) -> bool {
        valid_partition(
            request,
            response.schema_version,
            &response
                .groups
                .iter()
                .map(|group| group.cue_indices.clone())
                .collect::<Vec<_>>(),
        ) && response.groups.iter().all(|group| {
            if request.target_language.is_empty() {
                group.translation.is_none()
            } else {
                group
                    .translation
                    .as_ref()
                    .is_some_and(|text| !text.trim().is_empty())
            }
        })
    }
    #[derive(Default)]
    struct ResponseStats {
        group_count: usize,
        valid: bool,
        grouping_valid: bool,
        auxiliary_fields_checked: bool,
        edit_errors: usize,
        translation_errors: usize,
        usable_translations: usize,
        missing_required_translations: usize,
    }
    impl ResponseStats {
        fn auxiliary_fields_valid(&self) -> bool {
            self.auxiliary_fields_checked
                && self.edit_errors == 0
                && self.translation_errors == 0
                && self.missing_required_translations == 0
        }
    }
    fn response_stats(request: &TranscriptBatchRequest, content: &[u8]) -> ResponseStats {
        if !matches!(
            request.recipe,
            BatchTextRecipe::CueGroupsAndTextV3 | BatchTextRecipe::CueGroupsAndTextV4
        ) {
            let Ok(response) = serde_json::from_slice::<TranscriptBatchResponse>(content) else {
                return ResponseStats::default();
            };
            return ResponseStats {
                group_count: response.groups.len(),
                valid: valid(request, &response),
                grouping_valid: valid_partition(
                    request,
                    response.schema_version,
                    &response
                        .groups
                        .iter()
                        .map(|group| group.cue_indices.clone())
                        .collect::<Vec<_>>(),
                ),
                auxiliary_fields_checked: false,
                usable_translations: response
                    .groups
                    .iter()
                    .filter(|group| {
                        group
                            .translation
                            .as_ref()
                            .is_some_and(|text| !text.trim().is_empty())
                    })
                    .count(),
                ..Default::default()
            };
        }
        // Deserialize original decoded bytes directly. Value->from_value would
        // lose repeated keys inside an editing program before strict decoding.
        let Ok(response) = serde_json::from_slice::<TranscriptBatchResponseV3>(content) else {
            return ResponseStats::default();
        };
        let grouping_valid = valid_partition(
            request,
            response.schema_version,
            &response
                .groups
                .iter()
                .map(|group| group.cue_indices.clone())
                .collect::<Vec<_>>(),
        );
        let mut stats = ResponseStats {
            group_count: response.groups.len(),
            valid: grouping_valid,
            grouping_valid,
            auxiliary_fields_checked: grouping_valid,
            ..Default::default()
        };
        if !grouping_valid {
            return stats;
        }
        for group in &response.groups {
            let aux = group.decode_auxiliary();
            stats.edit_errors += usize::from(aux.edit_error.is_some());
            stats.translation_errors += usize::from(
                aux.translation_error.is_some()
                    || (request.target_language.is_empty() && aux.translation.is_some()),
            );
            if !request.target_language.is_empty() {
                stats.usable_translations += usize::from(aux.translation.is_some());
                stats.missing_required_translations += usize::from(aux.translation.is_none());
            }
        }
        stats
    }
    enum ProbeInput {
        Transcript(TranscriptBatchRequest),
        Source(SourceTextBatchRequest),
        Review(ReviewSourceTextBatchRequest),
    }
    impl ProbeInput {
        fn parse(input: Value, bytes: usize) -> Result<Self, &'static str> {
            if input["operation"] == "review_source_text_batch_v1" {
                let typed: ReviewSourceTextBatchRequest =
                    serde_json::from_value(input).map_err(|_| "request_schema_invalid")?;
                typed
                    .validate(bytes)
                    .map_err(|_| "source_review_invalid_or_over_budget")?;
                Ok(Self::Review(typed))
            } else if input["operation"] == "process_source_text_batch_v1" {
                let typed: SourceTextBatchRequest =
                    serde_json::from_value(input).map_err(|_| "request_schema_invalid")?;
                typed
                    .validate(bytes)
                    .map_err(|_| "source_request_invalid_or_over_budget")?;
                Ok(Self::Source(typed))
            } else {
                if bytes > MAX_INPUT_BYTES {
                    return Err("compact_request_exceeds_production_budget");
                }
                let typed: TranscriptBatchRequest =
                    serde_json::from_value(input).map_err(|_| "request_schema_invalid")?;
                if typed.operation != TextBatchOperation::ProcessTranscriptBatchV1
                    || typed.schema_version != 1
                {
                    return Err("joint_v1_request_required");
                }
                Ok(Self::Transcript(typed))
            }
        }
        fn target_language(&self) -> &str {
            match self {
                Self::Transcript(r) => &r.target_language,
                Self::Source(r) => &r.target_language,
                Self::Review(r) => &r.target_language,
            }
        }
        fn cue_count(&self) -> Option<usize> {
            match self {
                Self::Transcript(r) => Some(r.cues.len()),
                Self::Source(_) | Self::Review(_) => None,
            }
        }
        fn source_characters(&self) -> Option<usize> {
            match self {
                Self::Source(r) => Some(r.source_text.chars().count()),
                Self::Review(r) => Some(r.source_text.chars().count()),
                Self::Transcript(_) => None,
            }
        }
        fn stats(&self, bytes: &[u8]) -> ResponseStats {
            let (source_text, target_language) = match self {
                Self::Transcript(request) => return response_stats(request, bytes),
                Self::Source(request) => (&request.source_text, &request.target_language),
                Self::Review(request) => (&request.source_text, &request.target_language),
            };
            let Ok(reply) = serde_json::from_slice::<SourceTextBatchResponse>(bytes) else {
                return ResponseStats::default();
            };
            let plan = SourceTextPlan::from_text(source_text);
            let Ok(spans) = validate_source_text_response(&plan, &reply) else {
                return ResponseStats {
                    group_count: reply.sentences.len(),
                    ..Default::default()
                };
            };
            let mut stats = ResponseStats {
                group_count: reply.sentences.len(),
                valid: true,
                grouping_valid: true,
                auxiliary_fields_checked: true,
                ..Default::default()
            };
            for (sentence, span) in reply.sentences.iter().zip(&spans) {
                let aux = sentence.decode_auxiliary_for(span);
                stats.edit_errors += usize::from(aux.edit_error.is_some());
                stats.translation_errors += usize::from(
                    aux.translation_error.is_some()
                        || (target_language.is_empty() && aux.translation.is_some()),
                );
                if !target_language.is_empty() {
                    stats.usable_translations += usize::from(aux.translation.is_some());
                    stats.missing_required_translations += usize::from(aux.translation.is_none());
                }
            }
            stats
        }
    }
    pub fn run() -> Result<(), &'static str> {
        run_args(std::env::args_os().skip(1))
    }
    fn run_args(mut args: impl Iterator<Item = OsString>) -> Result<(), &'static str> {
        let (mut request_path, mut config_path, mut output_path) = (None, None, None);
        let (mut saved_path, mut operation) = (None, None);
        while let Some(flag) = args.next() {
            let slot = match flag.to_str() {
                Some("--request") => &mut request_path,
                Some("--config") => &mut config_path,
                Some("--output") => &mut output_path,
                Some("--decode-saved") => &mut saved_path,
                Some("--operation") => &mut operation,
                _ => return Err("unknown_argument"),
            };
            if slot.is_some() {
                return Err("duplicate_argument");
            }
            *slot = Some(PathBuf::from(args.next().ok_or("argument_path_required")?));
        }
        if let Some(saved_path) = saved_path {
            if request_path.is_some() || config_path.is_some() || output_path.is_some() {
                return Err("offline_mode_rejects_send_arguments");
            }
            let operation = operation
                .as_ref()
                .and_then(|value| value.to_str())
                .ok_or("offline_operation_required")?;
            return decode_saved(&saved_path, operation);
        }
        if operation.is_some() {
            return Err("operation_requires_offline_mode");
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
        let typed = ProbeInput::parse(input, request.len())?;
        let config: ProviderConfig =
            serde_json::from_slice(&fs::read(config_path).map_err(|_| "config_unreadable")?)
                .map_err(|_| "config_invalid_json")?;
        let review_configured = config.profile(Operation::ReviewSourceTextBatchV1).is_ok();
        let provider =
            HttpRegistry::new(config, Arc::new(EnvSecrets)).map_err(|_| "config_invalid")?;
        if (matches!(typed, ProbeInput::Review(_)) && !review_configured)
            || (!matches!(typed, ProbeInput::Review(_))
                && !provider
                    .text_batch_capability(!typed.target_language().is_empty())
                    .is_some_and(|cap| cap.joint))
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
                    json!({"send_calls":1,"cue_count":typed.cue_count(),"source_character_count":typed.source_characters(),"compact_request_bytes":request.len(),"raw_bytes":0,"raw_saved":false,"group_count":0,"elapsed_seconds":started.elapsed().as_secs_f64(),"valid":false})
                );
                return Err("send_failed_output_reserved_do_not_resend");
            }
        };
        output
            .write_all(&raw)
            .and_then(|()| output.sync_all())
            .map_err(|_| "raw_save_failed_do_not_resend")?;
        // Only after raw is durable may the production envelope decoder run.
        let decoded = provider.decode_response_for(&request, &raw).ok();
        let stats = decoded
            .as_ref()
            .map_or_else(ResponseStats::default, |bytes| typed.stats(bytes));
        let is_valid = stats.valid;
        println!(
            "{}",
            json!({"send_calls":1,"cue_count":typed.cue_count(),"source_character_count":typed.source_characters(),"compact_request_bytes":request.len(),"raw_bytes":raw.len(),"raw_saved":true,"group_count":stats.group_count,"elapsed_seconds":started.elapsed().as_secs_f64(),"valid":is_valid,"grouping_valid":stats.grouping_valid,"auxiliary_fields_checked":stats.auxiliary_fields_checked,"auxiliary_fields_valid":stats.auxiliary_fields_valid(),"edit_field_errors":stats.edit_errors,"translation_field_errors":stats.translation_errors,"usable_translations":stats.usable_translations,"missing_required_translations":stats.missing_required_translations,"business_adoption_checked":false})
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
        #[test]
        fn offline_summary_decodes_without_credentials_and_never_prints_body_or_unknown_keys() {
            let content="```json\n{\"schema_version\":1,\"corrections\":[{\"sentence_id\":\"private-sentence\",\"translation\":\"PRIVATE_BODY_SENTINEL\"}],\"PRIVATE_KEY_SENTINEL\":true}\n```";
            let raw = serde_json::to_vec(
                &json!({"choices":[{"finish_reason":"stop","message":{"content":content}}]}),
            )
            .unwrap();
            let summary = saved_summary(&raw, "review_batch").unwrap();
            assert_eq!(summary["corrections_count"], 1);
            assert_eq!(summary["send_calls"], 0);
            assert_eq!(summary["credential_reads"], 0);
            assert_eq!(summary["business_adoption_checked"], false);
            assert_eq!(
                summary["json_keys"],
                json!(["corrections", "schema_version"])
            );
            assert_eq!(summary["unknown_key_count"], 1);
            let printed = summary.to_string();
            assert!(!printed.contains("PRIVATE_BODY_SENTINEL"));
            assert!(!printed.contains("PRIVATE_KEY_SENTINEL"));
            assert!(!printed.contains("private-sentence"));
        }
        #[test]
        fn offline_mode_rejects_send_arguments_before_opening_any_files() {
            for flag in ["--request", "--config", "--output"] {
                let args = [
                    "--decode-saved",
                    "missing.raw",
                    "--operation",
                    "review_batch",
                    flag,
                    "never-open.json",
                ]
                .into_iter()
                .map(OsString::from);
                assert_eq!(run_args(args), Err("offline_mode_rejects_send_arguments"));
            }
            assert_eq!(
                run_args(
                    ["--decode-saved", "missing.raw"]
                        .into_iter()
                        .map(OsString::from)
                ),
                Err("offline_operation_required")
            );
        }
        #[test]
        fn v3_probe_retains_grouping_and_reports_bad_auxiliary_separately() {
            let mut input = request();
            input.target_language = "zh".into();
            let content=br#"{"schema_version":1,"groups":[{"cue_indices":[0,1],"edit_script":"source text is not a program","translation":"discard"},{"cue_indices":[2],"edit_script":null,"translation":"kept"}]}"#;
            for recipe in [
                BatchTextRecipe::CueGroupsAndTextV3,
                BatchTextRecipe::CueGroupsAndTextV4,
            ] {
                input.recipe = recipe;
                let stats = response_stats(&input, content);
                assert!(stats.valid && stats.grouping_valid);
                assert_eq!(stats.group_count, 2);
                assert_eq!(stats.edit_errors, 1);
                assert_eq!(stats.usable_translations, 1);
                assert_eq!(stats.missing_required_translations, 1);
                assert!(!stats.auxiliary_fields_valid());
            }
            input.recipe = BatchTextRecipe::CueGroupsAndTextV2;
            assert!(!response_stats(&input, content).valid);
        }
        #[test]
        fn v3_probe_does_not_repair_duplicate_program_fields_or_bad_coverage() {
            let mut input = request();
            input.recipe = BatchTextRecipe::CueGroupsAndTextV3;
            let content=br#"{"schema_version":1,"groups":[{"cue_indices":[0,1,2],"edit_script":{"schema_version":2,"schema_version":2,"ops":[]}}]}"#;
            let stats = response_stats(&input, content);
            assert!(stats.grouping_valid);
            assert_eq!(stats.edit_errors, 1);
            let bad =
                br#"{"schema_version":1,"groups":[{"cue_indices":[0,1],"edit_script":null}]}"#;
            let stats = response_stats(&input, bad);
            assert!(!stats.valid);
            assert!(!stats.auxiliary_fields_checked);
        }
        #[test]
        fn source_probe_validates_continuous_text_and_isolates_only_bad_auxiliary() {
            let input = json!({"operation":"process_source_text_batch_v1","recipe":"semantic_text_first_v5","schema_version":1,"language":"en","target_language":"zh","window":{"parent_request_hash":"parent","source_complete":false},"context_before":[],"context_after":[],"source_text":"First utterance. Now complete the next one."});
            let typed = ProbeInput::parse(input.clone(), serde_json::to_vec(&input).unwrap().len())
                .unwrap();
            let good=br#"{"schema_version":1,"sentences":[{"source_text":"First utterance.","edit_script":"not a program","translation":"discard"},{"source_text":"Now complete the next one.","edit_script":null,"translation":"retained"}]}"#;
            let stats = typed.stats(good);
            assert!(stats.valid && stats.grouping_valid);
            assert_eq!(stats.edit_errors, 1);
            assert_eq!(stats.usable_translations, 1);
            assert!(
                !typed
                    .stats(
                        br#"{"schema_version":1,"sentences":[{"source_text":"First utterance."}]}"#
                    )
                    .valid
            );
            assert_eq!(typed.cue_count(), None);
            assert!(typed.source_characters().unwrap() > 0);
            assert!(ProbeInput::parse(
                input,
                linewise_core::source_text_batch::MAX_INPUT_BYTES + 1
            )
            .is_err());
        }
        #[test]
        fn source_review_probe_uses_text_schema_without_material_or_time() {
            let input = json!({"operation":"review_source_text_batch_v1","recipe":"semantic_text_first_v5","schema_version":1,"review_recipe":"source_text_review_v1","thinking_recipe":"enabled_v1","language":"en","target_language":"","window":{"parent_request_hash":"parent","source_complete":true},"context_before":[],"context_after":[],"source_text":"First. Next.","processor_plan":[{"source_text":"First. Next.","edit_script":null,"translation":null}]});
            let typed = ProbeInput::parse(input.clone(), serde_json::to_vec(&input).unwrap().len())
                .unwrap();
            let stats=typed.stats(br#"{"schema_version":1,"sentences":[{"source_text":"First.","edit_script":null,"translation":null},{"source_text":"Next.","edit_script":null,"translation":null}]}"#);
            assert!(stats.valid && stats.auxiliary_fields_valid());
            assert_eq!(stats.group_count, 2);
            assert_eq!(typed.cue_count(), None);
            let mut invalid = input;
            invalid["processor_plan"] = json!([]);
            assert!(ProbeInput::parse(invalid, 0).is_err());
        }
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
