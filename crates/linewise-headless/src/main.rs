//! JSON-RPC 第二传输面。只解码、转发；分组回放明确为离线夹具。
use async_trait::async_trait;
use linewise_app::contract::ProcessSubtitleRequest;
use linewise_bootstrap::{assemble, defaults};
use linewise_providers::{
    transport::{RawProvider, UnconfiguredProvider},
    ProviderError,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    io::{self, BufRead},
    sync::{Arc, Mutex},
};

struct ReplayProvider {
    responses: Mutex<std::collections::VecDeque<Vec<u8>>>,
}
#[async_trait]
impl RawProvider for ReplayProvider {
    fn identity(&self) -> &str {
        "offline-fixture-v1"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .ok_or(ProviderError::RejectedPermanent {
                code: 0,
                detail: "fixture exhausted".into(),
            })
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rpc {
    jsonrpc: String,
    id: Value,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Configured<R, C> {
    request: R,
    config: C,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mut db = None;
    let mut script = None;
    let mut replay = None;
    let mut config = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--db" => db = args.next(),
            "--script" => script = args.next(),
            "--replay" => replay = args.next(),
            "--config" => config = args.next(),
            _ => return Err(format!("unknown argument: {arg}").into()),
        }
    }
    if replay.is_some() && config.is_some() {
        return Err("--replay and --config are mutually exclusive".into());
    }
    let provider: Arc<dyn RawProvider> = if let Some(path) = config {
        let config = serde_json::from_slice(&std::fs::read(path)?)
            .map_err(|_| "invalid provider configuration")?;
        linewise_bootstrap::http_provider(config, Arc::new(linewise_providers::config::EnvSecrets))
            .map_err(std::io::Error::other)?
    } else if let Some(path) = replay {
        let responses: Vec<Value> = serde_json::from_slice(&std::fs::read(path)?)?;
        Arc::new(ReplayProvider {
            responses: Mutex::new(
                responses
                    .into_iter()
                    .map(|v| serde_json::to_vec(&v).unwrap())
                    .collect(),
            ),
        })
    } else {
        Arc::new(UnconfiguredProvider)
    };
    let mut app = assemble(defaults::sqlite(db.ok_or("--db required")?, provider)?);
    let input: Box<dyn BufRead> = if let Some(path) = script {
        Box::new(io::BufReader::new(std::fs::File::open(path)?))
    } else {
        Box::new(io::BufReader::new(io::stdin()))
    };
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let rpc: Rpc = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => {
                println!(
                    "{}",
                    json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}})
                );
                continue;
            }
        };
        let result: Result<Value, String> = if rpc.jsonrpc != "2.0" {
            Err("invalid JSON-RPC version".into())
        } else {
            match rpc.method.as_str() {
                "process_text_file" => {
                    match serde_json::from_value::<
                        Configured<
                            linewise_bootstrap::alignment::TextFileRequest,
                            Option<linewise_bootstrap::alignment::CtcAlignmentConfig>,
                        >,
                    >(rpc.params)
                    {
                        Ok(input) => {
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)?
                                .as_millis() as i64;
                            futures::executor::block_on(linewise_bootstrap::alignment::import_text(
                                &mut app,
                                input.request,
                                input.config,
                                now,
                            ))
                            .map(|r| json!(r))
                        }
                        Err(e) => Err(e.to_string()),
                    }
                }
                "process_audio" => {
                    match serde_json::from_value::<
                        Configured<
                            linewise_bootstrap::speech::AudioFileRequest,
                            linewise_bootstrap::speech::WhisperConfig,
                        >,
                    >(rpc.params)
                    {
                        Ok(input) => {
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)?
                                .as_millis() as i64;
                            futures::executor::block_on(
                                linewise_bootstrap::speech::process_source_file(
                                    &mut app,
                                    input.request,
                                    input.config,
                                    now,
                                ),
                            )
                            .map(|r| json!(r))
                        }
                        Err(e) => Err(e.to_string()),
                    }
                }
                "attach_audio" => {
                    match serde_json::from_value::<linewise_bootstrap::media::AttachAudioRequest>(
                        rpc.params,
                    ) {
                        Ok(request) => {
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)?
                                .as_millis() as i64;
                            linewise_bootstrap::media::attach_audio_request(&app, request, now)
                                .map(|r| json!(r))
                        }
                        Err(e) => Err(e.to_string()),
                    }
                }
                "import_local_transcript" => {
                    match serde_json::from_value::<
                        linewise_bootstrap::local_transcript::LocalTranscriptRequest,
                    >(rpc.params)
                    {
                        Ok(request) => {
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)?
                                .as_millis() as i64;
                            futures::executor::block_on(
                                linewise_bootstrap::local_transcript::import_local_transcript(
                                    &mut app, request, now,
                                ),
                            )
                            .map(|r| json!(r))
                        }
                        Err(e) => Err(e.to_string()),
                    }
                }
                "process_text" => {
                    match serde_json::from_value::<linewise_app::text_import::ProcessTextRequest>(
                        rpc.params,
                    ) {
                        Ok(request) => {
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)?
                                .as_millis() as i64;
                            futures::executor::block_on(app.process_text(request, None, now))
                                .map(|r| json!(r))
                                .map_err(|e| e.to_string())
                        }
                        Err(e) => Err(e.to_string()),
                    }
                }
                "process_subtitle" => {
                    match serde_json::from_value::<ProcessSubtitleRequest>(rpc.params) {
                        Ok(request) => {
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)?
                                .as_millis() as i64;
                            futures::executor::block_on(app.process_subtitle(request, now))
                                .map(|r| json!(r))
                                .map_err(|e| e.to_string())
                        }
                        Err(e) => Err(e.to_string()),
                    }
                }
                "get_material" => app
                    .material(rpc.params["material_id"].as_str().unwrap_or(""))
                    .map(|m| json!(m))
                    .map_err(|e| e.to_string()),
                "prepare_course" => {
                    match serde_json::from_value::<linewise_app::preparation::PrepareCourseRequest>(
                        rpc.params,
                    ) {
                        Ok(request) => {
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)?
                                .as_millis() as i64;
                            futures::executor::block_on(app.prepare_course(request, now))
                                .map(|r| json!(r))
                                .map_err(|e| e.to_string())
                        }
                        Err(e) => Err(e.to_string()),
                    }
                }
                "events_since" => Ok(json!(
                    app.events_since(rpc.params["seq"].as_u64().unwrap_or(0))
                )),
                "workspace_command" => app
                    .workspace_command(&rpc.params.to_string())
                    .and_then(|result| {
                        serde_json::from_str(&result)
                            .map_err(|e| linewise_app::AppError::Invalid(e.to_string()))
                    })
                    .map_err(|e| e.to_string()),
                _ => Err("method not found".into()),
            }
        };
        println!(
            "{}",
            match result {
                Ok(value) => json!({"jsonrpc":"2.0","id":rpc.id,"result":value}),
                Err(message) =>
                    json!({"jsonrpc":"2.0","id":rpc.id,"error":{"code":-32000,"message":message}}),
            }
        );
    }
    Ok(())
}
