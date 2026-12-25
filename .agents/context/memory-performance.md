# Memory and performance

## Policies (two separate mechanisms)
### Time-based tab unloading (`src/browser/tabs.rs`)
- Setting: Off / 5 / 15 / 30 / 60 minutes, default 15 (`app_state.rs`, `internal/pages/settings.rs`).
- `auto_unload_due(...)` suspends an inactive tab when idle time is reached.
- Active tabs, already-suspended tabs, and tabs playing audio are never unloaded.
- Suspension drops the engine view and shows a themed placeholder. Reactivation recreates the view and restores URL, title, zoom, scroll and back/forward history. JS runtime, unsaved forms and arbitrary SPA state are not preserved.

### Global memory governor (`src/browser/governor.rs`)
- Setting: soft browser budget Off / 512 / 1024 / 2048 / 4096 MiB (`global_memory_limit_mb`, default `None`). It is a soft budget, not an OS cap.
- Policy constants: `SAMPLE_INTERVAL` 15 s, `COOLDOWN` 60 s, `RECHECK_DELAY` 2 s, `HYSTERESIS_PERCENT` 10 (recovery at or below 90% of budget), internal step spacing 1 s.
- `MemoryGovernor::evaluate(now, limit_mb, measured_kb, tabs)` is pure logic: no GTK/engine code. One instance belongs to each window.
- While over budget, it suspends eligible tabs in deterministic least-recently-active order (`inactive_secs` descending, tab id ascending tie-break), one at a time, rechecking soon. Active, suspended, viewless, audio-playing, loading/navigating, and dialog-bearing tabs are ineligible via `memory_suspend_eligible`.
- Missing or zero measurement is `InvalidMeasurement` and never unloads anything. `Disabled` (Off) skips scanning. An armed episode ends only at/below the recovery threshold; cooldown + hysteresis prevent suspend/reactivate oscillation.
- Wiring in `src/ui/window.rs`: one window-owned timer runs the time-based unload and the governor tick. The governor calls `memprobe::tree_memory_kb()` (PSS on Linux, private commit on Windows) only when a budget is configured. `run_governor` can be forced for smoke tests; `recheck_soon` schedules a delayed retick.

## Dialog protection
- `src/browser/dialogs.rs` has process-wide `OPEN_DIALOGS`, `DialogGuard` (increments on creation, decrements on drop) and `any_open()`.
- `gui/auth.rs` and the WebKit permission prompt create a `DialogGuard`; `src/ui/window.rs` increments/decrements `Tab::pending_dialog` around tab prompts.
- `memory_suspend_eligible` checks `tab.pending_dialog > 0 || dialogs::any_open()`.
- Any new modal prompt (permission, auth, confirmation) must use the guard/per-tab counter so the governor never suspends behind it.

## Measuring and testing memory
- Linux: PSS across browser + descendants via `/proc/<pid>/smaps_rollup`. `.github/memory-measure.sh` samples idle PSS. `.github/mem-smoke.sh` (normal/strict), `.github/rest-smoke.sh` (idle + 1/5/10/20 tabs of `axys://resources`), `.github/suspend-smoke.sh`.
- Windows: private commit via `PROCESS_MEMORY_COUNTERS_EX` (`src/ui/memprobe.rs`, `windows-sys`). Packaged-exe smokes: `.github/mem-smoke-windows.sh` (load + private-commit retention ratios; must exit within 30 s of `MEM_SMOKE_DONE`), `.github/rest-smoke-windows.sh` (same tab ladder with ceilings measured on the packaged build), `.github/suspend-smoke-windows.sh`, plus gestures.
- Built-in self-tests are driven by `AXYS_MEM_SMOKE`, `AXYS_REST_SMOKE`, `AXYS_SUSPEND_SMOKE` in `src/ui/{memsmoke,restsmoke,suspendsmoke}.rs`.
- Do not compare Linux PSS and Windows private commit as equivalent numbers. Thresholds are gated per platform/build.

## Rules for changes
- Preserve active/audio/loading and dialog protections; do not bypass the governor or fake measurements. Missing/zero measurement must never trigger unloading.
- Keep suspended tabs free of engine views/widgets/process references; avoid `Rc` cycles (use weak handles in closures/timers).
- New tab/layout/engine features must release views when hidden/closed and keep active, audio, loading and dialog-bearing tabs protected; background tabs must remain safely suspendable.
- For changes touching tabs, suspension, restoration, engine processes, settings or UI prompts, run the relevant unit tests and the memory/suspend smokes for the affected platform. If a platform cannot run locally, say so and rely on CI.
- Do not claim speed or memory improvements without before/after measurements.
- One historical Windows Load smoke failure was caused by retention variance (31% vs 25% gate) and passed on retry; treat such failures as possible flakiness until reproduced, never weaken gates.
