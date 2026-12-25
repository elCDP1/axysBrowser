---
name: context-efficiency
description: "Use when starting an axysBrowser task or when context or token use grows: locate only relevant files, read targeted ranges, load one context document and relevant skills, and keep edits minimal."
---

# Context efficiency

Goal: spend the fewest tokens that still produce a correct, verified change.

## Workflow
1. Read `AGENTS.md` once at session start. When Git state matters, inspect with read-only commands (`git status --short`, `git log`, `git diff --stat`).
2. Pick the single most relevant `.agents/context/` document and at most one or two matching `.agents/skills/` files. Do not load the whole context or skill set.
3. Search before reading: use symbol names, file patterns, or error text (`code_search`, `rg`, `glob`). Avoid dumping full trees or large files.
4. Read targeted line ranges. Stop when the change surface is clear.
5. Reuse findings from earlier tool output instead of re-reading files; summarize facts instead of copying large blocks.
6. Apply the smallest edit in one pass when edits are independent. Reference context paths instead of duplicating rules.
7. Run only the check that covers the change; report exact commands, outcomes and anything not run.

## Avoid
- Reading every `.md` file or every source file "for safety".
- Repeating architecture or safety rules in new documentation; link them instead.
- Editing `.opencode/skills/`, `.freebuff/`, `.ordewell/` state, or unrelated files while "cleaning up".
- Guessing about untested behavior; verify or label it unverified.

## Report
State what changed, what was checked, what failed, and what could not be checked. Keep it short and factual.
