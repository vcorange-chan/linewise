//! JSON-RPC 第二传输面。只解码、转发；分组回放明确为离线夹具。
use async_trait::async_trait;
use linewise_app::contract::ProcessSubtitleRequest;
use linewise_bootstrap::{
    assemble, defaults,
    processing_queue::ProcessingCommand,
    processing_runtime::{ProcessingHandle, ProcessingRuntime},
};
use linewise_media::process::ProcessControl;
use linewise_providers::{
    transport::{RawProvider, UnconfiguredProvider},
    ProviderError,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, Write},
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
    let mut speech = None;
    let provider: Arc<dyn RawProvider> = if let Some(path) = config {
        let config = serde_json::from_slice(&std::fs::read(path)?)
            .map_err(|_| "invalid provider configuration")?;
        let (config, speech_settings) =
            linewise_bootstrap::speech_services::split_runtime_config(config)?;
        let secrets = Arc::new(linewise_providers::config::EnvSecrets);
        speech = Some(Arc::new(
            linewise_bootstrap::speech_services::SpeechRuntime::build(
                speech_settings,
                secrets.clone(),
            )?,
        ));
        linewise_bootstrap::http_provider(config, secrets).map_err(std::io::Error::other)?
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
    let app = assemble(defaults::sqlite(
        db.ok_or("--db required")?,
        provider.clone(),
    )?);
    let events = app.event_log();
    let owner = format!("headless-{}", std::process::id());
    #[cfg(windows)]
    let runtime = ProcessingRuntime::start_suspended_with_native(
        app,
        owner,
        Arc::new(
            linewise_bootstrap::windows_ctc_platform::WindowsCtcPlatform::packaged()
                .map_err(io::Error::other)?,
        ),
    );
    #[cfg(not(windows))]
    let runtime = if speech.is_some() {
        ProcessingRuntime::start_suspended(app, owner)
    } else {
        ProcessingRuntime::start(app, owner)
    };
    let mut runtime = runtime.map_err(io::Error::other)?;
    let handle = runtime.handle();
    if let Some(speech) = speech {
        futures::executor::block_on(handle.replace_services(provider, speech))
            .map_err(io::Error::other)?;
    } else {
        #[cfg(windows)]
        futures::executor::block_on(handle.replace_provider(provider)).map_err(io::Error::other)?;
    }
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
                io::stdout().flush()?;
                continue;
            }
        };
        let result = if rpc.jsonrpc != "2.0" {
            Err("invalid JSON-RPC version".into())
        } else {
            futures::executor::block_on(dispatch(&handle, &events, &rpc.method, rpc.params))
        };
        println!(
            "{}",
            match result {
                Ok(value) => json!({"jsonrpc":"2.0","id":rpc.id,"result":value}),
                Err(message) =>
                    json!({"jsonrpc":"2.0","id":rpc.id,"error":{"code":-32000,"message":message}}),
            }
        );
        io::stdout().flush()?;
    }
    runtime.shutdown().map_err(io::Error::other)?;
    Ok(())
}

fn now_ms() -> Result<i64, String> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| "system clock precedes the Unix epoch".into())
        .and_then(|time| {
            i64::try_from(time.as_millis()).map_err(|_| "system clock overflow".into())
        })
}
fn parse<T: serde::de::DeserializeOwned>(params: Value) -> Result<T, String> {
    serde_json::from_value(params).map_err(|e| e.to_string())
}
/// Old script calls await the same durable worker. Only explicit queue-submit
/// calls acknowledge admission immediately and leave stdin available to cancel.
async fn legacy(handle: &ProcessingHandle, command: ProcessingCommand) -> Result<Value, String> {
    let key = command.request_id().to_owned();
    handle.enqueue(command, now_ms()?, &ProcessControl::default())?;
    let job = handle.wait(&key).await?;
    let bytes = linewise_bootstrap::processing_api::result_bytes(&job)?;
    serde_json::from_slice(&bytes).map_err(|_| "invalid saved business result".into())
}
async fn dispatch(
    handle: &ProcessingHandle,
    events: &linewise_app::contract::EventLog,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    match method {
        "speech_service_presets" => {
            serde_json::to_value(linewise_bootstrap::speech_services::speech_service_presets()?)
                .map_err(|_| "speech.invalid_response".into())
        }
        "start_dictation" => Ok(json!(handle.start_dictation()?)),
        "append_dictation_audio" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Input {
                session_id: String,
                pcm: Vec<u8>,
            }
            let input: Input = parse(params)?;
            handle.append_dictation_audio(&input.session_id, input.pcm)?;
            Ok(Value::Null)
        }
        "finish_dictation" | "cancel_dictation" | "dictation_events" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Input {
                session_id: String,
            }
            let input: Input = parse(params)?;
            match method {
                "finish_dictation" => {
                    handle.finish_dictation(&input.session_id)?;
                    Ok(Value::Null)
                }
                "cancel_dictation" => {
                    handle.cancel_dictation(&input.session_id)?;
                    Ok(Value::Null)
                }
                _ => serde_json::to_value(handle.dictation_events(&input.session_id)?)
                    .map_err(|_| "speech.invalid_response".into()),
            }
        }
        "service_presets" => serde_json::to_value(linewise_providers::catalog::service_presets())
            .map_err(|_| "models.invalid_response".into()),
        "discover_service_models" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct DiscoveryRequest {
                chat_endpoint: String,
                credential_ref: String,
            }
            let input: DiscoveryRequest = parse(params)?;
            // Same environment-based credential source as --config. No key is
            // placed in the JSON-RPC request, response or processing journal.
            // Reference catalogs need no key; the shared discovery adapter
            // validates a missing key only if it will make a metadata request.
            let api_key = std::env::var(&input.credential_ref).unwrap_or_default();
            let catalog =
                linewise_providers::catalog::discover_models(input.chat_endpoint, api_key).await?;
            serde_json::to_value(catalog).map_err(|_| "models.invalid_response".into())
        }
        "process_subtitle" => {
            legacy(
                handle,
                ProcessingCommand::Subtitle {
                    request: parse::<ProcessSubtitleRequest>(params)?,
                },
            )
            .await
        }
        "process_text" => {
            legacy(
                handle,
                ProcessingCommand::Text {
                    request: parse(params)?,
                },
            )
            .await
        }
        "process_text_file" => {
            let input: Configured<_, _> = parse(params)?;
            legacy(
                handle,
                ProcessingCommand::TextFile {
                    request: input.request,
                    config: input.config,
                },
            )
            .await
        }
        "process_native_text_file" => {
            let input: Configured<_, _> = parse(params)?;
            legacy(
                handle,
                ProcessingCommand::NativeTextFile {
                    request: input.request,
                    config: input.config,
                },
            )
            .await
        }
        "process_offline_native_text_file" => {
            let input: Configured<_, _> = parse(params)?;
            legacy(
                handle,
                ProcessingCommand::OfflineNativeTextFile {
                    request: input.request,
                    config: input.config,
                },
            )
            .await
        }
        "process_audio" => {
            let input: Configured<_, _> = parse(params)?;
            legacy(
                handle,
                ProcessingCommand::AudioSource {
                    request: input.request,
                    config: input.config,
                },
            )
            .await
        }
        "import_local_transcript" => {
            legacy(
                handle,
                ProcessingCommand::LocalTranscript {
                    request: parse(params)?,
                },
            )
            .await
        }
        "prepare_course" => {
            legacy(
                handle,
                ProcessingCommand::Prepare {
                    translation_recipe:None,
                    request: parse(params)?,
                },
            )
            .await
        }
        "events_since" => Ok(json!(events.since(params["seq"].as_u64().unwrap_or(0)))),
        "workspace_command" => {
            if let Some(result) = linewise_bootstrap::service_check::command(&params).await? {
                return serde_json::from_str(&result)
                    .map_err(|_| "invalid service check response".into());
            }
            if let Some(result) = linewise_bootstrap::native_alignment::inspection_command(&params)?
            {
                return serde_json::from_str(&result).map_err(|_| "invalid model response".into());
            }
            if let Some(result) = linewise_bootstrap::environment::command(&params)? {
                return serde_json::from_str(&result)
                    .map_err(|_| "invalid runtime response".into());
            }
            if let Some(result) =
                linewise_bootstrap::processing_api::command(handle, &params.to_string())?
            {
                return serde_json::from_str(&result).map_err(|_| "invalid queue response".into());
            }
            let app = handle.lock_app().await?;
            let result = app
                .workspace_command(&params.to_string())
                .map_err(|e| e.to_string())?;
            serde_json::from_str(&result).map_err(|e| e.to_string())
        }
        "get_material" => {
            let app = handle.lock_app().await?;
            app.material(params["material_id"].as_str().unwrap_or(""))
                .map(|value| json!(value))
                .map_err(|e| e.to_string())
        }
        "attach_audio" => {
            let request = parse(params)?;
            let app = handle.lock_app().await?;
            linewise_bootstrap::media::attach_audio_request(&app, request, now_ms()?)
                .map(|value| json!(value))
        }
        _ => Err("method not found".into()),
    }
}
