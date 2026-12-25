---
name: memory-performance
description: "Use when touching tabs, suspension, restoration, memory measurement, the global governor, browser dialogs, or memory smokes in axysBrowser: preserve protections, avoid cycles, and measure before claiming gains."
---

# Memory and performance

Read `.agents/context/memory-performance.md`.

## Invariants
- Keep the two policies separate: time-based inactive unloading (`auto_unload_due`) and the soft-budget governor (`MemoryGovernor`).
- Never suspend the active tab, a loading/navigating tab, audio-playing tab, viewless/suspended tab, or a tab with an open dialog. Check both `Tab::pending_dialog` and process-wide `dialogs::any_open()`.
- Missing/zero memory measurements are invalid and must never unload anything. Off disables scans.
- Preserve one governor per window and weak handles in timers/closures; avoid `Rc` cycles when dropping engine views.
- Preserve suspension/restore state: URL, title, zoom, scroll and back/forward history; do not claim JS runtime, forms or SPA state is restored.
- Every new modal browser dialog (permission, auth, confirmation) must use `DialogGuard` and/or the per-tab pending counter.
- Do not compare Linux PSS with Windows private commit as equal metrics. Do not claim speed/memory improvements without before/after measurements.

## Workflow
1. Identify whether the change affects time unloading, governor policy/wiring, dialog guards, measurement, or restoration.
2. Read the relevant functions in `src/browser/{governor,dialogs,tabs}.rs`, `src/ui/window.rs`, `src/ui/memprobe.rs`, and settings only.
3. Keep policy pure in `governor.rs`; test decisions with deterministic `Instant` inputs.
4. Run focused unit tests and the affected platform smokes (`mem-smoke`, `rest-smoke`, `suspend-smoke`, Windows packaged equivalents) when tabs/restore/engine processes are affected. If a platform cannot run locally, say so.
5. Report measured data and smoke results; never hide threshold failures by weakening gates.
