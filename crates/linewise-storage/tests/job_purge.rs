//! Private SQLite migration/deletion evidence; no user database or native model is used.
use linewise_core::{
    asr_chunks::{AsrChunkManifest, AsrChunkPlan, AsrChunkRawReceipt, AsrContextPolicy},
    cachekey::content_hash,
    execution::{Material, MediaAssets},
    file_command::{CapturedFile, FileInputManifest},
    mute::{MuteSpans, ProcessedAudioContract},
    native_stage::{
        NativeExecutionProcesses, NativeFileRef, NativeProcessDeathReceipt, NativeProcessPlatform,
        NativeStageArtifact, NativeStageKey, NativeStageOperation, NativeStageRecord,
        NativeStageRequest, NativeStageState, NativeStopReceipt, ProcessIncarnation,
    },
    ports::{IdemBegin, StoreBundle},
    processing_queue::{
        ExclusiveWorkerProof, NewProcessingJob, ProcessingJob, ProcessingOperation, WorkerLease,
    },
    Subtitle, SubtitleCue,
};
use linewise_storage::SqliteStores;
use rusqlite::{params, types::Value, Connection};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

fn database() -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/job-purge-storage");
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
fn command(n: u64) -> NewProcessingJob {
    let payload = serde_json::to_vec(&serde_json::json!({"private_text":n})).unwrap();
    NewProcessingJob {
        request_id: format!("019a0000-0000-7000-8000-{n:012x}"),
        operation: ProcessingOperation::Subtitle,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: "purge-fixture".into(),
        file_envelope: None,
        created_at_ms: 100,
    }
}
fn cancelled(stores: &StoreBundle, job: &NewProcessingJob) -> ProcessingJob {
    stores
        .queue
        .enqueue_named(job, None, Some("Private source name.mp4"), None)
        .unwrap();
    stores.queue.cancel(&job.request_id, 0).unwrap()
}
fn completed(stores: &StoreBundle, job: &NewProcessingJob) -> ProcessingJob {
    let worker = stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "private-fixture".into(),
        ))
        .unwrap();
    stores
        .queue
        .enqueue_named(job, None, Some("Private source name.mp4"), None)
        .unwrap();
    let active = stores.queue.claim_next(&worker).unwrap().unwrap();
    assert_eq!(
        stores
            .idempotency
            .begin_processing(
                &job.request_id,
                "business",
                &job.service_identity,
                job.file_envelope.as_deref(),
                100
            )
            .unwrap(),
        IdemBegin::Fresh
    );
    stores
        .idempotency
        .finish(&job.request_id, "business", b"private completion result")
        .unwrap();
    stores
        .queue
        .complete(
            &worker,
            &job.request_id,
            active.generation,
            active.revision,
            b"private completion result",
        )
        .unwrap()
}
fn capture(stores: &StoreBundle, job: &mut NewProcessingJob) -> (PathBuf, FileInputManifest) {
    let envelope = content_hash(job.request_id.as_bytes());
    let receipt = stores
        .idempotency
        .begin_file_command(&job.request_id, &envelope, 100)
        .unwrap();
    let directory = PathBuf::from(receipt.directory);
    std::fs::create_dir_all(&directory).unwrap();
    let file = directory.join("source.wav");
    std::fs::write(&file, b"owned source").unwrap();
    let manifest = FileInputManifest {
        version: 1,
        sealed: true,
        inputs: BTreeMap::from([(
            "media".into(),
            Some(CapturedFile {
                path: file.to_string_lossy().into(),
                sha256: content_hash(b"owned source"),
                size: 12,
            }),
        )]),
    };
    stores
        .idempotency
        .save_file_inputs(&job.request_id, &envelope, None, &manifest)
        .unwrap();
    job.file_envelope = Some(envelope);
    (file, manifest)
}
fn file(path: &Path, bytes: &[u8]) -> NativeFileRef {
    NativeFileRef {
        path: path.to_string_lossy().into(),
        sha256: content_hash(bytes),
        byte_len: bytes.len() as u64,
    }
}
/// Synthetic already-persisted records exercise storage validation only. They do
/// not assert that a real runner was started, stopped or acoustically verified.
fn seed_stage(sql: &Connection, key: &str, root: &Path, stopped: bool) -> NativeStageRecord {
    let request = NativeStageRequest::new(
        content_hash(key.as_bytes()),
        NativeStageOperation::Transcribe {
            pcm: file(&root.join("pcm.wav"), b"pcm"),
            model: file(&root.join("model.bin"), b"model"),
            language: "en".into(),
        },
    )
    .unwrap();
    let stage_key = NativeStageKey {
        request_id: key.into(),
        worker: WorkerLease {
            owner_id: "fixture-worker".into(),
            term: 1,
        },
        generation: 1,
        stage_id: request.stage_id.clone(),
        attempt: 1,
        request_hash: request.request_hash.clone(),
        broker_session: "fixture-session".into(),
    };
    let output = root.join("native-result.json");
    let raw = br#"{"complete":true,"segments":[]}"#;
    let stage = NativeStageRecord {
        key: stage_key.clone(),
        request,
        output_path: output.to_string_lossy().into(),
        state: if stopped {
            NativeStageState::Stopped
        } else {
            NativeStageState::Permitted
        },
        revision: if stopped { 3 } else { 0 },
        cancel_requested: false,
        artifact: stopped.then(|| NativeStageArtifact {
            file: file(&output, raw),
        }),
        stop: stopped.then_some(NativeStopReceipt { key: stage_key }),
    };
    stage.validate().unwrap();
    let bytes = serde_json::to_vec(&stage).unwrap();
    sql.execute("INSERT INTO native_stages(request_id,stage_id,attempt,generation,owner_id,owner_term,state,revision,record,record_hash,output_path,raw,raw_hash) VALUES(?1,?2,1,1,'fixture-worker',1,?3,?4,?5,?6,?7,?8,?9)",params![key,stage.key.stage_id,if stopped{"stopped"}else{"permitted"},stage.revision,bytes,content_hash(&bytes),stage.output_path,stopped.then_some(raw.as_slice()),stopped.then(||content_hash(raw))]).unwrap();
    stage
}
fn seed_cache(sql: &Connection, stage: &NativeStageRecord) -> (AsrChunkPlan, Vec<u8>) {
    let raw = br#"{"complete":true,"chunk_index":0,"segments":[]}"#.to_vec();
    let plan = AsrChunkPlan {
        version: 1,
        request_id: stage.key.request_id.clone(),
        parent_task_id: content_hash(b"shared task"),
        parent_request_hash: content_hash(b"shared request"),
        source_pcm_hash: content_hash(b"pcm"),
        model_hash: content_hash(b"model"),
        engine_recipe_hash: content_hash(b"engine-v1"),
        language: "en".into(),
        sample_rate: 16_000,
        channels: 1,
        total_frames: 16_000,
        chunk_frames: 480_000,
        context_policy: AsrContextPolicy::Independent,
    };
    let receipt = AsrChunkRawReceipt::new(
        &plan,
        stage.key.clone(),
        &plan.initial_cursor().unwrap(),
        &raw,
    )
    .unwrap();
    let manifest = AsrChunkManifest {
        version: 1,
        plan_id: plan.id().unwrap(),
        chunk_count: 1,
        total_frames: plan.total_frames,
        chain_hash: receipt.chain_hash.clone(),
    };
    let plan_bytes = serde_json::to_vec(&plan).unwrap();
    let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
    let receipt_bytes = serde_json::to_vec(&receipt).unwrap();
    sql.execute("INSERT INTO asr_plans(plan_id,request_id,parent_task_id,plan,plan_hash,next_index,next_frame,chain_hash,revision,manifest,manifest_hash) VALUES(?1,?2,?3,?4,?5,1,16000,?6,1,?7,?8)",params![manifest.plan_id,plan.request_id,plan.parent_task_id,plan_bytes,content_hash(&plan_bytes),receipt.chain_hash,manifest_bytes,content_hash(&manifest_bytes)]).unwrap();
    sql.execute("INSERT INTO asr_chunks(plan_id,chunk_index,receipt,receipt_hash,raw,raw_hash,accepted) VALUES(?1,0,?2,?3,?4,?5,1)",params![manifest.plan_id,receipt_bytes,content_hash(&receipt_bytes),raw,content_hash(&raw)]).unwrap();
    let process = ProcessIncarnation {
        platform: NativeProcessPlatform::Windows,
        boot_identity: "fixture-boot".into(),
        pid: 42,
        start_token: "fixture-start".into(),
    };
    let processes = NativeExecutionProcesses {
        coordinator: process.clone(),
        runner: process,
    };
    let binding = serde_json::to_vec(&processes).unwrap();
    sql.execute(
        "INSERT INTO native_execution_processes VALUES(?1,?2,1,?3,?4)",
        params![
            stage.key.request_id,
            stage.key.stage_id,
            binding,
            content_hash(&binding)
        ],
    )
    .unwrap();
    let death = NativeProcessDeathReceipt {
        key: stage.key.clone(),
        processes,
        verified_by: WorkerLease {
            owner_id: "fixture-observer".into(),
            term: 2,
        },
    };
    death.validate().unwrap();
    let bytes = serde_json::to_vec(&death).unwrap();
    sql.execute(
        "INSERT INTO native_process_deaths VALUES(?1,?2,1,?3,?4)",
        params![
            stage.key.request_id,
            stage.key.stage_id,
            bytes,
            content_hash(&bytes)
        ],
    )
    .unwrap();
    (plan, raw)
}
fn rows(sql: &Connection, table: &str) -> Vec<Vec<Value>> {
    let mut statement = sql
        .prepare(&format!("SELECT * FROM {table} ORDER BY 1,2"))
        .unwrap();
    let count = statement.column_count();
    statement
        .query_map([], |row| (0..count).map(|i| row.get(i)).collect())
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}
fn count(sql: &Connection, table: &str, key: &str) -> u64 {
    let column = if table == "idempotency_keys" {
        "key"
    } else {
        "request_id"
    };
    sql.query_row(
        &format!("SELECT COUNT(*) FROM {table} WHERE {column}=?1"),
        [key],
        |row| row.get(0),
    )
    .unwrap()
}
fn retained_material(stores: &StoreBundle, path: &Path) -> Material {
    let raw = Subtitle {
        lang: "en".into(),
        cues: vec![SubtitleCue {
            id: 0,
            start_ms: 100,
            end_ms: 900,
            end_estimated: false,
            text: "Retained course.".into(),
            words: vec![],
        }],
    };
    let material = Material {
        material_id: content_hash(b"retained course"),
        source_hash: content_hash(b"original source"),
        processing_fingerprint: content_hash(b"course recipe"),
        sentences: linewise_core::segment_cues(&raw.cues, &[vec![0]]).unwrap(),
        raw: raw.clone(),
        linear: raw,
    };
    stores.materials.put(&material).unwrap();
    stores
        .materials
        .save_media_assets(&MediaAssets {
            acoustic_media_identity: None,
            acoustic_boundaries: None,
            source_media_path: Some(path.to_string_lossy().into()),
            material_id: material.material_id.clone(),
            raw_audio_path: path.to_string_lossy().into(),
            clean_audio_path: path.to_string_lossy().into(),
            rendered_sha256: content_hash(b"pcm"),
            contract: ProcessedAudioContract {
                source_pcm_samples: 16_000,
                rendered_pcm_samples: 16_000,
                sample_rate_hz: 16_000,
                mute_spans: MuteSpans::default(),
            },
        })
        .unwrap();
    material
}

#[test]
fn migration_21_preserves_cache_bytes_and_immutable_guards_after_real_job_delete() {
    let path = database();
    let sql = Connection::open(&path).unwrap();
    sql.pragma_update(None, "foreign_keys", true).unwrap();
    for migration in [
        include_str!("../migrations/0001.sql"),
        include_str!("../migrations/0002.sql"),
        include_str!("../migrations/0003.sql"),
        include_str!("../migrations/0004.sql"),
        include_str!("../migrations/0005.sql"),
        include_str!("../migrations/0006.sql"),
        include_str!("../migrations/0007.sql"),
        include_str!("../migrations/0008.sql"),
        include_str!("../migrations/0009.sql"),
        include_str!("../migrations/0010.sql"),
        include_str!("../migrations/0011.sql"),
        include_str!("../migrations/0012.sql"),
        include_str!("../migrations/0013.sql"),
        include_str!("../migrations/0014.sql"),
        include_str!("../migrations/0015.sql"),
        include_str!("../migrations/0016.sql"),
        include_str!("../migrations/0017.sql"),
        include_str!("../migrations/0018.sql"),
        include_str!("../migrations/0019.sql"),
        include_str!("../migrations/0020.sql"),
        include_str!("../migrations/0021.sql"),
    ] {
        sql.execute_batch(migration).unwrap();
    }
    let job = command(1);
    sql.execute("INSERT INTO processing_jobs(request_id,command,state,operation,created_at_ms) VALUES(?1,?2,'cancelled','subtitle',100)",params![job.request_id,serde_json::to_vec(&job).unwrap()]).unwrap();
    sql.execute("INSERT INTO processing_job_metadata(request_id,display_name) VALUES(?1,'old private title')",[&job.request_id]).unwrap();
    let stage = seed_stage(&sql, &job.request_id, &path.with_extension("inputs"), true);
    let (plan, raw) = seed_cache(&sql, &stage);
    let tables = [
        "native_stages",
        "asr_plans",
        "asr_chunks",
        "native_execution_processes",
        "native_process_deaths",
    ];
    let before: Vec<_> = tables.iter().map(|table| rows(&sql, table)).collect();
    sql.pragma_update(None, "user_version", 21).unwrap();
    let stores = SqliteStores::open(&path).unwrap();
    assert_eq!(
        sql.pragma_query_value::<u32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        25
    );
    assert_eq!(
        sql.pragma_query_value::<u32, _>(None, "foreign_keys", |r| r.get(0))
            .unwrap(),
        1
    );
    assert!(rows(&sql, "pragma_foreign_key_check").is_empty());
    assert_eq!(
        tables
            .iter()
            .map(|table| rows(&sql, table))
            .collect::<Vec<_>>(),
        before
    );
    let purged = stores.queue.purge(&job.request_id, 0).unwrap();
    assert!(purged.retained_shared_evidence);
    assert_eq!(count(&sql, "processing_jobs", &job.request_id), 0);
    assert_eq!(count(&sql, "processing_job_metadata", &job.request_id), 0);
    assert_eq!(
        tables
            .iter()
            .map(|table| rows(&sql, table))
            .collect::<Vec<_>>(),
        before
    );
    assert_eq!(
        stores.native_stages.raw(&stage.key).unwrap().unwrap(),
        br#"{"complete":true,"segments":[]}"#
    );
    assert_eq!(
        stores
            .asr_chunks
            .journal(&plan.id().unwrap())
            .unwrap()
            .unwrap()
            .plan,
        plan
    );
    assert_eq!(
        stores
            .asr_chunks
            .raw_chunk(&plan.id().unwrap(), 0)
            .unwrap()
            .unwrap()
            .1,
        raw
    );
    for statement in [
        "DELETE FROM asr_chunks",
        "UPDATE asr_chunks SET raw=x'00'",
        "DELETE FROM native_execution_processes",
        "UPDATE native_execution_processes SET binding=x'00'",
        "DELETE FROM native_process_deaths",
        "UPDATE native_process_deaths SET receipt=x'00'",
    ] {
        assert!(sql.execute(statement, []).is_err(), "{statement}");
    }
    assert!(rows(&sql, "pragma_foreign_key_check").is_empty());
}

#[test]
fn completed_purge_removes_only_own_job_bodies_and_preserves_course_learning_and_shared_cache() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let mut job = command(2);
    let (source, _) = capture(&stores, &mut job);
    let done = completed(&stores, &job);
    let material = retained_material(&stores, &source);
    let sql = Connection::open(&path).unwrap();
    sql.execute(
        "INSERT INTO practice_events VALUES('practice',?1,'sentence','{\"answer\":\"kept\"}')",
        [&material.material_id],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO tasks VALUES('unknown-shared-provider','shared-request')",
        [],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO raw_responses VALUES('unknown-shared-provider',?1,?2)",
        params![content_hash(b"shared raw"), b"shared raw".as_slice()],
    )
    .unwrap();
    let before = [
        rows(&sql, "materials"),
        rows(&sql, "sentences"),
        rows(&sql, "material_media"),
        rows(&sql, "practice_events"),
        rows(&sql, "raw_responses"),
    ];
    let plan = stores.queue.purge(&job.request_id, done.revision).unwrap();
    assert!(plan.retained_shared_evidence);
    assert_eq!(plan.cleanup_files.len(), 1);
    assert_eq!(plan.cleanup_files[0].path, source.to_string_lossy());
    for table in [
        "processing_jobs",
        "processing_job_metadata",
        "file_commands",
        "processing_commands",
        "idempotency_keys",
        "native_alignment_models",
    ] {
        assert_eq!(count(&sql, table, &job.request_id), 0, "{table}");
    }
    assert_eq!(
        [
            rows(&sql, "materials"),
            rows(&sql, "sentences"),
            rows(&sql, "material_media"),
            rows(&sql, "practice_events"),
            rows(&sql, "raw_responses")
        ],
        before
    );
    assert_eq!(
        stores.materials.get(&material.material_id).unwrap(),
        Some(material)
    );
    assert!(source.is_file());
    assert_eq!(
        rows(&sql, "processing_request_identities"),
        vec![vec![Value::Text(job.request_id), Value::Integer(1)]]
    );
}

#[test]
fn purge_requires_terminal_cas_and_verified_native_stop_and_rolls_back_on_failure() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let job = command(3);
    stores.queue.enqueue(&job, None).unwrap();
    assert!(stores.queue.purge(&job.request_id, 0).is_err());
    assert!(!stores.queue.is_deleted(&job.request_id).unwrap());
    let stopped = stores.queue.cancel(&job.request_id, 0).unwrap();
    assert!(stores
        .queue
        .purge(&job.request_id, stopped.revision + 1)
        .is_err());
    let sql = Connection::open(&path).unwrap();
    let stage = seed_stage(&sql, &job.request_id, &path.with_extension("inputs"), false);
    assert!(stores
        .queue
        .purge(&job.request_id, stopped.revision)
        .is_err());
    assert_eq!(count(&sql, "processing_jobs", &job.request_id), 1);
    assert!(!stores.queue.is_deleted(&job.request_id).unwrap());
    sql.execute(
        "DELETE FROM native_stages WHERE request_id=?1",
        [&job.request_id],
    )
    .unwrap();
    let mut stage = stage;
    stage.state = NativeStageState::Stopped;
    stage.stop = Some(NativeStopReceipt {
        key: stage.key.clone(),
    });
    stage.validate().unwrap();
    let bytes = serde_json::to_vec(&stage).unwrap();
    // A checksum mismatch is not an exit proof and must not delete the job.
    sql.execute("INSERT INTO native_stages(request_id,stage_id,attempt,generation,owner_id,owner_term,state,revision,record,record_hash,output_path) VALUES(?1,?2,1,1,'fixture-worker',1,'stopped',0,?3,?4,?5)",params![job.request_id,stage.key.stage_id,bytes,content_hash(b"wrong record"),stage.output_path]).unwrap();
    assert!(stores
        .queue
        .purge(&job.request_id, stopped.revision)
        .is_err());
    assert!(!stores.queue.is_deleted(&job.request_id).unwrap());
    assert!(stores.queue.get(&job.request_id).unwrap().is_some());
}

#[test]
fn deleted_uuid_cannot_reappear_from_any_write_entry_or_after_cold_reopen() {
    let path = database();
    let job = command(4);
    let stores = SqliteStores::open(&path).unwrap();
    let stopped = cancelled(&stores, &job);
    let first = stores
        .queue
        .purge(&job.request_id, stopped.revision)
        .unwrap();
    assert_eq!(
        stores.queue.purge(&job.request_id, u64::MAX).unwrap(),
        first
    );
    drop(stores);
    let stores = SqliteStores::open(&path).unwrap();
    assert!(stores.queue.is_deleted(&job.request_id).unwrap());
    assert!(stores.queue.get(&job.request_id).unwrap().is_none());
    assert!(stores.queue.overview().unwrap().jobs.is_empty());
    assert!(stores.queue.enqueue(&job, None).is_err());
    assert!(stores
        .idempotency
        .begin_file_command(&job.request_id, &content_hash(b"new envelope"), 200)
        .is_err());
    assert!(stores
        .idempotency
        .begin_processing(&job.request_id, "new business", "new service", None, 200)
        .is_err());
    assert!(stores
        .idempotency
        .begin(&job.request_id, "new business", 200)
        .is_err());
    assert!(stores
        .idempotency
        .finish(&job.request_id, "new business", b"stale outbox")
        .is_err());
    let sql = Connection::open(&path).unwrap();
    assert!(sql
        .execute(
            "INSERT INTO processing_jobs(request_id,command,state) VALUES(?1,?2,'queued')",
            params![job.request_id, serde_json::to_vec(&job).unwrap()]
        )
        .is_err());
    assert!(sql
        .execute(
            "INSERT INTO file_commands(request_id,envelope_hash,created_at) VALUES(?1,'stale',0)",
            [&job.request_id]
        )
        .is_err());
    assert!(sql.execute("INSERT INTO processing_commands(request_id,fingerprint,result) VALUES(?1,'stale',x'01')",[&job.request_id]).is_err());
    assert!(sql
        .execute(
            "INSERT INTO idempotency_keys VALUES(?1,'stale',0,NULL)",
            [&job.request_id]
        )
        .is_err());
    assert!(sql
        .execute(
            "UPDATE processing_request_identities SET deleted=0 WHERE request_id=?1",
            [&job.request_id]
        )
        .is_err());
    assert!(sql
        .execute(
            "DELETE FROM processing_request_identities WHERE request_id=?1",
            [&job.request_id]
        )
        .is_err());
    assert_eq!(count(&sql, "processing_jobs", &job.request_id), 0);
}

#[test]
fn cleanup_protects_course_and_other_job_paths_without_protecting_every_deleted_output() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let mut first = command(5);
    let (source, _) = capture(&stores, &mut first);
    let done = cancelled(&stores, &first);
    let ownroot = source.parent().unwrap();
    let sql = Connection::open(&path).unwrap();
    let own = seed_stage(&sql, &first.request_id, ownroot, true);
    let material = retained_material(&stores, Path::new(&own.output_path));
    let mut second = command(6);
    let (second_source, _) = capture(&stores, &mut second);
    stores.queue.enqueue(&second, None).unwrap();
    let other = seed_stage(
        &sql,
        &second.request_id,
        second_source.parent().unwrap(),
        true,
    );
    let plan = stores
        .queue
        .purge(&first.request_id, done.revision)
        .unwrap();
    let protected = stores.queue.cleanup_protected_paths().unwrap();
    assert!(plan
        .cleanup_files
        .iter()
        .any(|file| file.path == own.output_path));
    assert!(protected.contains(&own.output_path));
    assert!(!protected.contains(&source.to_string_lossy().into_owned()));
    assert!(!protected.contains(&ownroot.join("pcm.wav").to_string_lossy().into_owned()));
    assert!(protected.contains(&second_source.to_string_lossy().into_owned()));
    assert!(protected.contains(&other.output_path));
    assert!(protected.contains(&ownroot.join("model.bin").to_string_lossy().into_owned()));
    assert!(stores
        .materials
        .get(&material.material_id)
        .unwrap()
        .is_some());
    assert!(plan.retained_shared_evidence);
}

#[test]
fn cleanup_manifest_survives_reopen_and_only_acknowledged_files_settle() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let mut job = command(7);
    let (source, _) = capture(&stores, &mut job);
    let done = cancelled(&stores, &job);
    let sql = Connection::open(&path).unwrap();
    seed_stage(&sql, &job.request_id, source.parent().unwrap(), true);
    let plan = stores.queue.purge(&job.request_id, done.revision).unwrap();
    assert_eq!(plan.cleanup_files.len(), 3);
    drop(stores);
    let stores = SqliteStores::open(&path).unwrap();
    assert_eq!(
        stores.queue.pending_purge_cleanup().unwrap(),
        vec![plan.clone()]
    );
    let settled = plan.cleanup_files[0].path.clone();
    stores
        .queue
        .finish_purge_cleanup(&job.request_id, std::slice::from_ref(&settled))
        .unwrap();
    let pending = stores.queue.pending_purge_cleanup().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].cleanup_files.len(), 2);
    assert!(!pending[0]
        .cleanup_files
        .iter()
        .any(|file| file.path == settled));
    assert!(source.is_file());
    let remaining: Vec<_> = pending[0]
        .cleanup_files
        .iter()
        .map(|file| file.path.clone())
        .collect();
    stores
        .queue
        .finish_purge_cleanup(&job.request_id, &remaining)
        .unwrap();
    assert!(stores.queue.pending_purge_cleanup().unwrap().is_empty());
    assert!(stores.queue.is_deleted(&job.request_id).unwrap());
    assert!(stores
        .queue
        .purge(&job.request_id, 0)
        .unwrap()
        .cleanup_files
        .is_empty());
}
