# Contributing

Thanks for your interest in axysBrowser.

## Getting set up

Requirements depend on the platform:

- **Linux**: Rust **1.92+**, GTK 4.10+ and WebKitGTK 6.0 (2.52+) development
  files. See [Build](README.md#build) for the exact packages.
- **Windows**: the MSVC toolchain, CMake, NASM, LLVM (`libclang`) and the GTK 4
  runtime from gvsbuild, with the paths and `PKG_CONFIG_PATH` described in
  [Build → Windows](README.md#windows).

```sh
git clone https://github.com/elCDP1/axysBrowser
cd axysBrowser
cargo run --release
```

The same source builds both: WebKitGTK on Linux, Servo on Windows.

## Before submitting a pull request

Run the full check suite for the platform you changed and make sure it is
green.

Linux:

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
xvfb-run -a bash .github/gui-smoke.sh
xvfb-run -a bash .github/mem-smoke.sh
```

Windows, from Git Bash in a shell where `vcvars64.bat` has been called and the
GTK, CMake, NASM and LLVM paths are on `PATH`/`PKG_CONFIG_PATH`
([Build → Windows](README.md#windows)):

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
bash .github/package-windows.sh --gtk /c/gtk
bash .github/mem-smoke-windows.sh
pwsh -NoProfile -File .github/installer-smoke-windows.ps1
```

`package-windows.sh` stages the release directory, builds the portable ZIP and
compiles the setup EXE with Inno Setup 6.7.4 (`--iscc FILE` to choose `ISCC.exe`,
or `--no-installer` when Inno Setup is not installed locally). The installer
smoke and packaged smokes run the packaged executable, so a missing runtime DLL,
a broken Default Programs registration, an install/uninstall leak or a page
that never loads fails here rather than in CI. CI installs the pinned Inno
Setup release with `.github/install-inno.ps1`; the three `cargo` commands need
no `--target` when the host is MSVC.

CI runs both platforms: formatting, clippy (`-D warnings`), tests and the Linux
smokes, plus MSRV, lint and audit jobs; the `windows` job repeats fmt, clippy
and tests for `x86_64-pc-windows-msvc`, builds the release binary, packages
the ZIP and setup EXE, runs the packaged-exe smokes and the installer smoke.

## Branches and pull requests

- `main` is the reference branch and the source of truth for shared code.
  Make every common change on a topic branch based on `main` and open a PR
  targeting `main`.
- `windows` is `main` plus the Windows + Servo port. Make Windows-only changes
  on a topic branch based on `windows` and open a PR targeting `windows`.
- Shared changes reach `windows` through a normal merge (`git merge main`),
  either from the automatic sync PR opened by `sync-windows.yml` or from a
  branch that merges `main`. Never synchronize the branches with
  `cherry-pick`.
- Never push directly to `main` or `windows`; both branches only receive
  reviewed PRs.
- Keep one topic per PR. Do not mix a refactor, a feature and a security fix in
  the same PR.
- Run the mandatory checks for both platforms when your change touches shared
  code: Linux (`cargo fmt --all --check`, `cargo build --locked`,
  `cargo test --locked`, `cargo clippy --locked --all-targets -- -D warnings`)
  and Windows (the same commands on MSVC, or the `windows` CI job).
- See [docs/branching.md](docs/branching.md) for the file classification,
  protected platform files and the merge-driver setup.

## Guidelines

- Keep changes focused; one topic per pull request.
- Add or update tests for behavior you change (see the existing
  `#[cfg(test)]` modules for the style used in this project).
- Match the existing code style and keep comments in English.
- Keep engine-specific code inside `src/browser/engine/`; UI and shared logic
  use `crate::browser::engine` and never import `webkit6` or `servo` directly.
  A capability a backend lacks is reported as unsupported, never faked.
- Update `locales/en.yml` and `locales/es.yml` together when adding UI text.
- Never commit secrets, credentials or local build artifacts.

## License

By contributing you agree that your contributions are licensed under the
[AXYS Attribution License 1.0](LICENSE). Derivative works must keep visible
attribution to the original project and author.
