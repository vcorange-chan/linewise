#![cfg(all(windows, feature = "test-fixture"))]
use linewise_core::{
    cachekey::content_hash,
    native_stage::{NativeExecutionProcesses, NativeStageKey, ProcessIncarnation},
    processing_queue::WorkerLease,
};
use linewise_windows_process::{
    capture_current_identity, observe_incarnation, verify_execution_domain_dead, DomainDeathCheck,
    OwnedJobChild, ProbeIssue, ProcessDeathReason, ProcessObservation, SpawnSpec,
};
use std::os::windows::process::CommandExt;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_linewise-process-fixture"))
}
fn directory() -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/windows-process-proof")
        .join(format!(
            "{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
    std::fs::create_dir_all(&directory).unwrap();
    directory
}
fn key() -> NativeStageKey {
    NativeStageKey {
        request_id: "019a0000-0000-7000-8000-000000000799".into(),
        worker: WorkerLease {
            owner_id: "fixture-original-worker".into(),
            term: 1,
        },
        generation: 1,
        stage_id: content_hash(b"asr"),
        attempt: 1,
        request_hash: content_hash(b"fixture-input"),
        broker_session: "fixture-session".into(),
    }
}
fn wait_file(path: &Path) {
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "controlled child did not reach handshake"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
fn wait_dead(record: &ProcessIncarnation) {
    let start = Instant::now();
    loop {
        if matches!(observe_incarnation(record), ProcessObservation::Dead(_)) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "job child was not confirmed dead"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
struct Parent(Child);
impl Drop for Parent {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn parent(arguments: &[&std::ffi::OsStr]) -> Parent {
    Parent(
        Command::new(fixture())
            .args(arguments)
            .creation_flags(0x08000000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    )
}

#[test]
fn suspended_child_has_real_identity_before_execution_and_unicode_pipes_use_no_shell() {
    let mut spec = SpawnSpec::new(fixture());
    let arguments = [
        "",
        "世界 with spaces",
        "quote\"inside",
        "trailing\\",
        "& powershell $(not-a-command)",
    ];
    spec.arg("echo").args(arguments);
    assert!(!format!("{spec:?}").contains("powershell"));
    let mut child = OwnedJobChild::spawn_suspended(&spec).unwrap();
    assert_ne!(child.identity().pid, std::process::id());
    assert_eq!(
        observe_incarnation(child.identity()),
        ProcessObservation::Alive
    );
    assert_eq!(child.try_wait().unwrap(), None);
    let mut input = child.take_stdin().unwrap();
    let output = child.take_stdout().unwrap();
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        output.take(8192).read_to_end(&mut bytes).unwrap();
        bytes
    });
    input.write_all("中文 framed input\n".as_bytes()).unwrap();
    drop(input);
    child.resume().unwrap();
    assert!(child.resume().is_err());
    assert_eq!(child.wait().unwrap(), 0);
    let value: serde_json::Value = serde_json::from_slice(&reader.join().unwrap()).unwrap();
    assert_eq!(value["arguments"], serde_json::json!(arguments));
    assert_eq!(value["input"], "中文 framed input\n");
}

#[test]
fn abrupt_owner_kill_reaps_running_and_not_yet_resumed_children_in_atomic_job() {
    for mode in ["suspended", "running"] {
        let root = directory();
        let state = root.join("binding.json");
        let marker = root.join("leaf.json");
        let mut owner = parent(&[
            "owner".as_ref(),
            state.as_os_str(),
            marker.as_os_str(),
            mode.as_ref(),
        ]);
        wait_file(&state);
        let domain: NativeExecutionProcesses =
            serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
        assert_ne!(domain.coordinator.pid, domain.runner.pid);
        if mode == "running" {
            wait_file(&marker);
        } else {
            assert!(!marker.exists());
        }
        assert!(matches!(
            observe_incarnation(&domain.runner),
            ProcessObservation::Alive
        ));
        owner.0.kill().unwrap();
        owner.0.wait().unwrap();
        wait_dead(&domain.runner);
        assert!(matches!(
            verify_execution_domain_dead(&key(), &domain, false),
            DomainDeathCheck::Proven(_)
        ));
        if mode == "suspended" {
            assert!(
                !marker.exists(),
                "child user code must never run before resume"
            );
        }
    }
}

#[test]
fn live_or_unknown_coordinator_never_terminates_its_runner() {
    let root = directory();
    let mut spec = SpawnSpec::new(fixture());
    spec.arg("leaf").arg(root.join("leaf.json"));
    let mut child = OwnedJobChild::spawn_suspended(&spec).unwrap();
    child.resume().unwrap();
    let mut domain = NativeExecutionProcesses {
        coordinator: capture_current_identity().unwrap(),
        runner: child.identity().clone(),
    };
    assert!(matches!(
        verify_execution_domain_dead(&key(), &domain, true),
        DomainDeathCheck::NotProven {
            coordinator: ProcessObservation::Alive,
            runner: None
        }
    ));
    assert_eq!(child.try_wait().unwrap(), None);
    domain.coordinator.pid = 0;
    assert!(matches!(
        verify_execution_domain_dead(&key(), &domain, true),
        DomainDeathCheck::NotProven {
            coordinator: ProcessObservation::Unknown(_),
            runner: None
        }
    ));
    assert_eq!(child.try_wait().unwrap(), None);
    child.terminate_and_wait().unwrap();
}

#[test]
fn creation_token_mismatch_simulates_pid_reuse_without_killing_current_incarnation() {
    let root = directory();
    let dead_marker = root.join("old-coordinator.json");
    let mut old = parent(&["leaf".as_ref(), dead_marker.as_os_str()]);
    wait_file(&dead_marker);
    let coordinator: ProcessIncarnation =
        serde_json::from_slice(&std::fs::read(&dead_marker).unwrap()).unwrap();
    old.0.kill().unwrap();
    old.0.wait().unwrap();
    let mut spec = SpawnSpec::new(fixture());
    spec.arg("leaf").arg(root.join("new-runner.json"));
    let mut child = OwnedJobChild::spawn_suspended(&spec).unwrap();
    child.resume().unwrap();
    let actual = child.identity().clone();
    let mut prior = actual.clone();
    prior.start_token = capture_current_identity().unwrap().start_token;
    assert_ne!(prior.start_token, actual.start_token);
    // Deliberately pair an old real creation token with a current PID. This
    // exercises the PID-reuse guard, NOT a claim Windows reused a forced PID.
    assert_eq!(
        observe_incarnation(&prior),
        ProcessObservation::Dead(ProcessDeathReason::IdentityReplaced)
    );
    let domain = NativeExecutionProcesses {
        coordinator,
        runner: prior,
    };
    assert!(matches!(
        verify_execution_domain_dead(&key(), &domain, true),
        DomainDeathCheck::Proven(_)
    ));
    assert_eq!(observe_incarnation(&actual), ProcessObservation::Alive);
    child.terminate_and_wait().unwrap();
}

#[test]
fn protected_system_process_access_failure_is_unknown_not_dead() {
    let mut record = capture_current_identity().unwrap();
    record.pid = 4;
    // Microsoft OpenProcess documents access denial for the System process.
    assert_eq!(
        observe_incarnation(&record),
        ProcessObservation::Unknown(ProbeIssue::AccessDenied)
    );
}

#[test]
fn verified_dead_coordinator_allows_only_matching_runner_termination_and_actual_wait() {
    let root = directory();
    let coordinator_marker = root.join("coordinator.json");
    let mut old = parent(&["leaf".as_ref(), coordinator_marker.as_os_str()]);
    wait_file(&coordinator_marker);
    let coordinator: ProcessIncarnation =
        serde_json::from_slice(&std::fs::read(&coordinator_marker).unwrap()).unwrap();
    old.0.kill().unwrap();
    old.0.wait().unwrap();
    let runner_marker = root.join("runner.json");
    let mut runner = parent(&["leaf".as_ref(), runner_marker.as_os_str()]);
    wait_file(&runner_marker);
    let recorded: ProcessIncarnation =
        serde_json::from_slice(&std::fs::read(&runner_marker).unwrap()).unwrap();
    let domain = NativeExecutionProcesses {
        coordinator,
        runner: recorded.clone(),
    };
    // This recovery fixture models a surviving old runner without a live job
    // owner. Both OS incarnations are real; no PID is inferred from a filename.
    assert!(matches!(
        verify_execution_domain_dead(&key(), &domain, false),
        DomainDeathCheck::NotProven {
            coordinator: ProcessObservation::Dead(_),
            runner: Some(ProcessObservation::Alive)
        }
    ));
    assert!(runner.0.try_wait().unwrap().is_none());
    assert!(matches!(
        verify_execution_domain_dead(&key(), &domain, true),
        DomainDeathCheck::Proven(_)
    ));
    runner.0.wait().unwrap();
    assert!(matches!(
        observe_incarnation(&recorded),
        ProcessObservation::Dead(_)
    ));
    let malformed_domain = NativeExecutionProcesses {
        coordinator: domain.coordinator,
        runner: capture_current_identity().unwrap(),
    };
    assert!(matches!(
        verify_execution_domain_dead(&key(), &malformed_domain, true),
        DomainDeathCheck::NotProven {
            runner: Some(ProcessObservation::Unknown(
                ProbeIssue::CurrentProcessProtected
            )),
            ..
        }
    ));
}

#[test]
fn noncanonical_incarnation_tokens_cannot_manufacture_a_different_boot_or_birth() {
    let actual = capture_current_identity().unwrap();
    let mut changed = actual.clone();
    changed.start_token = actual.start_token.to_uppercase();
    assert_eq!(
        observe_incarnation(&changed),
        ProcessObservation::Unknown(ProbeIssue::InvalidIdentity)
    );
    changed = actual;
    changed.boot_identity = "nt-boot:00000000-0000-0000-0000-000000000000".into();
    assert_eq!(
        observe_incarnation(&changed),
        ProcessObservation::Unknown(ProbeIssue::InvalidIdentity)
    );
}

#[test]
fn single_process_job_prevents_hidden_model_descendants() {
    let root = directory();
    let marker = root.join("forbidden-child");
    let mut spec = SpawnSpec::new(fixture());
    spec.arg("attempt-spawn").arg(&marker).single_process_job();
    let mut child = OwnedJobChild::spawn_suspended(&spec).unwrap();
    let mut stdout = child.take_stdout().unwrap();
    child.resume().unwrap();
    child.wait().unwrap();
    let mut reply = String::new();
    stdout.read_to_string(&mut reply).unwrap();
    assert_eq!(reply.trim(), "false");
    assert!(!marker.exists());
}

#[test]
fn cancellation_handle_does_not_keep_job_alive_and_requires_separate_wait() {
    let root = directory();
    let marker = root.join("leaf.json");
    let mut spec = SpawnSpec::new(fixture());
    spec.arg("leaf").arg(&marker).single_process_job();
    let mut child = OwnedJobChild::spawn_suspended(&spec).unwrap();
    let notice = child.cancellation_handle();
    let identity = child.identity().clone();
    child.resume().unwrap();
    wait_file(&marker);
    let waiter = std::thread::spawn(move || child.wait().unwrap());
    notice.request_termination().unwrap();
    assert_ne!(waiter.join().unwrap(), 0);
    wait_dead(&identity);
    let mut child = OwnedJobChild::spawn_suspended(&spec).unwrap();
    let retained_notice = child.cancellation_handle();
    let identity = child.identity().clone();
    child.resume().unwrap();
    drop(child);
    wait_dead(&identity);
    retained_notice.request_termination().unwrap();
}
