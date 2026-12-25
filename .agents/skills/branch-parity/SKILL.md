---
name: branch-parity
description: "Use when comparing main and windows, preparing or reviewing a sync/merge, or when local branch state diverges from origin: protect dirty work and use merge commits, never destructive Git operations or cherry-picks."
---

# Branch parity and local preservation

Read `.agents/context/branch-policy.md` and inspect only read-only Git state.

## Hard rules
- Never run `git reset`, `git clean`, `git stash`, `git worktree prune`, branch switches, worktree deletion, or remove untracked files.
- Never run pull, fetch, merge, rebase, cherry-pick, push or automatic sync without explaining the reason and a preservation plan and receiving user approval.
- Sync `main` into `windows` with a merge commit that preserves ancestry. No squash, no cherry-pick, no force-push.
- Protected/platform-specific paths (README, docs/porting, Windows startup/engine, `.cargo/audit.toml`, poc, Windows CI/smokes) keep their branch version during sync per remote `.gitattributes`/`docs/branching.md`.
- Outdated local worktrees may lack remote files (`docs/branching.md`, sync workflows, `window-open-smoke.sh`, engine isolation script). Verify files on disk before calling them and do not fetch to "fix" it without approval. The local release workflow references `.github/windows-release-sha`, which is absent locally and on `origin/windows`; do not create/fetch it without approval.

## Safe workflow
1. Read state: `git status --short`, `git rev-parse --abbrev-ref HEAD`, `git log --oneline -n`, `git rev-list --count HEAD..origin/windows`, `git worktree list --porcelain`, `git diff --stat`.
2. Identify local work in the dirty tree and state it explicitly; distinguish pre-existing changes from yours.
3. For sync/merge analysis use read-only `git log`, `git merge-base --is-ancestor`, `git diff` between refs. Do not modify the index or working tree.
4. If a merge is requested, present: reason, target ref, protected paths, local changes preservation method, expected conflicts (especially PR #13 popup changes that may be absent locally), and tests/verification plan before executing.
5. After an approved merge, verify ancestry, protected files, engine boundary, tests and changed-file list. Never run sync automation locally without approval.
