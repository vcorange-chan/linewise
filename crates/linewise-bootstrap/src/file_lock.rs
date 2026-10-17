//! OS-backed exclusion for both the queue owner and decoded-media cache.
//! The open File owns the kernel lock until drop, including process death.
use std::{fs::File, io};

pub(crate) fn try_lock_exclusive(file: &File) -> io::Result<()> {
    // The APK's Rust 1.95 std::File::try_lock returns Unsupported on Android.
    // fs2's Unix backend uses flock(LOCK_EX|LOCK_NB), supported by Bionic.
    // Keep the existing std implementation on every other platform.
    #[cfg(target_os = "android")]
    {
        fs2::FileExt::try_lock_exclusive(file)
    }
    #[cfg(not(target_os = "android"))]
    {
        file.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => io::Error::from(io::ErrorKind::WouldBlock),
            std::fs::TryLockError::Error(error) => error,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_handle_is_excluded_until_the_actual_owner_closes() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/bootstrap-file-lock-tests");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join(format!(
            "{}-{}.lock",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let first = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let second = File::options().read(true).write(true).open(&path).unwrap();
        try_lock_exclusive(&first).unwrap();
        assert_eq!(
            try_lock_exclusive(&second).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        drop(first);
        try_lock_exclusive(&second).unwrap();
    }
}
