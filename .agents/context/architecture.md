# Architecture

## Module map
| Area | Paths | Notes |
| --- | --- | --- |
| Entry/startup | `src/main.rs`, `src/app.rs`, `src/app/{linux,windows}.rs` | Shared app loop; Windows startup configures GTK runtime paths/renderer. |
| Platform facts | `src/platform/{mod,linux}.rs` | OS-specific facts outside the engine (e.g. WSL detection on Linux). |
| State/settings | `src/app_state.rs`, `src/paths.rs`, `src/i18n.rs`, `src/theme.rs` | Persisted settings, paths, locales, theme. |
| Browser logic | `src/browser/` | `tabs.rs`, `history.rs`, `bookmarks.rs`, `downloads.rs`, `permissions.rs`, `governor.rs`, `dialogs.rs`, `address.rs`, `util.rs`. |
| Engine seam | `src/browser/engine/mod.rs`, `types.rs`, `shared.rs` | Neutral contract and shared policy. Selector chooses backend. |
| Linux backend | `src/browser/engine/webkit.rs`, `webkit/{session,view,download}.rs` | Only code allowed to import `webkit6`. |
| Windows backend | `src/browser/engine/servo.rs`, `servo/{session,view,download}.rs` | Servo 0.7 with `no-wgl` (ANGLE). |
| UI | `src/ui/` | `window.rs` owns window/tabs/stack, timers, menus, gestures wiring; `tabs.rs`, `menu.rs`, `toolbar.rs`, `findbar.rs`, `auth.rs`, `gestures.rs`, `memprobe.rs`, smoke harnesses. |
| Internal pages | `src/internal/router.rs`, `src/internal/pages/*.rs` | Native `axys://` pages: newtab, settings, resources, bookmarks, history, downloads, tools, privacy, about, welcome. |

## Engine seam rules
- UI and shared browser logic use `crate::browser::engine::{View, WeakView, Session, ...}` and never import `webkit6` or `servo` directly.
- Backend selector is `src/browser/engine/mod.rs`. The lint rule allows `webkit6` only under `src/browser/engine/webkit*`, and `servo` only under `src/browser/engine/servo*`, `engine/mod.rs`, and `src/app/windows.rs` (verify exact exceptions in the lint job/script on refs that have `.github/check-engine-isolation.py`).
- `engine/types.rs` holds engine-neutral types (`View`, `ViewConfig`, `AuthPrompt`, `FindOutcome`, `LoadState`, `MenuItem`, `Unsupported`, etc.).
- `engine/shared.rs` holds policy shared by both backends: external-scheme policy, confirmation rule, failure page, `data:`/JS-string encoders. Policy must not drift between platforms.
- Honesty rule: a capability a backend lacks is reported (`Err(Unsupported)`, empty find outcome) or gated in the UI; never show a control that silently does nothing and never fake behavior.
- New engine capability: add the neutral type/method in the seam, implement it in both backends (or gate/report unsupported), update shared policy if relevant, and test both what can run and what cannot.

## Window, tabs and lifecycle
- `src/ui/window.rs` builds the GTK4 window and owns the tab list; each tab has a `gtk::Stack` content area and an optional engine `View`.
- `src/browser/tabs.rs` holds tab metadata/history, zoom/scroll restoration state, `pending_dialog`, suspension (`mark_suspended` drops the view), reactivation, and the two suspension predicates: `auto_unload_due` (time-based) and `memory_suspend_eligible` (memory-governor eligibility).
- One window-owned maintenance timer drives both time-based unloading and the governor tick; the governor only scans memory when a budget is configured.
- `src/browser/governor.rs` is pure policy with no GTK/engine code; it receives a `TabSnapshot` list and returns a `GovernorOutcome`.
- `src/browser/dialogs.rs` counts guarded browser dialogs (`DialogGuard`, `any_open`); `Tab::pending_dialog` tracks per-tab prompts. The governor never suspends tabs with an open dialog.
- Suspended tabs show a themed placeholder; reactivation recreates the engine view and restores URL, title, zoom, history and scroll. JS runtime/forms/SPA state is not preserved.

## Popups and platform-specific behavior
- Popup/opener/POST support is Linux/WebKitGTK work from PR #13 (related views). It is present on `origin/main` and synced to `origin/windows`, but this local checkout is behind and does not contain the remote smoke `window-open-smoke.sh`. When syncing or editing WebKit popups, reconcile with PR #13 instead of reverting it.
- Windows/Servo popups are currently closed because Servo's request carries no URL to open (see `src/browser/engine/servo/view.rs` and `docs/porting/windows-servo.md` §8).
- Engine-specific gaps and transport details are in `.agents/context/platforms.md`; packaging/installer specifics are in `.agents/context/windows-installer.md`.

## UI and design constraint
The Gtk4 UI/visual design is approved. Shared UI files must keep both platforms building. Do not redesign layout, colors, icons, spacing or controls; localized UI text must update `locales/en.yml` and `locales/es.yml` together.

## Data and privacy boundaries
- Persistent settings/data live under platform config/data directories; privacy windows use ephemeral sessions where the backend supports them.
- Keep WebKit privacy separation (ephemeral session, ITP/cookie policy, permissions) intact; do not merge sessions or weaken origin/user-gesture checks while refactoring.
- The Windows backend has one profile and no policy API yet; do not claim privacy features work there when they do not.
