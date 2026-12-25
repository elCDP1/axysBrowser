---
name: servo-windows
description: "Use when changing Windows/Servo behavior in axysBrowser: Servo backend, Windows startup, software rendering, event pump, unsupported-feature gating, and Windows packaging smokes."
---

# Servo / Windows

Read `.agents/context/platforms.md`, `.agents/context/architecture.md`, and relevant sections of `docs/porting/windows-servo.md`.

## Stack and files
- Windows target `x86_64-pc-windows-msvc`, Rust 1.92; GTK4 `0.11`, `servo 0.7` with `no-wgl` (ANGLE), `rustls 0.23`, `dpi 0.1`, `windows-sys 0.52`.
- Backend: `src/browser/engine/servo.rs`, `servo/{session,view,download}.rs`.
- Windows startup: `src/app/windows.rs` (PATH/`GDK_PIXBUF_MODULEDIR`, `GSK_RENDERER=cairo` unless set, Windows platform helpers).
- No WebKitGTK dependency or `webkit6` code is built on Windows; the GTK4 UI is shared.

## Invariants
- Rendering is the Servo software path: ANGLE/EGL-D3D11/WARP (`no-wgl`), CPU frame copy to `gdk::MemoryTexture`/`gtk::Picture`; `set_hardware_acceleration` is a no-op. One Servo engine per process (thread-local), woken through GLib with a 16 ms pump.
- Known limitations stay honest: no find (`FindOutcome` empty), print/MHTML `Unsupported`, downloads not wired, permissions denied, popups closed, privacy/ITP/cookie policy not isolated, `event.code` `Unidentified`; UI controls for unavailable features are hidden/gated.
- Shutdown ends with `TerminateProcess` in `src/main.rs` (`exit_after_shutdown`) because `ExitProcess` hangs; the blocking DLL is unidentified. Do not remove this without evidence of the cause.
- This local worktree is behind `origin/windows`; PR #13 popup work is Linux/WebKitGTK and does not make Servo popups supported.

## Verification
On a Windows MSVC environment (Git Bash with toolchain/GTK/NASM/LLVM):
- `cargo fmt --all --check`, `cargo check --locked --all-targets --target x86_64-pc-windows-msvc`, focused tests, clippy `-D warnings`.
- After packaging changes: `bash .github/package-windows.sh --gtk /c/gtk`, then run relevant packaged smokes (`mem-smoke-windows.sh`, `rest-smoke-windows.sh`, `suspend-smoke-windows.sh`, `gesture-smoke-windows.sh`, `installer-smoke-windows.ps1` on a clean disposable profile).
If Windows tooling is unavailable, do not claim the target built or passed; report it as not run.
