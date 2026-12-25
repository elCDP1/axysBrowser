---
name: webkitgtk-linux
description: "Use when changing Linux/WebKitGTK 6 behavior in axysBrowser: GTK4/WebKit view lifecycle, related-view popups, privacy sessions, permissions, downloads, or Linux smokes."
---

# WebKitGTK / Linux

Read `.agents/context/platforms.md` and `.agents/context/architecture.md`.

## Stack and files
- GTK4 `0.11` (`v4_10`), `webkit6 0.6.1` (`v2_52`), Rust 1.92/edition 2024.
- Engine code: `src/browser/engine/webkit.rs`, `webkit/{session,view,download}.rs` — the only WebKitGTK import surface.
- Shared UI/window logic: `src/ui/window.rs`, `src/browser/tabs.rs`, `src/browser/downloads.rs`, `src/browser/permissions.rs`.

## Invariants
- Do not import `webkit6` outside `src/browser/engine/webkit*` (plus selector where allowed).
- Preserve privacy boundaries: ephemeral/private session isolation, ITP/cookie policy, origin-bound permission answers, user-gesture requirements and dialog rate limits.
- Popups (PR #13, present on `origin/main`/`origin/windows`): use related views to preserve `window.opener` and POST, allow `about:blank`, distinguish app-initiated close. The outdated local worktree lacks the remote `window-open-smoke.sh`; do not assume it is missing from the design or revert the fix.
- Suspension cannot leave WebKit processes or views alive; dialog-bearing, loading, audio and active tabs stay protected.
- Do not fake backend capabilities; use `Unsupported` or gate UI.

## Verification (Linux host/Xvfb)
Run focused checks first (`cargo test --locked <name>`, `cargo check --locked --all-targets`, `cargo clippy ... -D warnings`). For affected behavior run relevant smokes:
- `xvfb-run -a bash .github/gui-smoke.sh [strict]`
- `xvfb-run -a bash .github/window-open-smoke.sh [strict]` (only on refs that contain it)
- `xvfb-run -a bash .github/mem-smoke.sh [strict]`, `rest-smoke.sh`, `suspend-smoke.sh`, `mhtml-smoke.sh`, `history-smoke.sh`, `gesture-smoke.sh`, `desktop-smoke.sh`

If not on Linux or dependencies are missing, report the tests not run rather than claiming success.
