# Contributing

Thanks for your interest in axysBrowser.

## Getting set up

Requirements: Rust **1.92+**, GTK 4.10+ and WebKitGTK 6.0 (2.52+) development
files. See the [README](README.md#build) for the exact packages.

```sh
git clone https://github.com/elCDP1/axysBrowser
cd axysBrowser
cargo run --release
```

## Before submitting a pull request

Run the full check suite and make sure it is green:

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
xvfb-run -a bash .github/gui-smoke.sh
xvfb-run -a bash .github/mem-smoke.sh
```

CI enforces formatting, tests and clippy (`-D warnings`) on every push.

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
- Update `locales/en.yml` and `locales/es.yml` together when adding UI text.
- Never commit secrets, credentials or local build artifacts.

## License

By contributing you agree that your contributions are licensed under the
[AXYS Attribution License 1.0](LICENSE). Derivative works must keep visible
attribution to the original project and author.
