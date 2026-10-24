//! Explicit, transient settings action. It never changes the active registry,
//! creates a processing job, or runs during application/configuration startup.
use crate::speech_services::{self, DictationAsrRoute, FileAsrRoute};
use futures::{stream, StreamExt};
use linewise_providers::{
    availability::{self, AvailabilityTarget, ServiceCheckOutcome},
    config::{EnvSecrets, Operation, Secret, SecretResolver},
    ProviderError,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckEnvelope {
    check_services: CheckInput,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckInput {
    config: Value,
    // Flutter injects these transiently from secure storage. Headless can omit
    // the map and use exactly the same credential references in its environment.
    #[serde(default)]
    secrets: Option<BTreeMap<String, String>>,
}

struct SuppliedSecrets(BTreeMap<String, String>);
impl SecretResolver for SuppliedSecrets {
    fn resolve(&self, reference: &str) -> Result<Secret, ProviderError> {
        Secret::new(self.0.get(reference).cloned().unwrap_or_default())
    }
}

struct PlannedCheck {
    domain: &'static str,
    profile_id: String,
    model: String,
    uses: Vec<&'static str>,
    target: AvailabilityTarget,
}

#[derive(Serialize)]
struct CheckResult {
    domain: &'static str,
    profile_id: String,
    model: String,
    uses: Vec<&'static str>,
    #[serde(flatten)]
    outcome: ServiceCheckOutcome,
}

type CheckPlan = (Vec<PlannedCheck>, BTreeSet<String>, Vec<&'static str>);

fn plan(config: Value) -> Result<CheckPlan, String> {
    let (chat, speech) = speech_services::split_runtime_config(config)?;
    let missing_routes = [
        (Operation::GroupFragments, "group_fragments"),
        (Operation::RewriteSentence, "rewrite_sentence"),
        (Operation::Translate, "translate"),
    ]
    .into_iter()
    .filter_map(|(operation, name)| chat.routes.profile_id(operation).is_none().then_some(name))
    .collect();
    let mut planned = Vec::new();
    let mut references = BTreeSet::new();
    for profile in chat.profiles {
        references.insert(profile.credential_ref.clone());
        let mut uses: Vec<_> = [
            (Operation::GroupFragments, "group_fragments"),
            (Operation::RewriteSentence, "rewrite_sentence"),
            (Operation::Translate, "translate"),
        ]
        .into_iter()
        .filter_map(|(operation, name)| {
            (chat.routes.profile_id(operation) == Some(profile.id.as_str())).then_some(name)
        })
        .collect();
        let reviewer = chat.routes.profile_id(Operation::ReviewBatch) == Some(profile.id.as_str());
        let separate_role = reviewer
            && !uses.is_empty()
            && profile.effective_request_options(Operation::ReviewBatch) != profile.request_options;
        if reviewer && !separate_role {
            uses.push("verify_equivalence");
        }
        if separate_role || !reviewer {
            planned.push(PlannedCheck {
                domain: "chat",
                profile_id: profile.id.clone(),
                model: profile.model.clone(),
                uses: uses.clone(),
                target: AvailabilityTarget::Chat(profile.clone()),
            });
        }
        if reviewer {
            planned.push(PlannedCheck {
                domain: "chat",
                profile_id: profile.id.clone(),
                model: profile.model.clone(),
                uses: if separate_role {
                    vec!["verify_equivalence"]
                } else {
                    uses
                },
                target: AvailabilityTarget::BatchReview(profile),
            });
        }
    }
    if let Some(settings) = speech {
        for profile in &settings.profiles {
            references.extend(profile.credential_refs.values().cloned());
            let used_for_file = matches!(&settings.routes.file_asr,
                FileAsrRoute::Cloud { profile_id } if profile_id == &profile.id);
            let used_for_live = matches!(&settings.routes.dictation_asr,
                DictationAsrRoute::Cloud { profile_id } if profile_id == &profile.id);
            let mut uses = Vec::new();
            if used_for_file {
                uses.push("file_asr");
            }
            if used_for_live {
                uses.push("dictation_asr");
            }
            let live = speech_services::realtime_config(profile)?;
            let file = speech_services::file_config(profile);
            // A profile is checked once. When both capabilities share it, the
            // outcome's scope states which synthetic protocol was exercised.
            let target = if used_for_live || file.is_none() {
                AvailabilityTarget::RealtimeSpeech(live.ok_or("settings.invalid_profile")?)
            } else {
                AvailabilityTarget::FileSpeech(file.ok_or("settings.invalid_profile")?)
            };
            planned.push(PlannedCheck {
                domain: "speech",
                profile_id: profile.id.clone(),
                model: profile.model.clone(),
                uses,
                target,
            });
        }
    }
    Ok((planned, references, missing_routes))
}

/// Both native workspace_command and JSON-RPC dispatch call this handler before
/// taking the app lock. No queue/journal stores the input or the check results.
pub async fn command(value: &Value) -> Result<Option<String>, String> {
    if value.get("check_services").is_none() {
        return Ok(None);
    }
    let input: CheckEnvelope = serde_json::from_value(value.clone())
        .map_err(|_| "settings.invalid_configuration".to_owned())?;
    let (planned, references, missing_routes) = plan(input.check_services.config)?;
    let secrets: Arc<dyn SecretResolver> = match input.check_services.secrets {
        Some(mut supplied) => Arc::new(SuppliedSecrets(
            references
                .into_iter()
                .filter_map(|reference| supplied.remove(&reference).map(|key| (reference, key)))
                .collect(),
        )),
        None => Arc::new(EnvSecrets),
    };
    let mut completed = stream::iter(planned.into_iter().enumerate().map(|(index, item)| {
        let secrets = secrets.clone();
        async move {
            let mut outcome = availability::check(item.target, secrets).await;
            if item.uses == ["verify_equivalence"]
                && outcome.status != availability::ServiceCheckStatus::Available
            {
                outcome.message = format!(
                    "可选批次核对检查未完成；其余服务设置仍可保存。{}",
                    outcome.message
                );
            }
            (
                index,
                CheckResult {
                    domain: item.domain,
                    profile_id: item.profile_id,
                    model: item.model,
                    uses: item.uses,
                    outcome,
                },
            )
        }
    }))
    .buffer_unordered(4)
    .collect::<Vec<_>>()
    .await;
    completed.sort_by_key(|(index, _)| *index);
    let mut results = completed
        .into_iter()
        .map(|(_, result)| serde_json::to_value(result))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "settings.check_unavailable".to_owned())?;
    if !missing_routes.is_empty() {
        // Configuration completeness is distinct from endpoint availability.
        // Report only during the explicit save check, without another request
        // or refusing to save incomplete/temporarily unused settings.
        results.push(serde_json::json!({
            "domain": "configuration",
            "uses": missing_routes,
            "status": "unverified",
            "code": "settings.operation_not_configured",
            "message": "以下文字用途尚未选择服务；使用这些用途前请完成选择。设置仍已保存。"
        }));
    }
    serde_json::to_string(&serde_json::json!({"results": results}))
        .map(Some)
        .map_err(|_| "settings.check_unavailable".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn four_chat_routes_use_one_check_and_no_secret_is_resolved_while_planning() {
        let (checks, references, missing_routes) = plan(json!({
            "profiles": [{"id":"one","endpoint":"http://127.0.0.1:1/chat/completions",
                "model":"test-model","credential_ref":"one-version","timeout_ms":1000}],
            "routes": {"group_fragments":"one","translate":"one"}
        }))
        .unwrap();
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].uses, ["group_fragments", "translate"]);
        assert_eq!(missing_routes, ["rewrite_sentence"]);
        assert_eq!(references.into_iter().collect::<Vec<_>>(), ["one-version"]);
    }

    #[test]
    fn missing_grouping_is_reported_separately_from_available_text_profiles() {
        let (checks, _, missing) = plan(json!({
            "profiles": [
                {"id":"primary","endpoint":"http://127.0.0.1:1/chat/completions",
                 "model":"primary","credential_ref":"primary-key","timeout_ms":1000},
                {"id":"verify","endpoint":"http://127.0.0.1:1/chat/completions",
                 "model":"verify","credential_ref":"verify-key","timeout_ms":1000}
            ],
            "routes":{"rewrite_sentence":"primary","translate":"primary",
                      "verify_equivalence":"verify"}
        }))
        .unwrap();
        assert_eq!(checks.len(), 2);
        assert_eq!(missing, ["group_fragments"]);
        assert_eq!(checks[0].uses, ["rewrite_sentence", "translate"]);
    }
    #[test]
    fn optional_reviewer_does_not_create_missing_route_and_distinct_wire_roles_are_checked_separately(
    ) {
        let (checks, _, missing) = plan(json!({
            "profiles":[{"id":"one","endpoint":"https://example.invalid/chat","model":"model","credential_ref":"key","timeout_ms":1000,
                "request_options":{"dialect":"deepseek","thinking":"disabled"}}],
            "routes":{"group_fragments":"one","translate":"one","verify_equivalence":"one"}
        })).unwrap();
        assert_eq!(missing, ["rewrite_sentence"]);
        assert_eq!(checks.len(), 2);
        assert_eq!(checks[0].uses, ["group_fragments", "translate"]);
        assert_eq!(checks[1].uses, ["verify_equivalence"]);
        assert!(matches!(checks[0].target, AvailabilityTarget::Chat(_)));
        assert!(matches!(
            checks[1].target,
            AvailabilityTarget::BatchReview(_)
        ));
    }

    #[test]
    fn one_dual_capability_profile_gets_one_live_check_when_used_for_dictation() {
        let (checks, _, _) = plan(json!({"profiles":[],"routes":{},"speech":{
            "schema_version":1,
            "profiles":[{"id":"one","provider_id":"doubao","model":"bigmodel",
                "credential_refs":{"api_key":"version"},"options":{}}],
            "routes":{"file_asr":{"kind":"cloud","profile_id":"one"},
                "dictation_asr":{"kind":"cloud","profile_id":"one"}}
        }}))
        .unwrap();
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].uses, ["file_asr", "dictation_asr"]);
        assert!(matches!(
            checks[0].target,
            AvailabilityTarget::RealtimeSpeech(_)
        ));
    }

    #[test]
    fn absent_action_and_empty_config_make_no_probe() {
        assert!(futures::executor::block_on(command(&json!({"library":{}})))
            .unwrap()
            .is_none());
        let result = futures::executor::block_on(command(&json!({"check_services":{
            "config":{"profiles":[],"routes":{}},"secrets":{"orphan":"bad\nkey"}
        }})))
        .unwrap()
        .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&result).unwrap(),
            json!({"results":[{"domain":"configuration","uses":["group_fragments","rewrite_sentence","translate"],"status":"unverified","code":"settings.operation_not_configured","message":"以下文字用途尚未选择服务；使用这些用途前请完成选择。设置仍已保存。"}]})
        );
    }

    #[test]
    fn batch_reports_each_profile_and_uses_only_its_current_secret_once() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
            thread,
            time::{Duration, Instant},
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}/chat/completions", listener.local_addr().unwrap());
        let peer = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut requests = 0;
            while requests < 2 && Instant::now() < deadline {
                let (mut socket, _) = match listener.accept() {
                    Ok(value) => value,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(error) => panic!("loopback accept failed: {}", error.kind()),
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut bytes = Vec::new();
                let header_end = loop {
                    let mut chunk = [0; 4096];
                    let n = socket.read(&mut chunk).unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&chunk[..n]);
                    if let Some(end) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                        break end + 4;
                    }
                };
                let headers = String::from_utf8_lossy(&bytes[..header_end]).to_ascii_lowercase();
                let length: usize = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .unwrap()
                    .trim()
                    .parse()
                    .unwrap();
                while bytes.len() < header_end + length {
                    let mut chunk = [0; 4096];
                    let n = socket.read(&mut chunk).unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&chunk[..n]);
                }
                let body: Value =
                    serde_json::from_slice(&bytes[header_end..header_end + length]).unwrap();
                let (status, response) = if body["model"] == "good" {
                    assert!(headers.contains("authorization: bearer current-good"));
                    (
                        "200 OK",
                        json!({"choices":[{"message":{"role":"assistant","content":"{\"ok\":true}"},"finish_reason":"stop"}]}),
                    )
                } else {
                    assert_eq!(body["model"], "bad");
                    assert!(headers.contains("authorization: bearer current-bad"));
                    (
                        "401 Unauthorized",
                        json!({"error":{"code":"invalid_api_key","message":"invalid test credential"}}),
                    )
                };
                let body = response.to_string();
                write!(socket, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                requests += 1;
            }
            requests
        });
        let result = futures::executor::block_on(command(&json!({"check_services": {
            "config": {"profiles":[
                {"id":"first","endpoint":endpoint,"model":"good","credential_ref":"new-good","timeout_ms":1000},
                {"id":"second","endpoint":endpoint,"model":"bad","credential_ref":"new-bad","timeout_ms":1000}
            ],"routes":{"group_fragments":"first","rewrite_sentence":"first","translate":"first","verify_equivalence":"second"}},
            "secrets":{"new-good":"current-good","new-bad":"current-bad","orphan":"invalid\nold key"}
        }}))).unwrap().unwrap();
        assert_eq!(peer.join().unwrap(), 2);
        let parsed: Value = serde_json::from_str(&result).unwrap();
        let rows = parsed["results"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["profile_id"], "first");
        assert_eq!(
            rows[0]["uses"],
            json!(["group_fragments", "rewrite_sentence", "translate"])
        );
        assert_eq!(rows[0]["status"], "available");
        assert_eq!(rows[1]["profile_id"], "second");
        assert_eq!(rows[1]["status"], "failed");
        assert_eq!(rows[1]["http_status"], 401);
        assert!(rows[1]["message"]
            .as_str()
            .unwrap()
            .contains("可选批次核对检查未完成"));
        for secret in ["current-good", "current-bad", "invalid\nold key"] {
            assert!(!result.contains(secret));
        }
    }
}
