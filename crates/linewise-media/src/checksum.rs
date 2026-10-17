//! SHA-256 of complete artifacts with bounded memory, suitable for multi-hour audio.
use crate::{process::ProcessControl, MediaError, Result};
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, path::Path};

pub fn file_sha256(path: &Path, control: &ProcessControl) -> Result<String> {
    let mut file = File::open(path)?;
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
