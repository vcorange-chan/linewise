//! Real SQLite recovery/CAS tests with controlled trusted adapter evidence.
//! Synthetic process identities exercise the repository boundary, not OS death
//! detection, model inference, file containment or atomic-file verification.
use linewise_core::{
    cachekey::content_hash,
    native_stage::{
        NativeExecutionProcesses, NativeFileRef, NativeProcessPlatform, NativeStageArtifact,
        NativeStageOperation, NativeStageRecord, NativeStageRequest, NativeStageState,
        NativeStopProof, ProcessIncarnation,
    },
    ports::StoreBundle,
    processing_queue::{
        ExclusiveWorkerProof, FailureKind, JobFailure, NewProcessingJob, ProcessingJob,
        ProcessingOperation, WorkerLease,
    },
    TaskLifecycle,
};
use linewise_storage::SqliteStores;
use std::path::PathBuf;

fn database() -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/recovered-native-artifact-tests");
    std::fs::create_dir_all(&root).unwrap();
    root.join(format!(
        "{}-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}
fn worker(stores: &StoreBundle, owner: &str) -> WorkerLease {
    // Test-only repo ownership assertion, not a production OS-lock fixture.
    stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            owner.into(),
        ))
        .unwrap()
}
fn file(path: &str, raw: &[u8]) -> NativeFileRef {
    NativeFileRef {
        path: path.into(),
        byte_len: raw.len() as u64,
        sha256: content_hash(raw),
    }
}
struct Fixture {
    path: PathBuf,
    stores: StoreBundle,
    lease: WorkerLease,
    job: ProcessingJob,
    stage: NativeStageRecord,
}
impl Fixture {
    fn new(transcribe: bool, bind: bool) -> Self {
        let path = database();
        let stores = SqliteStores::open(&path).unwrap();
        let lease = worker(&stores, "original-worker");
        let payload = b"{\"fixture\":true}".to_vec();
        let command = NewProcessingJob {
            request_id: "019a0000-0000-7000-8000-000000000911".into(),
            operation: ProcessingOperation::AudioSource,
            payload_hash: content_hash(&payload),
            payload,
            service_identity: "controlled-local-fixture".into(),
            file_envelope: None,
            created_at_ms: 1,
        };
        stores.queue.enqueue(&command, None).unwrap();
        let job = stores.queue.claim_next(&lease).unwrap().unwrap();
        let operation = if transcribe {
            NativeStageOperation::Transcribe {
                pcm: file("owned/pcm.wav", b"pcm"),
                model: file("model/local.bin", b"model"),
                language: "en".into(),
            }
        } else {
            NativeStageOperation::Decode {
                source: file("owned/original.mp3", b"source"),
            }
        };
        let request = NativeStageRequest::new(content_hash(b"fixture-stage"), operation).unwrap();
        let mut stage = stores
            .native_stages
            .permit(
                &lease,
                &command.request_id,
                job.generation,
                &request,
                "original-broker-session",
                "original-attempt/final",
            )
            .unwrap();
        if bind {
            let coordinator = ProcessIncarnation {
                platform: NativeProcessPlatform::Windows,
                boot_identity: "controlled-boot".into(),
                pid: 41,
                start_token: "controlled-coordinator-birth".into(),
            };
            let processes = NativeExecutionProcesses {
                runner: ProcessIncarnation {
                    pid: 42,
                    start_token: "controlled-runner-birth".into(),
                    ..coordinator.clone()
                },
                coordinator,
            };
            stage = stores
                .native_stages
                .bind_execution_process(&stage.key, stage.revision, &processes)
                .unwrap();
        }
        Self {
            path,
            stores,
            lease,
            job,
            stage,
        }
    }
    fn running(&mut self) {
        self.stage = self
            .stores
            .native_stages
            .mark_running(&self.stage.key, self.stage.revision)
            .unwrap();
    }
    fn stop(&mut self) {
        // The entire controlled runnable has actually joined. No production
        // Python/Android process-stop or model claim is made by this fixture.
        let key = self.stage.key.clone();
        let joined = std::thread::spawn(move || key).join().unwrap();
        let proof = NativeStopProof::after_actual_exit(joined);
        self.stage = self
            .stores
            .native_stages
            .acknowledge_stop(&self.stage.key, self.stage.revision, &proof)
            .unwrap();
    }
    fn artifact(&self, raw: &[u8]) -> NativeStageArtifact {
        NativeStageArtifact {
            file: file(&self.stage.output_path, raw),
        }
    }
    fn recover(
        &self,
        artifact: &NativeStageArtifact,
        raw: Option<&[u8]>,
    ) -> Result<NativeStageRecord, linewise_core::ports::StorageError> {
        self.stores.native_stages.recover_stopped_artifact(
            &self.stage.key,
            self.stage.revision,
            &self.lease,
            artifact,
            raw,
        )
    }
    fn fail_and_resume(&mut self) {
        let failed = self
            .stores
            .queue
            .fail(
                &self.lease,
                &self.job.command.request_id,
                self.job.generation,
                self.job.revision,
                &JobFailure {
                    kind: FailureKind::Manual,
                    code: "fixture_recovery".into(),
                    task_id: None,
                    details: None,
                },
            )
            .unwrap();
        self.job = self
            .stores
            .queue
            .resume(&self.lease, &self.job.command.request_id, failed.revision)
            .unwrap();
    }
}

#[test]
fn transcribe_gap_recovery_preserves_provenance_and_survives_sqlite_reopen() {
    let mut fixture = Fixture::new(true, true);
    fixture.running();
    fixture.stop();
    let raw = br#"{"language":"en","segments":[]}"#;
    let artifact = fixture.artifact(raw);
    let original = fixture.stage.clone();
    let saved = fixture.recover(&artifact, Some(raw)).unwrap();
    assert_eq!(saved.key, original.key);
    assert_eq!(saved.stop, original.stop);
    assert_eq!(saved.state, NativeStageState::Stopped);
    assert_eq!(saved.revision, original.revision + 1);
    assert_eq!(saved.artifact, Some(artifact.clone()));
    assert_eq!(fixture.recover(&artifact, Some(raw)).unwrap(), saved);
    assert!(fixture
        .stores
        .native_stages
        .mark_running(&saved.key, saved.revision)
        .is_err());
    let path = fixture.path.clone();
    drop(fixture);
    let reopened = SqliteStores::open(&path).unwrap();
    assert_eq!(
        reopened.native_stages.get(&saved.key).unwrap(),
        Some(saved.clone())
    );
    assert_eq!(
        reopened.native_stages.raw(&saved.key).unwrap().as_deref(),
        Some(raw.as_slice())
    );
    let receipt = reopened
        .native_stages
        .recover_stopped_artifact(
            &saved.key,
            original.revision,
            &saved.key.worker,
            &artifact,
            Some(raw),
        )
        .unwrap();
    assert_eq!(receipt, saved);
}

#[test]
fn current_same_term_later_generation_and_new_owner_can_preserve_old_key() {
    for new_owner in [false, true] {
        let mut fixture = Fixture::new(true, true);
        fixture.running();
        fixture.stop();
        let original = fixture.stage.clone();
        let old_worker = fixture.lease.clone();
        if new_owner {
            fixture.lease = worker(&fixture.stores, "replacement-worker");
            fixture.stores.queue.recover(&fixture.lease).unwrap();
            // New global owner is insufficient before it actually claims this job.
            assert!(fixture
                .recover(&fixture.artifact(b"raw"), Some(b"raw"))
                .is_err());
            let interrupted = fixture
                .stores
                .queue
                .get(&fixture.job.command.request_id)
                .unwrap()
                .unwrap();
            fixture.job = fixture
                .stores
                .queue
                .resume(
                    &fixture.lease,
                    &fixture.job.command.request_id,
                    interrupted.revision,
                )
                .unwrap();
            assert!(fixture
                .stores
                .native_stages
                .recover_stopped_artifact(
                    &original.key,
                    original.revision,
                    &old_worker,
                    &fixture.artifact(b"raw"),
                    Some(b"raw")
                )
                .is_err());
        } else {
            fixture.fail_and_resume();
        }
        assert!(fixture.job.generation > original.key.generation);
        let result = fixture
            .recover(&fixture.artifact(b"raw"), Some(b"raw"))
            .unwrap();
        assert_eq!(result.key, original.key);
        assert_eq!(result.stop, original.stop);
        assert_eq!(result.state, NativeStageState::Stopped);
        assert_ne!(result.key.generation, fixture.job.generation);
        if new_owner {
            assert_ne!(result.key.worker, fixture.lease);
        }
        assert!(fixture
            .stores
            .native_stages
            .mark_running(&result.key, result.revision)
            .is_err());
    }
}

#[test]
fn unsettled_or_unbound_stages_cannot_import_a_final() {
    for phase in 0..5 {
        let mut fixture = Fixture::new(true, phase != 4);
        if phase > 0 {
            fixture.running();
        }
        if phase == 2 {
            fixture.job = fixture
                .stores
                .queue
                .cancel(&fixture.job.command.request_id, fixture.job.revision)
                .unwrap();
            fixture.stage = fixture
                .stores
                .native_stages
                .request_cancel(&fixture.stage.key, fixture.stage.revision)
                .unwrap();
        }
        if phase == 3 {
            fixture.stage = fixture
                .stores
                .native_stages
                .persist_artifact(
                    &fixture.stage.key,
                    fixture.stage.revision,
                    &fixture.artifact(b"raw"),
                    Some(b"raw"),
                )
                .unwrap();
        }
        if phase == 4 {
            fixture.stop();
        }
        assert!(fixture
            .recover(&fixture.artifact(b"raw"), Some(b"raw"))
            .is_err());
        assert_eq!(
            fixture
                .stores
                .native_stages
                .get(&fixture.stage.key)
                .unwrap(),
            Some(fixture.stage.clone())
        );
    }
    let mut interrupted = Fixture::new(true, true);
    interrupted.running();
    interrupted.lease = worker(&interrupted.stores, "after-crash");
    interrupted
        .stores
        .queue
        .recover(&interrupted.lease)
        .unwrap();
    interrupted.stage = interrupted
        .stores
        .native_stages
        .recover(&interrupted.lease)
        .unwrap()
        .remove(0);
    assert_eq!(interrupted.stage.state, NativeStageState::Interrupted);
    assert!(interrupted
        .recover(&interrupted.artifact(b"raw"), Some(b"raw"))
        .is_err());
}

#[test]
fn fixed_path_hash_length_type_revision_and_key_must_match() {
    let mut fixture = Fixture::new(true, true);
    fixture.running();
    fixture.stop();
    let good = fixture.artifact(b"raw");
    let mut wrong = good.clone();
    wrong.file.path = "new-attempt/final".into();
    assert!(fixture.recover(&wrong, Some(b"raw")).is_err());
    wrong = good.clone();
    wrong.file.sha256 = content_hash(b"other");
    assert!(fixture.recover(&wrong, Some(b"raw")).is_err());
    wrong = good.clone();
    wrong.file.byte_len += 1;
    assert!(fixture.recover(&wrong, Some(b"raw")).is_err());
    assert!(fixture.recover(&good, None).is_err());
    assert!(fixture
        .stores
        .native_stages
        .recover_stopped_artifact(
            &fixture.stage.key,
            fixture.stage.revision - 1,
            &fixture.lease,
            &good,
            Some(b"raw")
        )
        .is_err());
    let mut key = fixture.stage.key.clone();
    key.generation += 1;
    assert!(fixture
        .stores
        .native_stages
        .recover_stopped_artifact(
            &key,
            fixture.stage.revision,
            &fixture.lease,
            &good,
            Some(b"raw")
        )
        .is_err());
    assert_eq!(
        fixture
            .stores
            .native_stages
            .raw(&fixture.stage.key)
            .unwrap(),
        None
    );
    let saved = fixture.recover(&good, Some(b"raw")).unwrap();
    assert!(fixture
        .recover(&fixture.artifact(b"replacement"), Some(b"replacement"))
        .is_err());
    assert!(fixture
        .stores
        .native_stages
        .recover_stopped_artifact(
            &saved.key,
            saved.revision + 1,
            &fixture.lease,
            &good,
            Some(b"raw")
        )
        .is_err());
    assert_eq!(
        fixture
            .stores
            .native_stages
            .raw(&saved.key)
            .unwrap()
            .as_deref(),
        Some(b"raw".as_slice())
    );
}

#[test]
fn decode_preserves_only_file_metadata_and_cancelled_execution_keeps_raw() {
    let mut decode = Fixture::new(false, true);
    decode.running();
    decode.stop();
    let artifact = decode.artifact(b"pcm-final");
    assert!(decode.recover(&artifact, Some(b"pcm-final")).is_err());
    let saved = decode.recover(&artifact, None).unwrap();
    assert_eq!(saved.artifact, Some(artifact));
    assert_eq!(decode.stores.native_stages.raw(&saved.key).unwrap(), None);
    let mut cancelled = Fixture::new(true, true);
    cancelled.running();
    cancelled.job = cancelled
        .stores
        .queue
        .cancel(&cancelled.job.command.request_id, cancelled.job.revision)
        .unwrap();
    cancelled.stage = cancelled
        .stores
        .native_stages
        .request_cancel(&cancelled.stage.key, cancelled.stage.revision)
        .unwrap();
    cancelled.stop();
    let saved = cancelled
        .recover(&cancelled.artifact(b"late-final"), Some(b"late-final"))
        .unwrap();
    assert!(saved.cancel_requested);
    assert_eq!(
        cancelled
            .stores
            .queue
            .get(&cancelled.job.command.request_id)
            .unwrap()
            .unwrap()
            .state,
        TaskLifecycle::Cancelling
    );
    assert_eq!(saved.stop, cancelled.stage.stop);
}

#[test]
fn database_error_rolls_back_both_receipt_and_raw_then_same_revision_can_retry() {
    let mut fixture = Fixture::new(true, true);
    fixture.running();
    fixture.stop();
    let sql = rusqlite::Connection::open(&fixture.path).unwrap();
    sql.execute_batch("CREATE TRIGGER fail_recovered BEFORE UPDATE ON native_stages BEGIN SELECT RAISE(ABORT,'fixture disk failure'); END;").unwrap();
    let artifact = fixture.artifact(b"raw");
    assert!(fixture.recover(&artifact, Some(b"raw")).is_err());
    assert_eq!(
        fixture
            .stores
            .native_stages
            .get(&fixture.stage.key)
            .unwrap(),
        Some(fixture.stage.clone())
    );
    assert_eq!(
        fixture
            .stores
            .native_stages
            .raw(&fixture.stage.key)
            .unwrap(),
        None
    );
    sql.execute_batch("DROP TRIGGER fail_recovered;").unwrap();
    let saved = fixture.recover(&artifact, Some(b"raw")).unwrap();
    assert_eq!(saved.revision, fixture.stage.revision + 1);
}

#[test]
fn corrupted_stage_or_process_binding_is_not_adopted() {
    for corrupt_stage in [false, true] {
        let mut fixture = Fixture::new(true, true);
        fixture.running();
        fixture.stop();
        let sql = rusqlite::Connection::open(&fixture.path).unwrap();
        if corrupt_stage {
            sql.execute("UPDATE native_stages SET record_hash='corrupt'", [])
                .unwrap();
        } else {
            // Deliberate corruption bypasses the immutable-binding trigger;
            // recovery must still independently validate persisted checksums.
            sql.execute_batch("DROP TRIGGER native_process_binding_immutable; UPDATE native_execution_processes SET binding_hash='corrupt';").unwrap();
        }
        assert!(fixture
            .recover(&fixture.artifact(b"raw"), Some(b"raw"))
            .is_err());
        assert_eq!(
            sql.query_row(
                "SELECT COUNT(*) FROM native_stages WHERE raw IS NOT NULL",
                [],
                |r| r.get::<_, u64>(0)
            )
            .unwrap(),
            0
        );
    }
}
