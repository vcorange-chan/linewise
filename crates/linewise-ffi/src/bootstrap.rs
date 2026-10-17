//! 根 A：唯一具体工厂调用点；与 headless 共用 assemble。
use futures::lock::Mutex;
use linewise_app::{
    contract::{CommandResult, ProcessSubtitleRequest},
    App,
};
use linewise_bootstrap::{assemble, defaults};
use linewise_providers::transport::UnconfiguredProvider;
use std::sync::{Arc, OnceLock};

struct Session {
    path: String,
    app: App,
}
fn playback_reader() -> &'static std::sync::Mutex<Option<linewise_app::playback::PlaybackReader>> {
    static READER: OnceLock<std::sync::Mutex<Option<linewise_app::playback::PlaybackReader>>> =
        OnceLock::new();
    READER.get_or_init(|| std::sync::Mutex::new(None))
}
fn event_reader() -> &'static std::sync::Mutex<Option<Arc<linewise_app::contract::EventLog>>> {
    static READER: OnceLock<std::sync::Mutex<Option<Arc<linewise_app::contract::EventLog>>>> =
        OnceLock::new();
    READER.get_or_init(|| std::sync::Mutex::new(None))
}
fn cancel_reader(
) -> &'static std::sync::Mutex<Option<linewise_app::cancellation::CancellationToken>> {
    static CANCEL: OnceLock<
        std::sync::Mutex<Option<linewise_app::cancellation::CancellationToken>>,
    > = OnceLock::new();
    CANCEL.get_or_init(|| std::sync::Mutex::new(None))
}
pub fn cancel_current() -> anyhow::Result<()> {
    let reader = cancel_reader()
        .lock()
        .map_err(|_| anyhow::anyhow!("cancellation unavailable"))?;
    reader
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("session is not open"))?
        .cancel();
    Ok(())
}
pub fn begin_operation(request_id: String) -> anyhow::Result<()> {
    anyhow::ensure!(
        linewise_core::execution::valid_request_id(&request_id),
        "request UUID v7 required"
    );
    let reader = cancel_reader()
        .lock()
        .map_err(|_| anyhow::anyhow!("cancellation unavailable"))?;
    reader
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("session is not open"))?
        .reset();
    Ok(())
}
fn session() -> &'static Mutex<Option<Session>> {
    static SESSION: OnceLock<Mutex<Option<Session>>> = OnceLock::new();
    SESSION.get_or_init(|| Mutex::new(None))
}
pub async fn open(path: String) -> anyhow::Result<()> {
    let mut lock = session().lock().await;
    if let Some(existing) = lock.as_ref() {
        anyhow::ensure!(
            existing.path == path,
            "session already open with a different database"
        );
        return Ok(());
    }
    let spec = defaults::sqlite(&path, Arc::new(UnconfiguredProvider))?;
    let app = assemble(spec);
    *playback_reader()
        .lock()
        .map_err(|_| anyhow::anyhow!("playback reader unavailable"))? = Some(app.playback_reader());
    *cancel_reader()
        .lock()
        .map_err(|_| anyhow::anyhow!("cancellation unavailable"))? = Some(app.cancellation_token());
    *event_reader()
        .lock()
        .map_err(|_| anyhow::anyhow!("event reader unavailable"))? = Some(app.event_log());
    *lock = Some(Session { path, app });
    Ok(())
}
pub async fn close() {
    *session().lock().await = None;
    *event_reader().lock().unwrap_or_else(|p| p.into_inner()) = None;
    *cancel_reader().lock().unwrap_or_else(|p| p.into_inner()) = None;
    *playback_reader().lock().unwrap_or_else(|p| p.into_inner()) = None;
}
pub async fn process_audio(
    json: String,
    config: String,
    now: i64,
) -> anyhow::Result<CommandResult> {
    let request =
        serde_json::from_str(&json).map_err(|_| anyhow::anyhow!("invalid audio import request"))?;
    let config = serde_json::from_str(&config)
        .map_err(|_| anyhow::anyhow!("invalid local speech configuration"))?;
    let mut lock = session().lock().await;
    let state = lock
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("session is not open"))?;
    linewise_bootstrap::speech::process_source_file(&mut state.app, request, config, now)
        .await
        .map_err(anyhow::Error::msg)
}
pub async fn import_local_transcript(json: String, now: i64) -> anyhow::Result<CommandResult> {
    let request = serde_json::from_str(&json)
        .map_err(|_| anyhow::anyhow!("invalid local speech response import"))?;
    let mut lock = session().lock().await;
    let state = lock
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("session is not open"))?;
    linewise_bootstrap::local_transcript::import_local_transcript(&mut state.app, request, now)
        .await
        .map_err(anyhow::Error::msg)
}
pub async fn process_text(
    json: String,
    config: Option<String>,
    now: i64,
) -> anyhow::Result<CommandResult> {
    let request =
        serde_json::from_str(&json).map_err(|_| anyhow::anyhow!("invalid text import request"))?;
    let config = config
        .map(|s| serde_json::from_str(&s))
        .transpose()
        .map_err(|_| anyhow::anyhow!("invalid local alignment configuration"))?;
    let mut lock = session().lock().await;
    let state = lock
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("session is not open"))?;
    linewise_bootstrap::alignment::import_text(&mut state.app, request, config, now)
        .await
        .map_err(anyhow::Error::msg)
}
pub async fn attach_audio(json: String, now: i64) -> anyhow::Result<String> {
    let lock = session().lock().await;
    let state = lock
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("session is not open"))?;
    let request = serde_json::from_str(&json)
        .map_err(|_| anyhow::anyhow!("invalid media attachment request"))?;
    let assets = linewise_bootstrap::media::attach_audio_request(&state.app, request, now)
        .map_err(anyhow::Error::msg)?;
    Ok(serde_json::to_string(&assets)?)
}
pub async fn workspace_command(json: String) -> anyhow::Result<String> {
    if let Ok(linewise_app::workspace::WorkspaceCommand::Playback {
        material_id,
        intent,
    }) = serde_json::from_str(&json)
    {
        let reader = playback_reader()
            .lock()
            .map_err(|_| anyhow::anyhow!("playback reader unavailable"))?;
        if let Some(view) = reader
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("session is not open"))?
            .command_if_cached(&material_id, intent)?
        {
            return Ok(serde_json::to_string(&view)?);
        }
    }
    if let Ok(linewise_app::workspace::WorkspaceCommand::EventsSince { seq }) =
        serde_json::from_str(&json)
    {
        let reader = event_reader()
            .lock()
            .map_err(|_| anyhow::anyhow!("event reader unavailable"))?;
        let log = reader
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("session is not open"))?;
        return Ok(serde_json::to_string(&log.since(seq))?);
    }
    let lock = session().lock().await;
    let state = lock
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("session is not open"))?;
    Ok(state.app.workspace_command(&json)?)
}
pub async fn configure_services(config: String, secrets: String) -> anyhow::Result<()> {
    let config = serde_json::from_str(&config)
        .map_err(|_| anyhow::anyhow!("invalid service configuration"))?;
    let values: std::collections::BTreeMap<String, String> = serde_json::from_str(&secrets)
        .map_err(|_| anyhow::anyhow!("invalid credential entries"))?;
    let memory = Arc::new(linewise_providers::config::MemorySecrets::default());
    for (name, value) in values {
        memory
            .insert(name, value)
            .map_err(|_| anyhow::anyhow!("invalid credential"))?;
    }
    let provider = linewise_bootstrap::http_provider(config, memory).map_err(anyhow::Error::msg)?;
    let mut lock = session().lock().await;
    let state = lock
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("session is not open"))?;
    state.app.replace_provider(provider);
    Ok(())
}
pub async fn prepare_course(json: String, now: i64) -> anyhow::Result<String> {
    let request = serde_json::from_str(&json)
        .map_err(|_| anyhow::anyhow!("invalid course preparation request"))?;
    let mut lock = session().lock().await;
    let state = lock
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("session is not open"))?;
    Ok(serde_json::to_string(
        &state.app.prepare_course(request, now).await?,
    )?)
}
pub async fn process(
    request: ProcessSubtitleRequest,
    now_ms: i64,
) -> anyhow::Result<CommandResult> {
    let mut lock = session().lock().await;
    let state = lock
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("session is not open"))?;
    Ok(state.app.process_subtitle(request, now_ms).await?)
}
pub async fn material(id: String) -> anyhow::Result<Option<CommandResult>> {
    let lock = session().lock().await;
    let state = lock
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("session is not open"))?;
    Ok(state.app.material(&id)?.map(|m| CommandResult {
        material_id: m.material_id,
        sentence_count: m.sentences.len(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_init_failure_is_retryable_duplicate_init_is_idempotent_and_close_releases_db() {
        futures::executor::block_on(async {
            close().await;
            let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/ffi-session-tests");
            std::fs::create_dir_all(&root).unwrap();
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let bad = root.join(format!("missing-{stamp}/state.sqlite"));
            assert!(open(bad.to_string_lossy().into_owned()).await.is_err());
            let path = root
                .join(format!("state-{stamp}.sqlite"))
                .to_string_lossy()
                .into_owned();
            open(path.clone()).await.unwrap();
            open(path.clone()).await.unwrap();
            // The real SQLite course is read through App; subsequent clock commands
            // must remain responsive even while a long operation owns Session.
            let stores = defaults::sqlite(&path, Arc::new(UnconfiguredProvider))
                .unwrap()
                .stores;
            let raw = linewise_core::Subtitle {
                lang: "en".into(),
                cues: vec![linewise_core::SubtitleCue {
                    id: 1,
                    start_ms: 100,
                    end_ms: 2000,
                    end_estimated: false,
                    text: "hello".into(),
                    words: vec![],
                }],
            };
            stores
                .materials
                .put(&linewise_core::execution::Material {
                    material_id: "clock".into(),
                    source_hash: "clock-source".into(),
                    processing_fingerprint: "clock-fingerprint".into(),
                    sentences: linewise_core::segment_cues(&raw.cues, &[vec![0]]).unwrap(),
                    raw: raw.clone(),
                    linear: raw,
                })
                .unwrap();
            drop(stores);
            workspace_command(
                r#"{"playback":{"material_id":"clock","intent":{"snapshot":{}}}}"#.into(),
            )
            .await
            .unwrap();
            {
                let _held = session().lock().await;
                assert_eq!(
                    workspace_command(r#"{"events_since":{"seq":0}}"#.into())
                        .await
                        .unwrap(),
                    "[]"
                );
                let snapshot = workspace_command(
                    r#"{"playback":{"material_id":"clock","intent":{"rate":{"rate":1.25}}}}"#
                        .into(),
                )
                .await
                .unwrap();
                assert_eq!(
                    serde_json::from_str::<serde_json::Value>(&snapshot).unwrap()["rate"],
                    1.25
                );
            }
            let cancelled_text = ProcessSubtitleRequest {
                idempotency_key: "019a0000-0000-7000-8000-000000000083".into(),
                source: b"Exact reading draft".to_vec(),
                format: linewise_core::SubtitleFormat::Txt,
                language: "en".into(),
                media_duration_ms: None,
            };
            begin_operation(cancelled_text.idempotency_key.clone()).unwrap();
            cancel_current().unwrap();
            assert!(process(cancelled_text.clone(), 100).await.is_err());
            begin_operation(cancelled_text.idempotency_key.clone()).unwrap();
            let draft = process(cancelled_text, 101).await.unwrap();
            let course: serde_json::Value = serde_json::from_str(
                &workspace_command(
                    serde_json::json!({"course":{"material_id":draft.material_id}}).to_string(),
                )
                .await
                .unwrap(),
            )
            .unwrap();
            assert_eq!(course["reading_only"], true);
            assert!(material("missing".into()).await.unwrap().is_none());
            assert!(open(format!("{path}.other")).await.is_err());
            close().await;
            assert!(material("missing".into()).await.is_err());
            std::fs::rename(&path, format!("{path}.closed")).unwrap();
        });
    }
}
