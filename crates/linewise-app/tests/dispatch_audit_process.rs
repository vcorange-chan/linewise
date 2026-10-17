//! 父进程真实kill证明：内存里的NotSent不算落盘凭据。
use async_trait::async_trait;
use linewise_app::{executor, AppError};
use linewise_core::{
    dispatch_audit::{DispatchAuditEntry, DispatchAuditEvent},
    execution::Checkpoint,
    ports::{CheckpointRepo, StorageError},
};
use linewise_providers::{transport::RawProvider, NotSentCause, ProviderError};
use linewise_storage::SqliteStores;
use std::{
    io::Write,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
fn pause(root: &std::path::Path) -> ! {
    let mut signal = std::fs::File::create(root.join("ready")).unwrap();
    signal.write_all(b"ready").unwrap();
    signal.sync_all().unwrap();
    loop {
        std::thread::park();
    }
}
struct Journal {
    inner: Arc<dyn CheckpointRepo>,
    root: PathBuf,
    phase: String,
    resume: bool,
}
impl CheckpointRepo for Journal {
    fn latest(&self, id: &str) -> Result<Option<Checkpoint>, StorageError> {
        self.inner.latest(id)
    }
    fn save(&self, cp: &Checkpoint) -> Result<(), StorageError> {
        self.inner.save(cp)
    }
    fn save_response(&self, cp: &Checkpoint, bytes: &[u8]) -> Result<(), StorageError> {
        self.inner.save_response(cp, bytes)
    }
    fn raw_response(&self, id: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.inner.raw_response(id)
    }
    fn trace(&self, id: &str) -> Result<Vec<Checkpoint>, StorageError> {
        self.inner.trace(id)
    }
    fn dispatch_audit(&self, id: &str) -> Result<Vec<DispatchAuditEntry>, StorageError> {
        self.inner.dispatch_audit(id)
    }
    fn append_dispatch_audit(&self, entry: &DispatchAuditEntry) -> Result<(), StorageError> {
        if !self.resume
            && self.phase == "BeforeSafeOutcome"
            && matches!(entry.event, DispatchAuditEvent::NotSent { .. })
        {
            pause(&self.root);
        }
        self.inner.append_dispatch_audit(entry)?;
        if !self.resume
            && ((self.phase == "Intent" && entry.event == DispatchAuditEvent::Intent)
                || (self.phase == "AfterSafeOutcome"
                    && matches!(entry.event, DispatchAuditEvent::NotSent { .. })))
        {
            pause(&self.root);
        }
        Ok(())
    }
}
struct Provider {
    root: PathBuf,
    resume: bool,
}
#[async_trait]
impl RawProvider for Provider {
    fn identity(&self) -> &str {
        "process-audit"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.root.join("provider_calls"))
            .unwrap();
        file.write_all(b"invoked\n").unwrap();
        file.sync_all().unwrap();
        if self.resume {
            Ok(br#"{"ok":true}"#.to_vec())
        } else {
            Err(ProviderError::NotSent {
                cause: NotSentCause::TransportBeforeSend {
                    detail: "no network write occurred".into(),
                },
            })
        }
    }
}
#[test]
fn audit_child() {
    let Ok(root) = std::env::var("LINEWISE_AUDIT_CHILD_DIR") else {
        return;
    };
    let root = PathBuf::from(root);
    let phase = std::env::var("LINEWISE_AUDIT_CHILD_PHASE").unwrap();
    let resume = std::env::var_os("LINEWISE_AUDIT_CHILD_RESUME").is_some();
    let stores = SqliteStores::open(root.join("state.sqlite")).unwrap();
    let journal = Journal {
        inner: stores.checkpoints,
        root: root.clone(),
        phase: phase.clone(),
        resume,
    };
    let provider = Provider { root, resume };
    let result: Result<serde_json::Value, _> = futures::executor::block_on(executor::execute(
        &journal,
        &provider,
        "audit-task",
        b"request",
    ));
    assert!(resume);
    if phase == "AfterSafeOutcome" {
        assert_eq!(result.unwrap(), serde_json::json!({"ok":true}));
    } else {
        assert!(matches!(result, Err(AppError::Ambiguous(_))));
    }
}
#[test]
fn killed_process_retries_only_after_safe_error_receipt_was_committed() {
    let exe = std::env::current_exe().unwrap();
    let target =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/dispatch-audit-process-tests");
    std::fs::create_dir_all(&target).unwrap();
    for phase in ["Intent", "BeforeSafeOutcome", "AfterSafeOutcome"] {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = target.join(format!("{}-{nonce}-{phase}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let command = || {
            let mut command = std::process::Command::new(&exe);
            command
                .args(["--exact", "audit_child", "--nocapture"])
                .env("LINEWISE_AUDIT_CHILD_DIR", &root)
                .env("LINEWISE_AUDIT_CHILD_PHASE", phase);
            command
        };
        let mut child = command().spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        while !root.join("ready").exists() {
            if child.try_wait().unwrap().is_some() {
                panic!("audit child exited before kill point: {phase}");
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                panic!("audit child did not reach kill point: {phase}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        let output = command()
            .env("LINEWISE_AUDIT_CHILD_RESUME", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "phase {phase}: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        let calls = std::fs::read_to_string(root.join("provider_calls"))
            .unwrap_or_default()
            .lines()
            .count();
        assert_eq!(
            calls,
            match phase {
                "Intent" => 0,
                "BeforeSafeOutcome" => 1,
                _ => 2,
            }
        );
        let stores = SqliteStores::open(root.join("state.sqlite")).unwrap();
        assert_eq!(
            stores
                .checkpoints
                .dispatch_audit("audit-task")
                .unwrap()
                .len(),
            match phase {
                "Intent" | "BeforeSafeOutcome" => 1,
                _ => 4,
            }
        );
    }
}
