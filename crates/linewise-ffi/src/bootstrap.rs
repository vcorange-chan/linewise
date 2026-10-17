//! 根 A：唯一具体工厂调用点；与 headless 共用 assemble。
use futures::lock::Mutex;
use linewise_app::contract::{CommandResult, ProcessSubtitleRequest};
use linewise_bootstrap::{assemble, defaults};
use linewise_bootstrap::{
    processing_queue::ProcessingCommand,
    processing_runtime::{ProcessingHandle, ProcessingRuntime},
};
use linewise_providers::transport::UnconfiguredProvider;
use std::sync::{Arc, OnceLock};

struct Session {
    path: String,
    runtime: ProcessingRuntime,
}
fn processing_reader() -> &'static std::sync::Mutex<Option<ProcessingHandle>> {
    static HANDLE: OnceLock<std::sync::Mutex<Option<ProcessingHandle>>> = OnceLock::new();
    HANDLE.get_or_init(|| std::sync::Mutex::new(None))
}
fn processing_handle() -> anyhow::Result<ProcessingHandle> {
    processing_reader()
        .lock()
        .map_err(|_| anyhow::anyhow!("processing reader unavailable"))?
        .clone()
        .ok_or_else(|| anyhow::anyhow!("session is not open"))
}
#[derive(Default)]
struct LegacyOperation {
    request_id: String,
    cancelled: bool,
    control: linewise_media::process::ProcessControl,
}
fn legacy_operation() -> &'static std::sync::Mutex<LegacyOperation> {
    static CURRENT: OnceLock<std::sync::Mutex<LegacyOperation>> = OnceLock::new();
    CURRENT.get_or_init(|| std::sync::Mutex::new(LegacyOperation::default()))
}
type AdmissionMap =
    std::collections::HashMap<String, (linewise_media::process::ProcessControl, usize)>;
fn legacy_admissions() -> &'static std::sync::Mutex<AdmissionMap> {
    static ADMISSIONS: OnceLock<std::sync::Mutex<AdmissionMap>> = OnceLock::new();
    ADMISSIONS.get_or_init(|| std::sync::Mutex::new(AdmissionMap::new()))
}
struct LegacyAdmission(String);
impl LegacyAdmission {
    fn capture(key: &str) -> anyhow::Result<(linewise_media::process::ProcessControl, Self)> {
        let mut legacy = legacy_operation()
            .lock()
            .map_err(|_| anyhow::anyhow!("operation state unavailable"))?;
        let mut admissions = legacy_admissions()
            .lock()
            .map_err(|_| anyhow::anyhow!("operation admissions unavailable"))?;
        if legacy.request_id != key {
            let control = admissions
                .get(key)
                .map(|(control, _)| control.clone())
                .unwrap_or_default();
            *legacy = LegacyOperation {
                request_id: key.into(),
                cancelled: control.is_cancelled(),
                control,
            };
        }
        anyhow::ensure!(!legacy.cancelled, "Cancelled");
        let (control, count) = admissions
            .entry(key.into())
            .or_insert_with(|| (legacy.control.clone(), 0));
        anyhow::ensure!(!control.is_cancelled(), "Cancelled");
        *count += 1;
        Ok((control.clone(), Self(key.into())))
    }
}
impl Drop for LegacyAdmission {
    fn drop(&mut self) {
        let mut admissions = legacy_admissions()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some((_, count)) = admissions.get_mut(&self.0) {
            *count -= 1;
            if *count == 0 {
                admissions.remove(&self.0);
            }
        }
    }
}
async fn queued(command: ProcessingCommand, now: i64) -> anyhow::Result<Vec<u8>> {
    let key = command.request_id().to_owned();
    anyhow::ensure!(
        linewise_core::execution::valid_request_id(&key),
        "request UUID v7 required"
    );
    let (control, admission) = LegacyAdmission::capture(&key)?;
    let handle = processing_handle()?;
    handle
        .enqueue(command, now, &control)
        .map_err(anyhow::Error::msg)?;
    if control.is_cancelled() {
        handle.cancel_request(&key).map_err(anyhow::Error::msg)?;
    }
    drop(admission);
    let job = handle.wait(&key).await.map_err(anyhow::Error::msg)?;
    linewise_bootstrap::processing_api::result_bytes(&job).map_err(anyhow::Error::msg)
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
pub(crate) fn workspace_event_log() -> anyhow::Result<Arc<linewise_app::contract::EventLog>> {
    event_reader()
        .lock()
        .map_err(|_| anyhow::anyhow!("event reader unavailable"))?
        .clone()
        .ok_or_else(|| anyhow::anyhow!("session is not open"))
}
/// Hold the short reader lock while publishing so close cannot detach the log
/// between the identity check and the send. Never holds the App/worker lock.
pub(crate) fn with_current_event_log<T>(
    expected: &Arc<linewise_app::contract::EventLog>,
    publish: impl FnOnce() -> T,
) -> Option<T> {
    let current = event_reader().lock().ok()?;
    current
        .as_ref()
        .filter(|log| Arc::ptr_eq(log, expected))
        .map(|_| publish())
}
fn cancel_reader(
) -> &'static std::sync::Mutex<Option<linewise_app::cancellation::CancellationToken>> {
    static CANCEL: OnceLock<
        std::sync::Mutex<Option<linewise_app::cancellation::CancellationToken>>,
    > = OnceLock::new();
    CANCEL.get_or_init(|| std::sync::Mutex::new(None))
}
pub fn cancel_current() -> anyhow::Result<()> {
    let handle = processing_handle()?;
    let key = {
        let mut legacy = legacy_operation()
            .lock()
            .map_err(|_| anyhow::anyhow!("operation state unavailable"))?;
        legacy.cancelled = true;
        legacy.control.cancel();
        legacy.request_id.clone()
    };
    if !key.is_empty()
        && handle
            .cancel_request(&key)
            .map_err(anyhow::Error::msg)?
            .is_some()
    {
        return Ok(());
    }
    let reader = cancel_reader()
        .lock()
        .map_err(|_| anyhow::anyhow!("cancellation unavailable"))?;
    reader
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("session is not open"))?
        .cancel_unscoped();
    Ok(())
}
pub fn begin_operation(request_id: String) -> anyhow::Result<()> {
    anyhow::ensure!(
        linewise_core::execution::valid_request_id(&request_id),
        "request UUID v7 required"
    );
    let handle = processing_handle()?;
    let active = handle
        .overview()
        .map_err(anyhow::Error::msg)?
        .jobs
        .iter()
        .any(|job| {
            matches!(
                job.state,
                linewise_core::TaskLifecycle::Active
                    | linewise_core::TaskLifecycle::Restoring
                    | linewise_core::TaskLifecycle::Cancelling
            )
        });
    {
        let mut legacy = legacy_operation()
            .lock()
            .map_err(|_| anyhow::anyhow!("operation state unavailable"))?;
        // Concurrent reception/replay of this UUID is one operation, even if a
        // different user action became current in between. Keep its cancellation
        // signal until every outstanding admission has left the publication gate.
        let control = legacy_admissions()
            .lock()
            .map_err(|_| anyhow::anyhow!("operation admissions unavailable"))?
            .get(&request_id)
            .map(|(control, _)| control.clone())
            .unwrap_or_default();
        *legacy = LegacyOperation {
            request_id,
            cancelled: control.is_cancelled(),
            control,
        };
    }
    // Learning writes use this legacy handshake too. They cannot clear the
    // cancellation flag belonging to an already admitted processing command.
    if active {
        return Ok(());
    }
    let reader = cancel_reader()
        .lock()
        .map_err(|_| anyhow::anyhow!("cancellation unavailable"))?;
    reader
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("session is not open"))?
        .reset_unscoped();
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
    let cancellation = app.cancellation_token();
    static OWNER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let owner = format!(
        "ffi-{}-{}",
        std::process::id(),
        OWNER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    #[cfg(target_os = "android")]
    let runtime = ProcessingRuntime::start_suspended_with_native(
        app,
        owner,
        Arc::new(crate::android_audio_platform::AndroidAudioPlatform),
    )
    .map_err(anyhow::Error::msg)?;
    #[cfg(not(target_os = "android"))]
    let runtime = ProcessingRuntime::start_suspended(app, owner).map_err(anyhow::Error::msg)?;
    let handle = runtime.handle();
    *playback_reader()
        .lock()
        .map_err(|_| anyhow::anyhow!("playback reader unavailable"))? =
        Some(handle.playback_reader());
    *cancel_reader()
        .lock()
        .map_err(|_| anyhow::anyhow!("cancellation unavailable"))? = Some(cancellation);
    *event_reader()
        .lock()
        .map_err(|_| anyhow::anyhow!("event reader unavailable"))? = Some(handle.event_log());
    *processing_reader()
        .lock()
        .map_err(|_| anyhow::anyhow!("processing reader unavailable"))? = Some(handle);
    *lock = Some(Session { path, runtime });
    Ok(())
}
pub async fn close() {
    let mut session_guard = session().lock().await;
    let closing = session_guard.take();
    *processing_reader()
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = None;
    *legacy_operation().lock().unwrap_or_else(|p| p.into_inner()) = LegacyOperation::default();
    *event_reader().lock().unwrap_or_else(|p| p.into_inner()) = None;
    *cancel_reader().lock().unwrap_or_else(|p| p.into_inner()) = None;
    *playback_reader().lock().unwrap_or_else(|p| p.into_inner()) = None;
    if let Some(mut state) = closing {
        let _ = state.runtime.shutdown();
    }
    drop(session_guard);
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
    Ok(serde_json::from_slice(
        &queued(ProcessingCommand::AudioSource { request, config }, now).await?,
    )?)
}
pub async fn import_local_transcript(json: String, now: i64) -> anyhow::Result<CommandResult> {
    let request = serde_json::from_str(&json)
        .map_err(|_| anyhow::anyhow!("invalid local speech response import"))?;
    Ok(serde_json::from_slice(
        &queued(ProcessingCommand::LocalTranscript { request }, now).await?,
    )?)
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
    Ok(serde_json::from_slice(
        &queued(ProcessingCommand::TextFile { request, config }, now).await?,
    )?)
}
pub async fn attach_audio(json: String, now: i64) -> anyhow::Result<String> {
    let app = processing_handle()?.app();
    let app = app.lock().await;
    let request = serde_json::from_str(&json)
        .map_err(|_| anyhow::anyhow!("invalid media attachment request"))?;
    let assets = linewise_bootstrap::media::attach_audio_request(&app, request, now)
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
    let handle = processing_handle()?;
    if let Some(result) =
        linewise_bootstrap::processing_api::command(&handle, &json).map_err(anyhow::Error::msg)?
    {
        return Ok(result);
    }
    let app = handle.app();
    let app = app.lock().await;
    Ok(app.workspace_command(&json)?)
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
    processing_handle()?
        .replace_provider(provider)
        .await
        .map_err(anyhow::Error::msg)
}
pub async fn prepare_course(json: String, now: i64) -> anyhow::Result<String> {
    let request = serde_json::from_str(&json)
        .map_err(|_| anyhow::anyhow!("invalid course preparation request"))?;
    String::from_utf8(queued(ProcessingCommand::Prepare { request }, now).await?)
        .map_err(anyhow::Error::msg)
}
pub async fn process(
    request: ProcessSubtitleRequest,
    now_ms: i64,
) -> anyhow::Result<CommandResult> {
    Ok(serde_json::from_slice(
        &queued(ProcessingCommand::Subtitle { request }, now_ms).await?,
    )?)
}
pub async fn material(id: String) -> anyhow::Result<Option<linewise_core::execution::Material>> {
    let app = processing_handle()?.app();
    let app = app.lock().await;
    Ok(app.material(&id)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct GateProvider {
        entered: std::sync::mpsc::Sender<()>,
        response: std::sync::Mutex<Option<futures::channel::oneshot::Receiver<Vec<u8>>>>,
    }
    #[async_trait::async_trait]
    impl linewise_providers::transport::RawProvider for GateProvider {
        fn identity(&self) -> &str {
            "ffi-queue-fixture"
        }
        async fn send(
            &self,
            _: &str,
            _: &[u8],
        ) -> Result<Vec<u8>, linewise_providers::ProviderError> {
            self.entered.send(()).unwrap();
            let response = self.response.lock().unwrap().take().unwrap();
            Ok(response.await.unwrap())
        }
    }
    async fn verify_queue_during_actual_processing() {
        let (entered, receive) = std::sync::mpsc::channel();
        let (send, response) = futures::channel::oneshot::channel();
        processing_handle()
            .unwrap()
            .replace_provider(Arc::new(GateProvider {
                entered,
                response: std::sync::Mutex::new(Some(response)),
            }))
            .await
            .unwrap();
        let request = ProcessSubtitleRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000903".into(),
            source: b"1\n00:00:00,000 --> 00:00:01,000\nActual first sentence.\n".to_vec(),
            format: linewise_core::SubtitleFormat::Srt,
            language: "en".into(),
            media_duration_ms: None,
        };
        begin_operation(request.idempotency_key.clone()).unwrap();
        let first = std::thread::spawn(move || futures::executor::block_on(process(request, 100)));
        receive
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        // The first future is genuinely waiting in its provider, holding App.
        // The second handshake must not reset its scoped cancellation signal.
        let key = "019a0000-0000-7000-8000-000000000904";
        begin_operation(key.into()).unwrap();
        let receipt:serde_json::Value=serde_json::from_str(&workspace_command(serde_json::json!({"queue_submit":{"command":{"subtitle":{"request":{"idempotency_key":key,"source":b"1\n00:00:00,000 --> 00:00:01,000\nMust stay queued.\n".to_vec(),"format":"srt","language":"en","media_duration_ms":null}}},"now_ms":101}}).to_string()).await.unwrap()).unwrap();
        assert_eq!(receipt["state"], "queued");
        assert!(receipt.get("payload").is_none());
        let summary: serde_json::Value = serde_json::from_str(
            &workspace_command(r#"{"queue_snapshot":{}}"#.into())
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(summary["queue_depth"], 1);
        let events: serde_json::Value = serde_json::from_str(
            &workspace_command(r#"{"events_since":{"seq":0}}"#.into())
                .await
                .unwrap(),
        )
        .unwrap();
        assert!(!events.as_array().unwrap().is_empty());
        cancel_current().unwrap();
        let cancelled: serde_json::Value = serde_json::from_str(
            &workspace_command(serde_json::json!({"queue_get":{"request_id":key}}).to_string())
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(cancelled["state"], "cancelled");
        send.send(br#"{"groups":[[0]]}"#.to_vec()).unwrap();
        assert_eq!(first.join().unwrap().unwrap().sentence_count, 1);
    }
    async fn verify_close_reopen_publishes_only_the_new_session(path: &str) {
        let (entered, receive) = std::sync::mpsc::channel();
        let (send, response) = futures::channel::oneshot::channel();
        processing_handle()
            .unwrap()
            .replace_provider(Arc::new(GateProvider {
                entered,
                response: std::sync::Mutex::new(Some(response)),
            }))
            .await
            .unwrap();
        let request = ProcessSubtitleRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000905".into(),
            source: b"1\n00:00:00,000 --> 00:00:01,000\nClose during this response.\n".to_vec(),
            format: linewise_core::SubtitleFormat::Srt,
            language: "en".into(),
            media_duration_ms: None,
        };
        begin_operation(request.idempotency_key.clone()).unwrap();
        let processing =
            std::thread::spawn(move || futures::executor::block_on(process(request, 102)));
        receive
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        let closing = std::thread::spawn(|| futures::executor::block_on(close()));
        let started = std::time::Instant::now();
        while processing_reader().lock().unwrap().is_some() {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(10),
                "close did not unpublish before joining its live worker"
            );
            std::thread::yield_now();
        }
        assert!(
            session().try_lock().is_none(),
            "close must retain the open/close publication lock"
        );
        let path = path.to_owned();
        let opening = std::thread::spawn(move || futures::executor::block_on(open(path)));
        send.send(br#"{"groups":[[0]]}"#.to_vec()).unwrap();
        closing.join().unwrap();
        opening.join().unwrap().unwrap();
        assert!(processing.join().unwrap().is_err());
        assert!(processing_handle().is_ok());
        let overview: serde_json::Value = serde_json::from_str(
            &workspace_command(r#"{"queue_snapshot":{}}"#.into())
                .await
                .unwrap(),
        )
        .unwrap();
        assert!(overview["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|job| job["request_id"] == "019a0000-0000-7000-8000-000000000905"));
    }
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
            configure_services(r#"{"profiles":[],"routes":{}}"#.into(), "{}".into())
                .await
                .unwrap();
            // Repeated begin of an in-flight file reception must keep the same
            // cancellation signal, including when another action intervenes.
            let receiving = "019a0000-0000-7000-8000-000000000902";
            begin_operation(receiving.into()).unwrap();
            let (control, admission) = LegacyAdmission::capture(receiving).unwrap();
            begin_operation("019a0000-0000-7000-8000-000000000901".into()).unwrap();
            begin_operation(receiving.into()).unwrap();
            let (duplicate, duplicate_admission) = LegacyAdmission::capture(receiving).unwrap();
            cancel_current().unwrap();
            assert!(control.is_cancelled());
            assert!(duplicate.is_cancelled());
            begin_operation(receiving.into()).unwrap();
            assert!(LegacyAdmission::capture(receiving).is_err());
            drop(duplicate_admission);
            drop(admission);
            // A new explicit attempt after every old admission returned can
            // receive a fresh control; it cannot resurrect either old copy.
            begin_operation(receiving.into()).unwrap();
            let (new_control, new_admission) = LegacyAdmission::capture(receiving).unwrap();
            assert!(!new_control.is_cancelled());
            assert!(control.is_cancelled());
            drop(new_admission);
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
                let app = processing_handle().unwrap().app();
                let _held = app.lock().await;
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
            verify_queue_during_actual_processing().await;
            verify_close_reopen_publishes_only_the_new_session(&path).await;
            close().await;
            assert!(material("missing".into()).await.is_err());
            std::fs::rename(&path, format!("{path}.closed")).unwrap();
        });
    }
}
