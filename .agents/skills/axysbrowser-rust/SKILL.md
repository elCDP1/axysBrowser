---
name: axysbrowser-rust
description: "Use when editing or verifying Rust code in axysBrowser: keep the change minimal, respect the shared/platform architecture, update locales and tests, and run focused Cargo checks."
---

# axysBrowser Rust engineering

Read `.agents/context/architecture.md` and `.agents/context/platforms.md` for boundaries. Load `.agents/skills/memory-performance/SKILL.md` or a platform skill when the change touches those areas.

## Constraints
- Rust 1.92, edition 2024; `Cargo.lock` is tracked. Do not add dependencies without demonstrated need and approval.
- Shared behavior belongs in shared modules; engine/platform specifics stay behind the seam. Never add Chromium.
- Comments in English; user-visible text changes `locales/en.yml` and `locales/es.yml` together.
- Follow existing `#[cfg(test)]` style. A function is not complete because an interface or stub exists.
- Do not modify approved visual design, CI workflows or scripts unless a planned task requires it.

## Workflow
1. Locate the exact symbol with search tools; read only the relevant function/module and neighboring tests.
2. Check callers and platform gates (`cfg(unix)`, `target_os = "linux"`, `cfg(windows)`) before editing.
3. Make the smallest correct edit; avoid unrelated refactors or formatting churn.
4. Add or update focused unit tests when behavior changes; do not weaken existing assertions.
5. Verify according to the change:
   - `cargo fmt --all --check`
   - `cargo check --locked --all-targets` (or `--target x86_64-pc-windows-msvc` on Windows)
   - focused `cargo test --locked <name>`; run broader tests only if the affected surface requires it
   - `cargo clippy --locked --all-targets -- -D warnings` when feasible or requested
6. Review `git diff` for scope, engine-boundary leaks, locale omissions, stubs/TODO, and accidental artifacts.

If the local toolchain cannot build the target, report the exact failure and do not claim it passed.
