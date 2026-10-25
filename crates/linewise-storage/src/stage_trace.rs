//! Explicit, content-free local diagnostics after the existing SQLite fence and
//! commit. This is neither a second progress store nor proof of model success.
use linewise_core::{
    course_batches::MeasuredStageProgress, processing_queue::WorkerLease,
    text_stream::TextStreamSnapshot,
};
use serde_json::{json, Value};
use std::{
    fs::OpenOptions,
    io::Write,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, OnceLock,
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

static WRITES: Mutex<()> = Mutex::new(());
static SEQUENCE: AtomicU64 = AtomicU64::new(0);
static ORIGIN: OnceLock<Instant> = OnceLock::new();
static FAILURES: AtomicU64 = AtomicU64::new(0);

fn utc_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}
fn monotonic_ns() -> u64 {
    ORIGIN
        .get_or_init(Instant::now)
        .elapsed()
        .as_nanos()
        .try_into()
        .unwrap_or(u64::MAX)
}

pub(super) struct Capture {
    path: PathBuf,
    callback_utc_ms: u64,
    callback_monotonic_ns: u64,
}
impl Capture {
    pub(super) fn from_environment() -> Option<Self> {
        Self::for_path(std::env::var_os("LINEWISE_STAGE_TRACE_PATH").map(PathBuf::from))
    }
    fn for_path(path: Option<PathBuf>) -> Option<Self> {
        let path = path?;
        if !path.is_absolute()
            || path.to_string_lossy().starts_with(r"\\")
            || path.to_string_lossy().starts_with("//")
        {
            return None;
        }
        Some(Self {
            path,
            callback_utc_ms: utc_ms(),
            callback_monotonic_ns: monotonic_ns(),
        })
    }
    fn append(self, worker: &WorkerLease, key: &str, generation: u64, mut fields: Value) {
        // Preserve actual callback arrival and successful commit as distinct
        // observations. SQLite throttle/poll timing is never called inference.
        fields["schema_version"] = json!(1);
        fields["source"] = json!("sqlite_fenced_committed_observation");
        fields["callback_utc_ms"] = json!(self.callback_utc_ms);
        fields["committed_utc_ms"] = json!(utc_ms());
        fields["callback_monotonic_ns"] = json!(self.callback_monotonic_ns);
        fields["committed_monotonic_ns"] = json!(monotonic_ns());
        fields["process_id"] = json!(std::process::id());
        fields["request_id"] = json!(key);
        fields["generation"] = json!(generation);
        fields["worker_owner"] = json!(worker.owner_id);
        fields["worker_term"] = json!(worker.term);
        let result = (|| -> std::io::Result<()> {
            let _guard = WRITES.lock().unwrap_or_else(|p| p.into_inner());
            fields["trace_sequence"] = json!(SEQUENCE.fetch_add(1, Ordering::Relaxed) + 1);
            let mut bytes = serde_json::to_vec(&fields)?;
            bytes.push(b'\n');
            // Parent creation and activation are explicit launcher actions.
            // No directory creation, raw content, model input, credentials,
            // provider errors or other arbitrary body strings enter this file.
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.path)?
                .write_all(&bytes)
        })();
        if result.is_err() {
            FAILURES.fetch_add(1, Ordering::Relaxed);
        }
    }
    pub(super) fn stage(
        self,
        worker: &WorkerLease,
        key: &str,
        generation: u64,
        m: &MeasuredStageProgress,
        committed: bool,
    ) {
        self.append(
            worker,
            key,
            generation,
            json!({
                "observation_kind":"stage", "stage":m.stage, "activity":m.status,
                "basis":m.basis, "unit":m.unit, "completed":m.completed,
                "total":m.total, "batch":m.batch, "business_milestone":committed,
            }),
        );
    }
    pub(super) fn stream(
        self,
        worker: &WorkerLease,
        key: &str,
        generation: u64,
        s: &TextStreamSnapshot,
    ) {
        self.append(
            worker,
            key,
            generation,
            json!({
                "observation_kind":"text_stream", "stage":s.stage, "activity":s.phase,
                "batch":s.batch, "call_id":s.call_id, "stream_sequence":s.sequence,
                "started_at_ms":s.started_at_ms, "elapsed_ms":s.elapsed_ms,
                "model":s.model, "received_bytes":s.received_bytes,
                "received_sentences":s.received_sentences, "has_error":s.error.is_some(),
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absent_relative_or_remote_activation_is_disabled() {
        assert!(Capture::for_path(None).is_none());
        assert!(Capture::for_path(Some(PathBuf::from("relative.jsonl"))).is_none());
        assert!(Capture::for_path(Some(PathBuf::from(r"\\server\share\trace.jsonl"))).is_none());
    }
    #[test]
    fn invalid_target_is_diagnostic_only() {
        let before = FAILURES.load(Ordering::Relaxed);
        let capture = Capture::for_path(Some(std::env::temp_dir())).unwrap();
        capture.append(
            &WorkerLease {
                owner_id: "fixture-owner".into(),
                term: 7,
            },
            "fixture-job",
            3,
            json!({"observation_kind":"fixture"}),
        );
        assert!(FAILURES.load(Ordering::Relaxed) > before);
    }
}
