//! Structural GGML Whisper inspection without loading a model or starting IO.
use crate::{MediaError, Result};
use serde::Serialize;
use std::{fs::File, io::Read, path::Path};
#[derive(Debug, Clone, Serialize)]
pub struct WhisperModelInfo {
    pub format: &'static str,
    pub byte_len: u64,
    pub quantization: i32,
}
pub fn inspect_header(path: &Path) -> Result<WhisperModelInfo> {
    let mut file = File::open(path)?;
    let byte_len = file.metadata()?.len();
    let mut header = [0u8; 48];
    file.read_exact(&mut header)
        .map_err(|_| MediaError::Invalid("invalid GGML Whisper header"))?;
    let integer = |index: usize| {
        i32::from_le_bytes(
            header[index * 4..index * 4 + 4]
                .try_into()
                .expect("fixed header"),
        )
    };
    if integer(0) != 0x67676d6c
        || byte_len <= 48
        || (1..11).any(|i| integer(i) <= 0)
        || integer(3) != integer(7)
        || integer(11) < 0
    {
        return Err(MediaError::Invalid("invalid GGML Whisper header"));
    }
    Ok(WhisperModelInfo {
        format: "ggml-whisper-v1",
        byte_len,
        quantization: integer(11),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn structural_inspection_rejects_truncated_wrong_magic_and_mismatched_states() {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "linewise-ggml-header-{}-{}.bin",
            std::process::id(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let mut header = vec![0u8; 49];
        let set = |bytes: &mut [u8], i: usize, value: i32| {
            bytes[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes())
        };
        set(&mut header, 0, 0x67676d6c);
        for i in 1..11 {
            set(&mut header, i, 1);
        }
        std::fs::write(&path, &header).unwrap();
        assert_eq!(inspect_header(&path).unwrap().format, "ggml-whisper-v1");
        set(&mut header, 7, 2);
        std::fs::write(&path, &header).unwrap();
        assert!(inspect_header(&path).is_err());
        set(&mut header, 7, 1);
        set(&mut header, 0, 0);
        std::fs::write(&path, &header).unwrap();
        assert!(inspect_header(&path).is_err());
        std::fs::write(&path, &header[..47]).unwrap();
        assert!(inspect_header(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
