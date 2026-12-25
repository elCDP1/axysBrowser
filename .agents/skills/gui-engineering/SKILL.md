---
name: gui-engineering
description: "Use when touching the GTK4 interface, internal axys:// pages, UI text, menus, themes or layout in axysBrowser: preserve the approved visual design, share UI across platforms, and keep locales in sync."
---

# GUI engineering (approved design is frozen)

Read `.agents/context/architecture.md` and `.agents/context/platforms.md` when needed.

## Hard limits
- Do not redesign the interface: colors, spacing, layout, fonts, icons, window order, widgets, CSS classes or visual styling are approved. Change them only when the user explicitly requests it.
- Do not add a new visual theme, icon set, graphics library or visual dependency by initiative.
- Same GTK4 UI on Linux and Windows. Gate unavailable controls per backend instead of showing dead switches/buttons.
- User-visible strings go in `locales/en.yml` and `locales/es.yml` together; no hardcoded visible text.
- Do not change shortcuts, menu structure or default behavior outside the requested task.

## Workflow
1. Locate the exact widget/page code (`src/ui/`, `src/internal/pages/`) and read surrounding patterns before editing.
2. Reuse existing helper components and styles; keep the change minimal and behavior-preserving where possible.
3. Check platform gating and accessibility/state handling (disabled, tooltip, no-op paths).
4. Update both locale files when text is added or changed.
5. Run focused checks (`cargo fmt --all --check`, `cargo test --locked`, relevant GUI/desktop smoke under Xvfb if Linux). If the UI was not actually viewed/run, say so explicitly; do not claim it looks right.

Never alter visuals to "improve" a task; report design issues as observations instead.
