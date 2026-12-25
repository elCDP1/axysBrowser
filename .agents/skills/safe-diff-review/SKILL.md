---
name: safe-diff-review
description: "Use when reviewing an axysBrowser diff or working tree before commit/merge: find regressions, scope creep, visual/design changes, unsafe edits, missing tests and local-work hazards without altering the checkout."
---

# Safe diff review

Read `.agents/context/branch-policy.md` and the relevant architecture/platform context.

## Scope and preservation
- Review working tree, staged diff, or branch diff with read-only commands:
  `git status --short`, `git diff --stat`, `git diff --check`, `git diff -- <paths>`; use `git diff origin/main...HEAD` only when reviewing commits.
- Never `reset`, `clean`, `stash`, checkout, or stage/revert user changes. Distinguish pre-existing local work from the reviewed change; do not call user work garbage.
- Do not edit while reviewing unless the user asks for fixes. Report findings by severity and file/line.

## Checklist
- Scope: only authorized files/features; no unplanned capabilities or dependencies.
- Visual design: no color/layout/icon/spacing/style changes, no new visual assets/themes.
- Architecture: engine crate names stay in backend modules; shared behavior platform-neutral; unsupported capabilities honestly `Unsupported`/gated, not stubs or fake UI.
- Platform/build: Windows-only and Linux-only changes gated; no accidental WebKitGTK on Windows or Servo on Linux; GTK shared code still compiles both ways.
- UI text: `locales/en.yml` and `locales/es.yml` updated together.
- Memory: active/audio/loading/dialog tabs protected; suspension drops views; no `Rc` cycles; thresholds/gates untouched.
- Tests/CI: relevant unit/smoke tests added or updated; assertions not weakened; CI/workflow changes justified.
- Safety: no secrets, credentials, absolute local paths, profile data, `target/`, `.freebuff/`, `.opencode/`, `.ordewell/` session changes.
- Docs/skills: frontmatter names match folders, IDs distinct from `.opencode/skills/`, links resolve, AGENTS remains concise.
- Incomplete work: TODO/FIXME/stubs/interfaces without implementation, missing callers, stale version/metadata labels (e.g. Inno 6.7.4 vs 7.1.1), missing referenced docs.

## Output
List verified findings first; separate unverified observations. State checks run and their results. Do not claim visual verification unless screenshots/runtime were actually inspected.
