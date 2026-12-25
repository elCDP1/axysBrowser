---
name: testing-ci-release
description: "Use when choosing tests for an axysBrowser change, diagnosing CI failures, updating or verifying smokes, or working with packaging/release jobs: run focused checks, fix root causes, and never weaken gates."
---

# Testing, CI and release

Read `.agents/context/testing-ci.md` and `.agents/context/platforms.md` as needed.

## Choose the smallest covering check
- Docs/skills only: structural/frontmatter/link validation; no runtime test required.
- Rust change: fmt + check/clippy + focused tests for affected module; add platform smoke only if UI/engine/process behavior changed.
- Tabs/memory/restore: unit tests in `governor.rs`/`tabs.rs` + relevant memory/suspend smoke.
- Windows packaging/installer: `package-windows.sh`, packaged smokes and `installer-smoke-windows.ps1` on a clean disposable profile.
- Linux UI/desktop: Xvfb GUI/desktop smoke.

## Commands
Use the platform commands in `.agents/context/testing-ci.md`. Reports must state exact commands run, outcomes, and tests not run (e.g. Linux smokes on a Windows host).

## CI and release rules
- Capture the first error from the failing job/log; fix the root cause. Never skip tests, weaken assertions or hide errors to get green.
- Keep CI annotations and existing gate thresholds; note intermittent failures (the Windows Load smoke retention gate once failed on variance and passed on retry) instead of silently lowering bars.
- Remember local tree is behind: remote refs contain `window-open-smoke.sh`, sync/ancestry jobs, `check-engine-isolation.py`; check disk before invoking.
- Release workflow: tag on `main`; validates tag/main version and pinned Windows commit. The local workflow references `.github/windows-release-sha`, but that file is absent locally and on `origin/windows` (pending gap). Builds Linux archive/binary and Windows setup/ZIP with checksums. Do not run release/push actions without explicit request.
- CI gap noticed locally: `gui-smoke-windows.sh` and `history-smoke-windows.sh` exist but are not invoked by local `ci.yml`; do not change workflow files without planned scope.

## Output
List passed, failed, and not-run checks with reasons. Do not say a feature works if only its interface compiled.
