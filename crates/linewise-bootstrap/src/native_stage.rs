//! Shared owner of one synchronous native stage. The platform supplies IO and
//! real exit evidence; it cannot advance the course or release a queue slot.
use linewise_app::cancellation::CancellationToken;
use linewise_core::{
    native_stage::{
        NativeFileRef, NativePermitReclaimProof, NativeStageArtifact, NativeStageKey,
        NativeStageKind, NativeStageOperation, NativeStageRecord, NativeStageRequest,
        NativeStageState, NativeStopProof,
    },
    ports::{NativeStageRepo, ProcessingQueueRepo, StorageError},
    processing_queue::ProcessingJob,
    TaskLifecycle,
};
use linewise_media::{checksum::file_sha256, process::ProcessControl, wav};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Condvar, Mutex,
    },
    thread::JoinHandle,
    time::Duration,
};

const RAW_LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeOutcome {
    Artifact,
    Cancelled,
    Failed,
}

/// No Deserialize: only an injected, trusted adapter can supply exit evidence.
pub struct NativeCall {
    pub artifact: Option<NativeStageArtifact>,
    pub outcome: NativeOutcome,
    pub exit: Option<NativeStopProof>,
}

pub trait NativeStagePort: Send + Sync {
    /// Execute on this call stack. The exact output is atomically published,
    /// never overwritten, and complete raw is retained even after late cancel.
    /// Return no proof for transport/cleanup uncertainty. Do not panic.
    fn execute(&self, permit: &NativeStageRecord) -> NativeCall;
    /// Notification only. It must cover cancellation arriving before execute.
    fn request_cancel(&self, key: &NativeStageKey);
    /// MUST block until actual native/resource/watcher exit is proven. No
    /// timeout, UI disconnect or cancellation flag may resolve uncertainty.
    /// The driver and its worker OS lock remain owned while this waits.
    fn wait_for_exit(&self, key: &NativeStageKey) -> NativeStopProof;
    /// Called only after execute, real exit and the Rust cancel forwarder join.
    /// This removes a dedup/cancel tombstone; it is not a stop proof.
    fn release(&self, key: &NativeStageKey);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeDriverError {
    Cancelled,
    InvalidRequest,
    InputChanged,
    ArtifactInvalid,
    RawTooLarge,
    Storage,
    OwnershipChanged,
    PreviousStageUnresolved,
    PublishedArtifactNeedsRecovery,
    CancellationMonitorUnavailable,
}
/// Read-only rejection evidence, never execution/stop authority. The complete
/// published file stays in its original attempt; oversized bodies stay on disk.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RejectedArtifact {
    version: u32,
    key: NativeStageKey,
    reason: NativeDriverError,
    claimed: Option<NativeFileRef>,
    retained: Option<NativeFileRef>,
}
impl From<StorageError> for NativeDriverError {
    fn from(_: StorageError) -> Self {
        Self::Storage
    }
}

pub struct NativeStageResult {
    pub record: NativeStageRecord,
    pub outcome: NativeOutcome,
    /// Exact bytes also committed with the stage artifact before any parsing.
    pub raw: Option<Vec<u8>>,
}

pub struct NativeStageDriver {
    stages: Arc<dyn NativeStageRepo>,
    queue: Arc<dyn ProcessingQueueRepo>,
    port: Arc<dyn NativeStagePort>,
    root: PathBuf,
    broker_session: String,
    single_call: Mutex<()>,
}
impl NativeStageDriver {
    /// Explicit composition-root construction, never model loading/inference.
    pub fn new(
        stages: Arc<dyn NativeStageRepo>,
        queue: Arc<dyn ProcessingQueueRepo>,
        port: Arc<dyn NativeStagePort>,
        root: &Path,
        broker_session: String,
    ) -> Result<Self, NativeDriverError> {
        if broker_session.is_empty()
            || broker_session.len() > 1024
            || broker_session.chars().any(char::is_control)
        {
            return Err(NativeDriverError::InvalidRequest);
        }
        std::fs::create_dir_all(root).map_err(|_| NativeDriverError::InvalidRequest)?;
        let root = std::fs::canonicalize(root).map_err(|_| NativeDriverError::InvalidRequest)?;
        Ok(Self {
            stages,
            queue,
            port,
            root,
            broker_session,
            single_call: Mutex::new(()),
        })
    }

    pub fn run(
        &self,
        job: &ProcessingJob,
        request: NativeStageRequest,
        cancellation: CancellationToken,
    ) -> Result<NativeStageResult, NativeDriverError> {
        self.run_with_admission(job, request, cancellation, |_| Ok(()))
    }

    /// Commit local execution metadata after the durable permit, but before
    /// dispatch becomes possible. The trusted hook may bind an immutable chunk
    /// plan or the current process identity; it MUST NOT start native work or
    /// change the stage to Running. It runs once for a fresh permit and is never
    /// reconstructed from a historical Sent checkpoint or replayed artifact.
    /// A rejected admission closes the gate and reclaims an undelivered permit.
    pub fn run_with_admission(
        &self,
        job: &ProcessingJob,
        request: NativeStageRequest,
        cancellation: CancellationToken,
        admit: impl FnOnce(&NativeStageRecord) -> Result<(), NativeDriverError>,
    ) -> Result<NativeStageResult, NativeDriverError> {
        let _owner = self
            .single_call
            .lock()
            .map_err(|_| NativeDriverError::PreviousStageUnresolved)?;
        request
            .validate()
            .map_err(|_| NativeDriverError::InvalidRequest)?;
        self.check_job(job)?;
        // Resume may reuse a stopped artifact. A published file with a missing
        // receipt is never silently replaced by another inference attempt.
        let previous = self.stages.list_for_job(&job.command.request_id)?;
        if let Some(old) = previous
            .iter()
            .rev()
            .find(|r| r.key.stage_id == request.stage_id)
        {
            if old.request != request {
                return Err(NativeDriverError::InvalidRequest);
            }
            if old.state != NativeStageState::Stopped {
                return Err(NativeDriverError::PreviousStageUnresolved);
            }
            if let Some(reason) = self.rejected_reason(old)? {
                return Err(reason);
            }
            if let Some(artifact) = &old.artifact {
                let raw = self.verify_artifact(old, artifact)?;
                if old.request.operation.kind().has_json_raw() && self.stages.raw(&old.key)? != raw
                {
                    return Err(NativeDriverError::ArtifactInvalid);
                }
                return Ok(NativeStageResult {
                    record: old.clone(),
                    outcome: NativeOutcome::Artifact,
                    raw,
                });
            }
            if Path::new(&old.output_path)
                .try_exists()
                .map_err(|_| NativeDriverError::ArtifactInvalid)?
            {
                // Process-death recovery can prove exit before the publisher's
                // artifact receipt reached SQLite. Reattach only the reserved
                // old final, keeping its original execution/stop provenance.
                if old.stop.is_none() || self.stages.execution_process(&old.key)?.is_none() {
                    return Err(NativeDriverError::PublishedArtifactNeedsRecovery);
                }
                let artifact = self
                    .published_candidate(old)
                    .ok_or(NativeDriverError::ArtifactInvalid)?;
                let raw = self.verify_artifact(old, &artifact)?;
                let worker = job
                    .worker
                    .as_ref()
                    .ok_or(NativeDriverError::OwnershipChanged)?;
                let recovered = self.stages.recover_stopped_artifact(
                    &old.key,
                    old.revision,
                    worker,
                    &artifact,
                    raw.as_deref(),
                )?;
                return Ok(NativeStageResult {
                    record: recovered,
                    outcome: NativeOutcome::Artifact,
                    raw,
                });
            }
        }
        if cancellation.is_cancelled() {
            return Err(NativeDriverError::Cancelled);
        }
        for input in inputs(&request.operation) {
            verify_file(
                input,
                &ProcessControl::from_shared_cancel(cancellation.shared_flag()),
            )?;
        }
        let output = self.reserve_output(request.operation.kind())?;
        let worker = job
            .worker
            .as_ref()
            .ok_or(NativeDriverError::OwnershipChanged)?;
        let permit = self.stages.permit(
            worker,
            &job.command.request_id,
            job.generation,
            &request,
            &self.broker_session,
            output.to_str().ok_or(NativeDriverError::InvalidRequest)?,
        )?;
        let watcher = match CancelForwarder::start(
            self.stages.clone(),
            self.queue.clone(),
            self.port.clone(),
            permit.key.clone(),
            cancellation.clone(),
        ) {
            Ok(value) => value,
            Err(error) => {
                retry_persistence(|| self.reclaim(&permit))?;
                return Err(error);
            }
        };
        // The synchronous dispatch gate is owned by this stack. No async
        // closure containing the permit exists before this point.
        if cancellation.is_cancelled() || self.check_job(job).is_err() {
            watcher.finish();
            retry_persistence(|| self.reclaim(&permit))?;
            self.port.release(&permit.key);
            return Err(NativeDriverError::Cancelled);
        }
        if let Err(error) = admit(&permit) {
            watcher.finish();
            // Retry only the idempotent local reclaim, never the admission hook
            // or native work. A failed admission may already have saved its plan.
            retry_persistence(|| self.reclaim(&permit))?;
            self.port.release(&permit.key);
            return Err(error);
        }
        // Cancellation may have arrived while the local transaction committed.
        // A saved plan is not authority to send the first chunk after cancel.
        if cancellation.is_cancelled() || self.check_job(job).is_err() {
            watcher.finish();
            retry_persistence(|| self.reclaim(&permit))?;
            self.port.release(&permit.key);
            return Err(NativeDriverError::Cancelled);
        }
        let running = match self.stages.mark_running(
            &permit.key,
            retry_persistence(|| self.current(&permit.key))?.revision,
        ) {
            Ok(value) => value,
            Err(error) => {
                watcher.finish();
                // A possibly committed Running acknowledgement is unknown.
                // Only an exact still-Permitted row permits a no-delivery proof.
                if retry_persistence(|| self.current(&permit.key))?.state
                    == NativeStageState::Permitted
                {
                    retry_persistence(|| self.reclaim(&permit))?;
                }
                self.port.release(&permit.key);
                return Err(error.into());
            }
        };
        // No fallible preflight between mark_running and synchronous delivery.
        let call = self.port.execute(&running);
        // Artifact persistence precedes drain/stop and ignores late cancel.
        let artifact = call
            .artifact
            .clone()
            .or_else(|| self.published_candidate(&running));
        // Try immediately. A failed local transaction does not erase the file
        // or escape the ownership/drain boundary; retry after actual exit.
        let _ = self.preserve(&running, artifact.as_ref());
        let mut exit = call.exit;
        while !exit.as_ref().is_some_and(|p| p.key() == &running.key) {
            // The platform may need an independent cleanup/reconciliation path.
            // It cannot turn an exception/timeout into an ordinary failure and
            // thereby drop this owner's worker lock while native may still live.
            exit = Some(self.port.wait_for_exit(&running.key));
        }
        watcher.finish();
        // The native call may have published only while wait_for_exit blocked.
        // Inspect again, before either stop acknowledgement or broker release.
        let artifact = artifact.or_else(|| self.published_candidate(&running));
        let (raw, rejection) = match retry_persistence(|| {
            self.preserve(&running, artifact.as_ref())
        }) {
            Ok(raw) if call.outcome != NativeOutcome::Artifact || artifact.is_some() => (raw, None),
            Ok(_) => {
                retry_persistence(|| {
                    self.retain_rejected(
                        &running,
                        artifact.as_ref(),
                        NativeDriverError::ArtifactInvalid,
                    )
                })?;
                (None, Some(NativeDriverError::ArtifactInvalid))
            }
            Err(reason @ (NativeDriverError::RawTooLarge | NativeDriverError::ArtifactInvalid)) => {
                // Consumption refusal is not a reason to forget known exit or
                // jam the global slot. Retain exact bytes plus rejection facts
                // first; this is NOT a ResponsePersisted or parsed transcript.
                retry_persistence(|| self.retain_rejected(&running, artifact.as_ref(), reason))?;
                (None, Some(reason))
            }
            Err(error) => return Err(error),
        };
        // The exact proof remains on this owning stack across database faults;
        // no new worker term, JSON boolean or fresh inference replaces it.
        let stopped = retry_persistence(|| {
            self.update(&running.key, |r| {
                self.stages
                    .acknowledge_stop(&r.key, r.revision, exit.as_ref().unwrap())
            })
        })?;
        self.port.release(&running.key);
        let record = stopped;
        if let Some(reason) = rejection {
            return Err(reason);
        }
        if call.outcome == NativeOutcome::Artifact && record.artifact.is_none() {
            return Err(NativeDriverError::ArtifactInvalid);
        }
        Ok(NativeStageResult {
            record,
            outcome: call.outcome,
            raw,
        })
    }

    fn preserve(
        &self,
        record: &NativeStageRecord,
        artifact: Option<&NativeStageArtifact>,
    ) -> Result<Option<Vec<u8>>, NativeDriverError> {
        let Some(artifact) = artifact else {
            return Ok(None);
        };
        let raw = self.verify_artifact(record, artifact)?;
        self.update(&record.key, |r| {
            self.stages
                .persist_artifact(&r.key, r.revision, artifact, raw.as_deref())
        })?;
        Ok(raw)
    }

    fn rejection_path(&self, record: &NativeStageRecord) -> Result<PathBuf, NativeDriverError> {
        let output = Path::new(&record.output_path);
        let parent = output.parent().ok_or(NativeDriverError::ArtifactInvalid)?;
        if std::fs::canonicalize(parent).ok().as_deref() != Some(parent)
            || !parent.starts_with(&self.root)
        {
            return Err(NativeDriverError::ArtifactInvalid);
        }
        Ok(parent.join("rejected.json"))
    }
    fn retain_rejected(
        &self,
        record: &NativeStageRecord,
        artifact: Option<&NativeStageArtifact>,
        reason: NativeDriverError,
    ) -> Result<(), NativeDriverError> {
        let path = self
            .rejection_path(record)
            .map_err(|_| NativeDriverError::Storage)?;
        let output = Path::new(&record.output_path);
        // Never follow a claimed foreign/symlink artifact. Only the exact
        // owned output may supply retained bytes; an empty file is evidence too.
        let retained = if std::fs::symlink_metadata(output).is_ok_and(|m| m.is_file()) {
            Some(NativeFileRef {
                path: record.output_path.clone(),
                byte_len: std::fs::metadata(output)
                    .map_err(|_| NativeDriverError::Storage)?
                    .len(),
                sha256: file_sha256(output, &ProcessControl::default())
                    .map_err(|_| NativeDriverError::Storage)?,
            })
        } else {
            None
        };
        let rejected = RejectedArtifact {
            version: 1,
            key: record.key.clone(),
            reason,
            claimed: artifact.map(|a| a.file.clone()),
            retained,
        };
        let bytes = serde_json::to_vec(&rejected).map_err(|_| NativeDriverError::Storage)?;
        if path.try_exists().map_err(|_| NativeDriverError::Storage)? {
            if read_rejection(&path).map_err(|_| NativeDriverError::Storage)? != bytes {
                return Err(NativeDriverError::Storage);
            }
            #[cfg(unix)]
            std::fs::File::open(path.parent().unwrap())
                .and_then(|dir| dir.sync_all())
                .map_err(|_| NativeDriverError::Storage)?;
            return Ok(());
        }
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let partial = path.with_file_name(format!(
            "rejected-{}-{}.part",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&partial)
            .map_err(|_| NativeDriverError::Storage)?;
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| NativeDriverError::Storage)?;
        drop(file);
        std::fs::hard_link(&partial, &path).map_err(|_| NativeDriverError::Storage)?;
        #[cfg(unix)]
        std::fs::File::open(path.parent().unwrap())
            .and_then(|dir| dir.sync_all())
            .map_err(|_| NativeDriverError::Storage)?;
        // A cleanup failure cannot overwrite successfully published evidence.
        let _ = std::fs::remove_file(partial);
        Ok(())
    }
    fn rejected_reason(
        &self,
        record: &NativeStageRecord,
    ) -> Result<Option<NativeDriverError>, NativeDriverError> {
        let path = self.rejection_path(record)?;
        if !path
            .try_exists()
            .map_err(|_| NativeDriverError::ArtifactInvalid)?
        {
            return Ok(None);
        }
        let rejected: RejectedArtifact = serde_json::from_slice(&read_rejection(&path)?)
            .map_err(|_| NativeDriverError::ArtifactInvalid)?;
        if rejected.version != 1
            || rejected.key != record.key
            || !matches!(
                rejected.reason,
                NativeDriverError::ArtifactInvalid | NativeDriverError::RawTooLarge
            )
        {
            return Err(NativeDriverError::ArtifactInvalid);
        }
        Ok(Some(rejected.reason))
    }

    fn check_job(&self, job: &ProcessingJob) -> Result<(), NativeDriverError> {
        let current = self
            .queue
            .get(&job.command.request_id)?
            .ok_or(NativeDriverError::OwnershipChanged)?;
        if current.worker != job.worker || current.generation != job.generation {
            return Err(NativeDriverError::OwnershipChanged);
        }
        if current.cancel_requested
            || !matches!(
                current.state,
                TaskLifecycle::Active | TaskLifecycle::Restoring
            )
        {
            return Err(NativeDriverError::Cancelled);
        }
        Ok(())
    }
    fn current(&self, key: &NativeStageKey) -> Result<NativeStageRecord, NativeDriverError> {
        self.stages.get(key)?.ok_or(NativeDriverError::Storage)
    }
    fn update(
        &self,
        key: &NativeStageKey,
        change: impl Fn(&NativeStageRecord) -> Result<NativeStageRecord, StorageError>,
    ) -> Result<NativeStageRecord, NativeDriverError> {
        loop {
            let old = self.current(key)?;
            match change(&old) {
                Ok(next) => return Ok(next),
                Err(StorageError::Conflict(_)) if self.current(key)?.revision != old.revision => {
                    continue
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
    fn reclaim(&self, permit: &NativeStageRecord) -> Result<(), NativeDriverError> {
        let proof = NativePermitReclaimProof::after_dispatch_gate_closed_before_delivery(
            permit.key.clone(),
        );
        self.update(&permit.key, |r| {
            self.stages.reclaim_unstarted(&r.key, r.revision, &proof)
        })
        .map(|_| ())
    }
    fn reserve_output(&self, kind: NativeStageKind) -> Result<PathBuf, NativeDriverError> {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| NativeDriverError::InvalidRequest)?
            .as_nanos();
        let directory = self.root.join(format!(
            "{}-{stamp}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&directory).map_err(|_| NativeDriverError::InvalidRequest)?;
        let directory =
            std::fs::canonicalize(directory).map_err(|_| NativeDriverError::InvalidRequest)?;
        if !directory.starts_with(&self.root) {
            return Err(NativeDriverError::InvalidRequest);
        }
        Ok(directory.join(match kind {
            NativeStageKind::Decode => "decoded.wav",
            NativeStageKind::Transcribe | NativeStageKind::Align => "response.json",
        }))
    }
    fn published_candidate(&self, record: &NativeStageRecord) -> Option<NativeStageArtifact> {
        // A final path is only created by the trusted adapter's atomic no-replace
        // publication; .part files can never enter this recovery path.
        identify(Path::new(&record.output_path))
            .ok()
            .map(|file| NativeStageArtifact { file })
    }
    fn verify_artifact(
        &self,
        record: &NativeStageRecord,
        artifact: &NativeStageArtifact,
    ) -> Result<Option<Vec<u8>>, NativeDriverError> {
        let path = Path::new(&record.output_path);
        let canonical =
            std::fs::canonicalize(path).map_err(|_| NativeDriverError::ArtifactInvalid)?;
        if artifact.file.path != record.output_path
            || canonical != path
            || !canonical.starts_with(&self.root)
        {
            return Err(NativeDriverError::ArtifactInvalid);
        }
        if identify(path)? != artifact.file {
            return Err(NativeDriverError::ArtifactInvalid);
        }
        match record.request.operation.kind() {
            NativeStageKind::Decode => {
                let duration = wav::inspect(path)
                    .map_err(|_| NativeDriverError::ArtifactInvalid)?
                    .duration_ms();
                if duration == 0 || duration > 14_400_000 {
                    return Err(NativeDriverError::ArtifactInvalid);
                }
                Ok(None)
            }
            NativeStageKind::Transcribe | NativeStageKind::Align => {
                if artifact.file.byte_len > RAW_LIMIT {
                    return Err(NativeDriverError::RawTooLarge);
                }
                let mut raw = Vec::new();
                std::fs::File::open(path)
                    .and_then(|file| file.take(RAW_LIMIT + 1).read_to_end(&mut raw))
                    .map_err(|_| NativeDriverError::ArtifactInvalid)?;
                if raw.len() as u64 != artifact.file.byte_len
                    || linewise_core::cachekey::content_hash(&raw) != artifact.file.sha256
                {
                    return Err(NativeDriverError::ArtifactInvalid);
                }
                Ok(Some(raw))
            }
        }
    }
}
fn read_rejection(path: &Path) -> Result<Vec<u8>, NativeDriverError> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(128 * 1024 + 1).read_to_end(&mut bytes))
        .map_err(|_| NativeDriverError::Storage)?;
    if bytes.len() > 128 * 1024 {
        return Err(NativeDriverError::ArtifactInvalid);
    }
    Ok(bytes)
}
fn retry_persistence<T>(
    mut save: impl FnMut() -> Result<T, NativeDriverError>,
) -> Result<T, NativeDriverError> {
    loop {
        match save() {
            // Only repeat local, idempotent persistence. The same native call
            // has already exited and must NEVER be executed again here. Retain
            // the owning stack/worker OS lock until the required facts commit.
            Err(NativeDriverError::Storage) => {
                std::thread::park_timeout(Duration::from_millis(100))
            }
            result => return result,
        }
    }
}
fn inputs(operation: &NativeStageOperation) -> Vec<&NativeFileRef> {
    match operation {
        NativeStageOperation::AcousticOnly { pcm, acoustic, .. } => vec![pcm, &acoustic.model],
        NativeStageOperation::Decode { source } => vec![source],
        NativeStageOperation::Transcribe { pcm, model, .. } => vec![pcm, model],
        NativeStageOperation::Align {
            pcm,
            model,
            acoustic,
            ..
        } => {
            let mut files = vec![pcm, model];
            if let Some(acoustic) = acoustic {
                files.push(&acoustic.model);
            }
            files
        }
    }
}
fn identify(path: &Path) -> Result<NativeFileRef, NativeDriverError> {
    let metadata =
        std::fs::symlink_metadata(path).map_err(|_| NativeDriverError::ArtifactInvalid)?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(NativeDriverError::ArtifactInvalid);
    }
    Ok(NativeFileRef {
        path: path
            .to_str()
            .ok_or(NativeDriverError::InvalidRequest)?
            .into(),
        byte_len: metadata.len(),
        sha256: file_sha256(path, &ProcessControl::default())
            .map_err(|_| NativeDriverError::ArtifactInvalid)?,
    })
}
fn verify_file(file: &NativeFileRef, control: &ProcessControl) -> Result<(), NativeDriverError> {
    let path = Path::new(&file.path);
    if !file.validate()
        || std::fs::canonicalize(path).ok().as_deref() != Some(path)
        || std::fs::metadata(path).ok().map(|m| m.len()) != Some(file.byte_len)
        || file_sha256(path, control).ok().as_deref() != Some(&file.sha256)
    {
        return Err(NativeDriverError::InputChanged);
    }
    Ok(())
}

struct CancelForwarder {
    state: Arc<(Mutex<bool>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}
impl CancelForwarder {
    fn start(
        stages: Arc<dyn NativeStageRepo>,
        queue: Arc<dyn ProcessingQueueRepo>,
        port: Arc<dyn NativeStagePort>,
        key: NativeStageKey,
        cancellation: CancellationToken,
    ) -> Result<Self, NativeDriverError> {
        let state = Arc::new((Mutex::new(false), Condvar::new()));
        let shared = state.clone();
        let thread = std::thread::Builder::new().name("linewise-native-cancel".into()).spawn(move || {
            loop {
                if *shared.0.lock().unwrap_or_else(|p| p.into_inner()) { break; }
                let current = queue.get(&key.request_id);
                let cancel = cancellation.is_cancelled() || !matches!(&current, Ok(Some(j)) if j.worker.as_ref()==Some(&key.worker) && j.generation==key.generation && !j.cancel_requested && matches!(j.state,TaskLifecycle::Active|TaskLifecycle::Restoring));
                if cancel {
                    if let Ok(Some(job)) = current {
                        if job.worker.as_ref() == Some(&key.worker) && job.generation == key.generation {
                            // The shared token also signals runtime shutdown and
                            // lost execution ownership. Stop this native attempt,
                            // but only an explicit queue cancellation may persist
                            // the user's intent to abandon the whole request.
                            if let Ok(Some(record)) = stages.get(&key) { let _ = stages.request_cancel(&key, record.revision); }
                        }
                    }
                    port.request_cancel(&key);
                }
                let done = shared.0.lock().unwrap_or_else(|p| p.into_inner());
                if *done { break; }
                drop(shared.1.wait_timeout(done, Duration::from_millis(20)).unwrap_or_else(|p| p.into_inner()));
            }
        }).map_err(|_| NativeDriverError::CancellationMonitorUnavailable)?;
        Ok(Self {
            state,
            thread: Some(thread),
        })
    }
    fn finish(mut self) {
        self.join();
    }
    fn join(&mut self) {
        *self.state.0.lock().unwrap_or_else(|p| p.into_inner()) = true;
        self.state.1.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
impl Drop for CancelForwarder {
    fn drop(&mut self) {
        self.join();
    }
}
