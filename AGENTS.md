# AGENTS.md — axysBrowser

Short entry point for coding agents. Load only the context documents and skills a task needs. All paths are relative to the repository root.

## Project philosophy
- axysBrowser is a lightweight, privacy-focused web browser in Rust 1.92 (edition 2024) with a shared GTK4 interface and English/Spanish locales.
- `main` is the Linux reference branch: GTK4 + WebKitGTK 6. `windows` is the Windows port: GTK4 + Servo 0.7, built by merging `main`. Never introduce Chromium.
- Shared browser behavior belongs in shared modules. Platform and engine code stay isolated behind `src/browser/engine/`. A capability a backend lacks is reported as unsupported or gated, never faked.
- Preserve memory optimizations (tab suspension, restoration, global governor) and privacy behavior. The Windows graphical installer (wizard) is a project requirement.
- The visual design is approved and frozen: do not change colors, layout, spacing, icons, typography or visual elements. Do not add unrequested features.
- Code and tests are the source of truth; documentation may lag. Check the actual files and Git state before acting.

## Safety and local work
- This checkout can be dirty and behind remote refs. Local modifications and untracked files are user work and are never disposable.
- Never run `git reset`, `git clean`, `git stash`, `git worktree prune`, a branch switch, or delete worktrees/local files.
- Do not run `git pull`, `fetch`, merge, rebase, cherry-pick, push or branch synchronization without explaining the reason and a preservation plan and receiving approval.
- Read-only Git inspection is allowed and encouraged.
- Do not modify `.freebuff/`, `.opencode/`, `.ordewell/` session state, `.opencode/skills/`, approved visuals, dependencies, or CI workflows/scripts unless a planned portability task explicitly requires it.
- Never commit secrets, local profiles, `target/`, or temporary files.

## Architecture at a glance
- UI and internal pages: `src/ui/`, `src/internal/pages/`, `src/internal/router.rs`.
- Application/browser logic: `src/app_state.rs`, `src/browser/` (tabs, history, bookmarks, downloads, permissions, governor, dialogs, engine seam).
- Engine seam: `src/browser/engine/{mod,types,shared}.rs`. Platform backends live only in `engine/webkit*` (Linux) and `engine/servo*` (Windows). Engine crate names do not leak outside the seam (see the lint rule for the narrow exceptions).
- Platform glue: `src/platform/`, `src/app/linux.rs`, `src/app/windows.rs`.
- Details: `.agents/context/architecture.md` and `.agents/context/platforms.md`.

## Branch parity
- `main` is the source of truth for shared code. Shared changes land on `main` first and reach `windows` through a merge commit; never squash or cherry-pick shared commits, and never force-push base branches.
- Protected platform-specific files keep their branch version during sync. Remote refs contain `docs/branching.md`, `.gitattributes`, sync automation and `.github/check-engine-isolation.py`; an outdated local worktree may not. Verify files on disk before using them.
- Never run automatic synchronization. Read `.agents/context/branch-policy.md` before any branch-related work.

## Context map (load on demand)
| Document | Read when |
| --- | --- |
| `.agents/context/project-overview.md` | Orientation, current snapshot, feature scope and open decisions. |
| `.agents/context/architecture.md` | Changing modules, engine seam, UI/state boundaries. |
| `.agents/context/branch-policy.md` | Git state, sync, protected paths, worktrees, local preservation. |
| `.agents/context/platforms.md` | Linux/WebKitGTK vs Windows/Servo differences and capability gaps. |
| `.agents/context/memory-performance.md` | Tabs, suspension/restore, governor, dialogs, memory smokes. |
| `.agents/context/windows-installer.md` | Packaging, Inno Setup wizard, Default Programs, installer smoke. |
| `.agents/context/testing-ci.md` | Focused tests, smokes, CI jobs, release flow. |
| `.agents/context/tooling.md` | Agent tool discovery (Freebuff, OpenCode, Goose, Ordewell). |

## Skills map (load only relevant skills)
| Skill | Use when |
| --- | --- |
| `.agents/skills/context-efficiency/SKILL.md` | Starting a task or reducing context/token use. |
| `.agents/skills/axysbrowser-rust/SKILL.md` | Editing Rust code or running Rust checks. |
| `.agents/skills/browser-engine-architecture/SKILL.md` | Changing the engine seam or portability behavior. |
| `.agents/skills/webkitgtk-linux/SKILL.md` | Work on WebKitGTK/Linux behavior. |
| `.agents/skills/servo-windows/SKILL.md` | Work on Servo/Windows behavior. |
| `.agents/skills/gui-engineering/SKILL.md` | Any GTK4 UI or locale change. |
| `.agents/skills/memory-performance/SKILL.md` | Tabs, suspension, restoration, governor, memory gates. |
| `.agents/skills/testing-ci-release/SKILL.md` | Choosing tests, fixing CI or release tasks. |
| `.agents/skills/windows-installer/SKILL.md` | Windows packaging, installer or wizard verification. |
| `.agents/skills/branch-parity/SKILL.md` | Branch comparison, sync or merge preparation. |
| `.agents/skills/safe-diff-review/SKILL.md` | Reviewing diffs for regressions and safety. |

## Working rules to save tokens
- Start with `AGENTS.md`, one relevant context document and at most one or two skills. Do not load all `.agents/context` or `.agents/skills` files.
- Search for symbols and paths first; read only the needed file ranges. Do not dump whole trees or large files.
- Reference context paths instead of repeating architecture or rules in skills.
- Make the smallest correct edit. Verify the affected target/test only; report exact commands, results and anything not run or not verifiable.
- Keep `.opencode/skills/` untouched; its IDs are legacy. Shared skill IDs in `.agents/skills/` are intentionally different.
