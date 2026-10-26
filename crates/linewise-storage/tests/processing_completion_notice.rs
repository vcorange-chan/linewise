use linewise_core::{
    cachekey::content_hash,
    execution::{Material, SentenceAnalysis},
    ports::{IdemBegin, StoreBundle},
    processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation, WorkerLease},
    segmentation::SplitFidelity,
    Sentence, Subtitle, SubtitleCue, TaskLifecycle,
};
use linewise_storage::SqliteStores;
use rusqlite::{params, Connection};
use std::path::PathBuf;

fn database() -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/processing-completion-notice-storage");
    std::fs::create_dir_all(&directory).unwrap();
    directory.join(format!(
        "{}-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}

fn material(label: &str, degraded: &[bool]) -> Material {
    let sentences = degraded
        .iter()
        .enumerate()
        .map(|(index, degraded)| Sentence {
            id: index as u64,
            first_cue_index: index as u32,
            last_cue_index: index as u32,
            start_ms: index as u64 * 2_000,
            end_ms: index as u64 * 2_000 + 1_000,
            raw_text: format!("PRIVATE-TRANSCRIPT-{label}-{index}."),
            words: Vec::new(),
            fidelity: if *degraded {
                SplitFidelity::Degraded
            } else {
                SplitFidelity::Evidenced
            },
        })
        .collect::<Vec<_>>();
    let raw = Subtitle {
        lang: "en".into(),
        cues: sentences
            .iter()
            .map(|sentence| SubtitleCue {
                id: sentence.id,
                start_ms: sentence.start_ms,
                end_ms: sentence.end_ms,
                end_estimated: false,
                text: sentence.raw_text.clone(),
                words: Vec::new(),
            })
            .collect(),
    };
    Material {
        material_id: content_hash(label.as_bytes()),
        source_hash: content_hash(serde_json::to_string(&raw).unwrap().as_bytes()),
        processing_fingerprint: content_hash(b"fixture-processing-rule"),
        raw: raw.clone(),
        linear: raw,
        sentences,
    }
}

fn analysis(sentence_id: &str, reason: Option<&str>) -> SentenceAnalysis {
    SentenceAnalysis {
        word_timing_policy: None,
        translation_source_hash: None,
        sentence_id: sentence_id.into(),
        script: None,
        target_language: "zh-CN".into(),
        translation: "PRIVATE-TRANSLATION".into(),
        fallback_reason: reason.map(str::to_owned),
    }
}

fn command(n: u64) -> NewProcessingJob {
    let payload = serde_json::to_vec(&serde_json::json!({
        "source":"PRIVATE-COMMAND", "sequence":n
    }))
    .unwrap();
    NewProcessingJob {
        request_id: format!("019a0000-0000-7000-8000-{n:012x}"),
        operation: ProcessingOperation::Prepare,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: "PRIVATE-SERVICE-IDENTITY".into(),
        file_envelope: None,
        created_at_ms: 100,
    }
}

fn worker(stores: &StoreBundle) -> WorkerLease {
    // This controlled repository test asserts ownership only for its own DB.
    // The production composition root must hold the actual OS lock.
    stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "completion-notice-fixture".into(),
        ))
        .unwrap()
}

fn enqueue(stores: &StoreBundle, command: &NewProcessingJob, material: &Material) {
    stores
        .queue
        .enqueue_named(
            command,
            None,
            Some("Fixture course"),
            Some(&material.material_id),
        )
        .unwrap();
}

fn complete(
    stores: &StoreBundle,
    lease: &WorkerLease,
    command: &NewProcessingJob,
    material: &Material,
) {
    let active = stores.queue.claim_next(lease).unwrap().unwrap();
    assert_eq!(active.command, *command);
    let result = serde_json::to_vec(&serde_json::json!({
        "material_id":material.material_id,
        "sentence_count":material.sentences.len(),
        "private_result":"PRIVATE-RESULT"
    }))
    .unwrap();
    assert_eq!(
        stores
            .idempotency
            .begin_processing(
                &command.request_id,
                "fixture-business-fingerprint",
                &command.service_identity,
                None,
                100,
            )
            .unwrap(),
        IdemBegin::Fresh
    );
    stores
        .idempotency
        .finish(&command.request_id, "fixture-business-fingerprint", &result)
        .unwrap();
    let completed = stores
        .queue
        .complete(
            lease,
            &command.request_id,
            active.generation,
            active.revision,
            &result,
        )
        .unwrap();
    assert_eq!(completed.state, TaskLifecycle::Completed);
}

fn notice(stores: &StoreBundle, request_id: &str) -> Option<u64> {
    let projected = stores
        .queue
        .overview()
        .unwrap()
        .jobs
        .into_iter()
        .find(|summary| summary.request_id == request_id)
        .unwrap()
        .completion_notice;
    assert_eq!(
        stores.queue.completion_notice(request_id).unwrap(),
        projected,
        "single-job and snapshot projections must share current-course facts"
    );
    projected.map(|value| value.affected_sentences)
}

#[derive(Debug, PartialEq, Eq)]
struct FrozenReceipt {
    command: Vec<u8>,
    queue_result: Vec<u8>,
    fingerprint: String,
    context_hash: Option<String>,
    business_result: Vec<u8>,
}

fn frozen_receipt(sql: &Connection, request_id: &str) -> FrozenReceipt {
    sql.query_row(
        "SELECT p.command,p.result,c.fingerprint,c.context_hash,c.result FROM processing_jobs p JOIN processing_commands c USING(request_id) WHERE p.request_id=?1",
        [request_id],
        |row| {
            Ok(FrozenReceipt {
                command: row.get(0)?,
                queue_result: row.get(1)?,
                fingerprint: row.get(2)?,
                context_hash: row.get(3)?,
                business_result: row.get(4)?,
            })
        },
    )
    .unwrap()
}

#[test]
fn completed_notice_is_per_course_deduplicated_and_survives_reopen() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let lease = worker(&stores);
    let affected = material("affected", &[false, true, true, false]);
    let healthy = material("healthy", &[false]);
    let unrelated = material("unrelated", &[true, true, true, true, true]);
    for value in [&affected, &healthy, &unrelated] {
        stores.materials.put(value).unwrap();
    }
    let ids = affected.sentence_ids();
    for index in [0, 2] {
        stores
            .materials
            .save_analysis(&analysis(&ids[index], Some("PRIVATE-FALLBACK")))
            .unwrap();
    }
    stores
        .materials
        .save_analysis(&analysis(&ids[3], Some("   ")))
        .unwrap();
    let affected_job = command(1);
    let healthy_job = command(2);
    let queued_job = command(3);
    enqueue(&stores, &affected_job, &affected);
    complete(&stores, &lease, &affected_job, &affected);
    enqueue(&stores, &healthy_job, &healthy);
    complete(&stores, &lease, &healthy_job, &healthy);
    enqueue(&stores, &queued_job, &affected);

    // One fallback-only, one degraded-only, and one with both count as three.
    // The other course, an unfinished job, and blank reasons cannot add notices.
    assert_eq!(notice(&stores, &affected_job.request_id), Some(3));
    assert_eq!(notice(&stores, &healthy_job.request_id), None);
    assert_eq!(notice(&stores, &queued_job.request_id), None);
    assert_eq!(stores.queue.overview().unwrap().queue_depth, 1);
    drop(stores);

    let reopened = SqliteStores::open(&path).unwrap();
    assert_eq!(notice(&reopened, &affected_job.request_id), Some(3));
    assert_eq!(notice(&reopened, &healthy_job.request_id), None);
    assert_eq!(notice(&reopened, &queued_job.request_id), None);
}

#[test]
fn explicit_followup_updates_current_notice_without_rewriting_original_receipt() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let lease = worker(&stores);
    let material = material("followup", &[false]);
    stores.materials.put(&material).unwrap();
    let sentence_id = material.sentence_ids().remove(0);
    stores
        .materials
        .save_analysis(&analysis(&sentence_id, Some("翻译未完成：fixture")))
        .unwrap();
    let command = command(4);
    enqueue(&stores, &command, &material);
    complete(&stores, &lease, &command, &material);
    let sql = Connection::open(&path).unwrap();
    let original = frozen_receipt(&sql, &command.request_id);
    assert_eq!(notice(&stores, &command.request_id), Some(1));

    // An explicit follow-up saves the corrected current analysis. Projection
    // changes are not a second execution or a rewrite of the old job receipt.
    stores
        .materials
        .save_analysis(&analysis(&sentence_id, None))
        .unwrap();
    assert_eq!(notice(&stores, &command.request_id), None);
    assert_eq!(frozen_receipt(&sql, &command.request_id), original);
    assert_eq!(
        stores
            .queue
            .get(&command.request_id)
            .unwrap()
            .unwrap()
            .command,
        command
    );
    drop(sql);
    drop(stores);

    let reopened = SqliteStores::open(&path).unwrap();
    assert_eq!(notice(&reopened, &command.request_id), None);
    let sql = Connection::open(&path).unwrap();
    assert_eq!(frozen_receipt(&sql, &command.request_id), original);
    let summary = reopened.queue.overview().unwrap().jobs.remove(0);
    assert!(serde_json::to_value(summary)
        .unwrap()
        .get("completion_notice")
        .is_none());
}

#[test]
fn malformed_course_json_cannot_break_status_or_expose_private_payloads() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let lease = worker(&stores);
    let material = material("malformed-json", &[false, true, false]);
    stores.materials.put(&material).unwrap();
    let ids = material.sentence_ids();
    stores
        .materials
        .save_analysis(&analysis(&ids[2], Some("PRIVATE-FALLBACK")))
        .unwrap();
    let command = command(5);
    enqueue(&stores, &command, &material);
    complete(&stores, &lease, &command, &material);
    let sql = Connection::open(&path).unwrap();
    sql.execute(
        "UPDATE sentences SET json=?1 WHERE sentence_id=?2",
        params!["{PRIVATE-BROKEN-SENTENCE", ids[0]],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO sentence_analysis(sentence_id,json) VALUES(?1,?2)",
        params![ids[1], "{PRIVATE-BROKEN-ANALYSIS"],
    )
    .unwrap();
    sql.execute(
        "UPDATE processing_jobs SET command=?1,result=?2 WHERE request_id=?3",
        params![
            b"{PRIVATE-BROKEN-COMMAND".as_slice(),
            b"{PRIVATE-BROKEN-RESULT".as_slice(),
            command.request_id
        ],
    )
    .unwrap();
    assert!(stores.materials.analysis(&ids[1]).is_err());
    assert!(stores.queue.get(&command.request_id).is_err());

    let overview = stores.queue.overview().unwrap();
    assert_eq!(overview.jobs.len(), 1);
    assert_eq!(
        overview.jobs[0]
            .completion_notice
            .as_ref()
            .unwrap()
            .affected_sentences,
        2
    );
    let public = serde_json::to_value(overview).unwrap();
    let text = serde_json::to_string(&public).unwrap();
    for marker in [
        "PRIVATE-",
        "command",
        "result",
        "payload",
        "service_identity",
        "fallback_reason",
        "raw_text",
        "translation",
    ] {
        assert!(!text.contains(marker), "status leaked {marker}");
    }
    assert_eq!(public["jobs"][0]["state"], "completed");
}

#[test]
fn completed_course_notice_is_not_blocked_by_an_unrelated_job_failure_json() {
    use linewise_core::processing_queue::{FailureKind, JobFailure};

    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let lease = worker(&stores);
    let course = material("isolated-completed-course", &[true]);
    stores.materials.put(&course).unwrap();
    let completed_command = command(6);
    enqueue(&stores, &completed_command, &course);
    complete(&stores, &lease, &completed_command, &course);
    let sql = Connection::open(&path).unwrap();
    let original = frozen_receipt(&sql, &completed_command.request_id);

    let unrelated = command(7);
    stores.queue.enqueue(&unrelated, None).unwrap();
    let active = stores.queue.claim_next(&lease).unwrap().unwrap();
    assert_eq!(active.command, unrelated);
    stores
        .queue
        .fail(
            &lease,
            &unrelated.request_id,
            active.generation,
            active.revision,
            &JobFailure {
                kind: FailureKind::Manual,
                code: "fixture.unrelated_failure".into(),
                task_id: None,
                details: None,
            },
        )
        .unwrap();
    sql.execute(
        "UPDATE processing_jobs SET failure=?1 WHERE request_id=?2",
        params![
            b"{PRIVATE-BROKEN-UNRELATED-FAILURE".as_slice(),
            unrelated.request_id
        ],
    )
    .unwrap();
    assert!(stores.queue.overview().is_err());
    let notice = stores
        .queue
        .completion_notice(&completed_command.request_id)
        .unwrap()
        .unwrap();
    assert_eq!(notice.affected_sentences, 1);
    assert_eq!(
        stores
            .queue
            .get(&completed_command.request_id)
            .unwrap()
            .unwrap()
            .command,
        completed_command
    );
    assert_eq!(
        frozen_receipt(&sql, &completed_command.request_id),
        original
    );
    assert!(stores
        .queue
        .completion_notice("missing-job")
        .unwrap()
        .is_none());
    assert!(stores
        .queue
        .completion_notice(&unrelated.request_id)
        .unwrap()
        .is_none());
}
