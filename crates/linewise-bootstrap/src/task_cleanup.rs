//! Best-effort cleanup of exact, already-owned task files. The caller supplies
//! ownership and a stable reference snapshot; this module makes no task-state,
//! course, model, retry or retention-policy decisions. It never removes folders.
#![forbid(unsafe_code)]

use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupCandidate {
    pub path: PathBuf,
    pub owned_root: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetainedReason {
    ProtectedReference,
    RelativePath,
    OutsideOwnedRoot,
    SymbolicLinkOrReparsePoint,
    Directory,
    UnsupportedFileType,
    OwnedRootIsNotDirectory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupOperation {
    InspectCandidate,
    InspectOwnedRoot,
    InspectAncestors,
    ResolveCandidate,
    ResolveOwnedRoot,
    ResolveProtectedReference,
    RemoveFile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CleanupStatus {
    Removed,
    Missing,
    Retained(RetainedReason),
    Deferred {
        operation: CleanupOperation,
        kind: io::ErrorKind,
        raw_os_error: Option<i32>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupOutcome {
    /// Preserve the supplied spelling so the caller can settle its exact manifest.
    pub path: PathBuf,
    pub status: CleanupStatus,
}

/// A borrowed model/external source must never be a candidate. The shared owner
/// should also include all course/media/other-request references in protection.
/// Results remain in input order; one failure never aborts the remaining files.
pub fn cleanup_files(
    candidates: &[CleanupCandidate],
    protected_paths: &[PathBuf],
) -> Vec<CleanupOutcome> {
    cleanup_with(candidates, protected_paths, |path| fs::remove_file(path))
}

fn deferred(operation: CleanupOperation, error: io::Error) -> CleanupStatus {
    CleanupStatus::Deferred {
        operation,
        kind: error.kind(),
        raw_os_error: error.raw_os_error(),
    }
}

fn normalized(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let mut result = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !result.pop() {
                    return None;
                }
            }
            _ => result.push(part.as_os_str()),
        }
    }
    Some(result)
}

fn same_path(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    {
        // Canonical paths resolve filesystem aliases. ASCII case folding also
        // protects original Windows drive/path spellings before resolution.
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

fn contained(path: &Path, root: &Path) -> bool {
    let mut actual = path.components();
    for expected in root.components() {
        let Some(part) = actual.next() else {
            return false;
        };
        if !same_path(Path::new(part.as_os_str()), Path::new(expected.as_os_str())) {
            return false;
        }
    }
    // The owned root itself can never be a file candidate.
    actual.next().is_some()
}

fn link(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn inspect_ancestors(path: &Path) -> Result<(), CleanupStatus> {
    for ancestor in path.ancestors() {
        let metadata = fs::symlink_metadata(ancestor)
            .map_err(|error| deferred(CleanupOperation::InspectAncestors, error))?;
        if link(&metadata) {
            return Err(CleanupStatus::Retained(
                RetainedReason::SymbolicLinkOrReparsePoint,
            ));
        }
    }
    Ok(())
}

fn cleanup_with(
    candidates: &[CleanupCandidate],
    protected_paths: &[PathBuf],
    mut remove: impl FnMut(&Path) -> io::Result<()>,
) -> Vec<CleanupOutcome> {
    candidates
        .iter()
        .map(|candidate| CleanupOutcome {
            path: candidate.path.clone(),
            status: cleanup_one(candidate, protected_paths, &mut remove),
        })
        .collect()
}

fn cleanup_one(
    candidate: &CleanupCandidate,
    protected_paths: &[PathBuf],
    remove: &mut impl FnMut(&Path) -> io::Result<()>,
) -> CleanupStatus {
    let Some(path) = normalized(&candidate.path) else {
        return CleanupStatus::Retained(RetainedReason::RelativePath);
    };
    if normalized(&candidate.owned_root).is_none() {
        return CleanupStatus::Retained(RetainedReason::RelativePath);
    }
    if protected_paths
        .iter()
        .filter_map(|reference| normalized(reference))
        .any(|reference| same_path(&path, &reference))
    {
        return CleanupStatus::Retained(RetainedReason::ProtectedReference);
    }
    let metadata = match fs::symlink_metadata(&candidate.path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return CleanupStatus::Missing,
        Err(error) => return deferred(CleanupOperation::InspectCandidate, error),
    };
    if link(&metadata) {
        return CleanupStatus::Retained(RetainedReason::SymbolicLinkOrReparsePoint);
    }
    if metadata.is_dir() {
        return CleanupStatus::Retained(RetainedReason::Directory);
    }
    if !metadata.is_file() {
        return CleanupStatus::Retained(RetainedReason::UnsupportedFileType);
    }
    let root_metadata = match fs::symlink_metadata(&candidate.owned_root) {
        Ok(metadata) => metadata,
        Err(error) => return deferred(CleanupOperation::InspectOwnedRoot, error),
    };
    if !root_metadata.is_dir() {
        return CleanupStatus::Retained(RetainedReason::OwnedRootIsNotDirectory);
    }
    if let Err(status) = inspect_ancestors(&candidate.path) {
        return status;
    }
    if let Err(status) = inspect_ancestors(&candidate.owned_root) {
        return status;
    }
    let canonical_root = match fs::canonicalize(&candidate.owned_root) {
        Ok(path) => path,
        Err(error) => return deferred(CleanupOperation::ResolveOwnedRoot, error),
    };
    let canonical_path = match fs::canonicalize(&candidate.path) {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return CleanupStatus::Missing,
        Err(error) => return deferred(CleanupOperation::ResolveCandidate, error),
    };
    if !contained(&canonical_path, &canonical_root) {
        return CleanupStatus::Retained(RetainedReason::OutsideOwnedRoot);
    }
    for reference in protected_paths {
        match fs::canonicalize(reference) {
            Ok(reference) if same_path(&reference, &canonical_path) => {
                return CleanupStatus::Retained(RetainedReason::ProtectedReference);
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return deferred(CleanupOperation::ResolveProtectedReference, error),
        }
    }
    // Recheck reparse points after reference resolution; remove the verified
    // canonical file, never a directory or the original unresolved alias.
    if let Err(status) = inspect_ancestors(&canonical_path) {
        return status;
    }
    match remove(&canonical_path) {
        Ok(()) => CleanupStatus::Removed,
        Err(error) if error.kind() == io::ErrorKind::NotFound => CleanupStatus::Missing,
        Err(error) => deferred(CleanupOperation::RemoveFile, error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "linewise-task-cleanup-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(fs::canonicalize(path).unwrap())
        }
        fn file(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, b"explicit disposable test fixture").unwrap();
            path
        }
        fn candidate(&self, path: PathBuf) -> CleanupCandidate {
            CleanupCandidate {
                path,
                owned_root: self.0.clone(),
            }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            // Test-only cleanup is restricted to the directory created above.
            assert!(self
                .0
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("linewise-task-cleanup-"));
            let temporary = fs::canonicalize(std::env::temp_dir()).unwrap();
            assert_eq!(self.0.parent(), Some(temporary.as_path()));
            assert_eq!(fs::canonicalize(&self.0).unwrap(), self.0);
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn protected_audio_and_external_source_are_retained() {
        let owned = Fixture::new();
        let external = Fixture::new();
        let audio = owned.file("课程 原声.wav");
        let model = owned.file("borrowed-model.bin");
        let source = external.file("original.mp4");
        let result = cleanup_files(
            &[
                owned.candidate(audio.clone()),
                owned.candidate(model.clone()),
                owned.candidate(source.clone()),
            ],
            &[audio.clone(), model.clone()],
        );
        assert_eq!(
            result[0].status,
            CleanupStatus::Retained(RetainedReason::ProtectedReference)
        );
        assert_eq!(
            result[1].status,
            CleanupStatus::Retained(RetainedReason::ProtectedReference)
        );
        assert_eq!(
            result[2].status,
            CleanupStatus::Retained(RetainedReason::OutsideOwnedRoot)
        );
        assert!(audio.exists() && model.exists() && source.exists());
    }

    #[test]
    fn canonical_alias_and_symlink_escape_cannot_delete_protected_data() {
        let owned = Fixture::new();
        let external = Fixture::new();
        let audio = owned.file("protected.wav");
        fs::create_dir(owned.0.join("sub")).unwrap();
        let alias = owned.0.join("sub").join("..").join("protected.wav");
        let protected_alias = owned.0.join("audio-link.wav");
        let outside = external.file("external.wav");
        let escape = owned.0.join("escape-link.wav");
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_file(&audio, &protected_alias).unwrap();
            std::os::windows::fs::symlink_file(&outside, &escape).unwrap();
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&audio, &protected_alias).unwrap();
            std::os::unix::fs::symlink(&outside, &escape).unwrap();
        }
        let result = cleanup_files(
            &[
                owned.candidate(alias),
                owned.candidate(escape.clone()),
                owned.candidate(
                    owned
                        .0
                        .join("..")
                        .join(external.0.file_name().unwrap())
                        .join("external.wav"),
                ),
            ],
            std::slice::from_ref(&protected_alias),
        );
        assert_eq!(
            result[0].status,
            CleanupStatus::Retained(RetainedReason::ProtectedReference)
        );
        assert_eq!(
            result[1].status,
            CleanupStatus::Retained(RetainedReason::SymbolicLinkOrReparsePoint)
        );
        assert_eq!(
            result[2].status,
            CleanupStatus::Retained(RetainedReason::OutsideOwnedRoot)
        );
        assert!(audio.exists() && outside.exists());
        fs::remove_file(protected_alias).unwrap();
        fs::remove_file(escape).unwrap();
    }

    #[test]
    fn one_remove_failure_is_deferred_without_stopping_later_files() {
        let owned = Fixture::new();
        let held = owned.file("held.wav");
        let disposable = owned.file("disposable.json");
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let lock = fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&held)
                .unwrap();
            let result = cleanup_files(
                &[
                    owned.candidate(held.clone()),
                    owned.candidate(disposable.clone()),
                ],
                &[],
            );
            assert!(matches!(result[0].status, CleanupStatus::Deferred { .. }));
            assert_eq!(result[1].status, CleanupStatus::Removed);
            drop(lock);
        }
        #[cfg(not(windows))]
        {
            let result = cleanup_with(
                &[
                    owned.candidate(held.clone()),
                    owned.candidate(disposable.clone()),
                ],
                &[],
                |path| {
                    if same_path(path, &held) {
                        Err(io::ErrorKind::PermissionDenied.into())
                    } else {
                        fs::remove_file(path)
                    }
                },
            );
            assert!(matches!(
                result[0].status,
                CleanupStatus::Deferred {
                    operation: CleanupOperation::RemoveFile,
                    ..
                }
            ));
            assert_eq!(result[1].status, CleanupStatus::Removed);
        }
        assert!(held.exists());
        assert!(!disposable.exists());
    }

    #[test]
    fn missing_and_repeated_files_are_idempotent() {
        let owned = Fixture::new();
        let file = owned.file("empty.lock");
        fs::write(&file, []).unwrap();
        let candidate = owned.candidate(file.clone());
        let result = cleanup_files(&[candidate.clone(), candidate.clone()], &[]);
        assert_eq!(result[0].status, CleanupStatus::Removed);
        assert_eq!(result[1].status, CleanupStatus::Missing);
        assert_eq!(
            cleanup_files(&[candidate], &[])[0].status,
            CleanupStatus::Missing
        );
    }

    #[test]
    fn directories_are_never_removed_or_walked() {
        let owned = Fixture::new();
        let folder = owned.0.join("course-media");
        fs::create_dir(&folder).unwrap();
        let media = folder.join("must-stay.wav");
        fs::write(&media, b"retained").unwrap();
        let result = cleanup_files(&[owned.candidate(folder.clone())], &[]);
        assert_eq!(
            result[0].status,
            CleanupStatus::Retained(RetainedReason::Directory)
        );
        assert!(folder.is_dir() && media.exists());
    }

    #[test]
    fn relative_paths_and_symlink_owned_roots_are_not_authority() {
        let owned = Fixture::new();
        let result = cleanup_files(&[owned.candidate(PathBuf::from("relative.wav"))], &[]);
        assert_eq!(
            result[0].status,
            CleanupStatus::Retained(RetainedReason::RelativePath)
        );
        let child = owned.0.join("real");
        fs::create_dir(&child).unwrap();
        let file = child.join("keep.wav");
        fs::write(&file, b"retained").unwrap();
        let alias = owned.0.join("root-alias");
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&child, &alias).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&child, &alias).unwrap();
        let result = cleanup_files(
            &[CleanupCandidate {
                path: alias.join("keep.wav"),
                owned_root: alias.clone(),
            }],
            &[],
        );
        assert!(matches!(
            result[0].status,
            CleanupStatus::Retained(
                RetainedReason::SymbolicLinkOrReparsePoint
                    | RetainedReason::OwnedRootIsNotDirectory
            )
        ));
        assert!(file.exists());
        #[cfg(windows)]
        fs::remove_dir(alias).unwrap();
        #[cfg(unix)]
        fs::remove_file(alias).unwrap();
    }
}
