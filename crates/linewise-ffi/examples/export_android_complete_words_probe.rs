//! Developer-only component permit export. No model/runtime, queue or network.
//! Source sentences stay private: read a saved native record, never embed text.
use linewise_core::{
    cachekey::content_hash,
    native_stage::{
        NativeAlignmentEvaluation, NativeFileRef, NativeStageKey, NativeStageOperation,
        NativeStageRecord, NativeStageRequest, NativeStageState,
    },
    processing_queue::WorkerLease,
};
use linewise_media::{checksum::file_sha256, process::ProcessControl, wav};
use std::{collections::BTreeMap, io::Write, path::Path};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = BTreeMap::new();
    let mut values = std::env::args().skip(1);
    while let Some(name) = values.next() {
        let value = values.next().ok_or("expected paired argument")?;
        if !matches!(
            name.as_str(),
            "--reference-record" | "--model-local" | "--pcm-local" | "--remote-root" | "--output"
        ) || args.insert(name, value).is_some()
        {
            return Err("unknown or duplicate argument".into());
        }
    }
    let get = |name: &str| {
        args.get(name)
            .map(String::as_str)
            .ok_or("required probe argument missing")
    };
    let reference = Path::new(get("--reference-record")?);
    if std::fs::metadata(reference)?.len() > 16 * 1024 * 1024 {
        return Err("reference exceeds native raw limit".into());
    }
    let saved: NativeStageRecord = serde_json::from_slice(&std::fs::read(reference)?)?;
    saved.validate()?;
    let NativeStageOperation::Align {
        pcm: expected_pcm,
        model: expected_model,
        sentences,
        language,
        evaluation: Some(NativeAlignmentEvaluation::CompleteWordsV1),
        ..
    } = &saved.request.operation
    else {
        return Err("explicit complete-word reference required".into());
    };
    let model = Path::new(get("--model-local")?);
    let pcm = Path::new(get("--pcm-local")?);
    let remote = get("--remote-root")?;
    let suffix = remote
        .strip_prefix("/storage/emulated/0/Android/data/dev.linewise.linewise_app/files/ctc-proof-")
        .ok_or("dedicated external component directory required")?;
    if suffix.is_empty()
        || !suffix
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("unsafe component directory suffix".into());
    }
    let control = ProcessControl::default();
    let model_sha = file_sha256(model, &control)?;
    let pcm_sha = file_sha256(pcm, &control)?;
    if model_sha != expected_model.sha256
        || pcm_sha != expected_pcm.sha256
        || std::fs::metadata(model)?.len() != expected_model.byte_len
        || std::fs::metadata(pcm)?.len() != expected_pcm.byte_len
    {
        return Err("probe files do not match the saved reference".into());
    }
    let info = wav::inspect(pcm)?;
    if info.duration_ms() == 0 || info.duration_ms() > 60_000 {
        return Err("component audio must be a bounded existing window".into());
    }
    let stage_id = content_hash(&serde_json::to_vec(&(
        "android-complete-words-component-permit-v1",
        &model_sha,
        &pcm_sha,
        sentences,
        language,
        remote,
    ))?);
    let request = NativeStageRequest::new(
        stage_id,
        NativeStageOperation::Align {
            pcm: NativeFileRef {
                path: format!("{remote}/source.wav"),
                sha256: pcm_sha.clone(),
                byte_len: expected_pcm.byte_len,
            },
            model: NativeFileRef {
                path: format!("{remote}/model.onnx"),
                sha256: model_sha.clone(),
                byte_len: expected_model.byte_len,
            },
            acoustic: None,
            sentences: sentences.clone(),
            language: language.clone(),
            evaluation: Some(NativeAlignmentEvaluation::CompleteWordsV1),
        },
    )?;
    let key = NativeStageKey {
        request_id: "019a0000-0000-7000-8000-000000009951".into(),
        worker: WorkerLease {
            owner_id: "synthetic-component-not-queue-authority".into(),
            term: 1,
        },
        generation: 1,
        stage_id: request.stage_id.clone(),
        attempt: 1,
        request_hash: request.request_hash.clone(),
        broker_session: format!("component-only-{suffix}"),
    };
    let record = NativeStageRecord {
        key: key.clone(),
        request,
        output_path: format!("{remote}/complete.json"),
        state: NativeStageState::Permitted,
        revision: 0,
        cancel_requested: false,
        artifact: None,
        stop: None,
    };
    record.validate()?;
    let wrapper = serde_json::json!({"version":1,"stage_key_json":serde_json::to_string(&key)?,"record":record});
    let output = Path::new(get("--output")?);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)?;
    file.write_all(&serde_json::to_vec(&wrapper)?)?;
    file.sync_all()?;
    println!(
        "{}",
        serde_json::json!({"scope":"synthetic_component_permit_not_queue_authority","model_sha256":model_sha,"pcm_sha256":pcm_sha,"duration_ms":info.duration_ms(),"source_sentences":sentences.len(),"output":output,"model_or_api_run":false})
    );
    Ok(())
}
