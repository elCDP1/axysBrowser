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
```

The last two stage the release directory and run the packaged executable, so a
missing runtime DLL or a page that never loads fails here rather than in CI.
The three `cargo` commands need no `--target` when the host is MSVC.

CI runs both platforms: formatting, clippy (`-D warnings`), tests and the Linux
smokes, plus MSRV, lint and audit jobs; the `windows` job repeats fmt, clippy
and tests for `x86_64-pc-windows-msvc`, builds the release binary, packages
the zip and runs the packaged-exe load smoke.

## Guidelines

- Keep changes focused; one topic per pull request.
- Add or update tests for behavior you change (see the existing
  `#[cfg(test)]` modules for the style used in this project).
- Match the existing code style and keep comments in English.
- Keep engine-specific code inside `src/browser/engine/`; a capability a
  backend lacks is reported as unsupported, never faked.
- Update `locales/en.yml` and `locales/es.yml` together when adding UI text.
- Never commit secrets, credentials or local build artifacts.

## License

By contributing you agree that your contributions are licensed under the
[AXYS Attribution License 1.0](LICENSE). Derivative works must keep visible
attribution to the original project and author.
