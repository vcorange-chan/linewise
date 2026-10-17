//! Process execution with bounded capture, cancellation, and child reaping.
use crate::{MediaError, Result};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct ProcessControl {
    cancelled: Arc<AtomicBool>,
    pub timeout: Duration,
}

impl Default for ProcessControl {
    fn default() -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            timeout: Duration::from_secs(30 * 60),
        }
    }
}
impl ProcessControl {
    /// Share the app task's cancellation signal without duplicating its state.
    pub fn from_shared_cancel(cancelled: Arc<AtomicBool>) -> Self {
        Self {
            cancelled,
            timeout: Duration::from_secs(30 * 60),
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

/// Stderr is discarded because runtimes may print transcript text there.
/// The caller must persist returned raw bytes before semantic parsing.
pub fn capture(
    command: &mut Command,
    control: &ProcessControl,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    if control.is_cancelled() {
        return Err(MediaError::Cancelled);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdout = child
        .stdout
        .take()
        .ok_or(MediaError::Invalid("runtime stdout unavailable"))?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout
            .take(max_bytes.saturating_add(1) as u64)
            .read_to_end(&mut bytes)
            .map(|_| bytes)
    });
    let start = Instant::now();
    let status = loop {
        if control.is_cancelled() || start.elapsed() >= control.timeout {
            let _ = child.kill();
            // Cancelled is a stop proof consumed by the dispatch audit. A failed
            // wait or output-reader shutdown must remain an IO/unknown outcome.
            if let Err(error) = child.wait() {
                drop(reader);
                return Err(MediaError::Io(error));
            }
            reader
                .join()
                .map_err(|_| MediaError::Invalid("runtime output reader failed"))??;
            return Err(if control.is_cancelled() {
                MediaError::Cancelled
            } else {
                MediaError::Timeout
            });
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(error.into());
            }
        }
    };
    let output = reader
        .join()
        .map_err(|_| MediaError::Invalid("runtime output reader failed"))??;
    if output.len() > max_bytes {
        return Err(MediaError::Invalid("runtime response exceeds limit"));
    }
    if !status.success() {
        return Err(MediaError::RuntimeFailed(status.code()));
    }
    Ok(output)
}
