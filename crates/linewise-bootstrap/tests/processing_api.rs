#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
use linewise_bootstrap::{
    assemble, defaults, processing_api, processing_runtime::ProcessingRuntime,
};
use linewise_providers::transport::UnconfiguredProvider;
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
fn runtime() -> ProcessingRuntime {
    runtime_with_path().0
}
fn runtime_with_path() -> (ProcessingRuntime, std::path::PathBuf) {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "linewise-queue-api-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).unwrap();
    let database = root.join("state.sqlite");
    let runtime = ProcessingRuntime::start(
        assemble(defaults::sqlite(&database, Arc::new(UnconfiguredProvider)).unwrap()),
        "api-fixture".into(),
    )
    .unwrap();
    (runtime, database)
}
#[test]
fn shared_queue_transport_replays_result_without_echoing_input_payload() {
    let mut runtime = runtime();
    let handle = runtime.handle();
    let key = "019a0000-0000-7000-8000-000000000901";
    let request = json!({"queue_submit":{"command":{"text":{"request":{"idempotency_key":key,"source":b"Do not expose this input in queue metadata.".to_vec(),"language":"en","audio_path":null,"audio_hash":null,"audio_duration_ms":null}}},"now_ms":100}});
    let receipt: Value = serde_json::from_str(
        &processing_api::command(&handle, &request.to_string())
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(receipt["request_id"], key);
    assert_eq!(receipt["operation"], "text_memory");
    assert!(receipt.get("payload").is_none());
    assert!(receipt.get("command").is_none());
    let done = futures::executor::block_on(handle.wait(key)).unwrap();
    let expected: Value =
        serde_json::from_slice(&processing_api::result_bytes(&done).unwrap()).unwrap();
    let get: Value = serde_json::from_str(
        &processing_api::command(
            &handle,
            &json!({"queue_get":{"request_id":key}}).to_string(),
        )
        .unwrap()
        .unwrap(),
    )
    .unwrap();
    assert_eq!(get["state"], "completed");
    assert_eq!(get["result"], expected);
    let replay: Value = serde_json::from_str(
        &processing_api::command(&handle, &request.to_string())
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(replay, get);
    let summary = processing_api::command(&handle, r#"{"queue_snapshot":{}}"#)
        .unwrap()
        .unwrap();
    assert!(!summary.contains("Do not expose"));
    assert!(!summary.contains("payload"));
    assert!(!summary.contains("result"));
    runtime.shutdown().unwrap();
}
#[test]
fn malformed_queue_commands_are_rejected_instead_of_falling_through_to_app() {
    let mut runtime = runtime();
    let handle = runtime.handle();
    for bad in [
        r#"{"queue_unknown":{}}"#,
        r#"{"queue_snapshot":{"extra":true}}"#,
        r#"{"queue_get":{}}"#,
        r#"{"queue_snapshot":{},"library":{}}"#,
        r#"{"queue_cancel":{"request_id":"x","expected_revision":0,"extra":true}}"#,
    ] {
        assert!(processing_api::command(&handle, bad).is_err(), "{bad}");
    }
    assert!(processing_api::command(&handle, r#"{"library":{}}"#)
        .unwrap()
        .is_none());
    runtime.shutdown().unwrap();
}
#[test]
fn queue_cancellation_and_queries_do_not_wait_for_app_lock() {
    let mut runtime = runtime();
    let handle = runtime.handle();
    let app = handle.app();
    let held = futures::executor::block_on(app.lock());
    let key = "019a0000-0000-7000-8000-000000000902";
    let receipt:Value=serde_json::from_str(&processing_api::command(&handle,&json!({"queue_submit":{"command":{"subtitle":{"request":{"idempotency_key":key,"source":b"1\n00:00:00,000 --> 00:00:01,000\nMust not dispatch.\n".to_vec(),"format":"srt","language":"en","media_duration_ms":null}}},"now_ms":100}}).to_string()).unwrap().unwrap()).unwrap();
    let cancelled: Value = serde_json::from_str(
        &processing_api::command(
            &handle,
            &json!({"queue_cancel":{"request_id":key,"expected_revision":receipt["revision"]}})
                .to_string(),
        )
        .unwrap()
        .unwrap(),
    )
    .unwrap();
    assert_eq!(cancelled["state"], "cancelled");
    assert!(
        processing_api::result_bytes(&handle.get(key).unwrap().unwrap())
            .unwrap_err()
            .contains("Cancelled")
    );
    let overview: Value = serde_json::from_str(
        &processing_api::command(&handle, r#"{"queue_snapshot":{}}"#)
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(overview["queue_depth"], 0);
    drop(held);
    runtime.shutdown().unwrap();
}

#[test]
fn every_queue_response_projects_shared_allowed_actions_and_resume_keeps_original_job() {
    let mut runtime = runtime();
    let handle = runtime.handle();
    let key = "019a0000-0000-7000-8000-000000000903";
    let app = handle.app();
    let held = futures::executor::block_on(app.lock());
    let invoke = |value: Value| -> Value {
        serde_json::from_str(
            &processing_api::command(&handle, &value.to_string())
                .unwrap()
                .unwrap(),
        )
        .unwrap()
    };
    let receipt = invoke(
        json!({"queue_submit":{"command":{"subtitle":{"request":{"idempotency_key":key,"source":b"1\n00:00:00,000 --> 00:00:01,000\nUnconfigured fixture.\n".to_vec(),"format":"srt","language":"en","media_duration_ms":null}}},"now_ms":100}}),
    );
    assert_eq!(receipt["allowed_actions"], json!(["cancel", "rename"]));
    let get = invoke(json!({"queue_get":{"request_id":key}}));
    assert_eq!(get["allowed_actions"], json!(["cancel", "rename"]));
    let snapshot = invoke(json!({"queue_snapshot":{}}));
    assert_eq!(
        snapshot["jobs"][0]["allowed_actions"],
        json!(["cancel", "rename"])
    );
    drop(held);
    let paused = futures::executor::block_on(handle.wait(key)).unwrap();
    assert!(matches!(
        paused.state,
        linewise_core::TaskLifecycle::NeedsManual | linewise_core::TaskLifecycle::AwaitingRetry
    ));
    let get = invoke(json!({"queue_get":{"request_id":key}}));
    assert_eq!(
        get["allowed_actions"],
        json!(["cancel", "resume", "rename"])
    );
    let held = futures::executor::block_on(app.lock());
    let resumed =
        invoke(json!({"queue_resume":{"request_id":key,"expected_revision":paused.revision}}));
    assert_eq!(resumed["request_id"], key);
    assert_eq!(resumed["allowed_actions"], json!(["cancel", "rename"]));
    let cancelled =
        invoke(json!({"queue_cancel":{"request_id":key,"expected_revision":resumed["revision"]}}));
    assert_eq!(cancelled["allowed_actions"], json!(["rename"]));
    drop(held);
    assert_eq!(
        futures::executor::block_on(handle.wait(key)).unwrap().state,
        linewise_core::TaskLifecycle::Cancelled
    );
    runtime.shutdown().unwrap();
}

#[test]
fn named_admission_and_metadata_commands_share_course_title_without_dispatch_or_identity_change() {
    let (mut runtime, database) = runtime_with_path();
    let handle = runtime.handle();
    let key = "019a0000-0000-7000-8000-000000000905";
    let invoke = |value: Value| -> Value {
        serde_json::from_str(
            &processing_api::command(&handle, &value.to_string())
                .unwrap()
                .unwrap(),
        )
        .unwrap()
    };
    let request = json!({"queue_submit":{"display_name":"真正原文件名.mp4","command":{"text":{"request":{"idempotency_key":key,"source":b"A retained reading lesson.".to_vec(),"language":"en","audio_path":null,"audio_hash":null,"audio_duration_ms":null}}},"now_ms":100}});
    let receipt = invoke(request.clone());
    assert_eq!(receipt["display_name"], "真正原文件名.mp4");
    let done = futures::executor::block_on(handle.wait(key)).unwrap();
    let id = serde_json::from_slice::<Value>(done.result.as_ref().unwrap()).unwrap()["material_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        invoke(json!({"queue_get":{"request_id":key}}))["material_id"],
        id
    );
    assert_eq!(
        invoke(json!({"queue_snapshot":{}}))["jobs"][0]["material_id"],
        id
    );
    let frozen = done.command.clone();
    let app = handle.app();
    let held = futures::executor::block_on(app.lock());
    // Queue presentation edits work while the App lock is held.
    let renamed = invoke(json!({"queue_rename":{"request_id":key,"display_name":"  听力 🎧  "}}));
    assert_eq!(
        renamed,
        json!({"request_id":key,"display_name":"听力 🎧","hidden":false,"material_id":id})
    );
    assert_eq!(held.library().unwrap()[0].display_name, "听力 🎧");
    assert_eq!(held.course(&id).unwrap().display_name, "听力 🎧");
    let ack: Value = serde_json::from_str(
        &held
            .workspace_command(
                &json!({"rename_course":{"material_id":id,"display_name":"课程名称"}}).to_string(),
            )
            .unwrap(),
    )
    .unwrap();
    assert_eq!(ack, json!({"material_id":id,"display_name":"课程名称"}));
    assert_eq!(
        invoke(json!({"queue_get":{"request_id":key}}))["display_name"],
        "听力 🎧"
    );
    let invalid = processing_api::command(
        &handle,
        &json!({"queue_rename":{"request_id":key,"display_name":" "}}).to_string(),
    );
    assert!(invalid
        .unwrap_err()
        .contains("metadata.invalid_display_name"));
    assert_eq!(handle.get(key).unwrap().unwrap().command, frozen);
    let removed =
        invoke(json!({"queue_delete":{"request_id":key,"expected_revision":done.revision}}));
    assert_eq!(removed["request_id"], key);
    assert_eq!(removed["deleted"], true);
    assert_eq!(removed["cleanup_pending"], 0);
    assert!(invoke(json!({"queue_snapshot":{}}))["jobs"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(handle.get(key).unwrap().is_none());
    assert!(processing_api::command(&handle, &request.to_string())
        .unwrap_err()
        .contains("job_deleted"));
    let repeated =
        invoke(json!({"queue_delete":{"request_id":key,"expected_revision":done.revision}}));
    assert_eq!(repeated["deleted"], true);
    let sql = rusqlite::Connection::open(&database).unwrap();
    for table in [
        "processing_jobs",
        "processing_job_metadata",
        "processing_commands",
        "file_commands",
        "idempotency_keys",
    ] {
        let column = if table == "idempotency_keys" {
            "key"
        } else {
            "request_id"
        };
        let count: i64 = sql
            .query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE {column}=?1"),
                [key],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 0, "deleted task must not remain in {table}");
    }
    drop(sql);
    assert_eq!(held.library().unwrap().len(), 1);
    drop(held);
    runtime.shutdown().unwrap();
    let mut reopened = ProcessingRuntime::start(
        assemble(defaults::sqlite(&database, Arc::new(UnconfiguredProvider)).unwrap()),
        "deleted-reopen".into(),
    )
    .unwrap();
    let handle = reopened.handle();
    assert!(handle.get(key).unwrap().is_none());
    assert!(processing_api::command(&handle, &request.to_string())
        .unwrap_err()
        .contains("job_deleted"));
    let app = futures::executor::block_on(handle.lock_app()).unwrap();
    assert_eq!(app.library().unwrap().len(), 1);
    assert_eq!(app.course(&id).unwrap().display_name, "课程名称");
    drop(app);
    reopened.shutdown().unwrap();
}

#[test]
fn snapshot_names_blocking_original_job_without_dispatching_queued_follower() {
    let mut runtime = runtime();
    let handle = runtime.handle();
    let invoke = |value: Value| -> Value {
        serde_json::from_str(
            &processing_api::command(&handle, &value.to_string())
                .unwrap()
                .unwrap(),
        )
        .unwrap()
    };
    let empty = invoke(json!({"queue_snapshot": {}}));
    assert_eq!(empty.get("blocked_by"), Some(&Value::Null));
    let head = "019a0000-0000-7000-8000-000000000911";
    let follower = "019a0000-0000-7000-8000-000000000912";
    let submit = |key: &str, name: &str| {
        invoke(json!({"queue_submit": {
            "command": {"subtitle": {"request": {
                "idempotency_key": key,
                "source": b"1\n00:00:00,000 --> 00:00:01,000\nUnconfigured fixture.\n".to_vec(),
                "format": "srt", "language": "en", "media_duration_ms": null
            }}},
            "now_ms": 100, "display_name": name
        }}))
    };
    submit(head, "旧任务.mp4");
    let paused = futures::executor::block_on(handle.wait(head)).unwrap();
    submit(follower, "新视频.mp4");
    let snapshot = invoke(json!({"queue_snapshot": {}}));
    assert_eq!(snapshot["queue_depth"], 1);
    assert_eq!(
        snapshot["blocked_by"],
        json!({
            "request_id": head, "enqueue_seq": paused.enqueue_seq,
            "display_name": "旧任务.mp4", "state": paused.state
        })
    );
    let queued = handle.get(follower).unwrap().unwrap();
    assert_eq!(queued.state, linewise_core::TaskLifecycle::Queued);
    assert_eq!(queued.stage, None);
    invoke(json!({"queue_cancel": {
        "request_id": follower, "expected_revision": queued.revision
    }}));
    let snapshot = invoke(json!({"queue_snapshot": {}}));
    assert_eq!(snapshot["queue_depth"], 0);
    assert_eq!(snapshot.get("blocked_by"), Some(&Value::Null));
    assert_eq!(handle.get(head).unwrap().unwrap().revision, paused.revision);
    runtime.shutdown().unwrap();
}

#[test]
fn completed_get_does_not_read_an_unrelated_corrupt_failure_or_rewrite_receipt() {
    let (mut runtime, database) = runtime_with_path();
    let handle = runtime.handle();
    let completed_key = "019a0000-0000-7000-8000-000000000921";
    let unrelated_key = "019a0000-0000-7000-8000-000000000922";
    let invoke = |value: Value| -> Value {
        serde_json::from_str(
            &processing_api::command(&handle, &value.to_string())
                .unwrap()
                .unwrap(),
        )
        .unwrap()
    };
    invoke(json!({"queue_submit": {
        "command":{"text":{"request":{
            "idempotency_key":completed_key,
            "source":b"A usable retained reading lesson.".to_vec(),
            "language":"en", "audio_path":null, "audio_hash":null,
            "audio_duration_ms":null
        }}},
        "now_ms":100
    }}));
    let completed = futures::executor::block_on(handle.wait(completed_key)).unwrap();
    assert_eq!(completed.state, linewise_core::TaskLifecycle::Completed);
    let original_get = invoke(json!({"queue_get":{"request_id":completed_key}}));
    let original_result = completed.result.clone().unwrap();
    assert_eq!(
        original_get["result"],
        serde_json::from_slice::<Value>(&original_result).unwrap()
    );
    assert!(original_get.get("completion_notice").is_none());

    invoke(json!({"queue_submit":{
        "command":{"subtitle":{"request":{
            "idempotency_key":unrelated_key,
            "source":b"1\n00:00:00,000 --> 00:00:01,000\nUnconfigured fixture.\n".to_vec(),
            "format":"srt", "language":"en", "media_duration_ms":null
        }}},
        "now_ms":101
    }}));
    let unrelated = futures::executor::block_on(handle.wait(unrelated_key)).unwrap();
    assert!(matches!(
        unrelated.state,
        linewise_core::TaskLifecycle::NeedsManual | linewise_core::TaskLifecycle::AwaitingRetry
    ));
    let sql = rusqlite::Connection::open(&database).unwrap();
    let original_business: Vec<u8> = sql
        .query_row(
            "SELECT result FROM processing_commands WHERE request_id=?1",
            [completed_key],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(original_business, original_result);
    sql.execute(
        "UPDATE processing_jobs SET failure=?1 WHERE request_id=?2",
        rusqlite::params![
            b"{PRIVATE-UNRELATED-BROKEN-FAILURE".as_slice(),
            unrelated_key
        ],
    )
    .unwrap();
    // The existing list remains strict about broken job metadata. Reading a
    // completed result must not depend on decoding another job's failure.
    assert!(processing_api::command(&handle, r#"{"queue_snapshot":{}}"#).is_err());
    let get_after = invoke(json!({"queue_get":{"request_id":completed_key}}));
    assert_eq!(get_after, original_get);
    let after = handle.get(completed_key).unwrap().unwrap();
    assert_eq!(after, completed);
    assert_eq!(after.result.unwrap(), original_result);
    let business_after: Vec<u8> = sql
        .query_row(
            "SELECT result FROM processing_commands WHERE request_id=?1",
            [completed_key],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(business_after, original_business);
    drop(sql);
    runtime.shutdown().unwrap();
}

#[test]
fn default_filename_metadata_allocates_unique_names_but_replays_original_assignment() {
    let mut runtime = runtime();
    let handle = runtime.handle();
    let app = handle.app();
    let held = futures::executor::block_on(app.lock());
    let request = |number: u32| {
        json!({"queue_submit":{
        "command":{"text":{"request":{
            "idempotency_key":format!("019a0000-0000-7000-8000-{number:012}"),
            "source":b"Local reading text.".to_vec(),"language":"en",
            "audio_path":null,"audio_hash":null,"audio_duration_ms":null}}},
        "now_ms":100,"default_display_name":"Lecture.mp4"}})
    };
    let invoke = |value: Value| -> Value {
        serde_json::from_str(
            &processing_api::command(&handle, &value.to_string())
                .unwrap()
                .unwrap(),
        )
        .unwrap()
    };
    let first = invoke(request(950));
    let second = invoke(request(951));
    let third = invoke(request(952));
    assert_eq!(first["display_name"], "Lecture.mp4");
    assert_eq!(second["display_name"], "Lecture1.mp4");
    assert_eq!(third["display_name"], "Lecture2.mp4");
    let mut retry = request(951);
    retry["queue_submit"]["default_display_name"] = "Changed during retry.mp4".into();
    let replay = invoke(retry);
    assert_eq!(replay["request_id"], second["request_id"]);
    assert_eq!(replay["display_name"], second["display_name"]);
    let mut conflicting = request(953);
    conflicting["queue_submit"]["display_name"] = "Custom".into();
    assert!(processing_api::command(&handle, &conflicting.to_string()).is_err());
    assert_eq!(handle.overview().unwrap().jobs.len(), 3);
    drop(held);
    runtime.shutdown().unwrap();
}

#[test]
fn get_and_list_project_the_same_measured_stage_without_waiting_for_provider_completion() {
    use linewise_core::course_batches::*;
    struct HeldProvider {
        entered: std::sync::mpsc::Sender<()>,
        release: std::sync::Mutex<Option<futures::channel::oneshot::Receiver<()>>>,
    }
    #[async_trait::async_trait]
    impl linewise_providers::transport::RawProvider for HeldProvider {
        fn identity(&self) -> &str {
            "measured-projection-fixture"
        }
        async fn send(
            &self,
            _: &str,
            _: &[u8],
        ) -> Result<Vec<u8>, linewise_providers::ProviderError> {
            self.entered.send(()).unwrap();
            let receive = self.release.lock().unwrap().take().unwrap();
            receive.await.unwrap();
            Ok(br#"{"groups":[[0]]}"#.to_vec())
        }
    }
    let (mut runtime, path) = runtime_with_path();
    let handle = runtime.handle();
    let (entered, ready) = std::sync::mpsc::channel();
    let (release, receive) = futures::channel::oneshot::channel();
    futures::executor::block_on(handle.replace_provider(Arc::new(HeldProvider {
        entered,
        release: std::sync::Mutex::new(Some(receive)),
    })))
    .unwrap();
    let key = "019a0000-0000-7000-8000-000000007997";
    let invoke = |v: Value| -> Value {
        serde_json::from_str(
            &processing_api::command(&handle, &v.to_string())
                .unwrap()
                .unwrap(),
        )
        .unwrap()
    };
    invoke(
        json!({"queue_submit":{"command":{"subtitle":{"request":{"idempotency_key":key,"source":b"1\n00:00:00,000 --> 00:00:01,000\nMeasured fixture.\n".to_vec(),"format":"srt","language":"en","media_duration_ms":null}}},"now_ms":100}}),
    );
    ready
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    let job = handle.get(key).unwrap().unwrap();
    // Reproduce the historical ASR high-water mark without changing the
    // active worker, revision or immutable command in this private fixture.
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute(
            "UPDATE processing_jobs SET stage='asr' WHERE request_id=?1",
            [key],
        )
        .unwrap();
    let stores = linewise_storage::SqliteStores::open(path).unwrap();
    stores
        .queue
        .record_stage_progress(
            job.worker.as_ref().unwrap(),
            key,
            job.generation,
            &MeasuredStageProgress {
                stage: CourseBatchStage::Asr,
                status: StageActivity::Completed,
                basis: ProgressBasis::WholeSource,
                unit: ProgressUnit::AudioMs,
                completed: 4607675,
                total: Some(4607675),
                batch: Some(BatchPosition { index: 7, total: 8 }),
            },
        )
        .unwrap();
    stores
        .queue
        .record_stage_progress(
            job.worker.as_ref().unwrap(),
            key,
            job.generation,
            &MeasuredStageProgress {
                stage: CourseBatchStage::Text,
                status: StageActivity::WaitingForProvider,
                basis: ProgressBasis::ReceivedInput,
                unit: ProgressUnit::Items,
                completed: 3,
                total: Some(10),
                batch: Some(BatchPosition { index: 0, total: 9 }),
            },
        )
        .unwrap();
    let get = invoke(json!({"queue_get":{"request_id":key}}));
    let list = invoke(json!({"queue_snapshot":{}}));
    assert_eq!(get["stage_progress"], list["jobs"][0]["stage_progress"]);
    assert_eq!(get["stage"], "segment");
    assert_eq!(get["stage"], list["jobs"][0]["stage"]);
    let text = get["stage_progress"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["stage"] == "text")
        .unwrap();
    assert_eq!(text["percent"], 30);
    assert_eq!(text["completed"], 3);
    assert_eq!(text["total"], 10);
    assert_eq!(text["status"], "waiting_for_provider");
    assert_eq!(
        handle.get(key).unwrap().unwrap().stage,
        Some(linewise_core::Stage::Asr)
    );
    assert_eq!(get["revision"], job.revision);
    release.send(()).unwrap();
    futures::executor::block_on(handle.wait(key)).unwrap();
    runtime.shutdown().unwrap();
}
