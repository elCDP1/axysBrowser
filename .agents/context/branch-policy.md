# Branch policy and local-work protection

## Branch roles
- `main`: Linux reference implementation, GTK4 + WebKitGTK 6. Source of truth for shared code.
- `windows`: `main` plus the Windows/Servo port. Shared changes reach it by merging `main`.
- Never introduce Chromium. Never publish a version that has not passed its tests.

## Non-negotiable protection of this checkout
The local worktree is dirty and behind remote refs. Treat every modified/untracked file as user work.
Forbidden without explicit approval and a written preservation plan:
- `git reset`, `git clean`, `git stash`, `git worktree prune`, changing branches, deleting worktrees.
- `git pull`, `git fetch`, merge, rebase, cherry-pick, push, or running automatic branch synchronization.
- Assuming a local change is disposable because the branch is behind. Never overwrite local work with a checkout of another ref.

Allowed:
- Read-only Git queries: `git status --short`, `git diff`, `git log`, `git show`, `git grep`, `git rev-list`, `git merge-base`, `git worktree list`.
- Running tests/builds that only write to ignored build directories, when appropriate.

## Current snapshot (2026-12-24)
- Local `windows` = `74a66e4` (23 behind `origin/windows` = `8d753cc`).
- Local `main` = `f842797` (8 behind `origin/main` = `84186f2`).
- 33 tracked modified files and 17 untracked paths existed before `.agents/` was added; diff ≈ 1684 insertions / 275 deletions.
- Five prunable worktree entries remain under `target/`: `main-wt` (main), `p0-linux` (`fix/linux-webkit-popup-opener-post-targetblank`), `p0-sync` (`sync/main-to-windows-84186f2`), `task1-main` (`refactor/engine-seam-main`), `task1-windows` (`sync/main-to-windows`). Do not prune/delete them.
- Remote refs include PR #13/#14 changes and files absent locally: `docs/branching.md`, `.github/window-open-smoke.sh`, `.github/window-open-server.py`, `.github/check-engine-isolation.py`, `.github/sync-windows.sh`, `.github/test-sync-windows.sh`, `.github/workflows/sync-windows.yml`. Check disk presence before calling them.
- The modified local `.github/workflows/release.yml` expects `.github/windows-release-sha`, but that file is absent locally and on `origin/windows`; treat it as a pending release-workflow gap, not as a file to fetch or create without approval.

## Sync rule: merge commits only
- When synchronizing `main` into `windows`, use a **merge commit** to preserve common ancestry. Do not squash or cherry-pick shared commits.
- `main` is merged into `windows`; `windows` is never rebased onto `main` or force-pushed.
- Remote policy (`docs/branching.md` on refs that have it): automatic sync creates/updates `sync/main-to-windows`, restores protected paths from `windows`, dispatches CI, and opens a PR that must be merged as a merge commit. Conflicts open an issue. Do not run this automation locally without approval.
- Run only after presenting reason + preservation plan and receiving approval. Before a sync, record local changes and confirm they are preserved in a commit/stash alternative accepted by the user (never use `git stash` unilaterally).

## File ownership / protected paths
From `docs/branching.md` (present on `origin/windows`; not in the outdated local tree):
- Common: `src/ui/**`, `src/internal/**`, shared `src/browser/*` modules, `engine/{mod,shared,types}.rs`, `engine/webkit*` (at shared/ownership level), `src/platform/mod.rs`, `src/app.rs`, `app_state.rs`, `i18n.rs`, `paths.rs`, `theme.rs`, `main.rs`, `browser/mod.rs`, shared Cargo base, `locales/**`, `assets/**`, shared CI/smoke files.
- Linux-only: `src/app/linux.rs`, `src/platform/linux.rs`, Linux Xvfb/packaging/install scripts; only `engine/webkit*` imports `webkit6`.
- Windows-only: `src/app/windows.rs`, `engine/servo.rs`, `engine/servo/**`, `.cargo/audit.toml`, `*-windows` scripts, `package-windows.sh`, `windows-servo.yml`, Windows CI job, Windows target dependency tables. (`docs/branching.md` also lists `src/platform/windows.rs`, but that file does not exist on disk or on `origin/windows`.)
- Temporary/experimental: `poc/**`, `target/**` (never committed).
Protected paths marked `merge=ours` in remote `.gitattributes` keep their current branch version: `README.md`, `docs/porting/**`, `src/app/windows.rs`, `src/browser/engine/servo*`, `.cargo/audit.toml`, `poc/**`, Windows CI/smoke files. (`docs/branching.md` also lists `src/platform/windows.rs`; that path is absent on disk and on `origin/windows`.) Do not treat protection as an excuse to fork shared behavior.

## Shared-code workflow and parity
1. Shared features land on `main` first, with Linux tests.
2. Backend-specific halves (e.g. Servo method) go in a PR targeting `windows` after the shared PR.
3. Sync via merge commit; resolve conflicts by keeping shared behavior from `main` and Windows-only files from `windows`.
4. Never cherry-pick shared commits.
- One CI item in `docs/porting/windows-servo.md` §9 remains open: a sync check that shared modules hash identically on `main` and `windows`. Remote refs contain sync/ancestry jobs and an engine-isolation check; do not assume the hash-parity check exists.
- Verify ancestry read-only: `git merge-base --is-ancestor origin/main origin/windows`; check refs/logs before proposing sync.
