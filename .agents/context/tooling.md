# Tooling compatibility (Freebuff, OpenCode, Goose, Ordewell)

Compatibility checked against public documentation on 2026-12-24. Do not assume a tool loads a path; verify with its docs/CLI if behavior changes.

## Discovery matrix
| Tool | `AGENTS.md` at repo root | `.agents/context/*.md` | Project skills discovery |
| --- | --- | --- | --- |
| Freebuff CLI | Read automatically from project root (fallback `CLAUDE.md`); desktop may require project instructions enabled. | Not loaded automatically; read on demand via paths in `AGENTS.md`. | `.agents/skills/<name>/SKILL.md` and `.claude/skills/` (project); global `~/.agents/skills`/`~/.claude/skills` in CLI. Folder name must be lowercase letters/digits/hyphens and equal frontmatter `name`; description max 1024 chars. |
| OpenCode CLI | Read automatically from workspace/ancestor directories (plus global config). | Not loaded automatically; only if referenced/read or configured. | Own `.opencode/skills/` plus compatibility `.agents/skills/` and `.claude/skills/` (project + user). Existing `.opencode/skills/` remains visible alongside shared `.agents/skills/`. |
| Goose | Read automatically at session start and in nested directories (also `.goosehints`; configurable via `CONTEXT_FILE_NAMES`). | Not loaded automatically; read when referenced. | Project `.agents/skills/<name>/SKILL.md` (recommended); also `.goose/skills`, `.claude/skills` and global `~/.agents/skills`. |
| Ordewell | Repository `AGENTS.md`/`CLAUDE.md` reach planner and writable task runners as text. | Not loaded automatically; agents can read files by path if requested. | **Does not auto-read `.agents/skills`.** Its unified skills loader reads workspace `.ordewell/skills/<name>/SKILL.md` and global `~/.ordewell/skills/`; folder name is identity (`name` should match), frontmatter `applies-to: planner|task` optional (default planner). |

## Decisions for this repository
- Root `AGENTS.md` is the shared entry point for all four tools. It maps `.agents/context/` and `.agents/skills/` and instructs agents to load only what a task needs.
- `.agents/context/*.md` is on-demand context, not automatically loaded documentation. Keep `AGENTS.md` short and point to exact paths.
- `.agents/skills/<name>/SKILL.md` uses Agent Skills frontmatter (`name`, `description`) and distinct IDs from legacy `.opencode/skills/` (`ci-fix`, `git-diff-review`, `gtk-webkit`, `rust-debug`, `rust-efficient`). Existing `.opencode/skills/` files are left untouched; OpenCode may show both sets, so IDs must not collide.
- Ordewell currently sees `AGENTS.md` and can be pointed to a concrete `.agents/skills/<name>/SKILL.md` file; no copy to `.ordewell/skills/` is created now (per repository decision). Add `.ordewell/skills/` only if an actual Ordewell need is demonstrated and approved. Do not modify `.ordewell/` session files (`last-session.json`, `opened.json`, `sessions/`) or `.ordewell/.gitignore`; sessions are local state.
- Do not modify `.freebuff/` or `.opencode/` configuration. `.freebuff/` currently stores only `.gitignore` and `project-id`.
- Keep skill descriptions start with a clear trigger ("Use when..."). Freebuff/OpenCode load skill bodies on demand; don't duplicate architecture or policies from context files—link to them.
- If a tool does not discover a skill automatically, its instructions still apply when the agent reads the file path from `AGENTS.md`; for Ordewell, attach/copy only after demonstrated need.

## References
- Freebuff project rules: https://docs.freebuff.page/project-rules ; skills: https://freebuff.com/docs/skills ; source loader: https://github.com/CodebuffAI/freebuff/blob/main/sdk/src/skills/load-skills.ts
- OpenCode skills: https://opencode.ai/docs/skills ; instructions: https://opencode.ai/docs/instructions
- Goose skills: https://github.com/aaif-goose/goose/blob/main/documentation/docs/guides/context-engineering/using-skills.md ; hints: https://github.com/aaif-goose/goose/blob/main/documentation/docs/guides/context-engineering/using-goosehints.md
- Ordewell skills: https://github.com/ordewell/ordewell/blob/main/docs/skills.md ; planners/runners: https://github.com/ordewell/ordewell/blob/main/docs/planners-and-runners.md
