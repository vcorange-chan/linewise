use async_trait::async_trait;
use linewise_app::{executor, AppError};
use linewise_core::{
    execution::Checkpoint,
    ports::{CheckpointRepo, StorageError},
};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

fn pause_for_kill(root: &Path) -> ! {
    let mut file = std::fs::File::create(root.join("ready")).unwrap();
    file.write_all(b"ready").unwrap();
    file.sync_all().unwrap();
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
impl Journal {
    fn maybe_pause(&self, cp: &Checkpoint) {
        if !self.resume && self.phase == format!("{:?}", cp.step) {
            pause_for_kill(&self.root);
        }
    }
}
impl CheckpointRepo for Journal {
    fn latest(&self, id: &str) -> Result<Option<Checkpoint>, StorageError> {
        self.inner.latest(id)
    }
    fn save(&self, cp: &Checkpoint) -> Result<(), StorageError> {
        self.inner.save(cp)?;
        self.maybe_pause(cp);
        Ok(())
    }
    fn save_response(&self, cp: &Checkpoint, bytes: &[u8]) -> Result<(), StorageError> {
        if !self.resume && self.phase == "PartialTransaction" {
            // 真正中断未提交的 SQLite 事务：不能把其中任何记录当作持久事实。
            let mut connection =
                rusqlite::Connection::open(self.root.join("state.sqlite")).unwrap();
            let tx = connection.transaction().unwrap();
            tx.execute(
                "INSERT INTO raw_responses(task_id,hash,bytes) VALUES(?1,?2,?3)",
                rusqlite::params![
                    cp.task_id,
                    linewise_core::cachekey::content_hash(bytes),
                    bytes
                ],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO checkpoints(task_id,ordinal,json) VALUES(?1,2,?2)",
                rusqlite::params![cp.task_id, serde_json::to_string(cp).unwrap()],
            )
            .unwrap();
            pause_for_kill(&self.root);
        }
        self.inner.save_response(cp, bytes)?;
        self.maybe_pause(cp);
        Ok(())
    }
    fn raw_response(&self, id: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.inner.raw_response(id)
    }
    fn trace(&self, id: &str) -> Result<Vec<Checkpoint>, StorageError> {
        self.inner.trace(id)
    }
}
struct Provider {
    root: PathBuf,
    phase: String,
    resume: bool,
}
#[async_trait]
impl RawProvider for Provider {
    fn identity(&self) -> &str {
        "counting-fake"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.root.join("requests"))
            .unwrap();
        file.write_all(b"sent\n").unwrap();
        file.sync_all().unwrap();
        if !self.resume && self.phase == "AfterProvider" {
            pause_for_kill(&self.root);
        }
        Ok(br#"{"actual_response":42}"#.to_vec())
    }
}

#[test]
fn recovery_child() {
    let Ok(root) = std::env::var("LINEWISE_RECOVERY_TEST_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let phase = std::env::var("LINEWISE_RECOVERY_TEST_PHASE").unwrap();
    let resume = std::env::var("LINEWISE_RECOVERY_TEST_RESUME").is_ok();
    let stores = SqliteStores::open(root.join("state.sqlite")).unwrap();
    let journal = Journal {
        inner: stores.checkpoints,
        root: root.clone(),
        phase: phase.clone(),
        resume,
    };
    let provider = Provider {
        root,
        phase: phase.clone(),
        resume,
    };
    let result: Result<serde_json::Value, _> = futures::executor::block_on(executor::execute(
        &journal,
        &provider,
        "stable-task",
        b"stable request",
    ));
    if resume
        && ["Dispatched", "Sent", "AfterProvider", "PartialTransaction"].contains(&phase.as_str())
    {
        assert!(matches!(result, Err(AppError::Ambiguous(_))));
        assert!(journal.raw_response("stable-task").unwrap().is_none());
    } else {
        assert_eq!(result.unwrap(), serde_json::json!({"actual_response":42}));
        assert_eq!(
            journal.raw_response("stable-task").unwrap().unwrap(),
            br#"{"actual_response":42}"#
        );
        assert_eq!(journal.trace("stable-task").unwrap().len(), 3);
    }
}

#[test]
fn killed_process_never_resends_unknown_requests_or_invents_missing_response() {
    let exe = std::env::current_exe().unwrap();
    let target = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/recovery-tests");
    std::fs::create_dir_all(&target).unwrap();
    for phase in [
        "Dispatched",
        "Sent",
        "AfterProvider",
        "PartialTransaction",
        "ResponsePersisted",
    ] {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = target.join(format!("{}-{nonce}-{phase}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let child_command = || {
            let mut cmd = std::process::Command::new(&exe);
            cmd.args(["--exact", "recovery_child", "--nocapture"])
                .env("LINEWISE_RECOVERY_TEST_ROOT", &root)
                .env("LINEWISE_RECOVERY_TEST_PHASE", phase);
            cmd
        };
        let mut child = child_command().spawn().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !root.join("ready").exists() {
            if let Some(status) = child.try_wait().unwrap() {
                panic!("child exited before kill: {phase} {status}");
            }
            if std::time::Instant::now() > deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("child not ready: {phase}");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(
            child_command()
                .env("LINEWISE_RECOVERY_TEST_RESUME", "1")
                .status()
                .unwrap()
                .success(),
            "resume {phase}"
        );
        let sent = std::fs::read_to_string(root.join("requests")).unwrap_or_default();
        let expected = if ["Dispatched", "Sent"].contains(&phase) {
            0
        } else {
            1
        };
        assert_eq!(
            sent.lines().count(),
            expected,
            "no duplicate sends at {phase}"
        );
    }
}

#[test]
fn legacy_parsed_and_advanced_checkpoints_replay_raw_without_new_writes_or_sends() {
    use linewise_core::{cachekey::content_hash, DispatchStep};
    for last_step in [DispatchStep::Parsed, DispatchStep::StateAdvanced] {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/recovery-tests")
            .join(format!(
                "legacy-{}-{nonce}-{last_step:?}",
                std::process::id()
            ));
        std::fs::create_dir_all(&root).unwrap();
        let stores = SqliteStores::open(root.join("state.sqlite")).unwrap();
        let raw = br#"{"actual_response":42}"#;
        let mut checkpoint = Checkpoint {
            task_id: "stable-task".into(),
            request_hash: content_hash(b"stable request"),
            step: DispatchStep::Dispatched,
            response_hash: None,
        };
        stores.checkpoints.save(&checkpoint).unwrap();
        checkpoint.step = DispatchStep::Sent;
        stores.checkpoints.save(&checkpoint).unwrap();
        checkpoint.step = DispatchStep::ResponsePersisted;
        checkpoint.response_hash = Some(content_hash(raw));
        stores.checkpoints.save_response(&checkpoint, raw).unwrap();
        checkpoint.step = DispatchStep::Parsed;
        stores.checkpoints.save(&checkpoint).unwrap();
        if last_step == DispatchStep::StateAdvanced {
            checkpoint.step = DispatchStep::StateAdvanced;
            stores.checkpoints.save(&checkpoint).unwrap();
        }
        let original_trace = stores.checkpoints.trace("stable-task").unwrap();
        drop(stores);
        let reopened = SqliteStores::open(root.join("state.sqlite")).unwrap();
        let provider = Provider {
            root: root.clone(),
            phase: "legacy".into(),
            resume: true,
        };
        let parsed: serde_json::Value = futures::executor::block_on(executor::execute(
            &*reopened.checkpoints,
            &provider,
            "stable-task",
            b"stable request",
        ))
        .unwrap();
        assert_eq!(parsed, serde_json::json!({"actual_response": 42}));
        assert!(!root.join("requests").exists());
        assert_eq!(
            reopened.checkpoints.trace("stable-task").unwrap(),
            original_trace
        );
        assert_eq!(
            reopened
                .checkpoints
                .raw_response("stable-task")
                .unwrap()
                .unwrap(),
            raw
        );
    }
}
