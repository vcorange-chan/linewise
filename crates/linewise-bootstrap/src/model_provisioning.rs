//! Explicit local-model preparation. Normal startup only reads the defaults manifest.
//! Shared by installer, GUI and headless; never creates an inference session.
use linewise_media::{checksum::file_sha256, process::ProcessControl};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::Duration,
};

pub const MODEL_MANIFEST: &str = "omp-models.json";
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize)]
pub struct ModelSpec {
    pub id: &'static str,
    pub preference: &'static str,
    pub purpose: &'static str,
    pub language: &'static str,
    pub format: &'static str,
    pub version: &'static str,
    pub filename: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    pub download_url: Option<&'static str>,
    pub license: &'static str,
    pub license_url: &'static str,
    #[serde(skip)]
    license_text: &'static str,
}

/// Only audited, immutable artifacts belong here. The CTC release contains the
/// verified Linewise ONNX export, never the incompatible upstream .pth.
pub fn catalog() -> [ModelSpec; 3] {
    [ModelSpec {
        id: "whisper-base-q5_1", preference: "local_whisper_model_path",
        purpose: "本地语音识别", language: "multilingual", format: "ggml-whisper-v1",
        version: "5359861c739e955e79d9a303bcbc70fb988958b1", filename: "ggml-base-q5_1.bin",
        bytes: 59_707_625, sha256: "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898",
        download_url: Some("https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base-q5_1.bin"),
        license: "MIT", license_url: "https://github.com/ggml-org/whisper.cpp/blob/master/LICENSE",
        license_text: include_str!("model_licenses/whisper-MIT.txt"),
    }, ModelSpec {
        id: "linewise-ctc-ls960-v1", preference: "local_alignment_model_path",
        purpose: "英文文稿对齐", language: "en", format: "linewise-ctc-onnx-ls960-v1",
        version: "linewise-ctc-recovery-export-20261022-v1", filename: "english-ls960.onnx",
        bytes: 377_856_217, sha256: "00425739055e2357b9f76ddbaba10d5cb1232cbb6fb263390b084495cf456952",
        download_url: Some("https://github.com/vcorange-chan/linewise-models/releases/download/english-ctc-ls960-v1/english-ls960.onnx"), license: "MIT",
        license_url: "https://github.com/vcorange-chan/linewise-models/releases/download/english-ctc-ls960-v1/LICENSE-MIT.txt",
        license_text: include_str!("model_licenses/ctc-MIT.txt"),
    }, ModelSpec {
        id: "silero-vad-16k", preference: "local_acoustic_model_path",
        purpose: "声音边界修整", language: "multilingual", format: "silero-onnx-16k-recurrent-v1",
        version: "066409f3d9db45a30d21dfcbf9147826ffdd7052", filename: "silero_vad.onnx",
        bytes: 2_327_524, sha256: "1a153a22f4509e292a94e67d6f9b85e8deb25b4988682b7e174c65279d8788e3",
        download_url: Some("https://raw.githubusercontent.com/snakers4/silero-vad/066409f3d9db45a30d21dfcbf9147826ffdd7052/src/silero_vad/data/silero_vad.onnx"),
        license: "MIT", license_url: "https://raw.githubusercontent.com/snakers4/silero-vad/066409f3d9db45a30d21dfcbf9147826ffdd7052/LICENSE",
        license_text: include_str!("model_licenses/silero-MIT.txt"),
    }]
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrepareRequest {
    pub model_root: PathBuf,
    #[serde(default)]
    pub search_directories: Vec<PathBuf>,
    #[serde(default)]
    pub selected: BTreeMap<String, PathBuf>,
    #[serde(default)]
    pub download: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreparedModel {
    pub id: String,
    pub preference: String,
    pub purpose: String,
    pub language: String,
    pub format: String,
    pub version: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub sha256: String,
    pub license: String,
    pub license_url: String,
    pub managed: bool,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModelManifest {
    pub schema_version: u32,
    pub models: Vec<PreparedModel>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Progress {
    pub model: String,
    pub purpose: String,
    pub state: String,
    pub downloaded: u64,
    pub total: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}
fn event(spec: &ModelSpec, state: &str, downloaded: u64, code: Option<&str>) -> Progress {
    Progress {
        model: spec.id.into(),
        purpose: spec.purpose.into(),
        state: state.into(),
        downloaded,
        total: spec.bytes,
        code: code.map(str::to_owned),
    }
}

/// A cheap read of previously prepared defaults: no discovery, hashing, network
/// or inference. An explicit empty preference is handled by the consuming shell.
pub fn defaults_at(install_root: &Path) -> BTreeMap<String, PathBuf> {
    read_manifest(install_root)
        .models
        .into_iter()
        .filter(|model| model.path.is_absolute() && model.path.is_file())
        .map(|model| (model.preference, model.path))
        .collect()
}
fn read_manifest(root: &Path) -> ModelManifest {
    fs::read(root.join(MODEL_MANIFEST))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<ModelManifest>(&bytes).ok())
        .filter(|manifest| manifest.schema_version == 1)
        .unwrap_or_default()
}

pub fn known_directories() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(user) = std::env::var_os("USERPROFILE") {
        let user = PathBuf::from(user);
        roots.push(user.join("Downloads"));
        roots.push(user.join(".cache/whisper"));
        // Only one named hub cache, at most 32 known snapshot directories.
        let snapshots =
            user.join(".cache/huggingface/hub/models--ggerganov--whisper.cpp/snapshots");
        if let Ok(entries) = fs::read_dir(snapshots) {
            roots.extend(entries.flatten().take(32).map(|entry| entry.path()));
        }
    }
    for key in ["APPDATA", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(key) {
            for relative in [
                "dev.linewise/Linewise/workspace/models",
                "Linewise/workspace/models",
                "linewise_app/workspace/models",
                "com.example/linewise_app/workspace/models",
                "com.example.linewise_app/workspace/models",
            ] {
                roots.push(PathBuf::from(&base).join(relative));
            }
        }
    }
    roots
}

fn inspect(
    spec: &ModelSpec,
    path: &Path,
    control: &ProcessControl,
) -> Result<(u64, String), String> {
    if !path.is_absolute() || !path.is_file() {
        return Err("models.file_missing".into());
    }
    if control.is_cancelled() {
        return Err("models.cancelled".into());
    }
    match spec.id {
        "whisper-base-q5_1" => {
            linewise_media::whisper_model::inspect_header(path)
                .map_err(|_| "models.whisper_incompatible")?;
        }
        #[cfg(feature = "factory-native-ctc")]
        "linewise-ctc-ls960-v1" => {
            let value = linewise_media::ctc_onnx::inspect_model(path, None)
                .map_err(|_| "models.ctc_incompatible")?;
            return Ok((value.model_bytes, value.model_sha256));
        }
        #[cfg(feature = "factory-native-ctc")]
        "silero-vad-16k" => {
            let value = linewise_media::ctc_onnx::inspect_silero_model(path, None)
                .map_err(|_| "models.silero_incompatible")?;
            return Ok((value.model_bytes, value.model_sha256));
        }
        _ => return Err("models.inspector_not_built".into()),
    }
    let bytes = fs::metadata(path)
        .map_err(|_| "models.file_unreadable")?
        .len();
    let hash = file_sha256(path, control).map_err(|_| {
        if control.is_cancelled() {
            "models.cancelled"
        } else {
            "models.file_unreadable"
        }
    })?;
    Ok((bytes, hash))
}

pub fn prepare(
    install_root: &Path,
    request: &PrepareRequest,
    cancelled: Arc<AtomicBool>,
    progress: impl FnMut(Progress),
) -> Result<ModelManifest, String> {
    let directories = known_directories();
    let mut request = request.clone();
    // Installer can reuse previous arbitrary user selections without changing
    // their settings. GUI-supplied selections (including explicit empty) win.
    for directory in &directories {
        let Some(parent) = directory
            .parent()
            .filter(|_| directory.file_name().is_some_and(|name| name == "models"))
        else {
            continue;
        };
        let preferences = fs::read(parent.join("settings.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|value| {
                value
                    .get("preferences")
                    .and_then(serde_json::Value::as_object)
                    .cloned()
            });
        if let Some(preferences) = preferences {
            for spec in catalog() {
                if let Some(path) = preferences
                    .get(spec.preference)
                    .and_then(serde_json::Value::as_str)
                {
                    request
                        .selected
                        .entry(spec.preference.into())
                        .or_insert_with(|| PathBuf::from(path));
                }
            }
        }
    }
    prepare_with_directories(install_root, &request, cancelled, &directories, progress)
}

fn prepare_with_directories(
    install_root: &Path,
    request: &PrepareRequest,
    cancelled: Arc<AtomicBool>,
    directories: &[PathBuf],
    mut progress: impl FnMut(Progress),
) -> Result<ModelManifest, String> {
    if !install_root.is_absolute()
        || !request.model_root.is_absolute()
        || request.search_directories.len() > 64
    {
        return Err("models.invalid_directories".into());
    }
    let previous = read_manifest(install_root);
    let control = ProcessControl::from_shared_cancel(cancelled.clone());
    let mut result = ModelManifest {
        schema_version: 1,
        models: Vec::new(),
    };
    let mut roots = vec![request.model_root.clone(), install_root.join("models")];
    roots.extend(request.search_directories.iter().cloned());
    roots.extend(directories.iter().cloned());
    for spec in catalog() {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        progress(event(&spec, "discovering", 0, None));
        let mut candidates = Vec::new();
        if let Some(path) = request.selected.get(spec.preference) {
            candidates.push(path.clone());
        }
        if let Some(old) = previous.models.iter().find(|old| old.id == spec.id) {
            candidates.push(old.path.clone());
        }
        for root in &roots {
            candidates.push(root.join(spec.filename));
            candidates.push(root.join(spec.id).join(spec.filename));
        }
        candidates.dedup();
        let mut found = None;
        for candidate in candidates {
            if cancelled.load(Ordering::Relaxed) {
                break;
            }
            if let Ok((bytes, hash)) = inspect(&spec, &candidate, &control) {
                found = Some((candidate, bytes, hash, false));
                break;
            }
        }
        if found.is_none() && !cancelled.load(Ordering::Relaxed) && request.download {
            if spec.download_url.is_none() {
                progress(event(
                    &spec,
                    "unavailable",
                    0,
                    Some("models.distribution_unavailable"),
                ));
            } else {
                progress(event(&spec, "downloading", 0, None));
                match download(&spec, &request.model_root, &control, &mut progress) {
                    Ok(path) => found = Some((path, spec.bytes, spec.sha256.into(), true)),
                    Err(code) => progress(event(
                        &spec,
                        if control.is_cancelled() {
                            "cancelled"
                        } else {
                            "failed"
                        },
                        0,
                        Some(&code),
                    )),
                }
            }
        } else if found.is_none() && !cancelled.load(Ordering::Relaxed) {
            progress(event(&spec, "missing", 0, None));
        }
        if let Some((path, bytes, sha256, newly_managed)) = found {
            let path = fs::canonicalize(path).map_err(|_| "models.file_unreadable")?;
            let managed_root = fs::canonicalize(&request.model_root).ok();
            let managed = newly_managed
                || managed_root
                    .as_ref()
                    .is_some_and(|root| path.starts_with(root));
            result.models.push(PreparedModel {
                id: spec.id.into(),
                preference: spec.preference.into(),
                purpose: spec.purpose.into(),
                language: spec.language.into(),
                format: spec.format.into(),
                version: if sha256 == spec.sha256 {
                    spec.version.into()
                } else {
                    "user-compatible".into()
                },
                path,
                bytes,
                sha256: sha256.clone(),
                license: if sha256 == spec.sha256 {
                    spec.license.into()
                } else {
                    "user-supplied".into()
                },
                license_url: if sha256 == spec.sha256 {
                    spec.license_url.into()
                } else {
                    String::new()
                },
                managed,
            });
            progress(event(&spec, "ready", bytes, None));
        }
    }
    // Cancellation/failure never drops previous valid defaults. Successful files
    // can remain installed, but defaults are published only on a completed run.
    if cancelled.load(Ordering::Relaxed) {
        return Err("models.cancelled".into());
    }

    publish(install_root, &result)?;
    Ok(result)
}

type DownloadStream = std::sync::mpsc::Receiver<Result<Vec<u8>, &'static str>>;

fn http_stream(
    spec: &ModelSpec,
    byte_range: Option<&'static str>,
) -> Result<DownloadStream, String> {
    let url = spec.download_url.ok_or("models.distribution_unavailable")?;
    let expected_bytes = spec.bytes;
    let (sender, receiver) = std::sync::mpsc::sync_channel::<Result<Vec<u8>, &'static str>>(2);
    // Keep cancellation responsive even if the server stalls in a socket
    // read. This bounded reader owns no files/configuration and exits when
    // the receiver disappears (or the finite HTTP deadline expires).
    std::thread::spawn(move || {
        let read = (|| {
            let client = reqwest::blocking::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(15 * 60))
                .build()
                .map_err(|_| "models.network_unavailable")?;
            let mut request = client.get(url);
            if let Some(range) = byte_range {
                request = request.header(reqwest::header::RANGE, range);
            }
            let mut response = request
                .send()
                .and_then(reqwest::blocking::Response::error_for_status)
                .map_err(|_| "models.download_failed")?;
            if response
                .content_length()
                .is_some_and(|length| length != expected_bytes)
            {
                return Err("models.download_size_mismatch");
            }
            loop {
                let mut block = vec![0u8; 256 * 1024];
                let count = response
                    .read(&mut block)
                    .map_err(|_| "models.download_failed")?;
                block.truncate(count);
                if sender.send(Ok(block)).is_err() || count == 0 {
                    return Ok(());
                }
            }
        })();
        if let Err(code) = read {
            let _ = sender.send(Err(code));
        }
    });
    Ok(receiver)
}

fn download(
    spec: &ModelSpec,
    root: &Path,
    control: &ProcessControl,
    progress: &mut impl FnMut(Progress),
) -> Result<PathBuf, String> {
    download_with_source(spec, root, control, progress, || http_stream(spec, None))
}

fn download_with_source(
    spec: &ModelSpec,
    root: &Path,
    control: &ProcessControl,
    progress: &mut impl FnMut(Progress),
    source: impl FnOnce() -> Result<DownloadStream, String>,
) -> Result<PathBuf, String> {
    let directory = root.join(spec.id);
    fs::create_dir_all(&directory).map_err(|_| "models.directory_unavailable")?;
    let destination = directory.join(spec.filename);
    if destination.exists() {
        return Err("models.managed_destination_exists".into());
    }
    let temporary = directory.join(format!(
        ".{}-{}-{}.part",
        spec.filename,
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let outcome = (|| {
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|_| "models.write_failed")?;
        let receiver = source()?;
        let mut received = 0;
        loop {
            if control.is_cancelled() {
                return Err("models.cancelled".into());
            }
            let block = match receiver.recv_timeout(Duration::from_millis(100)) {
                Ok(Ok(block)) => block,
                Ok(Err(code)) => return Err(code.into()),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => return Err("models.download_failed".into()),
            };
            if block.is_empty() {
                break;
            }
            received += block.len() as u64;
            if received > spec.bytes {
                return Err("models.download_size_mismatch".into());
            }
            output
                .write_all(&block)
                .map_err(|_| "models.write_failed")?;
            progress(event(spec, "downloading", received, None));
        }
        output.sync_all().map_err(|_| "models.write_failed")?;
        drop(output);
        if received != spec.bytes {
            return Err("models.download_size_mismatch".into());
        }
        progress(event(spec, "verifying", received, None));
        let (bytes, hash) = inspect(spec, &temporary, control)?;
        if bytes != spec.bytes || hash != spec.sha256 {
            return Err("models.download_checksum_mismatch".into());
        }
        if control.is_cancelled() {
            return Err("models.cancelled".into());
        }
        // Preserve both upstream copyright/permission and the audited origin.
        fs::write(directory.join("LICENSE-MIT.txt"), spec.license_text)
            .map_err(|_| "models.write_failed")?;
        fs::write(
            directory.join("source.json"),
            serde_json::to_vec_pretty(spec).map_err(|_| "models.metadata_invalid")?,
        )
        .map_err(|_| "models.write_failed")?;
        // hard_link fails atomically if another preparer already published it.
        fs::hard_link(&temporary, &destination).map_err(|_| "models.publish_failed")?;
        Ok(destination)
    })();
    let _ = fs::remove_file(&temporary);
    outcome
}
fn publish(root: &Path, manifest: &ModelManifest) -> Result<(), String> {
    fs::create_dir_all(root).map_err(|_| "models.directory_unavailable")?;
    let temporary = root.join(format!(
        ".omp-models-{}-{}.tmp",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|_| "models.manifest_unwritable")?;
        output
            .write_all(&serde_json::to_vec_pretty(manifest).map_err(|_| "models.metadata_invalid")?)
            .map_err(|_| "models.manifest_unwritable")?;
        output
            .sync_all()
            .map_err(|_| "models.manifest_unwritable")?;
        drop(output);
        fs::rename(&temporary, root.join(MODEL_MANIFEST)).map_err(|_| "models.manifest_unwritable")
    })();
    let _ = fs::remove_file(temporary);
    result.map_err(str::to_owned)
}

#[derive(Clone, Serialize)]
struct JobView {
    running: bool,
    cancelled: bool,
    progress: Vec<Progress>,
    defaults: BTreeMap<String, PathBuf>,
    error: Option<String>,
}
struct Job {
    view: JobView,
    cancel: Arc<AtomicBool>,
}
static JOB: OnceLock<Mutex<Option<Job>>> = OnceLock::new();
fn job() -> &'static Mutex<Option<Job>> {
    JOB.get_or_init(|| Mutex::new(None))
}

/// Explicit commands are intercepted by the same environment leaf in both
/// transports. Background downloading never holds App/database/queue locks.
pub fn command(value: &serde_json::Value) -> Result<Option<String>, String> {
    let start = value.get("prepare_local_models");
    let status = value.get("local_model_preparation_status").is_some();
    let cancel = value.get("cancel_local_model_preparation").is_some();
    if start.is_none() && !status && !cancel {
        return Ok(None);
    }
    let executable = std::env::current_exe().map_err(|_| "models.install_root_unavailable")?;
    let root = executable
        .parent()
        .ok_or("models.install_root_unavailable")?
        .to_path_buf();
    let mut guard = job().lock().map_err(|_| "models.preparation_unavailable")?;
    if let Some(input) = start {
        if guard.as_ref().is_some_and(|job| job.view.running) {
            return Err("models.preparation_in_progress".into());
        }
        let request: PrepareRequest =
            serde_json::from_value(input.clone()).map_err(|_| "models.invalid_request")?;
        let cancelled = Arc::new(AtomicBool::new(false));
        *guard = Some(Job {
            view: JobView {
                running: true,
                cancelled: false,
                progress: vec![],
                defaults: defaults_at(&root),
                error: None,
            },
            cancel: cancelled.clone(),
        });
        let worker_root = root.clone();
        std::thread::spawn(move || {
            let outcome = prepare(&worker_root, &request, cancelled.clone(), |event| {
                if let Ok(mut guard) = job().lock() {
                    if let Some(job) = guard.as_mut() {
                        job.view.progress.retain(|old| old.model != event.model);
                        job.view.progress.push(event);
                    }
                }
            });
            if let Ok(mut guard) = job().lock() {
                if let Some(job) = guard.as_mut() {
                    job.view.running = false;
                    job.view.cancelled = cancelled.load(Ordering::Relaxed);
                    job.view.defaults = defaults_at(&worker_root);
                    job.view.error = outcome.err();
                }
            }
        });
    }
    if cancel {
        if let Some(job) = guard.as_mut() {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }
    let view = guard
        .as_ref()
        .map(|job| job.view.clone())
        .unwrap_or(JobView {
            running: false,
            cancelled: false,
            progress: vec![],
            defaults: defaults_at(&root),
            error: None,
        });
    serde_json::to_string(&view)
        .map(Some)
        .map_err(|_| "models.metadata_invalid".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "linewise-model-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }
    fn whisper(path: &Path) {
        let mut header = vec![0; 49];
        for i in 0..12 {
            header[i * 4..i * 4 + 4]
                .copy_from_slice(&(if i == 0 { 0x67676d6c_i32 } else { 1_i32 }).to_le_bytes());
        }
        fs::write(path, header).unwrap();
    }
    #[test]
    fn offline_reuses_compatible_user_file_and_reading_defaults_never_inspects_again() {
        let root = fixture();
        let models = root.join("models");
        fs::create_dir(&models).unwrap();
        let input = root.join("custom.bin");
        whisper(&input);
        let request = PrepareRequest {
            model_root: models,
            selected: [("local_whisper_model_path".into(), input.clone())].into(),
            ..Default::default()
        };
        let result = prepare_with_directories(
            &root,
            &request,
            Arc::new(AtomicBool::new(false)),
            &[],
            |_| {},
        )
        .unwrap();
        assert_eq!(result.models.len(), 1);
        assert!(!result.models[0].managed);
        assert_eq!(result.models[0].version, "user-compatible");
        fs::write(&input, b"changed after preparation").unwrap();
        assert_eq!(
            defaults_at(&root).get("local_whisper_model_path"),
            Some(&fs::canonicalize(input).unwrap())
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn cancelled_preparation_keeps_previous_manifest_and_user_file() {
        let root = fixture();
        let original = b"previous exact bytes";
        fs::write(root.join(MODEL_MANIFEST), original).unwrap();
        let request = PrepareRequest {
            model_root: root.join("models"),
            ..Default::default()
        };
        assert_eq!(
            prepare_with_directories(
                &root,
                &request,
                Arc::new(AtomicBool::new(true)),
                &[],
                |_| {}
            )
            .unwrap_err(),
            "models.cancelled"
        );
        assert_eq!(fs::read(root.join(MODEL_MANIFEST)).unwrap(), original);
        fs::remove_dir_all(root).unwrap();
    }
    fn fixture_spec(root: &Path) -> (ModelSpec, Vec<u8>) {
        let path = root.join("input.bin");
        whisper(&path);
        let bytes = fs::read(&path).unwrap();
        let hash = file_sha256(&path, &ProcessControl::default()).unwrap();
        let spec = ModelSpec {
            bytes: bytes.len() as u64,
            sha256: Box::leak(hash.into_boxed_str()),
            ..catalog()[0].clone()
        };
        (spec, bytes)
    }
    fn stream(blocks: Vec<Result<Vec<u8>, &'static str>>) -> DownloadStream {
        let (sender, receiver) = std::sync::mpsc::channel();
        for block in blocks {
            sender.send(block).unwrap();
        }
        receiver
    }
    #[test]
    fn complete_checked_download_publishes_once_with_license_and_origin() {
        let root = fixture();
        let (spec, bytes) = fixture_spec(&root);
        let mut events = Vec::new();
        let path = download_with_source(
            &spec,
            &root,
            &ProcessControl::default(),
            &mut |event| events.push(event),
            || Ok(stream(vec![Ok(bytes.clone()), Ok(vec![])])),
        )
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(path.parent().unwrap().join("LICENSE-MIT.txt").is_file());
        assert!(path.parent().unwrap().join("source.json").is_file());
        assert_eq!(events.last().unwrap().state, "verifying");
        assert_eq!(
            download_with_source(
                &spec,
                &root,
                &ProcessControl::default(),
                &mut |_| {},
                || panic!("existing file must not request network")
            )
            .unwrap_err(),
            "models.managed_destination_exists"
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn checksum_failure_and_interrupted_stream_leave_no_published_or_partial_file() {
        let root = fixture();
        let (spec, mut bytes) = fixture_spec(&root);
        bytes[48] = 99;
        for (blocks, expected) in [
            (
                vec![Ok(bytes), Ok(vec![])],
                "models.download_checksum_mismatch",
            ),
            (
                vec![Ok(vec![1, 2, 3]), Err("models.download_failed")],
                "models.download_failed",
            ),
        ] {
            assert_eq!(
                download_with_source(
                    &spec,
                    &root,
                    &ProcessControl::default(),
                    &mut |_| {},
                    || Ok(stream(blocks))
                )
                .unwrap_err(),
                expected
            );
            assert!(!root.join(spec.id).join(spec.filename).exists());
            assert!(fs::read_dir(root.join(spec.id)).unwrap().next().is_none());
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn cancellation_during_download_removes_partial_file_before_reporting_stop() {
        let root = fixture();
        let (spec, bytes) = fixture_spec(&root);
        let control = ProcessControl::default();
        let progress_cancel = control.clone();
        let result = download_with_source(
            &spec,
            &root,
            &control,
            &mut |_| progress_cancel.cancel(),
            || Ok(stream(vec![Ok(bytes), Ok(vec![])])),
        );
        assert_eq!(result.unwrap_err(), "models.cancelled");
        assert!(fs::read_dir(root.join(spec.id)).unwrap().next().is_none());
        fs::remove_dir_all(root).unwrap();
    }
    /// Explicit network check: exactly one Range GET; no full weight download.
    #[test]
    #[ignore = "explicit approved model source check requires internet and local reference"]
    fn approved_ctc_range_matches_verified_local_export() {
        let path = std::env::var_os("LINEWISE_TEST_CTC_MODEL").expect("explicit local reference");
        let mut expected = [0u8; 48];
        std::fs::File::open(path)
            .unwrap()
            .read_exact(&mut expected)
            .unwrap();
        let mut spec = catalog()[1].clone();
        spec.bytes = 48;
        let receiver = http_stream(&spec, Some("bytes=0-47")).unwrap();
        let mut actual = Vec::new();
        loop {
            let block = receiver
                .recv_timeout(Duration::from_secs(30))
                .unwrap()
                .unwrap();
            if block.is_empty() {
                break;
            }
            actual.extend(block);
            assert!(
                actual.len() <= 48,
                "range request must never fetch full weights"
            );
        }
        assert_eq!(actual, expected);
    }
    #[test]
    fn catalog_pins_hashes_and_approved_compatible_sources() {
        let specs = catalog();
        assert!(specs[1]
            .download_url
            .unwrap()
            .contains("releases/download/english-ctc-ls960-v1/english-ls960.onnx"));
        for spec in specs {
            assert_eq!(spec.sha256.len(), 64);
            assert_eq!(spec.license, "MIT");
            if let Some(url) = spec.download_url {
                assert!(url.starts_with("https://"));
                assert!(!url.contains("/main/"));
                if spec.id != "linewise-ctc-ls960-v1" {
                    assert!(url.contains(spec.version));
                }
            }
        }
    }
}
