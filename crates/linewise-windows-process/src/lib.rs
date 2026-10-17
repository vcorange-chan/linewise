//! Windows-only, safe outward process ownership. The minimum WinAPI unsafe is
//! isolated here; media/bootstrap retain their `forbid(unsafe_code)` contracts.
//! No model, shell, network or process starts merely by constructing SpawnSpec.
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;
