//! Local media IO. Grounded edits and mute interval decisions belong to core.
//! Constructors never start processes, download models, or access the network.
#![forbid(unsafe_code)]

pub mod alignment;
pub mod checksum;
pub mod ctc;
pub mod ctc_evaluation;
#[cfg(feature = "ctc-onnx")]
pub mod ctc_onnx;
pub mod ctc_pcm;
pub mod frame_slice;
pub mod process;
pub mod runtime;
pub mod speech;
pub mod vad_observation;
#[cfg(feature = "ctc-onnx")]
pub mod vad_onnx;
pub mod wav;
pub mod whisper_model;
#[cfg(windows)]
pub mod whisper_session;

use std::fmt;

#[derive(Debug)]
pub enum MediaError {
    Io(std::io::Error),
    Json(serde_json::Error),
    Invalid(&'static str),
    RuntimeFailed(Option<i32>),
    Cancelled,
    Timeout,
}

impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "media IO: {error}"),
            Self::Json(_) => f.write_str("invalid media runtime response"),
            Self::Invalid(reason) => f.write_str(reason),
            Self::RuntimeFailed(code) => write!(f, "local media runtime failed ({code:?})"),
            Self::Cancelled => f.write_str("media operation cancelled"),
            Self::Timeout => f.write_str("media runtime timed out"),
        }
    }
}

impl std::error::Error for MediaError {}
impl From<std::io::Error> for MediaError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}
impl From<serde_json::Error> for MediaError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}
pub type Result<T> = std::result::Result<T, MediaError>;
