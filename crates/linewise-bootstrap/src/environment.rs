//! Read installed runtime paths. Discovery/installation is an explicit setup step.
//! This query never executes a tool, downloads a file, or loads a model.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const RUNTIME_MANIFEST: &str = "omp-runtime.json";
pub const WHISPER_WORKER: &str = "linewise-whisper-worker.exe";
pub const CTC_RUNTIME: &str = "onnxruntime.dll";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolOverrides {
    #[serde(default)]
    pub ffmpeg_path: Option<PathBuf>,
    #[serde(default)]
    pub ffprobe_path: Option<PathBuf>,
}

/// Common installation output for geek and commercial Windows products.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeManifest {
    pub schema_version: u32,
    pub ffmpeg_path: PathBuf,
    pub ffprobe_path: PathBuf,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimePaths {
    pub ffmpeg_path: Option<PathBuf>,
    pub ffprobe_path: Option<PathBuf>,
    pub whisper_executable: Option<PathBuf>,
    pub ctc_runtime_path: Option<PathBuf>,
    #[serde(default)]
    pub model_defaults: std::collections::BTreeMap<String, PathBuf>,
    #[serde(default)]
    pub model_root: Option<PathBuf>,
}

fn installed_file(root: &Path, path: &Path) -> Option<PathBuf> {
    if path.as_os_str().is_empty() {
        return None;
    }
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    resolved.is_file().then_some(resolved)
}

fn explicit_file(path: Option<&PathBuf>) -> Option<PathBuf> {
    path.filter(|path| path.is_absolute() && path.is_file())
        .cloned()
}

pub fn runtime_paths_at(root: &Path, overrides: &ToolOverrides) -> Result<RuntimePaths, String> {
    let mut ffmpeg = explicit_file(overrides.ffmpeg_path.as_ref());
    let mut ffprobe = explicit_file(overrides.ffprobe_path.as_ref());
    // Valid existing user settings do not depend on installation metadata.
    if ffmpeg.is_none() || ffprobe.is_none() {
        let manifest = root.join(RUNTIME_MANIFEST);
        if manifest.is_file() {
            let bytes = std::fs::read(manifest)
                .map_err(|_| "dependencies.manifest_unreadable".to_owned())?;
            let value: RuntimeManifest = serde_json::from_slice(&bytes)
                .map_err(|_| "dependencies.manifest_invalid".to_owned())?;
            if value.schema_version != 1 {
                return Err("dependencies.manifest_version_unsupported".into());
            }
            ffmpeg = ffmpeg.or_else(|| installed_file(root, &value.ffmpeg_path));
            ffprobe = ffprobe.or_else(|| installed_file(root, &value.ffprobe_path));
        }
        ffmpeg = ffmpeg.or_else(|| installed_file(root, Path::new("tools/ffmpeg.exe")));
        ffprobe = ffprobe.or_else(|| installed_file(root, Path::new("tools/ffprobe.exe")));
    }
    Ok(RuntimePaths {
        ffmpeg_path: ffmpeg,
        ffprobe_path: ffprobe,
        whisper_executable: installed_file(root, Path::new(WHISPER_WORKER)),
        ctc_runtime_path: installed_file(root, Path::new(CTC_RUNTIME)),
        model_defaults: crate::model_provisioning::defaults_at(root),
        model_root: Some(root.join("models")),
    })
}

pub fn command(value: &serde_json::Value) -> Result<Option<String>, String> {
    if let Some(result) = crate::model_provisioning::command(value)? {
        return Ok(Some(result));
    }
    if value.get("runtime_paths").is_none() {
        return Ok(None);
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Query {
        runtime_paths: ToolOverrides,
    }
    let query: Query = serde_json::from_value(value.clone())
        .map_err(|_| "dependencies.invalid_query".to_owned())?;
    let executable =
        std::env::current_exe().map_err(|_| "dependencies.executable_unavailable".to_owned())?;
    let root = executable
        .parent()
        .ok_or("dependencies.install_directory_unavailable")?;
    serde_json::to_string(&runtime_paths_at(root, &query.runtime_paths)?)
        .map(Some)
        .map_err(|_| "dependencies.paths_unrepresentable".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);

    struct Directory(PathBuf);
    impl Directory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "omp-install-paths-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn file(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            // Deliberately not executable: path lookup must never try to run it.
            std::fs::write(&path, b"not-an-executable").unwrap();
            path
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            if self.0.parent() == Some(std::env::temp_dir().as_path()) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    #[test]
    fn installed_relative_paths_and_native_binaries_need_no_process() {
        let root = Directory::new();
        let ffmpeg = root.file("tools/ffmpeg.exe");
        let ffprobe = root.file("tools/ffprobe.exe");
        let worker = root.file(WHISPER_WORKER);
        let ort = root.file(CTC_RUNTIME);
        assert_eq!(
            runtime_paths_at(&root.0, &ToolOverrides::default()).unwrap(),
            RuntimePaths {
                ffmpeg_path: Some(ffmpeg),
                ffprobe_path: Some(ffprobe),
                whisper_executable: Some(worker),
                ctc_runtime_path: Some(ort),
                model_defaults: Default::default(),
                model_root: Some(root.0.join("models")),
            }
        );
    }

    #[test]
    fn existing_user_paths_do_not_get_blocked_by_unused_old_manifest() {
        let root = Directory::new();
        let ffmpeg = root.file("用户 工具/ffmpeg.exe");
        let ffprobe = root.file("用户 工具/ffprobe.exe");
        std::fs::write(root.0.join(RUNTIME_MANIFEST), b"invalid old metadata").unwrap();
        let paths = runtime_paths_at(
            &root.0,
            &ToolOverrides {
                ffmpeg_path: Some(ffmpeg.clone()),
                ffprobe_path: Some(ffprobe.clone()),
            },
        )
        .unwrap();
        assert_eq!(paths.ffmpeg_path, Some(ffmpeg));
        assert_eq!(paths.ffprobe_path, Some(ffprobe));
    }

    #[test]
    fn manifest_reuses_external_paths_and_only_missing_tools_fall_back() {
        let root = Directory::new();
        let external = Directory::new();
        let ffmpeg = external.file("ffmpeg.exe");
        let ffprobe = root.file("tools/ffprobe.exe");
        std::fs::write(
            root.0.join(RUNTIME_MANIFEST),
            serde_json::to_vec(&RuntimeManifest {
                schema_version: 1,
                ffmpeg_path: ffmpeg.clone(),
                ffprobe_path: "missing-old-probe.exe".into(),
            })
            .unwrap(),
        )
        .unwrap();
        let paths = runtime_paths_at(&root.0, &ToolOverrides::default()).unwrap();
        assert_eq!(paths.ffmpeg_path, Some(ffmpeg));
        assert_eq!(paths.ffprobe_path, Some(ffprobe));
        assert!(paths.whisper_executable.is_none());
    }
}
