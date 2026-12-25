---
name: browser-engine-architecture
description: "Use when changing the engine seam, adding a browser capability, or reasoning about Linux/WebKitGTK vs Windows/Servo portability: define neutral contracts and report unsupported capabilities honestly."
---

# Browser engine architecture

Read `.agents/context/architecture.md`, `.agents/context/platforms.md`, and `docs/porting/phase4-engine-api.md` as needed.

## Invariants
- UI and shared browser logic use `crate::browser::engine` types only. Engine crate names (`webkit6`, `servo`) stay in their backend modules and the documented selector/startup exceptions.
- Shared policy (`engine/shared.rs`: external schemes, confirmation, failure page, encoders) must not diverge per platform.
- A missing backend capability is reported (`Err(Unsupported)`, empty `FindOutcome`) or gated in the UI. Never fake it or leave a button that silently does nothing.
- Never introduce Chromium. Never move WebKit-only code into shared modules without a platform-neutral design.
- This local checkout is behind refs that contain PR #13's WebKit related-view popup work; do not revert it during sync or edits.

## Workflow
1. Write the contract in neutral types (`engine/types.rs`) or reuse existing `View`/`Session` methods.
2. For each backend (`engine/webkit*`, `engine/servo*`) implement the method or return the explicit unsupported result; update UI gating if the capability is absent.
3. Put policy shared by both backends in `engine/shared.rs`.
4. Add/update tests at the right level: pure policy tests, seam tests, and platform smokes where available.
5. Verify engine isolation: use `.github/check-engine-isolation.py` if present on disk; otherwise search tests/imports so no engine name leaks outside the seam.
6. Check both branches' implications: shared behavior lands on `main` first; Windows-only backend half targets `windows`.

Report which backend/target was actually compiled or tested and which was not.
