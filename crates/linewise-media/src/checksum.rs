//! SHA-256 of complete artifacts with bounded memory, suitable for multi-hour audio.
use crate::{process::ProcessControl, MediaError, Result};
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, path::Path};

pub fn file_sha256(path: &Path, control: &ProcessControl) -> Result<String> {
    let mut file = File::open(path)?;
    file_sha256_reader(&mut file, control)
}
fn file_sha256_reader(file: &mut File, control: &ProcessControl) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 65536];
    loop {
        if control.is_cancelled() {
            return Err(MediaError::Cancelled);
        }
        let length = file.read(&mut buffer)?;
        if length == 0 {
            break;
        }
        hasher.update(&buffer[..length]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Windows-only, task-owned immutable file proof. FILE_SHARE_READ permits
/// readers but refuses concurrent writers, replacement and deletion until drop.
/// The hash is calculated from this held handle, never a later path reopening.
#[cfg(windows)]
pub struct PinnedReadOnlyFile {
    file: File,
    path: std::path::PathBuf,
    sha256: String,
    byte_len: u64,
}
#[cfg(windows)]
impl PinnedReadOnlyFile {
    pub fn open(
        path: &Path,
        expected_sha256: Option<&str>,
        control: &ProcessControl,
    ) -> Result<Self> {
        use std::io::{Seek, SeekFrom};
        use std::os::windows::fs::OpenOptionsExt;
        if control.is_cancelled() {
            return Err(MediaError::Cancelled);
        }
        let canonical = path.canonicalize()?;
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&canonical)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || canonical != path.canonicalize()? {
            return Err(MediaError::Invalid(
                "pinned file identity changed during open",
            ));
        }
        file.seek(SeekFrom::Start(0))?;
        let sha256 = file_sha256_reader(&mut file, control)?;
        if expected_sha256.is_some_and(|expected| expected != sha256) {
            return Err(MediaError::Invalid("pinned file checksum changed"));
        }
        Ok(Self {
            file,
            path: canonical,
            sha256,
            byte_len: metadata.len(),
        })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
    pub fn byte_len(&self) -> u64 {
        self.byte_len
    }
    pub(crate) fn wav_info(&self) -> Result<crate::wav::WavInfo> {
        use std::io::{Seek, SeekFrom};
        let mut handle = self.file.try_clone()?;
        handle.seek(SeekFrom::Start(0))?;
        crate::wav::inspect_file(&mut handle)
    }
    pub(crate) fn reader(&self) -> PinnedReader<'_> {
        PinnedReader {
            proof: self,
            position: 0,
        }
    }
}
#[cfg(windows)]
pub(crate) struct PinnedReader<'a> {
    proof: &'a PinnedReadOnlyFile,
    position: u64,
}
#[cfg(windows)]
impl std::io::Read for PinnedReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        use std::os::windows::fs::FileExt;
        let count = self.proof.file.seek_read(buffer, self.position)?;
        self.position += count as u64;
        Ok(count)
    }
}
#[cfg(windows)]
impl std::io::Seek for PinnedReader<'_> {
    fn seek(&mut self, from: std::io::SeekFrom) -> std::io::Result<u64> {
        let position = match from {
            std::io::SeekFrom::Start(position) => i128::from(position),
            std::io::SeekFrom::Current(offset) => i128::from(self.position) + i128::from(offset),
            std::io::SeekFrom::End(offset) => i128::from(self.proof.byte_len) + i128::from(offset),
        };
        self.position = u64::try_from(position).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "negative pinned reader position",
            )
        })?;
        Ok(self.position)
    }
}

#[cfg(all(test, windows))]
mod pinned_tests {
    use super::*;
    #[test]
    fn pinned_proof_hashes_held_file_and_denies_write_replace_delete_until_drop() {
        let path = std::env::temp_dir().join(format!(
            "linewise-pinned-{}-{:?}.bin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&path, b"original immutable evidence").unwrap();
        let control = ProcessControl::default();
        let hash = file_sha256(&path, &control).unwrap();
        assert!(PinnedReadOnlyFile::open(&path, Some(&"0".repeat(64)), &control).is_err());
        let proof = PinnedReadOnlyFile::open(&path, Some(&hash), &control).unwrap();
        assert_eq!(proof.sha256(), hash);
        assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
        assert!(std::fs::remove_file(&path).is_err());
        let renamed = path.with_extension("replaced");
        assert!(std::fs::rename(&path, &renamed).is_err());
        let mut reader = proof.reader();
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"original immutable evidence");
        drop(reader);
        drop(proof);
        std::fs::write(&path, b"replacement after real exit").unwrap();
        std::fs::remove_file(path).unwrap();
    }
}
