//! The engine seam: the only module that selects a browser engine.
//!
//! Everything outside `browser::engine` reaches the engine through
//! `BrowserEngine` and through the session and view types re-exported here.
//! On `main` the only backend is WebKitGTK; the Windows branch adds Servo
//! without changing this contract.
//!
//! The re-exported types come from the backend module, so no file outside
//! `browser::engine` names WebKit (`grep -rn webkit6 src | grep -v
//! '^src/browser/engine/'` is empty). Policy shared by backends lives in
//! [`shared`], and engine-neutral shapes live in [`types`].

mod shared;
mod types;

#[cfg(target_os = "linux")]
mod webkit;

#[cfg(not(target_os = "linux"))]
compile_error!(
    "the `main` branch builds the WebKitGTK backend on Linux only; the Windows + Servo port lives on the `windows` branch"
);

pub use types::{
    AuthPrompt, Credentials, FindOutcome, FindRequest, LoadState, MenuItem, SandboxStatus,
    ViewConfig,
};

#[cfg(target_os = "linux")]
pub use webkit::{
    AuthenticateHandler, BrowserEngine, Download, Session, View, WeakView, web_cache_dir,
};
