//! Platform facts that are not engine facts.
//!
//! `browser::engine` answers "which browser engine runs here". This module
//! answers "which operating system is this" for the handful of decisions that
//! are neither: how a path is spelled, and whether we are inside WSLg, whose
//! compositor changes how wheel input and rendering behave.

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
pub(crate) use linux::running_under_wsl;
