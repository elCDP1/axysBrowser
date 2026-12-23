# Branch model and file ownership

`main` is the reference branch and the single source of truth for shared code.
It builds axysBrowser on Linux with GTK4 and WebKitGTK 6. `windows` is `main`
plus the Windows + Servo port; it builds the same interface and the same
browser logic on Windows. Shared work lands on `main` first and reaches
`windows` through a normal merge. Never synchronize the branches with
`cherry-pick`.

## File classification

The classification below covers the whole repository. A directory rule applies
to every file under it unless a narrower rule says otherwise.

| Class | Paths |
| --- | --- |
| Common | `src/ui/**`, `src/internal/**`, `src/browser/address.rs`, `src/browser/bookmarks.rs`, `src/browser/downloads.rs`, `src/browser/history.rs`, `src/browser/permissions.rs`, `src/browser/tabs.rs`, `src/browser/util.rs`, `src/browser/engine/mod.rs`, `src/browser/engine/shared.rs`, `src/browser/engine/types.rs`, `src/browser/engine/webkit.rs`, `src/browser/engine/webkit/**`, `src/platform/mod.rs`, `src/app.rs`, `src/app_state.rs`, `src/i18n.rs`, `src/paths.rs`, `src/theme.rs`, `src/main.rs`, `src/browser/mod.rs`, `Cargo.toml` (shared base), `Cargo.lock` (shared base), `build.rs`, `config/**`, `locales/**`, `assets/**`, `.github/dependabot.yml`, `.github/install-deps.sh`, `.github/enable-sandbox.sh`, common smoke scripts, `.github/workflows/ci.yml` (shared Linux jobs) |
| Linux-only | `src/app/linux.rs`, `src/platform/linux.rs`, `src/browser/engine/webkit.rs` and `src/browser/engine/webkit/**` at build time (the only code allowed to import `webkit6`), Linux Xvfb smoke helpers and Linux packaging/installing scripts |
| Windows-only | `src/app/windows.rs`, `src/platform/windows.rs`, `src/browser/engine/servo.rs`, `src/browser/engine/servo/**`, `.cargo/audit.toml`, `.github/*-windows.sh`, `.github/*-windows.py`, `.github/package-windows.sh`, `.github/workflows/windows-servo.yml`, Windows MSVC job in `.github/workflows/ci.yml`, Windows target tables in `Cargo.toml` / `Cargo.lock` |
| Platform-specific documentation | `README.md` (Linux reference on `main`, cross-platform on `windows`), `docs/porting/**`, `docs/porting/windows-servo.md`, platform notes in `SECURITY.md` when they differ |
| Platform-specific configuration | `[target.'cfg(target_os = "linux")'.dependencies]` on `main`, `[target.'cfg(windows)'.dependencies]` on `windows`, `.cargo/audit.toml` on `windows`, platform entries in `.github/workflows/*.yml`, `.gitattributes` merge rules |
| Temporary / experimental | `poc/**` (Servo embedding proof of concept; Windows branch only), `target/**` and other local build artifacts (never committed) |

`src/browser/engine/mod.rs` is the seam selector: it is the only shared file
that names a backend module (`webkit` on Linux, `servo` on Windows) so the rest
of the tree can use `crate::browser::engine::{View, Session, Download, ...}`.
`shared.rs` and `types.rs` must stay free of engine crates.

## Rules for new files

1. Shared functionality goes on `main`, in a platform-neutral module, and uses
   the `browser::engine` contract.
2. If code needs a platform API, put it behind `#[cfg(target_os = "linux")]`
   or `#[cfg(windows)]` in a shared file, or put the whole file in the
   platform module (`src/app/linux.rs`, `src/app/windows.rs`,
   `src/platform/linux.rs`, `src/platform/windows.rs`). Do not fork a shared
   file just to change one platform branch.
3. Engine-specific code goes under `src/browser/engine/webkit*` or
   `src/browser/engine/servo*`. UI and shared logic never import `webkit6` or
   `servo` directly; run `python3 .github/check-engine-isolation.py` to check.
4. New Windows scripts, workflows and packaging files are named `*-windows*` or
   placed in `docs/porting/`; new Linux-only files stay on `main` and are listed
   in this document when they are added.
5. Update `locales/en.yml` and `locales/es.yml` together on `main`; the merge
   brings both to `windows`.
6. Never commit `target/`, local profiles or temporary probe files.

## Merging `main` into `windows`

`main` is merged into `windows` with a merge commit:

```sh
git switch windows
git pull --ff-only
git merge main
```

Resolve conflicts while keeping the common behavior from `main` and the
Windows-only files from `windows`. Do not copy commits with `cherry-pick` and
do not force-push either base branch. The PR from your working branch targets
`windows`; `windows` never receives direct pushes.

`.github/workflows/sync-windows.yml` runs on every push to `main`. It checks
whether `main` is already an ancestor of `windows`; otherwise it runs
`.github/sync-windows.sh` to create the branch `sync/main-to-windows` from
`windows` with `main` merged in, restores every protected path from
`windows`, and pushes that already-merged branch:

- with no conflicts, it opens a PR from `sync/main-to-windows` to `windows` (or
  updates the existing open PR and its branch);
- with conflicts, it opens one issue titled `Sync conflict: main into windows`
  listing the conflicted files (or updates that open issue instead of creating a
  duplicate), so no conflicting PR is left behind.

GitHub does not run custom merge drivers when it merges a PR. The workflow
therefore builds a real merge commit on `sync/main-to-windows` first, and the
PR can only be merged as a merge commit. Because a PR created with
`GITHUB_TOKEN` does not trigger `pull_request` workflows, the workflow also
dispatches `ci.yml` on `sync/main-to-windows` with `workflow_dispatch` (it needs
`contents: write`, `pull-requests: write`, `issues: write` and `actions: write`,
and the repository must allow GitHub Actions to create pull requests).

The merge script also restores the protected paths explicitly after
`git merge --no-commit`, including paths added by `main` that `windows` does
not have and paths deleted by `windows`. This matters because Git's `ours`
merge rule only keeps the current branch's version when both branches changed
the file since the merge base; if only `main` changed a protected file, a plain
`merge=ours` merge would take `main`'s version. The script is covered by
`.github/test-sync-windows.sh`, which the CI lint job runs.

Once the sync PR is merged, the next push to `main` repeats the cycle.

## Protected platform files and the merge driver

`.gitattributes` marks files that must keep their branch's version when the
other branch is merged:

- `README.md` — `main` keeps the Linux reference README; `windows` keeps the
  cross-platform README.
- `docs/porting/**` — porting notes and Windows design history.
- `src/app/windows.rs`, `src/platform/windows.rs` — Windows startup code.
- `src/browser/engine/servo.rs`, `src/browser/engine/servo/**` — the Windows
  engine backend.
- `.cargo/audit.toml` — Windows-only advisory policy for Servo's dependency
  tree.
- `poc/**` — the Windows Servo embedding proof of concept.
- Windows-specific CI and smoke files (`.github/*-windows.*`,
  `.github/workflows/windows-servo.yml`).

These files are protected because their content is intentionally different per
platform; a merge of the other branch must not replace them with the other
platform's version. They are not an excuse to fork shared code: a change that
belongs to shared behavior must still land on `main` and be edited in the
shared file.

The driver is Git's `ours` merge rule. It is not built in, so each clone that
does local merges must enable it once:

```sh
git config merge.ours.driver true
```

The sync workflow configures the same driver before testing a merge. With the
driver configured, a merge takes the current branch's version of every file
marked `merge=ours`, without a conflict. Without it, Git reports a conflict on
those files; resolve them by keeping the current branch's platform version.

When you add a shared feature on `main`:

1. Implement and test it on `main` against the WebKitGTK backend.
2. If the feature needs Windows code (for example a new backend method), add
   the backend half in `src/browser/engine/servo*` or `src/app/windows.rs` on a
   PR targeting `windows` after the shared PR is merged.
3. Let the sync PR (or a local `git merge main`) bring the shared change into
   `windows`. Never copy the shared commit with `cherry-pick`.

## CI checks

- Linux CI runs `cargo fmt --all --check`, `cargo build --locked`,
  `cargo test --locked` and `cargo clippy --locked --all-targets -- -D warnings`
  on both `main` and `windows`.
- The lint job runs `.github/check-engine-isolation.py`: `webkit6` may only
  appear in `src/browser/engine/webkit*`; `servo` may only appear in
  `src/browser/engine/servo*`, `src/browser/engine/mod.rs` (the selector) and
  `src/app/windows.rs`. Comments are ignored so documentation does not create
  false positives.
- The `ancestry` job runs on the `windows` branch (push or PR targeting it) and
  verifies `git merge-base --is-ancestor origin/main HEAD`. When `main` is not
  an ancestor yet, the job allows a three-day grace period measured from the
  oldest unmerged commit on `origin/main` so the automatic sync PR can be
  opened, reviewed and merged without blocking every push immediately. After
  that margin the job fails and asks for a sync merge.
- Windows CI (on `windows` and PRs targeting it) runs formatting, clippy and the
  MSVC build/tests for the Servo backend.
