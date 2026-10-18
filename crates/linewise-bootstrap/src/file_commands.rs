//! Durable file acceptance before business IO or provider dispatch.
use linewise_app::{contract::CommandResult, file_commands::FileCommandReader, App};
use linewise_core::{
    cachekey::content_hash,
    file_command::{CapturedFile, FileInputManifest},
};
use linewise_media::{checksum::file_sha256, process::ProcessControl};
use serde::Serialize;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub struct AcceptedFiles {
    reader: FileCommandReader,
    key: String,
    envelope: String,
    directory: PathBuf,
    manifest: Option<FileInputManifest>,
    pub(crate) result: Option<CommandResult>,
}
/// Proof that the accepted manifest was durably sealed. Business validation and
/// provider dispatch remain the worker's responsibility.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedFiles {
    key: String,
    envelope: String,
}
impl SealedFiles {
    pub fn key(&self) -> &str {
        &self.key
    }
    pub fn envelope(&self) -> &str {
        &self.envelope
    }
}
struct PendingCopy {
    file: CapturedFile,
    retain: bool,
}
impl Drop for PendingCopy {
    fn drop(&mut self) {
        if !self.retain {
            let _ = std::fs::remove_file(&self.file.path);
        }
    }
}
pub(crate) fn accept<R: Serialize, C: Serialize>(
    app: &App,
    key: &str,
    operation: (linewise_core::processing_queue::ProcessingOperation, &str),
    request: &R,
    config: &C,
    now: i64,
) -> Result<AcceptedFiles, String> {
    let (service_operation, operation) = operation;
    accept_with_reader(
        app.file_command_reader(),
        app.processing_identity_for(service_operation),
        key,
        operation,
        request,
        config,
        now,
    )
}
/// Preserve the original request/config bytes when accepting again in a worker.
/// Owned paths belong to the manifest, never to a rewritten request envelope.
pub fn accept_with_reader<R: Serialize, C: Serialize>(
    reader: FileCommandReader,
    semantic_provider_identity: &str,
    key: &str,
    operation: &str,
    request: &R,
    config: &C,
    now: i64,
) -> Result<AcceptedFiles, String> {
    let envelope=content_hash(&serde_json::to_vec(&serde_json::json!({"file_envelope_version":1,"operation":operation,"request":request,"config":config,"semantic_provider":semantic_provider_identity})).map_err(|e|e.to_string())?);
    let receipt = reader
        .accept(key, &envelope, now)
        .map_err(|e| e.to_string())?;
    Ok(AcceptedFiles {
        reader,
        key: key.into(),
        envelope,
        directory: receipt.directory.into(),
        manifest: receipt.manifest,
        result: receipt
            .result
            .map(|bytes| serde_json::from_slice(&bytes).map_err(|e| e.to_string()))
            .transpose()?,
    })
}
impl AcceptedFiles {
    /// Media belongs to the sealed private input, never its external source folder.
    pub(crate) fn media_root(&self) -> PathBuf {
        self.directory.join("media")
    }
    #[cfg(windows)]
    pub(crate) fn captured_hash(&self, role: &str) -> Option<&str> {
        self.manifest
            .as_ref()?
            .inputs
            .get(role)?
            .as_ref()
            .map(|file| file.sha256.as_str())
    }
    pub(crate) fn has_captured(&self, role: &str) -> bool {
        self.manifest
            .as_ref()
            .and_then(|m| m.inputs.get(role))
            .is_some_and(Option::is_some)
    }
    pub fn seal(&mut self) -> Result<SealedFiles, String> {
        let mut next = self
            .manifest
            .clone()
            .ok_or("file inputs were not captured")?;
        if !next.sealed {
            next.sealed = true;
            self.reader
                .save_inputs(&self.key, &self.envelope, self.manifest.as_ref(), &next)
                .map_err(|e| e.to_string())?;
            self.manifest = Some(next);
        }
        Ok(SealedFiles {
            key: self.key.clone(),
            envelope: self.envelope.clone(),
        })
    }
    pub(crate) fn bind(
        &mut self,
        app: &App,
    ) -> Result<linewise_app::file_commands::FileCommandGuard, String> {
        let sealed = self.seal()?;
        app.enter_file_command(sealed.key(), sealed.envelope())
            .map_err(|e| e.to_string())
    }
    /// A stored input is always checked against its accepted digest. The original
    /// path is not reopened after a role was accepted, including after a crash.
    pub fn capture(
        &mut self,
        role: &str,
        source: Option<&Path>,
        max_bytes: Option<u64>,
        control: &ProcessControl,
    ) -> Result<Option<PathBuf>, String> {
        if control.is_cancelled() {
            return Err("file acceptance cancelled".into());
        }
        if let Some(captured) = self.manifest.as_ref().and_then(|m| m.inputs.get(role)) {
            return captured
                .as_ref()
                .map(|input| {
                    let path = PathBuf::from(&input.path);
                    if std::fs::metadata(&path)
                        .map_err(|_| "accepted input is missing")?
                        .len()
                        != input.size
                        || file_sha256(&path, control).map_err(|e| e.to_string())? != input.sha256
                    {
                        return Err("accepted input content changed".into());
                    }
                    Ok(path)
                })
                .transpose();
        }
        let mut next = self.manifest.clone().unwrap_or_default();
        let mut pending = if let Some(source) = source {
            Some(self.copy_owned(role, source, max_bytes, control)?)
        } else {
            None
        };
        let captured = pending.as_ref().map(|p| p.file.clone());
        let path = captured.as_ref().map(|c| PathBuf::from(&c.path));
        next.inputs.insert(role.into(), captured);
        // Once commit is attempted its outcome may be uncertain after an IO
        // error. Never delete a file a committed receipt might now reference.
        if let Some(copy) = pending.as_mut() {
            copy.retain = true;
        }
        self.reader
            .save_inputs(&self.key, &self.envelope, self.manifest.as_ref(), &next)
            .map_err(|e| e.to_string())?;
        self.manifest = Some(next);
        Ok(path)
    }
    fn copy_owned(
        &self,
        role: &str,
        source: &Path,
        max_bytes: Option<u64>,
        control: &ProcessControl,
    ) -> Result<PendingCopy, String> {
        if role.is_empty() || !role.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err("invalid input role".into());
        }
        let metadata = std::fs::metadata(source).map_err(|_| "input source cannot be read")?;
        if !metadata.is_file() || max_bytes.is_some_and(|max| metadata.len() > max) {
            return Err("input is not a file or exceeds size limit".into());
        }
        let source_hash = file_sha256(source, control).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&self.directory).map_err(|e| e.to_string())?;
        let extension = source
            .extension()
            .and_then(|s| s.to_str())
            .filter(|s| s.len() <= 16 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
            .unwrap_or("bin");
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let path = self.directory.join(format!(
            "{role}-{}-{stamp}-{}.{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed),
            extension
        ));
        let mut pending = PendingCopy {
            file: CapturedFile {
                path: path.to_string_lossy().into_owned(),
                sha256: source_hash.clone(),
                size: 0,
            },
            retain: true,
        };
        let mut input = std::fs::File::open(source).map_err(|_| "input source cannot be read")?;
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| e.to_string())?;
        pending.retain = false;
        let mut buffer = [0u8; 64 * 1024];
        let mut size = 0u64;
        loop {
            if control.is_cancelled() {
                return Err("file acceptance cancelled".into());
            }
            let n = input.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            size = size.checked_add(n as u64).ok_or("input size overflow")?;
            if max_bytes.is_some_and(|max| size > max) {
                return Err("input exceeds size limit".into());
            }
            output.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
        }
        output.sync_all().map_err(|e| e.to_string())?;
        drop(output);
        if size != metadata.len()
            || file_sha256(&path, control).map_err(|e| e.to_string())? != source_hash
            || file_sha256(source, control).map_err(|e| e.to_string())? != source_hash
        {
            return Err("input source changed during acceptance".into());
        }
        pending.file.size = size;
        Ok(pending)
    }
}
