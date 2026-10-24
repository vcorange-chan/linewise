#![cfg(all(windows, feature = "factory-media", feature = "factory-sqlite"))]
//! Opt-in real CUDA acceptance. Uses only a newly created private database.
use async_trait::async_trait;
use linewise_app::{contract::CommandResult, App};
use linewise_bootstrap::{
    processing_queue::{ProcessingCommand, ProcessingWorker, QueueIngress},
    speech::{AudioFileRequest, WhisperConfig, WhisperRuntime},
};
use linewise_core::{cachekey::content_hash, TaskLifecycle};
use linewise_media::{checksum::file_sha256, process::ProcessControl};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

struct NeverCloud(AtomicUsize);
#[async_trait]
impl RawProvider for NeverCloud {
    fn identity(&self) -> &str {
        "must-not-dispatch-cloud-offline-test-v1"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        panic!("offline course must not call a cloud service")
    }
}
fn required(name: &str) -> PathBuf {
    std::env::var_os(name)
        .unwrap_or_else(|| panic!("set {name}"))
        .into()
}
fn evidence(db: &Path) -> serde_json::Value {
    let db = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    let mut raw = db
        .prepare("SELECT task_id,hash,length(bytes) FROM raw_responses ORDER BY task_id")
        .unwrap();
    let raw = raw
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, u64>(2)?,
            ))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let count = |name: &str| {
        db.query_row(&format!("SELECT count(*) FROM {name}"), [], |r| {
            r.get::<_, u64>(0)
        })
        .unwrap()
    };
    serde_json::json!({"raw":raw,"dispatches":count("task_dispatch"),"audit":count("dispatch_attempt_audit"),"checkpoints":count("checkpoints"),"tasks":count("tasks"),"materials":count("materials"),"sentences":count("sentences"),"commands":count("idempotency_keys")})
}
#[test]
#[ignore = "requires explicitly approved GPU short-model resource window and four LINEWISE_OFFLINE_* paths"]
fn actual_cuda_course_survives_reopen_without_cloud_translation_or_redispatch() {
    let root = required("LINEWISE_OFFLINE_OUTPUT");
    std::fs::create_dir(&root).expect("use a new output directory; never reuse a user database");
    let source = required("LINEWISE_OFFLINE_AUDIO");
    let worker_path = required("LINEWISE_OFFLINE_WORKER");
    let model_path = required("LINEWISE_OFFLINE_MODEL");
    let control = ProcessControl::default();
    let source_sha = file_sha256(&source, &control).unwrap();
    let worker_sha = file_sha256(&worker_path, &control).unwrap();
    let model_sha = file_sha256(&model_path, &control).unwrap();
    let input = root.join("selected-source.wav");
    std::fs::copy(&source, &input).unwrap();
    let db = root.join("state.sqlite");
    let cloud = Arc::new(NeverCloud(AtomicUsize::new(0)));
    let mut app = App::new(SqliteStores::open(&db).unwrap(), cloud.clone());
    // Even a selected cloud ASR must not override an explicitly offline command.
    app.replace_services(cloud.clone(), Some(cloud.clone()));
    let command = ProcessingCommand::AudioSource {
        request: AudioFileRequest {
            sentence_policy: None,
            preparation: None,
            idempotency_key: "019a0000-0000-7000-8000-000000009451".into(),
            pcm_path: input.clone(),
            language: "en".into(),
        },
        config: WhisperConfig {
            offline_alignment: None,
            executable: worker_path,
            ffmpeg: "unused-for-pcm.exe".into(),
            ffprobe_path: None,
            model_dir: model_path.parent().unwrap().into(),
            model: model_path.file_name().unwrap().to_str().unwrap().into(),
            job_root: root.join("jobs"),
            runtime: Some(WhisperRuntime::WhisperCppCudaOfflineV1),
        },
    };
    let ingress = QueueIngress::from_app(&app);
    let admitted = ingress.enqueue(command.clone(), 100, &control).unwrap();
    let mut worker = ProcessingWorker::open(&ingress, "offline-real-first".into()).unwrap();
    let started = std::time::Instant::now();
    let completed = worker.run_next(&mut app).unwrap().unwrap();
    let elapsed = started.elapsed().as_secs_f64();
    // Preserve diagnostics even when this opt-in real experiment finds a defect.
    std::fs::write(
        root.join("queue-result.json"),
        serde_json::to_vec_pretty(&completed).unwrap(),
    )
    .unwrap();
    assert_eq!(
        completed.state,
        TaskLifecycle::Completed,
        "actual queue failed: {:?}",
        completed.failure
    );
    let result: CommandResult = serde_json::from_slice(completed.result.as_ref().unwrap()).unwrap();
    let material = app.material(&result.material_id).unwrap().unwrap();
    let course = app.course(&result.material_id).unwrap();
    assert_eq!(
        material.raw.cues.len(),
        5,
        "compare this fixed natural short fixture, not an arbitrary recording"
    );
    assert_eq!(course.sentences.len(), 3);
    assert!(!course.reading_only);
    for sentence in &course.sentences {
        assert_eq!(sentence.raw_text, sentence.clean_text);
        assert!(sentence.translation.is_none());
        assert!(sentence.start_ms < sentence.end_ms);
    }
    let assets = app.media_assets(&result.material_id).unwrap().unwrap();
    let raw_sha = file_sha256(Path::new(&assets.raw_audio_path), &control).unwrap();
    let clean_sha = file_sha256(Path::new(&assets.clean_audio_path), &control).unwrap();
    assert_eq!(raw_sha, source_sha);
    assert_eq!(raw_sha, clean_sha, "original audio must remain unchanged");
    let before = evidence(&db);
    assert!(!before["raw"].as_array().unwrap().is_empty());
    assert_eq!(cloud.0.load(Ordering::SeqCst), 0);
    assert!(worker.run_next(&mut app).unwrap().is_none());
    drop(worker);
    drop(ingress);
    drop(app);
    std::fs::remove_file(&input).unwrap();
    let mut reopened = App::new(SqliteStores::open(&db).unwrap(), cloud.clone());
    let ingress = QueueIngress::from_app(&reopened);
    let replay = ingress.enqueue(command, 200, &control).unwrap();
    assert_eq!(replay, completed);
    assert_eq!(
        serde_json::to_value(reopened.course(&result.material_id).unwrap()).unwrap(),
        serde_json::to_value(&course).unwrap()
    );
    assert_eq!(
        serde_json::to_value(reopened.media_assets(&result.material_id).unwrap().unwrap()).unwrap(),
        serde_json::to_value(&assets).unwrap()
    );
    let mut worker = ProcessingWorker::open(&ingress, "offline-real-reopened".into()).unwrap();
    assert!(worker.run_next(&mut reopened).unwrap().is_none());
    let after = evidence(&db);
    assert_eq!(before, after, "replay must not infer or dispatch again");
    assert_eq!(cloud.0.load(Ordering::SeqCst), 0);
    let report = serde_json::json!({
        "schema_version":1,"scope":"real shared Rust GPU offline course and private SQLite reopen, not GUI or listening",
        "source_sha256":source_sha,"worker_sha256":worker_sha,"model_sha256":model_sha,"runtime":"whisper_cpp_cuda_offline_v1",
        "elapsed_seconds":elapsed,"queue_state":completed.state,"service_identity":admitted.command.service_identity,
        "cue_count":material.raw.cues.len(),"sentence_count":course.sentences.len(),
        "sentence_ranges_ms":course.sentences.iter().map(|s|[s.start_ms,s.end_ms]).collect::<Vec<_>>(),
        "raw_audio_sha256":raw_sha,"clean_audio_sha256":clean_sha,"no_translation":true,"cloud_calls":cloud.0.load(Ordering::SeqCst),
        "reopened_same_course":true,"same_uuid_replay":true,"external_selected_source_removed":true,"replay_no_additional_dispatch":true,
        "course_sha256":content_hash(&serde_json::to_vec(&course).unwrap()),"before":before,"after":after,
        "word_level_acceptance":false,"ctc_inference":false,"python_runtime":false
    });
    std::fs::write(
        root.join("acceptance.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    println!("{}", serde_json::to_string(&report).unwrap());
}
