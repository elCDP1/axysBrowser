//! axysBrowser: a lightweight, privacy-focused web browser for Linux and
//! Windows.
//!
//! Built with Rust + GTK4, on WebKitGTK 6 for Linux and on Servo for Windows.
//! The crate is a single binary; the interesting structure for contributors
//! is:
//!
//! - [`browser`]: engine/session setup, address resolution + search engines,
//!   tabs model, bookmarks, history and downloads managers.
//! - [`ui`]: windows, toolbar, tab bar, bookmark bar, find bar and menus.
//!   Each window owns its tabs; [`ui::window`] wires everything together.
//! - [`internal`]: `axys://` pages (new tab, settings, history, …) and their
//!   router. They are plain GTK widgets, no web content.
//! - [`app_state`]: persisted user settings + shared managers (history,
//!   downloads, bookmarks) and the application CSS provider.
//! - [`paths`]: XDG data locations (`%APPDATA%`/`%LOCALAPPDATA%` on Windows).
//!   [`theme`]: light/dark stylesheets. [`i18n`]: English/Spanish locale
//!   helpers (`locales/`).
//!
//! Privacy model: the normal window uses a persistent `NetworkSession`
//! (SQLite cookie jar, disk cache); every privacy window gets a fresh
//! ephemeral session, and history/downloads/bookmarks writes are gated on
//! `!private_mode` (see [`ui::window`]). That is the Linux/WebKitGTK model: the
//! Servo backend has one profile and no session isolation yet
//! (`docs/porting/windows-servo.md`, §8).

rust_i18n::i18n!("locales", fallback = "en");

mod app;
mod app_state;
mod browser;
mod i18n;
mod internal;
mod paths;
mod platform;
mod theme;
mod ui;

fn main() {
    paths::secure_dirs();

    let code = i32::from(app::run());

    exit_after_shutdown(code);
}

/// Ends the process once the interface has shut down.
///
/// `std::process::exit` ends in `ExitProcess` on Windows, and that call sends
/// every loaded DLL a detach notification before the process goes away. One of
/// the engine's teardown paths blocks in that notification: measured on the
/// packaged build, the window had closed, the shutdown hook had flushed
/// history, `app::run` had returned, and the process was still there with two
/// waiting threads and no CPU, so a browser that had quit looked like it had
/// not. Terminating the process skips those notifications. Nothing of ours is
/// left to write at this point — the application has already shut down, which
/// is what flushed the deferred state.
fn exit_after_shutdown(code: i32) -> ! {
    #[cfg(windows)]
    unsafe {
        // SAFETY: `GetCurrentProcess` is a pseudo-handle that is always valid,
        // and this asks it to end with the code `main` computed. It does not
        // return on success; if it fails, the ordinary exit below still runs.
        windows_sys::Win32::System::Threading::TerminateProcess(
            windows_sys::Win32::System::Threading::GetCurrentProcess(),
            code as u32,
        );
    }

    std::process::exit(code)
}

#[cfg(test)]
mod version_tests {
    /// The About page and the new tab footer read `CARGO_PKG_VERSION`, so the
    /// only version that can go stale by hand is the README status line.
    /// Failing here turns a release-time slip into a test failure.
    #[test]
    fn readme_status_matches_the_crate_version() {
        const README: &str = include_str!("../README.md");

        let expected = format!("Status: `{}`", env!("CARGO_PKG_VERSION"));

        assert!(
            README.contains(&expected),
            "README status must match Cargo.toml ({expected})"
        );
    }
}
