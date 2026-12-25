# axysBrowser 1.4.0 feature matrix and roadmap

This roadmap is grounded in the 1.3.1 tree. It does not assume that WebKitGTK
(Linux) and Servo (Windows) expose identical engine APIs: engine-specific
features must sit behind the shared engine layer or be explicitly gated.

## Confirmed in 1.3.1

| Feature | Status | Main modules |
| --- | --- | --- |
| Tab suspension / automatic unloading | Implemented; active and audio tabs protected; restores URL, title, zoom and history | `src/browser/tabs.rs`, `src/browser/engine/`, `src/ui/suspend*`, `src/ui/memsmoke.rs`, `src/ui/suspendsmoke.rs` |
| Global memory governor | Implemented; soft PSS/private-commit budget, LRU eligible background tabs, hysteresis/cooldown, Off disables pressure unloading | `src/browser/governor.rs`, `src/browser/dialogs.rs`, `src/ui/window.rs`, `src/ui/memsmoke.rs` |
| Mouse gestures | Implemented; right-drag Back/Forward/Close tab/Reload, 60 px threshold, settings toggle | `src/ui/gestures.rs`, `src/ui/window.rs`, `src/ui/gesture-smoke` |
| History and navigation | Implemented; coalesced history persistence and back/forward restoration on reactivation | `src/browser/history.rs`, `src/browser/tabs.rs`, `src/ui/historysmoke.rs` |
| Per-site permissions | Implemented for notifications, camera, microphone, location, clipboard-read; origin-bound answers | `src/browser/permissions.rs`, `src/browser/dialogs.rs`, `src/ui/auth.rs`, `src/browser/engine/` |
| Privacy window and tracking prevention | Implemented; ephemeral session, WebKit ITP and cookie policy settings | `src/app_state.rs`, `src/browser/engine/webkit.rs`, `src/internal/pages/settings.rs` |
| Private downloads, popup blocking, dialog rate limits | Implemented | `src/browser/downloads.rs`, `src/browser/engine/`, `src/browser/dialogs.rs` |
| Built-in pages (`axys://`) | Implemented: new tab, history, downloads, bookmarks, settings, resources, tools, about | `src/internal/router.rs`, `src/internal/pages/` |
| Reopen closed tab | Implemented | `src/browser/tabs.rs`, `src/ui/shortcuts.rs` |

## Vivaldi-inspired features

| Feature | Current status / modules | Linux WebKitGTK feasibility | Windows Servo feasibility | Memory impact | Privacy impact | Complexity | Required tests | Priority |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Tab Stacks / Tab Groups | Missing; flat tab list in `src/browser/tabs.rs`, strip in `src/ui/tabs.rs` | High: GTK stack model, shared logic | High: same GTK UI/shared tab model over Servo views | Low metadata; collapsed groups can suspend tabs to reduce RAM | Neutral; group metadata is local profile data | Medium | Tab model grouping/move/close, collapsed group suspend/reactivate, persistence | 1 |
| Workspaces | Missing; single global tab set; settings in `src/app_state.rs` | High | High | Low when inactive workspaces suspend their tabs | Neutral; workspace names stay local | Medium-high | Switch/create/delete workspace, restore tab sets, suspend inactive workspace tabs | 2 |
| Tab Tiling / split view | Missing; one visible view per active tab in `src/ui/window.rs` | High: GTK paned/grid around active views | Medium-high: Servo view lifecycles through `src/browser/engine/servo/` need multi-visible support | Higher per visible pane (multiple live engine views) | Neutral | High | Layout split/resize/merge, focus, close pane, view release on unsplit | 3 |
| Web Panels | Missing; only internal pages via `src/internal/router.rs` | Medium-high: persistent side view | Medium-high: persistent Servo view, API capability must be checked | One extra live view while open; suspendable when hidden | Panel sites need per-site permission isolation | High | Open/close panel, URL navigation, permission boundary, suspend when hidden | 4 |
| Quick Commands | Missing; static shortcuts in `src/ui/shortcuts.rs`, `src/ui/menu.rs` | High: GTK search popover | High: same GTK UI | Low | Neutral | Medium | Fuzzy filter, action execution, keyboard navigation, no action leaks | 5 |
| Command Chains | Missing; needs a reusable action registry beyond menu/shortcut handlers | High | High (shared action layer) | Low | Neutral | High | Sequence ordering, stop conditions, failure reporting | Later |
| Configurable gestures | Basic fixed right-drag actions exist in `src/ui/gestures.rs`; no remapping | High | High (shared UI) | Low | Neutral | Medium | Settings remap/disable, threshold, conflict handling, gesture smoke | Later |
| Notes and Reading List | Missing; local storage patterns exist in `src/browser/bookmarks.rs` / `history.rs` | High | High | Low | Local-only data; no sync unless added later | Medium | Save/edit/delete note, reading-list add/restore, persistence | Later |

## Other browser-inspired features

| Feature | Current status / modules | Linux WebKitGTK feasibility | Windows Servo feasibility | Memory impact | Privacy impact | Complexity | Required tests | Priority |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Brave-style shields / tracker blocking | Partial: WebKit ITP and cookie policy; no content-blocker lists | High with WebKit content-filter APIs | Medium: Servo needs an independent filter engine; cannot assume WebKit APIs | Filter lists add parse/index memory; keep optional/compact | Strong positive; list updates need privacy review | High | Filter matching, per-site disable, list update/cache, no sandbox regression | After core UI features |
| Firefox-style containers / isolated profiles | Partial: ephemeral privacy window; persistent containers missing | Medium-high: separate WebKit data stores | Medium-high: separate Servo sessions/storage | Each live container session adds engine process/data-store overhead | Strong isolation; must prevent cookie/storage leaks | High | Cookie/storage isolation, container assignment, close clears state | Later |
| Sleeping tabs / resource efficiency | Implemented in 1.3.1 (suspension, auto-unload, governor) | High: releases WebKit views | High: releases Servo views; verify lifecycle callbacks on both | Already lowers idle/background RAM | Neutral | Maintained | Existing mem/suspend/rest/smoke suites on both branches | Done; keep regression gates |
| Customizable keyboard shortcuts | Missing; fixed shortcuts in `src/ui/shortcuts.rs` | High | High | Low | Neutral | Medium | Override/conflict/disable shortcuts, persistence, default reset | Medium |
| Better session restoration | Partial: history persistence and reopen-closed-tab; full window/tab session restore missing | High | High (shared tab model) | Low metadata; restoring many tabs must respect suspension | Neutral; session file is local sensitive data (0600) | Medium | Restore windows/tabs/workspace on launch, crash-safe writes, opt-out | Medium-high |
| Reader View | Missing | Medium-high via WebKit/JS extraction | Medium: needs portable extraction script/engine capability | Small per-article; temporary | Avoid sending content off-device; local extraction only | High | Extraction quality, image handling, exit restores page, tests on local fixtures | Later |
| Per-site resource and privacy controls | Partial: per-site permissions + global governor; no per-site memory/CPU limits | Medium: WebKit view-level limits/measurement | Medium: Servo limits need separate implementation | Low metadata; enforcement can reduce impact | Positive when user-visible and explicit | Medium-high | Limit persistence, enforcement, diagnostics, no active-tab unloading | Later |

## Recommended 1.4.0 implementation order

1. **Tab Stacks** (shared tab model, collapsed groups suspend their tabs).
2. **Workspaces** (named saved tab sets; inactive workspaces suspend).
3. **Tab Tiling** (multi-view layout through the shared engine layer).
4. **Web Panels** (persistent side view with permission isolation).
5. **Quick Commands** (command palette over a reusable action registry).

These five reuse the shared GTK UI and shared tab/governor model, and they
extend the existing suspension work instead of fighting it.

## Major API and memory limits

- WebKitGTK exposes WebKitWebView settings, content filters, data stores and
  process APIs that Servo does not expose identically. New engine features
  need explicit WebKit and Servo implementations (or gated capability checks),
  plus separate lifecycle and memory tests on both branches.
- Linux measurements use PSS (shared pages split across processes); Windows
  reports working set and private bytes separately. Cross-platform figures
  must not be compared as if they were the same metric.
- Extra visible views (tiling, panels) cost real memory. Any layout feature
  must release views when hidden/closed and leave active tabs protected from
  the governor.
- Do not use Vivaldi proprietary source; implement documented behaviour in
  independent Rust code.
