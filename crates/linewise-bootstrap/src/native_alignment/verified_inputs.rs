//! Job-owned Windows file guards. No global cache, mtime proof or path-only hit.
use super::*;
use linewise_media::{checksum::PinnedReadOnlyFile, frame_slice::VerifiedPcmSource};
use std::{collections::BTreeMap, sync::Mutex};

pub(super) struct JobFileProofs {
    scope: Vec<u8>,
    state: Mutex<State>,
}
#[derive(Default)]
struct State {
    models: BTreeMap<PathBuf, Arc<PinnedReadOnlyFile>>,
    pcm: BTreeMap<(PathBuf, String), Arc<VerifiedPcmSource>>,
    #[cfg(test)]
    full_hashes: usize,
}
fn scope(job: &ProcessingJob) -> Vec<u8> {
    serde_json::to_vec(&(&job.command.request_id, job.generation, &job.worker))
        .expect("serializable job file proof scope")
}
impl JobFileProofs {
    pub(super) fn new(job: &ProcessingJob) -> Self {
        Self {
            scope: scope(job),
            state: Mutex::new(State::default()),
        }
    }
    fn checked<'a>(
        &'a self,
        expected: &[u8],
        control: &ProcessControl,
    ) -> Result<std::sync::MutexGuard<'a, State>, ProviderError> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if expected != self.scope {
            return Err(not_sent("native file proof job scope changed"));
        }
        if control.is_cancelled() {
            state.models.clear();
            state.pcm.clear();
            return Err(ProviderError::Cancelled);
        }
        Ok(state)
    }
    pub(super) fn model(
        &self,
        job: &ProcessingJob,
        path: &Path,
        expected: Option<&str>,
        control: &ProcessControl,
    ) -> Result<NativeFileRef, ProviderError> {
        self.model_for_scope(&scope(job), path, expected, control)
    }
    fn model_for_scope(
        &self,
        owner: &[u8],
        path: &Path,
        expected: Option<&str>,
        control: &ProcessControl,
    ) -> Result<NativeFileRef, ProviderError> {
        let mut state = self.checked(owner, control)?;
        let canonical = path
            .canonicalize()
            .map_err(|_| not_sent("alignment_model_unavailable"))?;
        let proof = if let Some(proof) = state.models.get(&canonical) {
            if expected.is_some_and(|hash| hash != proof.sha256()) {
                return Err(not_sent("alignment_model_changed"));
            }
            proof.clone()
        } else {
            let proof = Arc::new(
                PinnedReadOnlyFile::open(&canonical, expected, control).map_err(|_| {
                    if control.is_cancelled() {
                        ProviderError::Cancelled
                    } else {
                        not_sent("alignment_model_unavailable")
                    }
                })?,
            );
            #[cfg(test)]
            {
                state.full_hashes += 1;
            }
            state.models.insert(canonical.clone(), proof.clone());
            proof
        };
        if proof.path() != canonical.as_path() {
            return Err(not_sent("alignment_model_changed"));
        }
        Ok(NativeFileRef {
            // Keep the admitted spelling. Canonical paths are cache keys only;
            // changing this persisted field would change native request identity.
            path: path.to_string_lossy().into_owned(),
            sha256: proof.sha256().into(),
            byte_len: proof.byte_len(),
        })
    }
    pub(super) fn pcm(
        &self,
        job: &ProcessingJob,
        path: &Path,
        expected: &str,
        control: &ProcessControl,
    ) -> Result<Arc<VerifiedPcmSource>, ProviderError> {
        let mut state = self.checked(&scope(job), control)?;
        let canonical = path
            .canonicalize()
            .map_err(|_| not_sent("semantic alignment PCM invalid"))?;
        let key = (canonical, expected.to_owned());
        if let Some(proof) = state.pcm.get(&key) {
            return Ok(proof.clone());
        }
        let proof = Arc::new(
            VerifiedPcmSource::open(&key.0, expected, control).map_err(|_| {
                if control.is_cancelled() {
                    ProviderError::Cancelled
                } else {
                    not_sent("semantic alignment PCM identity changed")
                }
            })?,
        );
        #[cfg(test)]
        {
            state.full_hashes += 1;
        }
        state.pcm.insert(key, proof.clone());
        Ok(proof)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn path() -> PathBuf {
        std::env::temp_dir().join(format!(
            "linewise-job-proof-{}-{}.bin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }
    #[test]
    fn job_file_proof_reuses_one_held_hash_and_rejects_another_scope_or_identity() {
        let path = path();
        std::fs::write(&path, b"model fixture only; never loaded").unwrap();
        let owner = b"first-job-generation-and-worker";
        let cache = JobFileProofs {
            scope: owner.to_vec(),
            state: Mutex::default(),
        };
        let control = ProcessControl::default();
        let first = cache.model_for_scope(owner, &path, None, &control).unwrap();
        assert_eq!(
            cache
                .model_for_scope(owner, &path, Some(&first.sha256), &control)
                .unwrap(),
            first
        );
        assert_eq!(cache.state.lock().unwrap().full_hashes, 1);
        assert!(cache
            .model_for_scope(b"another-job", &path, None, &control)
            .is_err());
        assert!(cache
            .model_for_scope(owner, &path, Some(&"0".repeat(64)), &control)
            .is_err());
        assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
        assert!(std::fs::remove_file(&path).is_err());
        drop(cache);
        std::fs::write(&path, b"new job source").unwrap();
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn job_file_proof_preserves_admitted_path_spelling_across_canonical_cache_hits() {
        let path = path();
        std::fs::write(&path, b"admitted model fixture").unwrap();
        let owner = b"same-admitted-job";
        let cache = JobFileProofs {
            scope: owner.to_vec(),
            state: Mutex::default(),
        };
        let control = ProcessControl::default();
        let admitted = file_ref(&path, &control).unwrap();
        let first = cache
            .model_for_scope(
                owner,
                Path::new(&admitted.path),
                Some(&admitted.sha256),
                &control,
            )
            .unwrap();
        assert_eq!(first, admitted);
        let canonical = path.canonicalize().unwrap();
        let alias = cache
            .model_for_scope(owner, &canonical, Some(&admitted.sha256), &control)
            .unwrap();
        assert_eq!(alias.path, canonical.to_string_lossy());
        let original_spelling = cache
            .model_for_scope(owner, &path, Some(&admitted.sha256), &control)
            .unwrap();
        assert_eq!(original_spelling.path, path.to_string_lossy());
        assert_eq!(original_spelling.sha256, admitted.sha256);
        assert_eq!(
            cache
                .model_for_scope(
                    owner,
                    Path::new(&admitted.path),
                    Some(&admitted.sha256),
                    &control
                )
                .unwrap(),
            admitted
        );
        assert_eq!(cache.state.lock().unwrap().full_hashes, 1);
        drop(cache);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn job_file_proof_cancel_drops_cached_guards_without_authorizing_fresh_io() {
        let path = path();
        std::fs::write(&path, b"model fixture only; never loaded").unwrap();
        let owner = b"one-job";
        let cache = JobFileProofs {
            scope: owner.to_vec(),
            state: Mutex::default(),
        };
        let control = ProcessControl::default();
        cache.model_for_scope(owner, &path, None, &control).unwrap();
        control.cancel();
        assert!(matches!(
            cache.model_for_scope(owner, &path, None, &control),
            Err(ProviderError::Cancelled)
        ));
        assert_eq!(cache.state.lock().unwrap().full_hashes, 1);
        std::fs::write(&path, b"guard released after cancel").unwrap();
        std::fs::remove_file(path).unwrap();
    }
}
