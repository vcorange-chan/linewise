//! Explicit, offline dependency preparation shared by Windows installers.
//! Normal application queries only read the resulting runtime manifest.
use crate::environment::{RuntimeManifest, ToolOverrides, RUNTIME_MANIFEST};
use linewise_media::{checksum::file_sha256, process::ProcessControl};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Reuse verified user tools, installing only missing tools from the offline payload.
/// Neither existing tools nor PATH are modified. Failed preparation retains the
/// previous manifest; unreferenced managed files may remain for a later repair.
pub fn prepare_installation(
    install_root: &Path,
    payload_root: &Path,
    overrides: &ToolOverrides,
) -> Result<RuntimeManifest, String> {
    let mut directories: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default();
    if let Some(root) = std::env::var_os("LOCALAPPDATA") {
        directories.push(PathBuf::from(root).join("Programs/ffmpeg/bin"));
    }
    for name in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(root) = std::env::var_os(name) {
            directories.push(PathBuf::from(root).join("ffmpeg/bin"));
        }
    }
    prepare_with(
        install_root,
        payload_root,
        overrides,
        &directories,
        version_probe,
    )
}

fn version_probe(path: &Path, tool: &str) -> bool {
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new(path);
    command.arg("-version").creation_flags(0x08000000);
    let mut control = ProcessControl::default();
    control.timeout = std::time::Duration::from_secs(3);
    linewise_media::process::capture(&mut command, &control, 64 * 1024)
        .is_ok_and(|bytes| bytes.starts_with(format!("{tool} version ").as_bytes()))
}

fn prepare_with(
    install_root: &Path,
    payload_root: &Path,
    overrides: &ToolOverrides,
    directories: &[PathBuf],
    mut probe: impl FnMut(&Path, &str) -> bool,
) -> Result<RuntimeManifest, String> {
    fs::create_dir_all(install_root).map_err(|_| "dependencies.install_directory_unavailable")?;
    let root =
        fs::canonicalize(install_root).map_err(|_| "dependencies.install_directory_unavailable")?;
    // Explicit setup can repair stale/invalid metadata, without publishing over it
    // until both replacement tools are verified.
    let previous = fs::read(root.join(RUNTIME_MANIFEST))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<RuntimeManifest>(&bytes).ok())
        .filter(|manifest| manifest.schema_version == 1);
    let mut choose = |tool: &str, explicit: Option<&PathBuf>, old: Option<&PathBuf>| {
        let filename = format!("{tool}.exe");
        let mut candidates = Vec::new();
        if let Some(path) = explicit.filter(|path| path.is_absolute()) {
            candidates.push(path.clone());
        }
        if let Some(path) = old {
            candidates.push(if path.is_absolute() {
                path.clone()
            } else {
                root.join(path)
            });
        }
        candidates.push(root.join("tools").join(&filename));
        candidates.extend(
            directories
                .iter()
                .filter(|path| path.is_absolute())
                .map(|path| path.join(&filename)),
        );
        for candidate in candidates {
            if candidate.is_file() && probe(&candidate, tool) {
                return fs::canonicalize(candidate)
                    .map_err(|_| "dependencies.tool_unavailable".to_owned());
            }
        }
        let source = payload_root.join("tools").join(&filename);
        if !source.is_file() || !probe(&source, tool) {
            return Err("dependencies.payload_tool_unavailable".into());
        }
        let hash = file_sha256(&source, &ProcessControl::default())
            .map_err(|_| "dependencies.payload_unreadable")?;
        let directory = root.join("tools").join(&hash);
        fs::create_dir_all(&directory).map_err(|_| "dependencies.tool_install_failed")?;
        let destination = directory.join(filename);
        if !destination.exists() {
            // Never replace a user tool or a previously managed file.
            let mut input = File::open(&source).map_err(|_| "dependencies.payload_unreadable")?;
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&destination)
                .map_err(|_| "dependencies.tool_install_failed")?;
            let copied = std::io::copy(&mut input, &mut output).and_then(|_| output.sync_all());
            drop(output);
            if copied.is_err() {
                // Only this create_new-owned file may be removed after failed IO.
                let _ = fs::remove_file(&destination);
                return Err("dependencies.tool_install_failed".into());
            }
        }
        if file_sha256(&destination, &ProcessControl::default())
            .ok()
            .as_ref()
            != Some(&hash)
            || !probe(&destination, tool)
        {
            return Err("dependencies.installed_tool_invalid".into());
        }
        Ok(destination)
    };
    let manifest = RuntimeManifest {
        schema_version: 1,
        ffmpeg_path: choose(
            "ffmpeg",
            overrides.ffmpeg_path.as_ref(),
            previous.as_ref().map(|p| &p.ffmpeg_path),
        )?,
        ffprobe_path: choose(
            "ffprobe",
            overrides.ffprobe_path.as_ref(),
            previous.as_ref().map(|p| &p.ffprobe_path),
        )?,
    };
    publish(&root, &manifest)?;
    Ok(manifest)
}

fn publish(root: &Path, manifest: &RuntimeManifest) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(manifest).map_err(|_| "dependencies.manifest_invalid")?;
    let temporary = root.join(format!(
        ".omp-runtime-{}-{}.tmp",
        std::process::id(),
        TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|_| "dependencies.manifest_publish_failed")?;
    let result = (|| {
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        // Windows rename replaces the destination atomically; never remove the old
        // manifest first. The temporary file is on the same volume/directory.
        fs::rename(&temporary, root.join(RUNTIME_MANIFEST))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(|_| "dependencies.manifest_publish_failed".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "omp-setup-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }
        fn tool(&self, relative: &str, tool: &str) -> PathBuf {
            let path = self.0.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, format!("{tool} version fixture")).unwrap();
            path
        }
        fn run(
            &self,
            overrides: &ToolOverrides,
            directories: &[PathBuf],
        ) -> Result<RuntimeManifest, String> {
            prepare_with(
                &self.0.join("安装 空格"),
                &self.0.join("载荷"),
                overrides,
                directories,
                |path, tool| {
                    fs::read(path)
                        .is_ok_and(|bytes| bytes.starts_with(format!("{tool} version ").as_bytes()))
                },
            )
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            if self.0.parent() == Some(std::env::temp_dir().as_path()) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
    }

    #[test]
    fn verified_explicit_tools_need_no_payload_and_keep_user_files() {
        let f = Fixture::new();
        let ffmpeg = f.tool("用户 工具/ffmpeg.exe", "ffmpeg");
        let ffprobe = f.tool("用户 工具/ffprobe.exe", "ffprobe");
        let result = f
            .run(
                &ToolOverrides {
                    ffmpeg_path: Some(ffmpeg.clone()),
                    ffprobe_path: Some(ffprobe.clone()),
                },
                &[],
            )
            .unwrap();
        assert_eq!(result.ffmpeg_path, fs::canonicalize(&ffmpeg).unwrap());
        assert_eq!(result.ffprobe_path, fs::canonicalize(&ffprobe).unwrap());
        assert_eq!(fs::read(ffmpeg).unwrap(), b"ffmpeg version fixture");
        assert!(!f.0.join("安装 空格/tools").exists());
    }

    #[test]
    fn missing_one_installs_only_that_tool() {
        let f = Fixture::new();
        let existing = f.tool("PATH/ffmpeg.exe", "ffmpeg");
        let payload = f.tool("载荷/tools/ffprobe.exe", "ffprobe");
        let result = f
            .run(&ToolOverrides::default(), &[f.0.join("PATH")])
            .unwrap();
        assert_eq!(result.ffmpeg_path, fs::canonicalize(existing).unwrap());
        assert!(result
            .ffprobe_path
            .starts_with(fs::canonicalize(f.0.join("安装 空格/tools")).unwrap()));
        assert_eq!(
            fs::read(result.ffprobe_path).unwrap(),
            fs::read(payload).unwrap()
        );
    }

    #[test]
    fn missing_both_installs_offline_and_repeat_reuses_without_payload() {
        let f = Fixture::new();
        let a = f.tool("载荷/tools/ffmpeg.exe", "ffmpeg");
        let b = f.tool("载荷/tools/ffprobe.exe", "ffprobe");
        let first = f.run(&ToolOverrides::default(), &[]).unwrap();
        let original_manifest = fs::read(f.0.join("安装 空格").join(RUNTIME_MANIFEST)).unwrap();
        fs::remove_file(a).unwrap();
        fs::remove_file(b).unwrap();
        let again = f.run(&ToolOverrides::default(), &[]).unwrap();
        assert_eq!(first.ffmpeg_path, again.ffmpeg_path);
        assert_eq!(first.ffprobe_path, again.ffprobe_path);
        assert_eq!(
            fs::read(f.0.join("安装 空格").join(RUNTIME_MANIFEST)).unwrap(),
            original_manifest
        );
    }

    #[test]
    fn invalid_old_tool_is_not_replaced_and_discovery_continues() {
        let f = Fixture::new();
        let invalid = f.tool("old/ffmpeg.exe", "wrong");
        let replacement = f.tool("PATH/ffmpeg.exe", "ffmpeg");
        f.tool("PATH/ffprobe.exe", "ffprobe");
        let result = f
            .run(
                &ToolOverrides {
                    ffmpeg_path: Some(invalid.clone()),
                    ffprobe_path: None,
                },
                &[f.0.join("PATH")],
            )
            .unwrap();
        assert_eq!(result.ffmpeg_path, fs::canonicalize(replacement).unwrap());
        assert_eq!(fs::read(invalid).unwrap(), b"wrong version fixture");
    }

    #[test]
    fn second_tool_failure_retains_previous_manifest_exactly() {
        let f = Fixture::new();
        let root = f.0.join("安装 空格");
        fs::create_dir_all(&root).unwrap();
        let original = b"{ \"schema_version\":1,\"ffmpeg_path\":\"absent-a\",\"ffprobe_path\":\"absent-b\" }\n";
        fs::write(root.join(RUNTIME_MANIFEST), original).unwrap();
        f.tool("载荷/tools/ffmpeg.exe", "ffmpeg");
        f.tool("载荷/tools/ffprobe.exe", "invalid");
        assert_eq!(
            f.run(&ToolOverrides::default(), &[]).unwrap_err(),
            "dependencies.payload_tool_unavailable"
        );
        assert_eq!(fs::read(root.join(RUNTIME_MANIFEST)).unwrap(), original);
    }

    #[test]
    fn corrupted_managed_destination_is_rejected_not_overwritten() {
        let f = Fixture::new();
        let source = f.tool("载荷/tools/ffmpeg.exe", "ffmpeg");
        f.tool("载荷/tools/ffprobe.exe", "ffprobe");
        let hash = file_sha256(&source, &ProcessControl::default()).unwrap();
        let corrupt = f.tool(&format!("安装 空格/tools/{hash}/ffmpeg.exe"), "wrong");
        assert_eq!(
            f.run(&ToolOverrides::default(), &[]).unwrap_err(),
            "dependencies.installed_tool_invalid"
        );
        assert_eq!(fs::read(corrupt).unwrap(), b"wrong version fixture");
        assert!(!f.0.join("安装 空格").join(RUNTIME_MANIFEST).exists());
    }
}
