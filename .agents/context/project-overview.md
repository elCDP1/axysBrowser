# Project overview

## What axysBrowser is
- Lightweight, privacy-focused browser written in Rust 1.92 (edition 2024) with a GTK4 interface and English/Spanish UI.
- `main` is the Linux reference: GTK4 + WebKitGTK 6 (2.52+).
- `windows` is the Windows port: the same GTK4 interface with Servo 0.7 instead of WebKitGTK. It is built by merging `main` into `windows` with merge commits.
- Chromium is not part of the project. Do not introduce it.

## Repository snapshot (read-only audit, 2026-12-24)
- Active local branch: `windows` at `74a66e4`, 23 commits behind `origin/windows` (`8d753cc`, PR #14 merge of `origin/main` at `84186f2`, which includes PR #13).
- Local `main`: `f842797`, 8 commits behind `origin/main` (`84186f2`).
- Working tree: 33 tracked files modified and 17 untracked paths before this instruction system was added; diff was about 1684 insertions / 275 deletions.
- Five old worktree entries are prunable under `target/` (`main-wt`, `p0-linux`, `p0-sync`, `task1-main`, `task1-windows`). They are not to be pruned or deleted.
- The root `installer` file is a 5-byte untracked ASCII file; leave it untouched.
- Last known merged PRs: #9 (engine seam/main WebKitGTK), #10 (sync `main` to `windows`), #11 (CI for sync branches), #13 (Linux/WebKitGTK popups with related views, `window.opener` and POST), #14 (sync `main` to `windows`).
- Because the local worktree is behind, remote refs contain files not present on disk locally (`docs/branching.md`, `window-open-smoke.sh`, sync workflow/scripts, engine-isolation script). Verify on disk before referencing or running them.
- The modified local `.github/workflows/release.yml` references `.github/windows-release-sha`; that file is absent locally and on `origin/windows` (pending release gap).

## Local work in progress (uncommitted)
The dirty tree is not stale scratch work; it contains newer work based on an older `windows` commit:
- Global memory governor and dialog guard: `src/browser/governor.rs`, `src/browser/dialogs.rs`, settings/UI and window wiring.
- Windows graphical installer work: `.github/axysbrowser.iss`, `.github/install-inno.ps1`, `.github/installer-smoke-windows.ps1`, `package-windows.sh` installer integration.
- Linux per-user desktop packaging/smoke scripts, `assets/com.axys.axysbrowser.desktop.in`, memory measurement helpers.
- `Cargo.toml` version is `1.3.1` locally; `origin/windows` still has `1.3.0`.
- `docs/roadmap-1.4.0.md` is an untracked planning document, not a committed release plan.

Do not overwrite, discard or "clean" any of these files.

## What works in the local tree
Linux and Windows share the GTK4 UI, tabs, internal `axys://` pages, bookmarks, history, downloads manager (engine wiring differs by platform), zoom, themes, i18n, context menus, mouse gestures, tab suspension/restoration, and the local memory governor.
Linux additionally has WebKitGTK-only behavior: find in page, print, MHTML export, downloads engine hook, site permissions, tracking prevention (ITP), cookie policy, isolated privacy windows, and related-view popups with user-gesture/rate limits.
The memory limit setting (Off / 512 / 1024 / 2048 / 4096 MiB) is a soft budget, not an OS cap.

## Windows capability gaps (verified in docs/code)
Servo does not currently provide these on Windows; they are gated or reported unsupported, not faked:
- Find returns an empty `FindOutcome`; Print and Save Page (MHTML) return `Unsupported`.
- Downloads are not wired to the engine.
- Site permission requests are denied; popups are closed; privacy windows are not isolated; no ITP/cookie policy.
- Hardware acceleration setting is a no-op (software CPU copy path); `event.code` is `Unidentified`.
- Settings hides controls that cannot work on Windows (tracking prevention, cookies, developer tools, hardware acceleration, clipboard reads).

Details: `README.md`, `docs/porting/windows-servo.md` (§8, §11–12), `docs/porting/phase4-engine-api.md`, `.agents/context/platforms.md`.

## Roadmap and open decisions
`docs/roadmap-1.4.0.md` lists proposed Vivaldi-inspired features (Tab Stacks, Workspaces, Tab Tiling, Web Panels, Quick Commands) that are missing; none are approved for implementation by default. Do not start them without an explicit request.
`docs/porting/windows-servo.md` §12 leaves open decisions for Windows: Print strategy, DevTools scope, tracker blocking design, and identifying the DLL that blocks shutdown. Do not invent solutions.

## Primary documentation
- `README.md` — user features, platform differences, build/test instructions (cross-platform state on the Windows branch).
- `CONTRIBUTING.md` — requirements, check commands, contribution rules.
- `docs/porting/windows-servo.md` — design history, Servo port details, memory gates, open questions.
- `docs/porting/phase4-engine-api.md` — engine seam contract and what remains unsupported.
- `docs/branching.md` (exists on `origin/windows`, not in the outdated local tree) — branch ownership and sync automation.
