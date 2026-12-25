# Platforms: Linux/WebKitGTK vs Windows/Servo

## Stack and toolchain
| Item | Linux (`main` reference) | Windows (`windows` port) |
| --- | --- | --- |
| Engine crate | `webkit6 0.6.1` (`v2_52`), `webkit6-sys 0.6.0` | `servo 0.7` (`no-wgl`), `rustls 0.23`, `dpi 0.1`, `windows-sys 0.52` |
| UI | GTK4 `0.11` (`v4_10`) | Same GTK4 `0.11` (`v4_10`) |
| Rust | 1.92+ / edition 2024 | 1.92+ / edition 2024 |
| Build deps | GTK 4.10+, WebKitGTK 6.0 (2.52+), pkg-config | MSVC Build Tools 2022, CMake, NASM, LLVM/libclang, gvsbuild GTK4 (CI uses `C:\gtk`) |
| Target | host Linux | `x86_64-pc-windows-msvc` |
| Packages | raw binary + Linux desktop archive (`tar.gz`) with per-user `install.sh`/`uninstall.sh` | portable ZIP + per-user Inno Setup `setup.exe` |

## Linux/WebKitGTK specifics
- Files: `src/browser/engine/webkit.rs` and `webkit/{session,view,download}.rs`; platform startup in `src/app/linux.rs`, `src/platform/linux.rs`.
- Full feature set: find, print, MHTML export, downloads hook, site permissions, popups with user-gesture/rate limits, privacy window, ITP/cookie policy, settings for WebKit features.
- PR #13 (merged on `origin/main`, synced to `origin/windows`): popups use real related WebKitGTK views to preserve `window.opener` and POST; `about:blank` allowed; app-initiated close is distinguished from web close; smoke `.github/window-open-smoke.sh` + `.github/window-open-server.py` exists on those refs. This local checkout is behind and does not contain the smoke; keep PR #13 behavior when syncing.
- Linux GUI smokes run under Xvfb; CI enables bubblewrap sandbox namespaces and checks normal + `strict` modes.
- Memory is measured as PSS across the browser and descendant processes (`/proc/<pid>/smaps_rollup`, `.github/memory-measure.sh`).
- Linux desktop packaging files in the local dirty tree (`.github/package-linux-desktop.sh`, `linux-install.sh`, `linux-uninstall.sh`, `desktop-smoke.sh`, `assets/com.axys.axysbrowser.desktop.in`) install per-user under `~/.local/opt/axysbrowser/<version>` and register `com.axys.axysbrowser.desktop` as a browser candidate without silently changing defaults.

## Windows/Servo specifics
- Files: `src/browser/engine/servo.rs` and `servo/{session,view,download}.rs`; `src/app/windows.rs`. No WebKitGTK dependency is built on Windows.
- Rendering: Servo's `no-wgl` path uses ANGLE (EGL over D3D11, WARP when no GPU); frames are read to a `gdk::MemoryTexture` and shown in a `gtk::Picture` (CPU copy). Hardware acceleration setting only records a value and changes nothing. GTK UI uses `GSK_RENDERER=cairo` set by `app/windows.rs` unless already set.
- Event pump: `EventLoopWaker` wakes GLib; a 16 ms local timeout spins `Servo::spin_event_loop()` and paints dirty views. One Servo engine per process (thread-local slot); rustls provider installed once.
- Input: GDK events to Servo; GDK keyvals do not provide W3C `event.code`, so keyboard events use `Key::Character`/`Key::Named` and `Code::Unidentified`.
- Shutdown: `exit_after_shutdown` in `src/main.rs` ends a Windows build with `TerminateProcess` because `ExitProcess` hangs in DLL detach; the blocking module is unidentified. Packaged Windows memory smoke fails if exit takes >30 s after `MEM_SMOKE_DONE`. Do not remove the workaround without identifying the blocking module.
- Servo reports started/complete load states only (two of four `LoadState` values); `redirected`/`committed` exist only where WebKit reports them.
- Windows startup (`app/windows.rs`) configures runtime DLL/`GDK_PIXBUF_MODULEDIR`/`PATH` and renderer for the staged package.

## Capability matrix
| Capability | Linux/WebKitGTK | Windows/Servo (verified gaps) |
| --- | --- | --- |
| Navigation, tabs, zoom, bookmarks, history, `axys://` | Yes | Yes (same shared UI); `event.code` limited |
| Find in page | Yes | Empty `FindOutcome` (no find API) |
| Print / MHTML | Yes | `Err(Unsupported)` |
| Downloads | Yes (engine hook + manager) | Not wired; download hook/save dialog not compiled |
| Site permissions | Prompts + origin-bound store | Denies every request and logs; permission store not compiled |
| Popups | Related views, opener/POST, gesture/rate limits (PR #13 refs) | Closed (`request_create_new` has no URL) |
| Private windows, ITP, cookie policy | Yes | Not isolated/enforced; one profile, no policy API |
| Hardware acceleration | WebKit setting | No-op (software path) |
| Memory metric | PSS | Private commit (`PROCESS_MEMORY_COUNTERS_EX`) |
| Installer | Linux desktop archive `install.sh` | Inno Setup per-user setup EXE (wizard requirement) |

Do not compare Linux PSS and Windows private commit as the same metric.

## Open Windows decisions (do not implement without a decision)
From `docs/porting/windows-servo.md` §12: Print scope (defer or bitmap), DevTools scope (page source + JS console?), tracker-blocking design (Servo lacks ITP), and the shutdown-blocking DLL. Reference docs: `docs/porting/windows-servo.md`, `docs/porting/phase4-engine-api.md`.
