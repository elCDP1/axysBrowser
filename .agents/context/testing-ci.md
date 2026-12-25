# Testing, smokes, CI and release

## Principle
Run the smallest check that covers the change. For code changes identify affected platform and tests; for docs-only changes, structural validation is enough. Never disable/weaken a check to pass. Report tests not run and why.

## Local commands
Linux (`README.md`, `CONTRIBUTING.md`):
```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
xvfb-run -a bash .github/gui-smoke.sh [strict]
xvfb-run -a bash .github/mem-smoke.sh [strict]
xvfb-run -a bash .github/gesture-smoke.sh
xvfb-run -a bash .github/desktop-smoke.sh   # needs desktop-file-utils
```
Focused variants: `cargo test --locked <name>`, `cargo check --locked --all-targets`; run only relevant smoke when impacted. `window-open-smoke.sh` (PR #13) exists on `origin/main`/`origin/windows`, not in this outdated local tree; run it on refs that include PR #13 when touching WebKit popups.

Windows (Git Bash after `vcvars64.bat`; GTK/CMake/NASM/LLVM on PATH/PKG_CONFIG_PATH):
```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
bash .github/package-windows.sh --gtk /c/gtk
bash .github/mem-smoke-windows.sh
pwsh -NoProfile -File .github/installer-smoke-windows.ps1
```
Use `--target x86_64-pc-windows-msvc` when not on an MSVC host/appropriate target. `package-windows.sh` needs Inno Setup 7.1.1 (or `--iscc FILE`; `--no-installer` for ZIP-only). `installer-smoke-windows.ps1` requires a clean disposable account/runner and `python`; never run it against a real profile with axysBrowser installed.

## Smoke inventory
- Linux: `.github/gui-smoke.sh`, `rest-smoke.sh`, `mem-smoke.sh`, `suspend-smoke.sh`, `mhtml-smoke.sh`, `history-smoke.sh`, `gesture-smoke.sh`, `desktop-smoke.sh`, `memory-measure.sh`, and `window-open-smoke.sh` on PR #13 refs.
- Windows: `.github/gui-smoke-windows.sh/.py`, `history-smoke-windows.sh`, `mem-smoke-windows.sh`, `rest-smoke-windows.sh`, `suspend-smoke-windows.sh`, `gesture-smoke-windows.sh/.py`, `installer-smoke-windows.ps1`.
- Built-in self-tests (`src/ui/{memsmoke,restsmoke,suspendsmoke,historysmoke,mhtmlsmoke}.rs`) are launched by scripts via env modes like `AXYS_MEM_SMOKE`, `AXYS_REST_SMOKE`, `AXYS_SUSPEND_SMOKE`.
- Windows packaged smokes run the staged/packaged exe; memory gates use private commit and thresholds measured on that build. Linux memory gates use PSS; no direct cross-platform comparison.

## CI workflows (local files at audit)
- `.github/workflows/ci.yml` jobs: `linux` (fmt, build, test, clippy), `msrv` (1.92 build/test), `lint` (ShellCheck/actionlint + engine isolation + sync tests on refs that have them), `gui-smoke` (Xvfb: GUI normal/strict, rest, MHTML, history, suspend, gestures, memory normal/strict, desktop-smoke), `release` (non-PR release build), `audit` (cargo audit), `windows` (MSVC: fmt, compile all targets, clippy `-D warnings`, tests, release build, install Inno, package+installer, installer smoke, packaged memory load smoke, rest ladder, suspend/reactivate, gestures). Local CI timeout for Windows is 300 minutes.
- Remote refs with PR #13 also run `window-open-smoke.sh` normal/strict in gui-smoke; remote `origin/windows` includes ancestry/sync checks and `.github/check-engine-isolation.py` (absent in local outdated tree). Check actual files before relying on them.
- `.github/workflows/windows-servo.yml` builds/runs the `poc/windows-servo` self-test.
- `.github/workflows/release.yml`: tag on `main` only; the modified local workflow validates tag/main version and a pinned Windows commit via `.github/windows-release-sha`, but that file is absent locally and on `origin/windows` (pending release gap; check disk). Builds/publishes Linux binary + desktop archive and Windows installer/ZIP with checksums. Local release workflow includes installer steps but log/labels still say Inno 6.7.4 (pending metadata mismatch).
- CI gap observed locally: `gui-smoke-windows.sh` and `history-smoke-windows.sh` exist but are not invoked by the local `ci.yml` (verify whether intended before adding; don't modify workflows without planned scope).

## Failure handling
- Capture command, first error and relevant log; fix root cause; rerun only the failed check. Do not hide failures or weaken gates.
- One historical Windows Load smoke failure was retention ratio variance (31% > 25%) and passed on retry; note such flakiness in reports instead of changing thresholds casually.
- CI annotations for Windows compile/test errors are emitted on purpose; preserve that behavior.
- For this documentation/system task, no code tests are required; validate paths/frontmatter and report that no runtime tests were run.
