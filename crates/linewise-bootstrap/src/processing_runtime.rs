//! One owner joins its worker; cloneable handles never own that thread. Async
//! result waits use notifications, not polling or blocking a bridge executor.
use crate::processing_queue::{ProcessingCommand, ProcessingWorker, QueueIngress, WorkerFailure};
use futures::{
    channel::oneshot,
    future::{Either, Shared},
    lock::{Mutex as AsyncMutex, OwnedMutexGuard},
    FutureExt,
};
use linewise_app::{contract::EventLog, playback::PlaybackReader, App};
use linewise_core::{
    ports::{MaterialRepo, NativeStageRepo, ProcessingQueueRepo},
    processing_queue::{
        ProcessingAction, ProcessingJob, QueueOverview, QueueSnapshot, WorkerLease,
    },
    TaskLifecycle,
};
use linewise_media::process::ProcessControl;
use linewise_providers::transport::RawProvider;
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    ops::{Deref, DerefMut},
    sync::{Arc, Condvar, Mutex, Weak},
    thread::JoinHandle,
    time::Duration,
};

/// Stable public diagnostic, produced from typed internal failure sites only.
#[derive(Clone, Copy, Debug, serde::Serialize, PartialEq, Eq)]
pub struct RuntimeFailure {
    pub code: &'static str,
    pub message: &'static str,
}
#[derive(Clone, Copy, Debug)]
enum RuntimeStopFailure {
    RunReady(WorkerFailure),
    UnexpectedExit,
    ThreadFailed,
}
impl RuntimeStopFailure {
    fn public(self) -> RuntimeFailure {
        match self {
            Self::RunReady(error) => {
                let (_, code, message) = error.diagnostic();
                RuntimeFailure { code, message }
            }
            Self::UnexpectedExit | Self::ThreadFailed => RuntimeFailure {
                code: "processing.worker_exited",
                message: "处理线程异常退出，原任务保留。",
            },
        }
    }
}
impl std::fmt::Display for RuntimeStopFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RunReady(error) => write!(
                f,
                "processing worker stopped after a storage or ownership failure: {error}"
            ),
            Self::UnexpectedExit => f.write_str("processing worker exited unexpectedly"),
            Self::ThreadFailed => f.write_str("processing worker thread failed"),
        }
    }
}

struct Control {
    stopping: bool,
    ready: bool,
    error: Option<RuntimeStopFailure>,
    epoch: u64,
    publication: u64,
    serial: u64,
    ingress: QueueIngress,
    text_identity_history: BTreeSet<String>,
    lease: WorkerLease,
    admissions: BTreeMap<u64, ProcessControl>,
    app_calls: BTreeSet<u64>,
    waiters: BTreeMap<u64, oneshot::Sender<()>>,
    stop: Option<oneshot::Sender<()>>,
    #[cfg(feature = "factory-http")]
    speech: Option<Arc<crate::speech_services::SpeechRuntime>>,
}
struct ServicePublication {
    text: Arc<dyn RawProvider>,
    file_speech: Option<Arc<dyn RawProvider>>,
    #[cfg(feature = "factory-http")]
    speech: Option<Arc<crate::speech_services::SpeechRuntime>>,
}
struct SharedState {
    #[cfg(feature = "factory-http")]
    dictation: crate::speech_sessions::DictationSessions,
    shutdown: Arc<AtomicBool>,
    app: Arc<AsyncMutex<App>>,
    repo: Arc<dyn ProcessingQueueRepo>,
    native_stages: Arc<dyn NativeStageRepo>,
    materials: Arc<dyn MaterialRepo>,
    cancellation: linewise_app::cancellation::CancellationToken,
    events: Arc<EventLog>,
    playback: PlaybackReader,
    control: Mutex<Control>,
    wake: Condvar,
    stop: Shared<oneshot::Receiver<()>>,
}
fn running(control: &Control) -> Result<(), String> {
    if let Some(error) = &control.error {
        return Err(error.to_string());
    }
    if control.stopping {
        return Err("processing runtime has stopped".into());
    }
    Ok(())
}
fn initialized(control: &Control) -> Result<(), String> {
    running(control)?;
    if !control.ready {
        return Err("service initialization incomplete; check service settings".into());
    }
    Ok(())
}
fn filter_actions(control: &Control, actions: &mut Vec<ProcessingAction>) {
    if control.stopping || control.error.is_some() {
        actions.clear();
    } else if !control.ready {
        actions.retain(|action| *action != ProcessingAction::Resume);
    }
}
fn serial(control: &mut Control) -> Result<u64, String> {
    control.serial = control
        .serial
        .checked_add(1)
        .ok_or("runtime sequence exhausted")?;
    Ok(control.serial)
}
fn notify(shared: &SharedState, control: &mut Control) {
    control.epoch = control.epoch.wrapping_add(1);
    for (_, waiter) in std::mem::take(&mut control.waiters) {
        let _ = waiter.send(());
    }
    shared.wake.notify_all();
}
fn stop(shared: &SharedState, error: Option<RuntimeStopFailure>) {
    #[cfg(feature = "factory-http")]
    shared.dictation.close();
    let mut control = shared.control.lock().unwrap_or_else(|p| p.into_inner());
    control.stopping = true;
    shared.shutdown.store(true, Ordering::Release);
    if error.is_some() {
        control.error = error;
    }
    for admission in control.admissions.values() {
        admission.cancel();
    }
    shared.cancellation.cancel();
    if let Some(signal) = control.stop.take() {
        let _ = signal.send(());
    }
    notify(shared, &mut control);
}

pub struct ProcessingRuntime {
    handle: ProcessingHandle,
    thread: Option<JoinHandle<()>>,
    worker_lock: Option<Arc<File>>,
}
#[derive(Clone)]
pub struct ProcessingHandle {
    shared: Arc<SharedState>,
}
impl ProcessingRuntime {
    pub fn start(app: App, owner_id: String) -> Result<Self, String> {
        Self::start_with_ready(app, owner_id, true, None)
    }
    /// Restore ownership without consuming persisted work before the settings
    /// layer publishes its verified provider configuration.
    pub fn start_suspended(app: App, owner_id: String) -> Result<Self, String> {
        Self::start_with_ready(app, owner_id, false, None)
    }
    pub fn start_suspended_with_native(
        app: App,
        owner_id: String,
        platform: Arc<dyn crate::native_audio::NativeAudioPlatform>,
    ) -> Result<Self, String> {
        Self::start_with_ready(app, owner_id, false, Some(platform))
    }
    fn start_with_ready(
        app: App,
        owner_id: String,
        ready: bool,
        native: Option<Arc<dyn crate::native_audio::NativeAudioPlatform>>,
    ) -> Result<Self, String> {
        let mut ingress = QueueIngress::from_app(&app);
        if let Some(platform) = native.as_ref() {
            ingress = ingress.with_native_platform(platform.clone());
        }
        let mut worker = ProcessingWorker::open(&ingress, owner_id)?;
        if let Some(platform) = native {
            worker.set_native_platform(&ingress, platform)?;
        }
        let worker_lock = worker.lock_handle();
        let shutdown = Arc::new(AtomicBool::new(false));
        worker.set_shutdown_signal(shutdown.clone());
        let (stop_tx, stop_rx) = oneshot::channel();
        let shared = Arc::new(SharedState {
            #[cfg(feature = "factory-http")]
            dictation: Default::default(),
            shutdown,
            repo: app.processing_queue_repo(),
            native_stages: app.native_stage_repo(),
            materials: app.material_repo(),
            cancellation: app.cancellation_token(),
            events: app.event_log(),
            playback: app.playback_reader(),
            app: Arc::new(AsyncMutex::new(app)),
            control: Mutex::new(Control {
                stopping: false,
                ready,
                error: None,
                epoch: 0,
                publication: 0,
                serial: 0,
                text_identity_history: [ingress.text_identity().to_owned()].into_iter().collect(),
                ingress,
                lease: worker.lease(),
                admissions: BTreeMap::new(),
                app_calls: BTreeSet::new(),
                waiters: BTreeMap::new(),
                stop: Some(stop_tx),
                #[cfg(feature = "factory-http")]
                speech: None,
            }),
            wake: Condvar::new(),
            stop: stop_rx.shared(),
        });
        let state = shared.clone();
        let thread = std::thread::Builder::new()
            .name("linewise-processing".into())
            .spawn(move || drive(worker, state))
            .map_err(|_| "processing worker thread cannot start")?;
        Ok(Self {
            handle: ProcessingHandle { shared },
            thread: Some(thread),
            worker_lock: Some(worker_lock),
        })
    }
    pub fn handle(&self) -> ProcessingHandle {
        self.handle.clone()
    }
    /// True only after shutdown joined the worker, drained all admitted calls,
    /// and released its exclusive ownership. A historical worker failure may
    /// still be returned by shutdown; it does not revoke this exit proof.
    pub fn shutdown_completed(&self) -> bool {
        self.thread.is_none() && self.worker_lock.is_none()
    }
    /// Do not call while retaining an App guard. Queued work stays queued; a
    /// running operation settles from actual business facts before lock release.
    pub fn shutdown(&mut self) -> Result<(), String> {
        stop(&self.handle.shared, None);
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                stop(&self.handle.shared, Some(RuntimeStopFailure::ThreadFailed));
            }
        }
        let mut control = self
            .handle
            .shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        while !control.admissions.is_empty() || !control.app_calls.is_empty() {
            control = self
                .handle
                .shared
                .wake
                .wait(control)
                .unwrap_or_else(|p| p.into_inner());
        }
        let result = match &control.error {
            Some(error) => Err(error.to_string()),
            None => Ok(()),
        };
        drop(control);
        // The worker has really exited, and every admitted App call/file
        // reception has returned. Only now may another process own this DB.
        drop(self.worker_lock.take());
        result
    }
}
impl Drop for ProcessingRuntime {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

fn drive(mut worker: ProcessingWorker, shared: Arc<SharedState>) {
    crate::task_deletion::resume_pending_cleanup(shared.repo.as_ref());
    let mut exit = WorkerExit {
        shared: shared.clone(),
        normal: false,
    };
    loop {
        let epoch = {
            let mut control = shared.control.lock().unwrap_or_else(|p| p.into_inner());
            while !control.stopping && !control.ready {
                control = shared.wake.wait(control).unwrap_or_else(|p| p.into_inner());
            }
            if control.stopping {
                break;
            }
            control.epoch
        };
        // A pending App lock is cancellable, so shutdown never needs to wait for
        // an unrelated retained learning/query guard before releasing the worker.
        let app = futures::executor::block_on(async {
            match futures::future::select(
                Box::pin(shared.app.lock()),
                Box::pin(shared.stop.clone()),
            )
            .await
            {
                Either::Left((app, _)) => Some(app),
                Either::Right(_) => None,
            }
        });
        // The synchronous worker owns its own executor. Leave the lock-acquire
        // executor before entering it; nesting LocalPool executors is invalid.
        let result = match app {
            Some(app)
                if !shared
                    .control
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .stopping =>
            {
                let mut execution = app.processing_execution_context();
                drop(app);
                worker.run_ready(&mut execution)
            }
            _ => Ok(None),
        };
        let mut control = shared.control.lock().unwrap_or_else(|p| p.into_inner());
        match result {
            Ok(Some(_)) => {
                notify(&shared, &mut control);
            }
            Ok(None) => {
                while !control.stopping && control.epoch == epoch {
                    control = shared.wake.wait(control).unwrap_or_else(|p| p.into_inner());
                }
            }
            Err(error) => {
                drop(control);
                // Typed fixed stages are shared by public diagnostics and the
                // existing close/wait error; never expose underlying error text.
                stop(&shared, Some(RuntimeStopFailure::RunReady(error)));
                break;
            }
        }
    }
    exit.normal = true;
}
struct WorkerExit {
    shared: Arc<SharedState>,
    normal: bool,
}
impl Drop for WorkerExit {
    fn drop(&mut self) {
        if !self.normal {
            stop(&self.shared, Some(RuntimeStopFailure::UnexpectedExit));
        }
    }
}

struct Registration {
    shared: Weak<SharedState>,
    id: u64,
    admission: bool,
}
impl Drop for Registration {
    fn drop(&mut self) {
        if let Some(shared) = self.shared.upgrade() {
            let mut control = shared.control.lock().unwrap_or_else(|p| p.into_inner());
            if self.admission {
                control.admissions.remove(&self.id);
                shared.wake.notify_all();
            } else {
                control.waiters.remove(&self.id);
            }
        }
    }
}
/// A received direct App call retains this scope until its synchronous work
/// returns. Neither waiting for App nor holding this guard holds control's mutex.
/// Drop the App mutex before notifying shutdown that this call has finished.
pub struct ProcessingAppGuard {
    app: OwnedMutexGuard<App>,
    _registration: AppCallRegistration,
}
impl Deref for ProcessingAppGuard {
    type Target = App;
    fn deref(&self) -> &App {
        &self.app
    }
}
impl DerefMut for ProcessingAppGuard {
    fn deref_mut(&mut self) -> &mut App {
        &mut self.app
    }
}
struct AppCallRegistration {
    shared: Weak<SharedState>,
    id: u64,
}
impl Drop for AppCallRegistration {
    fn drop(&mut self) {
        if let Some(shared) = self.shared.upgrade() {
            let mut control = shared.control.lock().unwrap_or_else(|p| p.into_inner());
            control.app_calls.remove(&self.id);
            shared.wake.notify_all();
        }
    }
}
fn observable(state: TaskLifecycle) -> bool {
    state.is_terminal()
        || matches!(
            state,
            TaskLifecycle::AwaitingRetry | TaskLifecycle::NeedsManual | TaskLifecycle::Interrupted
        )
}

impl ProcessingHandle {
    #[cfg(feature = "factory-http")]
    pub fn start_dictation(&self) -> Result<String, String> {
        let speech = self.speech_services()?;
        self.shared.dictation.start(speech.as_ref())
    }
    #[cfg(feature = "factory-http")]
    pub fn append_dictation_audio(&self, id: &str, pcm: Vec<u8>) -> Result<(), String> {
        self.shared.dictation.append(id, pcm)
    }
    #[cfg(feature = "factory-http")]
    pub fn finish_dictation(&self, id: &str) -> Result<(), String> {
        self.shared.dictation.finish(id)
    }
    #[cfg(feature = "factory-http")]
    pub fn cancel_dictation(&self, id: &str) -> Result<(), String> {
        self.shared.dictation.cancel(id)
    }
    #[cfg(feature = "factory-http")]
    pub fn dictation_events(
        &self,
        id: &str,
    ) -> Result<Vec<linewise_providers::realtime_asr::RealtimeAsrEvent>, String> {
        self.shared.dictation.events(id)
    }
    /// Received entrypoint calls must use this scope, not retain a naked App Arc.
    /// Stop wakes lock waiters. A granted call may finish while stopping, but the
    /// runtime keeps the OS worker lock until its guard has been dropped.
    pub async fn lock_app(&self) -> Result<ProcessingAppGuard, String> {
        let id = {
            let mut control = self
                .shared
                .control
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            running(&control)?;
            let id = serial(&mut control)?;
            control.app_calls.insert(id);
            id
        };
        let registration = AppCallRegistration {
            shared: Arc::downgrade(&self.shared),
            id,
        };
        let app = match futures::future::select(
            Box::pin(self.shared.app.clone().lock_owned()),
            Box::pin(self.shared.stop.clone()),
        )
        .await
        {
            Either::Left((app, _)) => app,
            Either::Right(_) => return Err("processing runtime has stopped".into()),
        };
        {
            let control = self
                .shared
                .control
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            running(&control)?;
        }
        Ok(ProcessingAppGuard {
            app,
            _registration: registration,
        })
    }
    /// Low-level owner/test access only. Transport entrypoints use lock_app.
    pub fn app(&self) -> Arc<AsyncMutex<App>> {
        self.shared.app.clone()
    }
    pub fn event_log(&self) -> Arc<EventLog> {
        self.shared.events.clone()
    }
    pub fn playback_reader(&self) -> PlaybackReader {
        self.shared.playback.clone()
    }
    /// Public status only; internal storage errors and request data stay local.
    pub fn runtime_notice(&self) -> Option<&'static str> {
        let control = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if control.error.is_some() {
            Some("处理引擎已停止，原任务保留；请关闭并重新打开应用。")
        } else if control.stopping {
            Some("处理引擎正在关闭，原任务保留。")
        } else {
            None
        }
    }
    /// Available even after stopping; normal shutdown does not erase a failure.
    pub fn runtime_failure(&self) -> Option<RuntimeFailure> {
        self.shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .error
            .map(RuntimeStopFailure::public)
    }
    pub fn snapshot(&self) -> Result<QueueSnapshot, String> {
        self.shared
            .repo
            .snapshot()
            .map_err(|_| "queue snapshot unavailable".into())
    }
    pub fn stage_progress(
        &self,
        key: &str,
    ) -> Result<Vec<linewise_core::course_batches::StageProgressView>, String> {
        self.shared
            .repo
            .stage_progress(key)
            .map_err(|_| "processing progress unavailable".into())
    }
    pub fn overview(&self) -> Result<QueueOverview, String> {
        let control = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let mut overview = self
            .shared
            .repo
            .overview()
            .map_err(|_| "queue overview unavailable")?;
        for job in &mut overview.jobs {
            filter_actions(&control, &mut job.allowed_actions);
        }
        Ok(overview)
    }
    pub fn completion_notice(
        &self,
        key: &str,
    ) -> Result<Option<linewise_core::processing_queue::CourseCompletionNotice>, String> {
        self.shared
            .repo
            .completion_notice(key)
            .map_err(|_| "queue completion notice unavailable".into())
    }
    /// A stale result receipt must not advertise capabilities from a newer
    /// revision. Projection is advisory; every mutation still performs its CAS.
    pub fn actions_for(&self, job: &ProcessingJob) -> Result<Vec<ProcessingAction>, String> {
        let control = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let mut actions = self
            .shared
            .repo
            .actions(&job.command.request_id)
            .map_err(|_| "queue actions unavailable")?
            .filter(|actions| actions.revision == job.revision)
            .map_or_else(Vec::new, |actions| actions.allowed_actions);
        filter_actions(&control, &mut actions);
        Ok(actions)
    }
    pub fn get(&self, key: &str) -> Result<Option<ProcessingJob>, String> {
        self.shared
            .repo
            .get(key)
            .map_err(|_| "queue job unavailable".into())
    }
    /// Reads immutable evidence through the store, without waiting for App's
    /// processing mutex or constructing any native/provider execution object.
    pub fn alignment_review(
        &self,
        request_id: &str,
    ) -> Result<crate::native_alignment_report::SavedAlignmentReview, String> {
        use linewise_core::sentence_timing_confirmation::{
            current_confirmations, TimingReviewBinding,
        };
        if self
            .shared
            .repo
            .is_deleted(request_id)
            .map_err(|error| error.to_string())?
        {
            return Err("metadata.job_deleted".into());
        }
        let mut result = crate::native_alignment_report::saved_review(
            self.shared.native_stages.as_ref(),
            request_id,
        )?;
        if let (Some(report), Some(pcm), Some(sentences), Some(review)) = (
            &result.report_sha256,
            &result.pcm_sha256,
            &result.sentences_sha256,
            &result.review,
        ) {
            let binding = TimingReviewBinding {
                source_request_id: request_id.into(),
                report_sha256: report.clone(),
                pcm_sha256: pcm.clone(),
                sentences_sha256: sentences.clone(),
                review_recipe: review.recipe.clone(),
            };
            let records = self
                .shared
                .materials
                .sentence_timing_confirmations(request_id)
                .map_err(|error| error.to_string())?;
            result.confirmations = current_confirmations(&records, &binding);
        }
        Ok(result)
    }
    pub fn open_alignment_audition(
        &self,
        request: crate::alignment_audition::OpenAlignmentAudition,
    ) -> Result<crate::alignment_audition::AlignmentAudition, String> {
        if self
            .shared
            .repo
            .is_deleted(&request.binding.source_request_id)
            .map_err(|error| error.to_string())?
        {
            return Err("metadata.job_deleted".into());
        }
        crate::alignment_audition::open(
            self.shared.native_stages.as_ref(),
            &self.shared.playback,
            request,
            &ProcessControl::from_shared_cancel(self.shared.shutdown.clone()),
        )
    }
    pub fn alignment_audition_intent(
        &self,
        id: &str,
        intent: linewise_app::playback::PlaybackIntent,
    ) -> Result<linewise_app::playback::PlaybackView, String> {
        if !id.starts_with("alignment-audition:") {
            return Err("invalid alignment audition identity".into());
        }
        self.shared
            .playback
            .command_if_cached(id, intent)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "alignment audition closed".into())
    }
    pub fn select_alignment_audition(
        &self,
        id: &str,
        index: usize,
    ) -> Result<linewise_app::playback::PlaybackView, String> {
        self.shared
            .playback
            .select_alignment_audition(id, index)
            .map_err(|error| error.to_string())
    }
    pub fn close_alignment_audition(&self, id: &str) -> Result<(), String> {
        self.shared
            .playback
            .close_alignment_audition(id)
            .map_err(|error| error.to_string())
    }
    pub fn confirm_alignment_timing(
        &self,
        request: linewise_core::sentence_timing_confirmation::ConfirmSentenceTimingRequest,
    ) -> Result<linewise_core::sentence_timing_confirmation::SentenceTimingConfirmation, String>
    {
        if self
            .shared
            .repo
            .is_deleted(&request.binding.source_request_id)
            .map_err(|error| error.to_string())?
        {
            return Err("metadata.job_deleted".into());
        }
        crate::alignment_audition::confirm(
            self.shared.native_stages.as_ref(),
            self.shared.materials.as_ref(),
            request,
        )
    }
    pub fn remove_course(
        &self,
        request: linewise_core::course_deletion::RemoveMyCourseRequest,
    ) -> Result<linewise_app::course_deletion::CourseRemovalView, String> {
        let outcome = {
            // Snapshot typed targets and commit while new admissions are fenced;
            // neither the long-running App mutex nor platform IO is awaited here.
            let mut control = self
                .shared
                .control
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            running(&control)?;
            let result = crate::course_deletion::commit(
                self.shared.materials.as_ref(),
                self.shared.repo.as_ref(),
                &self.shared.playback,
                request,
            )?;
            notify(&self.shared, &mut control);
            result
        };
        Ok(crate::course_deletion::finish_cleanup(
            self.shared.repo.as_ref(),
            outcome,
        ))
    }
    pub fn create_alignment_course(
        &self,
        request: linewise_core::sentence_timing_course::CreateSentenceTimingCourseRequest,
    ) -> Result<linewise_core::ports::TimingCoursePublicationReceipt, String> {
        crate::alignment_course::create(
            self.shared.native_stages.as_ref(),
            self.shared.materials.as_ref(),
            self.shared.repo.as_ref(),
            request,
            &ProcessControl::from_shared_cancel(self.shared.shutdown.clone()),
        )
    }
    pub fn enqueue(
        &self,
        command: ProcessingCommand,
        now: i64,
        source_control: &ProcessControl,
    ) -> Result<ProcessingJob, String> {
        self.enqueue_named(command, now, source_control, None)
    }
    pub fn enqueue_named(
        &self,
        command: ProcessingCommand,
        now: i64,
        source_control: &ProcessControl,
        display_name: Option<&str>,
    ) -> Result<ProcessingJob, String> {
        self.enqueue_with_names(command, now, source_control, display_name, None)
    }
    pub fn enqueue_with_names(
        &self,
        command: ProcessingCommand,
        now: i64,
        source_control: &ProcessControl,
        display_name: Option<&str>,
        default_display_name: Option<&str>,
    ) -> Result<ProcessingJob, String> {
        if self
            .shared
            .repo
            .is_deleted(command.request_id())
            .map_err(|error| error.to_string())?
        {
            return Err("metadata.job_deleted".into());
        }
        if display_name.is_some() && default_display_name.is_some() {
            return Err("metadata.ambiguous_display_name".into());
        }
        let default_display_name = default_display_name
            .map(str::to_owned)
            .or_else(|| {
                display_name
                    .is_none()
                    .then(|| command.default_display_name())
                    .flatten()
            })
            .map(|name| linewise_core::processing_queue::normalize_display_name(&name))
            .transpose()
            .map_err(str::to_owned)?;
        let display_name = display_name
            .map(linewise_core::processing_queue::normalize_display_name)
            .transpose()
            .map_err(str::to_owned)?;
        let material_id = match &command {
            ProcessingCommand::Prepare { request, .. } => Some(request.material_id.clone()),
            _ => None,
        };
        let mut copy = ProcessControl::default();
        copy.timeout = source_control.timeout;
        let (ingress, publication, id) = {
            let mut control = self
                .shared
                .control
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            initialized(&control)?;
            let id = serial(&mut control)?;
            control.admissions.insert(id, copy.clone());
            (control.ingress.clone(), control.publication, id)
        };
        let _registration = Registration {
            shared: Arc::downgrade(&self.shared),
            id,
            admission: true,
        };
        let _forward = AdmissionCancellation::start(source_control.clone(), copy.clone())?;
        let prepared = ingress.prepare_admission(command, now, &copy)?;
        let mut control = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        initialized(&control)?;
        if control.publication != publication {
            return Err(
                "service configuration changed during file acceptance; original receipt retained"
                    .into(),
            );
        }
        if copy.is_cancelled() || source_control.is_cancelled() {
            return Err("queue admission cancelled".into());
        }
        let result = match default_display_name.as_deref() {
            Some(name) => self.shared.repo.enqueue_default_named(
                prepared.command(),
                None,
                name,
                material_id.as_deref(),
            ),
            None => self.shared.repo.enqueue_named(
                prepared.command(),
                None,
                display_name.as_deref(),
                material_id.as_deref(),
            ),
        }
        .map_err(|_| "queue admission conflicted or could not be saved")?;
        notify(&self.shared, &mut control);
        Ok(result)
    }
    pub fn display(
        &self,
        key: &str,
    ) -> Result<linewise_core::processing_queue::JobDisplay, String> {
        self.shared
            .repo
            .display(key)
            .map_err(|_| "queue metadata unavailable")?
            .ok_or_else(|| "metadata.job_not_found".into())
    }
    pub fn rename(
        &self,
        key: &str,
        display_name: &str,
    ) -> Result<linewise_core::processing_queue::JobDisplay, String> {
        linewise_core::processing_queue::normalize_display_name(display_name)
            .map_err(str::to_owned)?;
        let mut control = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        running(&control)?;
        let result = self
            .shared
            .repo
            .rename(key, display_name)
            .map_err(|_| "queue rename conflicted or could not be saved")?;
        notify(&self.shared, &mut control);
        Ok(result)
    }
    pub fn delete_task(
        &self,
        key: &str,
        revision: u64,
    ) -> Result<crate::task_deletion::TaskDeletionReport, String> {
        {
            let control = self
                .shared
                .control
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            running(&control)?;
        }
        let result = crate::task_deletion::delete(self.shared.repo.as_ref(), key, revision)?;
        let mut control = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        notify(&self.shared, &mut control);
        Ok(result)
    }
    pub fn hide(&self, key: &str, revision: u64) -> Result<(), String> {
        let mut control = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        running(&control)?;
        self.shared
            .repo
            .hide(key, revision)
            .map_err(|_| "metadata.job_not_stopped_or_revision_changed")?;
        notify(&self.shared, &mut control);
        Ok(())
    }
    pub fn cancel(&self, key: &str, revision: u64) -> Result<ProcessingJob, String> {
        let mut control = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        running(&control)?;
        let result = self
            .shared
            .repo
            .cancel(key, revision)
            .map_err(|_| "queue cancellation conflicted or could not be saved")?;
        notify(&self.shared, &mut control);
        Ok(result)
    }
    /// Cancel the exact legacy request under the same short gate as enqueue.
    /// Its independent admission signal is cancelled by the caller first.
    pub fn cancel_request(&self, key: &str) -> Result<Option<ProcessingJob>, String> {
        let mut control = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        running(&control)?;
        loop {
            let Some(job) = self
                .shared
                .repo
                .get(key)
                .map_err(|_| "queue cancellation state unavailable")?
            else {
                return Ok(None);
            };
            match self.shared.repo.cancel(key, job.revision) {
                Ok(next) => {
                    notify(&self.shared, &mut control);
                    return Ok(Some(next));
                }
                Err(linewise_core::ports::StorageError::Conflict(_)) => {
                    let next = self
                        .shared
                        .repo
                        .get(key)
                        .map_err(|_| "queue cancellation state unavailable")?
                        .ok_or("queue job disappeared")?;
                    if next.revision != job.revision {
                        continue;
                    }
                    return Err("queue cancellation conflicted".into());
                }
                Err(_) => return Err("queue cancellation could not be saved".into()),
            }
        }
    }
    /// The Active/Restoring receipt is committed before acknowledgement. A
    /// process crash before wake is recovered as Interrupted by the next owner.
    pub fn resume(&self, key: &str, revision: u64) -> Result<ProcessingJob, String> {
        let mut control = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        initialized(&control)?;
        let result = self
            .shared
            .repo
            .resume(&control.lease, key, revision)
            .map_err(|_| "queue resume conflicted or could not be saved")?;
        notify(&self.shared, &mut control);
        Ok(result)
    }
    pub async fn replace_provider(&self, provider: Arc<dyn RawProvider>) -> Result<(), String> {
        self.publish_services(ServicePublication {
            text: provider,
            file_speech: None,
            #[cfg(feature = "factory-http")]
            speech: None,
        })
        .await
    }
    #[cfg(feature = "factory-http")]
    pub async fn replace_services(
        &self,
        provider: Arc<dyn RawProvider>,
        speech: Arc<crate::speech_services::SpeechRuntime>,
    ) -> Result<(), String> {
        self.publish_services(ServicePublication {
            text: provider,
            file_speech: speech.file_provider.clone(),
            speech: Some(speech),
        })
        .await
    }
    #[cfg(feature = "factory-http")]
    pub fn speech_services(&self) -> Result<Arc<crate::speech_services::SpeechRuntime>, String> {
        let control = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        initialized(&control)?;
        control
            .speech
            .clone()
            .ok_or_else(|| "speech.not_configured".into())
    }
    async fn publish_services(&self, services: ServicePublication) -> Result<(), String> {
        {
            let control = self
                .shared
                .control
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            running(&control)?;
        }
        let mut app = self.lock_app().await?;
        let mut control = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        running(&control)?;
        let publication = control
            .publication
            .checked_add(1)
            .ok_or("service publication sequence exhausted")?;
        app.replace_services(services.text, services.file_speech);
        #[cfg(feature = "factory-http")]
        {
            control.speech = services.speech;
        }
        control.ingress = control.ingress.refresh_from_app(&app);
        let published_identity = control.ingress.text_identity().to_owned();
        control.text_identity_history.insert(published_identity);
        control.publication = publication;
        control.ready = true;
        notify(&self.shared, &mut control);
        Ok(())
    }
    pub async fn wait(&self, key: &str) -> Result<ProcessingJob, String> {
        loop {
            // Subscribe before the off-thread read. A concurrent terminal write
            // either appears in that read or has already fired this receiver.
            let (id, receive) = {
                let mut control = self
                    .shared
                    .control
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                let id = serial(&mut control)?;
                let (send, receive) = oneshot::channel();
                control.waiters.insert(id, send);
                (id, receive)
            };
            let registration = Registration {
                shared: Arc::downgrade(&self.shared),
                id,
                admission: false,
            };
            let repo = self.shared.repo.clone();
            let key = key.to_owned();
            let (send, read) = oneshot::channel();
            std::thread::Builder::new()
                .name("linewise-queue-read".into())
                .spawn(move || {
                    let _ = send.send(repo.get(&key));
                })
                .map_err(|_| "queue result reader cannot start")?;
            let job = read
                .await
                .map_err(|_| "queue result reader stopped")?
                .map_err(|_| "queue result unavailable")?
                .ok_or("queue job missing")?;
            if observable(job.state) {
                return Ok(job);
            }
            {
                let control = self
                    .shared
                    .control
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                running(&control)?;
            }
            receive
                .await
                .map_err(|_| "processing notification unavailable")?;
            drop(registration);
        }
    }
}

struct AdmissionCancellation {
    state: Arc<(Mutex<bool>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}
impl AdmissionCancellation {
    fn start(source: ProcessControl, target: ProcessControl) -> Result<Self, String> {
        let state = Arc::new((Mutex::new(false), Condvar::new()));
        let shared = state.clone();
        let thread = std::thread::Builder::new()
            .name("linewise-admission-cancel".into())
            .spawn(move || {
                let (mutex, wake) = &*shared;
                loop {
                    let done = mutex.lock().unwrap_or_else(|p| p.into_inner());
                    if *done {
                        break;
                    }
                    drop(done);
                    if source.is_cancelled() {
                        target.cancel();
                        break;
                    }
                    let done = mutex.lock().unwrap_or_else(|p| p.into_inner());
                    if *done {
                        break;
                    }
                    drop(
                        wake.wait_timeout(done, Duration::from_millis(20))
                            .unwrap_or_else(|p| p.into_inner()),
                    );
                }
            })
            .map_err(|_| "admission cancellation monitor cannot start")?;
        Ok(Self {
            state,
            thread: Some(thread),
        })
    }
}
impl Drop for AdmissionCancellation {
    fn drop(&mut self) {
        *self.state.0.lock().unwrap_or_else(|p| p.into_inner()) = true;
        self.state.1.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(serde::Serialize)]
pub struct TextFailureDecisionView {
    pub cue_grouping_version: u32,
    pub failed_task_id: String,
    pub occurred_at_ms: Option<i64>,
    pub stage: linewise_core::Stage,
    pub provider_identity: Option<String>,
    pub provider_label: Option<String>,
    pub model: Option<String>,
    pub reason_code: String,
    pub retry_used: bool,
    pub can_retry: bool,
    pub can_keep_original: bool,
    pub can_change_service: bool,
}
struct TextFailureReadScope {
    job: ProcessingJob,
    history: Vec<linewise_core::text_failure_resolution::TextFailureResolutionRecord>,
    batch: Option<u64>,
}
/// Display-only read: no text-decision IO for a queued/active/non-text job.
fn read_text_failure_scope(
    job: ProcessingJob,
    history: impl FnOnce() -> Result<
        Vec<linewise_core::text_failure_resolution::TextFailureResolutionRecord>,
        linewise_core::ports::StorageError,
    >,
    batch: impl FnOnce(u64) -> Result<Option<u64>, linewise_core::ports::StorageError>,
    latest: impl FnOnce() -> Result<Option<ProcessingJob>, linewise_core::ports::StorageError>,
) -> Result<Option<TextFailureReadScope>, String> {
    if !matches!(
        job.command.operation,
        linewise_core::processing_queue::ProcessingOperation::AudioSource
            | linewise_core::processing_queue::ProcessingOperation::AudioPcm
    ) || !linewise_core::text_failure_resolution::capabilities(&job, &[]).can_change_service
    {
        return Ok(None);
    }
    let history = match history() {
        Ok(history) => history,
        Err(error) => {
            return text_failure_scope_read_error(
                "text_failure.history_unavailable",
                error,
                &job,
                latest,
            )
        }
    };
    let batch = match batch(job.generation) {
        Ok(batch) => batch,
        Err(error) => {
            return text_failure_scope_read_error(
                "text_failure.batch_scope_unavailable",
                error,
                &job,
                latest,
            )
        }
    };
    Ok(Some(TextFailureReadScope {
        job,
        history,
        batch,
    }))
}
fn text_failure_scope_read_error(
    code: &str,
    error: linewise_core::ports::StorageError,
    observed: &ProcessingJob,
    latest: impl FnOnce() -> Result<Option<ProcessingJob>, linewise_core::ports::StorageError>,
) -> Result<Option<TextFailureReadScope>, String> {
    if matches!(error, linewise_core::ports::StorageError::Conflict(_)) {
        let current = latest().map_err(|_| code.to_owned())?;
        if current.is_none_or(|job| {
            job.generation != observed.generation || job.revision != observed.revision
        }) {
            // Read the new version on the next projection; never reset a journal.
            return Ok(None);
        }
    }
    // Corrupt/IO and same-version conflicts remain actual read failures.
    Err(code.to_owned())
}

impl ProcessingHandle {
    pub fn current_cue_grouping_version(&self) -> u32 {
        self.shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .ingress
            .cue_grouping_version()
    }
    pub fn current_text_service_identity(&self) -> String {
        self.shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .ingress
            .text_identity()
            .to_owned()
    }
    pub fn text_failure_decision(
        &self,
        key: &str,
    ) -> Result<Option<TextFailureDecisionView>, String> {
        let Some(job) = self.get(key)? else {
            return Ok(None);
        };
        let Some(TextFailureReadScope {
            job,
            history,
            batch,
        }) = read_text_failure_scope(
            job,
            || self.shared.repo.text_failure_resolutions(key),
            |generation| self.shared.repo.text_failure_batch(key, generation),
            || self.shared.repo.get(key),
        )?
        else {
            return Ok(None);
        };
        let caps =
            linewise_core::text_failure_resolution::capabilities_for_batch(&job, &history, batch);
        if !caps.can_retry_once && !caps.can_keep_original && !caps.can_change_service {
            return Ok(None);
        }
        let current = self.current_text_service_identity();
        let identity = history
            .last()
            .map(|r| r.selected_text_identity.clone())
            .or_else(|| {
                crate::processing_queue::text_identity_matches_job(&job, &current)
                    .then_some(current)
            });
        let failure = job.failure.as_ref().ok_or("text_failure.failure_missing")?;
        let reason = match failure
            .code
            .strip_prefix("semantic_grouping.v2.")
            .or_else(|| failure.code.strip_prefix("semantic_grouping."))
            .unwrap_or(failure.code.as_str())
        {
            "dispatch_ambiguous" => "result_unknown",
            "provider_rate_limited" => "rate_limited",
            "provider_unavailable" => "service_unavailable",
            "provider_not_sent" => "not_sent",
            "semantic_invalid_response" => "invalid_response",
            _ if failure
                .details
                .as_ref()
                .and_then(|d| d.http_status)
                .is_some_and(|s| s >= 400) =>
            {
                "http_rejected"
            }
            _ => "unknown",
        };
        let cue_version = if failure.code.starts_with("semantic_grouping.v2.") {
            2
        } else if failure.code.starts_with("semantic_grouping.") {
            1
        } else {
            history
                .last()
                .and_then(|record| record.cue_grouping_version)
                .unwrap_or(1)
        };
        Ok(Some(TextFailureDecisionView {
            cue_grouping_version: cue_version,
            failed_task_id: caps.failed_task_id.ok_or("text_failure.failure_missing")?,
            occurred_at_ms: None,
            stage: linewise_core::text_failure_resolution::effective_failure_stage(&job)
                .ok_or("text_failure.stage_missing")?,
            provider_identity: identity,
            provider_label: None,
            model: None,
            reason_code: reason.into(),
            retry_used: !caps.can_retry_once,
            can_retry: caps.can_retry_once,
            can_keep_original: caps.can_keep_original,
            can_change_service: caps.can_change_service,
        }))
    }
    pub fn resolve_text_failure(
        &self,
        request: &linewise_core::text_failure_resolution::TextFailureResolutionRequest,
    ) -> Result<linewise_core::text_failure_resolution::TextFailureResolution, String> {
        let mut control = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        initialized(&control)?;
        let job = self
            .shared
            .repo
            .get(&request.request_id)
            .map_err(|_| "text_failure.job_unavailable")?
            .ok_or("text_failure.job_missing")?;
        if !matches!(
            job.command.operation,
            linewise_core::processing_queue::ProcessingOperation::AudioSource
                | linewise_core::processing_queue::ProcessingOperation::AudioPcm
        ) {
            return Err("text_failure.unsupported_parent".into());
        }
        let history = self
            .shared
            .repo
            .text_failure_resolutions(&request.request_id)
            .map_err(|_| "text_failure.history_unavailable")?;
        let current = control.ingress.text_identity();
        let original = match history.first() {
            Some(record) => record.original_text_identity.as_str(),
            None => control
                .text_identity_history
                .iter()
                .find(|identity| crate::processing_queue::text_identity_matches_job(&job, identity))
                .map(String::as_str)
                .ok_or("text_failure.original_service_identity_unavailable")?,
        };
        let result = self
            .shared
            .repo
            .resolve_text_failure_with_cue_recipe(
                &control.lease,
                request,
                original,
                current,
                control.ingress.cue_grouping_version(),
            )
            .map_err(|error| error.to_string())?;
        notify(&self.shared, &mut control);
        Ok(result)
    }
}

#[cfg(test)]
mod text_failure_projection_race_tests {
    use super::*;
    use linewise_core::{
        cachekey::content_hash,
        ports::StorageError,
        processing_queue::{FailureKind, JobFailure, NewProcessingJob, ProcessingOperation},
        Stage,
    };
    fn job() -> ProcessingJob {
        let payload = b"{}".to_vec();
        ProcessingJob {
            command: NewProcessingJob {
                request_id: "019a0000-0000-7000-8000-000000009601".into(),
                operation: ProcessingOperation::AudioSource,
                payload_hash: content_hash(&payload),
                payload,
                service_identity: "frozen-text-and-speech".into(),
                file_envelope: None,
                created_at_ms: 1,
            },
            enqueue_seq: 1,
            state: TaskLifecycle::NeedsManual,
            stage: Some(Stage::Segment),
            revision: 4,
            generation: 1,
            worker: Some(WorkerLease {
                owner_id: "worker".into(),
                term: 1,
            }),
            cancel_requested: false,
            result: None,
            failure: Some(JobFailure {
                kind: FailureKind::Ambiguous,
                code: "semantic_grouping.dispatch_ambiguous".into(),
                task_id: Some("failed-text-task".into()),
                details: None,
            }),
        }
    }
    #[test]
    fn queue_claim_and_non_text_failures_never_read_text_history_or_batch_scope() {
        for (state, stage) in [
            (TaskLifecycle::Queued, None),
            (TaskLifecycle::Active, Some(Stage::Segment)),
            (TaskLifecycle::NeedsManual, Some(Stage::Asr)),
            (TaskLifecycle::Cancelled, Some(Stage::Segment)),
        ] {
            let mut observed = job();
            observed.state = state;
            observed.stage = stage;
            if stage == Some(Stage::Asr) {
                observed.failure.as_mut().unwrap().code = "provider_unavailable".into();
            }
            if state == TaskLifecycle::Queued {
                observed.generation = 0;
                observed.revision = 1;
            }
            let result = read_text_failure_scope(
                observed,
                || panic!("non-text receipt read failure history"),
                |_| panic!("queued generation must not be queried after claim"),
                || panic!("ineligible projection does not reread"),
            );
            assert!(result.unwrap().is_none());
        }
    }
    #[test]
    fn text_failure_scope_conflict_is_stale_only_after_confirmed_version_change() {
        let observed = job();
        let mut advanced = observed.clone();
        advanced.generation += 1;
        advanced.revision += 1;
        advanced.state = TaskLifecycle::Active;
        let stale = read_text_failure_scope(
            observed.clone(),
            || Ok(vec![]),
            |_| Err(StorageError::Conflict("generation changed".into())),
            || Ok(Some(advanced.clone())),
        );
        assert!(stale.unwrap().is_none());
        let same = read_text_failure_scope(
            observed.clone(),
            || Ok(vec![]),
            |_| {
                Err(StorageError::Conflict(
                    "same generation broken scope".into(),
                ))
            },
            || Ok(Some(observed.clone())),
        );
        assert!(matches!(same, Err(code) if code == "text_failure.batch_scope_unavailable"));
        let corrupt = read_text_failure_scope(
            observed.clone(),
            || Ok(vec![]),
            |_| Err(StorageError::Corrupt("damaged typed receipt".into())),
            || panic!("a newer job cannot conceal actual corruption"),
        );
        assert!(matches!(corrupt, Err(code) if code == "text_failure.batch_scope_unavailable"));
        let valid = read_text_failure_scope(
            observed,
            || Ok(vec![]),
            |_| Ok(Some(2)),
            || panic!("a successful read does not reread"),
        );
        assert_eq!(valid.unwrap().unwrap().batch, Some(2));
    }
}
