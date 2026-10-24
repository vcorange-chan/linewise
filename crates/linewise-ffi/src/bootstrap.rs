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
    close_error: Option<String>,
}
fn processing_reader() -> &'static std::sync::Mutex<Option<ProcessingHandle>> {
    static HANDLE: OnceLock<std::sync::Mutex<Option<ProcessingHandle>>> = OnceLock::new();
    HANDLE.get_or_init(|| std::sync::Mutex::new(None))
}
/// Session acceptance is the short reader capture, not construction of an
/// unpolled caller Future. Never run file reception, enqueue, or await here.
fn with_current_processing<T>(
    capture: impl FnOnce(&ProcessingHandle) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let reader = processing_reader()
        .lock()
        .map_err(|_| anyhow::anyhow!("processing reader unavailable"))?;
    let handle = reader
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("session is not open"))?;
    capture(handle)
}
fn processing_handle() -> anyhow::Result<ProcessingHandle> {
    with_current_processing(|handle| Ok(handle.clone()))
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
fn legacy_admissions_changed() -> &'static std::sync::Condvar {
    static CHANGED: std::sync::Condvar = std::sync::Condvar::new();
    &CHANGED
}
fn wait_legacy_admissions() {
    let mut admissions = legacy_admissions()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    while !admissions.is_empty() {
        admissions = legacy_admissions_changed()
            .wait(admissions)
            .unwrap_or_else(|p| p.into_inner());
    }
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
        legacy_admissions_changed().notify_all();
    }
}
async fn queued(command: ProcessingCommand, now: i64) -> anyhow::Result<Vec<u8>> {
    let key = command.request_id().to_owned();
    anyhow::ensure!(
        linewise_core::execution::valid_request_id(&key),
        "request UUID v7 required"
    );
    let (handle, control, admission) = with_current_processing(|handle| {
        let (control, admission) = LegacyAdmission::capture(&key)?;
        Ok((handle.clone(), control, admission))
    })?;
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
    let (handle, key, cancellation) = with_current_processing(|handle| {
        let mut legacy = legacy_operation()
            .lock()
            .map_err(|_| anyhow::anyhow!("operation state unavailable"))?;
        legacy.cancelled = true;
        legacy.control.cancel();
        let cancellation = cancel_reader()
            .lock()
            .map_err(|_| anyhow::anyhow!("cancellation unavailable"))?
            .clone()
            .ok_or_else(|| anyhow::anyhow!("session is not open"))?;
        Ok((handle.clone(), legacy.request_id.clone(), cancellation))
    })?;
    // Durable cancellation may access SQLite; the reader gate is already free.
    // Both this handle and the fallback token remain bound to the captured session.
    if !key.is_empty()
        && handle
            .cancel_request(&key)
            .map_err(anyhow::Error::msg)?
            .is_some()
    {
        return Ok(());
    }
    cancellation.cancel_unscoped();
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
    with_current_processing(|current| {
        anyhow::ensure!(
            Arc::ptr_eq(&current.event_log(), &handle.event_log()),
            "session changed before operation admission"
        );
        let mut legacy = legacy_operation()
            .lock()
            .map_err(|_| anyhow::anyhow!("operation state unavailable"))?;
        // Keep reception cancellation until all captures of this UUID drain.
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
        // An admitted processing command owns its token independently.
        if !active {
            cancel_reader()
                .lock()
                .map_err(|_| anyhow::anyhow!("cancellation unavailable"))?
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("session is not open"))?
                .reset_unscoped();
        }
        Ok(())
    })
}

fn session() -> &'static Mutex<Option<Session>> {
    static SESSION: OnceLock<Mutex<Option<Session>>> = OnceLock::new();
    SESSION.get_or_init(|| Mutex::new(None))
}
pub async fn open(path: String) -> anyhow::Result<()> {
    let mut lock = session().lock().await;
    if let Some(existing) = lock.as_ref() {
        if let Some(error) = &existing.close_error {
            anyhow::bail!("previous session shutdown failed: {error}");
        }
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
    #[cfg(windows)]
    let runtime = ProcessingRuntime::start_suspended_with_native(
        app,
        owner,
        Arc::new(
            linewise_bootstrap::windows_ctc_platform::WindowsCtcPlatform::packaged()
                .map_err(anyhow::Error::msg)?,
        ),
    )
    .map_err(anyhow::Error::msg)?;
    #[cfg(not(any(target_os = "android", windows)))]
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
    {
        let mut reader = processing_reader()
            .lock()
            .map_err(|_| anyhow::anyhow!("processing reader unavailable"))?;
        anyhow::ensure!(
            legacy_admissions()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .is_empty(),
            "previous operation admissions have not drained"
        );
        *legacy_operation().lock().unwrap_or_else(|p| p.into_inner()) = LegacyOperation::default();
        *reader = Some(handle);
    }
    *lock = Some(Session {
        path,
        runtime,
        close_error: None,
    });
    Ok(())
}
pub async fn close() -> anyhow::Result<()> {
    use flutter_rust_bridge::BaseAsyncRuntime;

    // Retain the same namespace guard across shutdown/reopen. Blocking joins
    // cannot run on an async worker: a stopped App waiter must be polled there
    // before its registration can drop and let shutdown finish.
    let session_guard = session().lock().await;
    crate::frb_generated::FLUTTER_RUST_BRIDGE_HANDLER
        .async_runtime()
        .spawn(async move {
            flutter_rust_bridge::spawn_blocking_with(
                move || close_locked(session_guard),
                crate::frb_generated::FLUTTER_RUST_BRIDGE_HANDLER.thread_pool(),
            )
            .await
            .map_err(|error| anyhow::anyhow!("session close worker failed: {error}"))?
        })
        .await
        .map_err(|error| anyhow::anyhow!("session close dispatch failed: {error}"))?
}

fn close_locked(
    mut session_guard: futures::lock::MutexGuard<'static, Option<Session>>,
) -> anyhow::Result<()> {
    let closing = session_guard.take();
    *processing_reader()
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = None;
    *event_reader().lock().unwrap_or_else(|p| p.into_inner()) = None;
    *cancel_reader().lock().unwrap_or_else(|p| p.into_inner()) = None;
    *playback_reader().lock().unwrap_or_else(|p| p.into_inner()) = None;
    if let Some(mut state) = closing {
        let stopped = state.runtime.shutdown();
        // Stop first, then drain callers captured before unpublication. Holding
        // Session prevents reopening/resetting this namespace beneath their Drop.
        wait_legacy_admissions();
        if let Err(error) = stopped {
            // Report the failure to this caller, but retain ownership only if
            // exit remains unproven. A joined, drained worker's old error must
            // not permanently veto every subsequent window-close request.
            if !state.runtime.shutdown_completed() {
                state.close_error = Some(error.clone());
                *session_guard = Some(state);
            }
            return Err(anyhow::anyhow!(error));
        }
    } else {
        wait_legacy_admissions();
    }
    drop(session_guard);
    Ok(())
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
    let handle = processing_handle()?;
    let app = handle.lock_app().await.map_err(anyhow::Error::msg)?;
    let request = serde_json::from_str(&json)
        .map_err(|_| anyhow::anyhow!("invalid media attachment request"))?;
    let assets = linewise_bootstrap::media::attach_audio_request(&app, request, now)
        .map_err(anyhow::Error::msg)?;
    Ok(serde_json::to_string(&assets)?)
}
pub async fn workspace_command(json: String) -> anyhow::Result<String> {
    let value: serde_json::Value = serde_json::from_str(&json)?;
    if let Some(result) = linewise_bootstrap::service_check::command(&value)
        .await
        .map_err(anyhow::Error::msg)?
    {
        return Ok(result);
    }
    if let Some(result) = linewise_bootstrap::native_alignment::inspection_command(&value)
        .map_err(anyhow::Error::msg)?
    {
        return Ok(result);
    }
    if let Some(result) =
        linewise_bootstrap::environment::command(&value).map_err(anyhow::Error::msg)?
    {
        return Ok(result);
    }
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
    let app = handle.lock_app().await.map_err(anyhow::Error::msg)?;
    Ok(app.workspace_command(&json)?)
}
#[cfg(test)]
fn configured_http_provider(
    config: linewise_providers::config::ProviderConfig,
    values: std::collections::BTreeMap<String, String>,
) -> anyhow::Result<Arc<dyn linewise_providers::transport::RawProvider>> {
    configured_services(serde_json::to_value(config)?, values).map(|(provider, _)| provider)
}
fn configured_services(
    config: serde_json::Value,
    mut values: std::collections::BTreeMap<String, String>,
) -> anyhow::Result<(
    Arc<dyn linewise_providers::transport::RawProvider>,
    Arc<linewise_bootstrap::speech_services::SpeechRuntime>,
)> {
    let (config, speech) = linewise_bootstrap::speech_services::split_runtime_config(config)
        .map_err(anyhow::Error::msg)?;
    let memory = Arc::new(linewise_providers::config::MemorySecrets::default());
    let references = config
        .profiles
        .iter()
        .map(|profile| profile.credential_ref.as_str())
        .chain(
            speech
                .iter()
                .flat_map(|settings| settings.profiles.iter())
                .flat_map(|profile| profile.credential_refs.values().map(String::as_str)),
        )
        .collect::<std::collections::BTreeSet<_>>();
    for reference in references {
        // Only this parsed, temporary map is consumed. Historical secure-store
        // versions stay untouched; a shared reference is inserted just once.
        if let Some(value) = values.remove(reference) {
            memory
                .insert(reference.to_owned(), value)
                .map_err(|_| anyhow::anyhow!("settings.invalid_credential"))?;
        }
    }
    let provider =
        linewise_bootstrap::http_provider(config, memory.clone()).map_err(anyhow::Error::msg)?;
    let speech = linewise_bootstrap::speech_services::SpeechRuntime::build(speech, memory)
        .map_err(anyhow::Error::msg)?;
    Ok((provider, Arc::new(speech)))
}
pub async fn configure_services(config: String, secrets: String) -> anyhow::Result<()> {
    let config = serde_json::from_str(&config)
        .map_err(|_| anyhow::anyhow!("settings.invalid_configuration"))?;
    let values = serde_json::from_str(&secrets)
        .map_err(|_| anyhow::anyhow!("settings.invalid_credential"))?;
    let (provider, speech) = configured_services(config, values)?;
    processing_handle()?
        .replace_services(provider, speech)
        .await
        .map_err(anyhow::Error::msg)
}
pub(crate) fn start_dictation() -> anyhow::Result<String> {
    processing_handle()?
        .start_dictation()
        .map_err(anyhow::Error::msg)
}
pub(crate) fn append_dictation_audio(id: String, pcm: Vec<u8>) -> anyhow::Result<()> {
    processing_handle()?
        .append_dictation_audio(&id, pcm)
        .map_err(anyhow::Error::msg)
}
pub(crate) fn finish_dictation(id: String) -> anyhow::Result<()> {
    processing_handle()?
        .finish_dictation(&id)
        .map_err(anyhow::Error::msg)
}
pub(crate) fn cancel_dictation(id: String) -> anyhow::Result<()> {
    processing_handle()?
        .cancel_dictation(&id)
        .map_err(anyhow::Error::msg)
}
pub(crate) fn dictation_events(id: String) -> anyhow::Result<String> {
    Ok(serde_json::to_string(
        &processing_handle()?
            .dictation_events(&id)
            .map_err(anyhow::Error::msg)?,
    )?)
}
pub async fn prepare_course(json: String, now: i64) -> anyhow::Result<String> {
    let request = serde_json::from_str(&json)
        .map_err(|_| anyhow::anyhow!("invalid course preparation request"))?;
    String::from_utf8(queued(ProcessingCommand::Prepare { request,translation_recipe:None }, now).await?)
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
    let handle = processing_handle()?;
    let app = handle.lock_app().await.map_err(anyhow::Error::msg)?;
    Ok(app.material(&id)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credential_config() -> linewise_providers::config::ProviderConfig {
        serde_json::from_value(serde_json::json!({
            "profiles": [
                {"id":"group","endpoint":"https://provider.invalid/chat/completions",
                 "model":"model-a","credential_ref":"active","timeout_ms":1000},
                {"id":"verify","endpoint":"https://provider.invalid/chat/completions",
                 "model":"model-b","credential_ref":"active","timeout_ms":1000}
            ],
            "routes":{"group_fragments":"group"}
        }))
        .unwrap()
    }

    #[test]
    fn configuration_ignores_orphan_credentials_and_accepts_shared_reference() {
        let values = std::collections::BTreeMap::from([
            ("active".into(), "synthetic-valid-key".into()),
            ("old-empty-version".into(), "".into()),
            ("old-control-version".into(), "synthetic\ninvalid".into()),
        ]);
        assert!(configured_http_provider(credential_config(), values).is_ok());
    }

    #[test]
    fn configuration_rejects_invalid_referenced_credentials() {
        for invalid in ["", "\n", "synthetic\0invalid"] {
            let values = std::collections::BTreeMap::from([("active".into(), invalid.into())]);
            let error = configured_http_provider(credential_config(), values)
                .err()
                .unwrap();
            assert_eq!(error.to_string(), "settings.invalid_credential");
        }
    }

    #[test]
    fn configuration_missing_referenced_credential_fails_only_on_use() {
        let provider = configured_http_provider(
            credential_config(),
            std::collections::BTreeMap::from([("old-empty-version".into(), "".into())]),
        )
        .unwrap();
        // Secret resolution fails before a worker/network request is started.
        let error = futures::executor::block_on(provider.send(
            "missing-credential",
            br#"{"operation":"group_fragments","cues":[]}"#,
        ))
        .unwrap_err();
        assert!(matches!(
            error,
            linewise_providers::ProviderError::NotSent {
                cause: linewise_providers::NotSentCause::InvalidInput { .. }
            }
        ));
    }

    #[test]
    fn configuration_retains_independent_model_validation() {
        let mut config = credential_config();
        config.profiles[1].model = config.profiles[0].model.clone();
        config.routes.rewrite_sentence = Some("group".into());
        config.routes.verify_equivalence = Some("verify".into());
        let error = configured_http_provider(
            config,
            std::collections::BTreeMap::from([("active".into(), "synthetic-valid-key".into())]),
        )
        .err()
        .unwrap();
        assert_eq!(error.to_string(), "settings.independent_model_required");
    }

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
        closing.join().unwrap().unwrap();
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
    async fn verify_captured_app_waiter_cannot_write_after_close_and_other_db_reopen(path: &str) {
        use futures::FutureExt;
        open(format!("{path}.old-writer")).await.unwrap();
        let old = processing_handle().unwrap();
        let inspection = old.app();
        let held = inspection.lock().await;
        let mut writing = Box::pin(workspace_command(
            r#"{"set_learning_settings":{"request_id":"019a0000-0000-7000-8000-000000000952","desired_retention":0.8,"now_ms":100}}"#.into(),
        ));
        assert!(writing.as_mut().now_or_never().is_none());
        let closing = std::thread::spawn(|| futures::executor::block_on(close()));
        assert!(writing.await.unwrap_err().to_string().contains("stopped"));
        closing.join().unwrap().unwrap();
        open(format!("{path}.new-writer")).await.unwrap();
        assert!(old.lock_app().await.is_err());
        // The old guard and old handle still exist: neither can rebind the
        // rejected command to this freshly published workspace.
        let value: serde_json::Value = serde_json::from_str(
            &workspace_command(r#"{"learning_settings":{}}"#.into())
                .await
                .unwrap(),
        )
        .unwrap();
        assert!((value["desired_retention"].as_f64().unwrap() - 0.9).abs() < 0.00001);
        drop(held);
        close().await.unwrap();
        open(format!("{path}.old-writer")).await.unwrap();
        let value: serde_json::Value = serde_json::from_str(
            &workspace_command(r#"{"learning_settings":{}}"#.into())
                .await
                .unwrap(),
        )
        .unwrap();
        assert!((value["desired_retention"].as_f64().unwrap() - 0.9).abs() < 0.00001);
        close().await.unwrap();
    }
    async fn verify_close_drains_legacy_capture_and_new_database_resets_cancel(path: &str) {
        let key = "019a0000-0000-7000-8000-000000000954";
        open(format!("{path}.legacy-old")).await.unwrap();
        begin_operation(key.into()).unwrap();
        let (old, control, admission) = with_current_processing(|handle| {
            let (control, admission) = LegacyAdmission::capture(key)?;
            Ok((handle.clone(), control, admission))
        })
        .unwrap();
        cancel_current().unwrap();
        assert!(control.is_cancelled());
        let (sent, finished) = std::sync::mpsc::channel();
        let closing = std::thread::spawn(move || {
            let result = futures::executor::block_on(close());
            sent.send(result).unwrap();
        });
        let started = std::time::Instant::now();
        while processing_reader().lock().unwrap().is_some() {
            assert!(started.elapsed() < std::time::Duration::from_secs(10));
            std::thread::yield_now();
        }
        assert!(matches!(
            finished.recv_timeout(std::time::Duration::from_millis(50)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
        assert!(session().try_lock().is_none());
        // A previously captured caller can only target the stopped old handle.
        assert!(old.lock_app().await.is_err());
        drop(admission);
        finished
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
            .unwrap();
        closing.join().unwrap();
        open(format!("{path}.legacy-new")).await.unwrap();
        // Deliberately do not begin_operation: publishing a new workspace must
        // itself remove the old session's cancellation for this identical UUID.
        let (fresh, admission) =
            with_current_processing(|_| LegacyAdmission::capture(key)).unwrap();
        assert!(!fresh.is_cancelled());
        assert!(control.is_cancelled());
        drop(admission);
        assert!(legacy_admissions().lock().unwrap().is_empty());
        close().await.unwrap();
    }
    async fn verify_shutdown_error_is_reported_but_proven_exit_allows_close_and_reopen(path: &str) {
        struct PanicProvider;
        #[async_trait::async_trait]
        impl linewise_providers::transport::RawProvider for PanicProvider {
            fn identity(&self) -> &str {
                "controlled-worker-panic"
            }
            async fn send(
                &self,
                _: &str,
                _: &[u8],
            ) -> Result<Vec<u8>, linewise_providers::ProviderError> {
                panic!("controlled processing-worker failure")
            }
        }
        open(format!("{path}.close-error")).await.unwrap();
        processing_handle()
            .unwrap()
            .replace_provider(Arc::new(PanicProvider))
            .await
            .unwrap();
        let normal: serde_json::Value = serde_json::from_str(
            &workspace_command(r#"{"queue_snapshot":{}}"#.into())
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(normal.get("runtime_notice"), Some(&serde_json::Value::Null));
        assert_eq!(
            normal.get("runtime_failure"),
            Some(&serde_json::Value::Null)
        );
        let request = ProcessSubtitleRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000953".into(),
            source: b"1\n00:00:00,000 --> 00:00:01,000\nControlled failure.\n".to_vec(),
            format: linewise_core::SubtitleFormat::Srt,
            language: "en".into(),
            media_duration_ms: None,
        };
        assert!(process(request, 100).await.is_err());
        let failed: serde_json::Value = serde_json::from_str(
            &workspace_command(r#"{"queue_snapshot":{}}"#.into())
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            failed["runtime_notice"],
            "处理引擎已停止，原任务保留；请关闭并重新打开应用。"
        );
        assert_eq!(
            failed["runtime_failure"]["code"],
            "processing.worker_exited"
        );
        assert_eq!(
            failed["runtime_failure"]["message"],
            "处理线程异常退出，原任务保留。"
        );
        assert!(!serde_json::to_string(&failed)
            .unwrap()
            .contains("controlled processing-worker failure"));
        assert!(!session()
            .lock()
            .await
            .as_ref()
            .unwrap()
            .runtime
            .shutdown_completed());
        let (_, admission) = with_current_processing(|_| {
            LegacyAdmission::capture("019a0000-0000-7000-8000-000000000955")
        })
        .unwrap();
        let (sent, finished) = std::sync::mpsc::channel();
        let closing = std::thread::spawn(move || {
            sent.send(futures::executor::block_on(close())).unwrap();
        });
        let started = std::time::Instant::now();
        while processing_reader().lock().unwrap().is_some() {
            assert!(started.elapsed() < std::time::Duration::from_secs(10));
            std::thread::yield_now();
        }
        assert!(matches!(
            finished.recv_timeout(std::time::Duration::from_millis(50)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
        drop(admission);
        let first = finished
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
            .unwrap_err()
            .to_string();
        closing.join().unwrap();
        assert!(!first.is_empty());
        assert!(processing_handle().is_err());
        // The original close error remains observed above. Ownership has now
        // really drained, so retrying window close succeeds and a new owner
        // may reopen the same database without test-only state manipulation.
        assert!(session().lock().await.is_none());
        close().await.unwrap();
        open(format!("{path}.close-error")).await.unwrap();
        assert!(processing_handle().is_ok());
        close().await.unwrap();
    }
    fn verify_close_yields_to_a_registered_waiter_on_one_async_executor(path: &str) {
        // One actual executor polls BOTH futures. The previous synchronous
        // shutdown blocks that executor before the waiter can drop its real
        // app_call registration. The deadline only fails a hung regression;
        // it never releases ownership or pretends shutdown has completed.
        let path = format!("{path}.single-async-close");
        let (finished, observed) = std::sync::mpsc::channel();
        let caller = std::thread::spawn(move || {
            futures::executor::block_on(async {
                use futures::FutureExt;
                open(path.clone()).await.unwrap();
                let old = processing_handle().unwrap();
                let inspection = old.app();
                let held = inspection.lock().await;
                let mut writing = Box::pin(workspace_command(
                    r#"{"set_learning_settings":{"request_id":"019a0000-0000-7000-8000-000000000957","desired_retention":0.8,"now_ms":100}}"#.into(),
                ));
                // This poll has entered lock_app, registered the real caller,
                // and parked on held. Nothing here supplies a fake completion.
                assert!(writing.as_mut().now_or_never().is_none());
                let (writing, closing) = futures::join!(writing, close());
                assert!(writing.unwrap_err().to_string().contains("stopped"));
                closing.unwrap();
                assert!(session().lock().await.is_none());
                assert!(old.lock_app().await.is_err());
                drop(held);
                // The rejected call cannot leak into this reopened namespace.
                open(path).await.unwrap();
                let settings: serde_json::Value = serde_json::from_str(
                    &workspace_command(r#"{"learning_settings":{}}"#.into())
                        .await
                        .unwrap(),
                )
                .unwrap();
                assert!((settings["desired_retention"].as_f64().unwrap() - 0.9).abs() < 0.00001);
                close().await.unwrap();
            });
            finished.send(()).unwrap();
        });
        observed
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("close must yield so an admitted App waiter can really exit");
        caller.join().unwrap();
    }

    #[test]
    fn session_init_failure_is_retryable_duplicate_init_is_idempotent_and_close_releases_db() {
        futures::executor::block_on(async {
            close().await.unwrap();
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
            close().await.unwrap();
            assert!(material("missing".into()).await.is_err());
            std::fs::rename(&path, format!("{path}.closed")).unwrap();
            verify_captured_app_waiter_cannot_write_after_close_and_other_db_reopen(&path).await;
            verify_close_drains_legacy_capture_and_new_database_resets_cancel(&path).await;
            verify_shutdown_error_is_reported_but_proven_exit_allows_close_and_reopen(&path).await;
            verify_close_yields_to_a_registered_waiter_on_one_async_executor(&path);
        });
    }
}
