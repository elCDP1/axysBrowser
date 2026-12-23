#!/usr/bin/env bash
# Create a branch based on windows that merges main, then restore every
# protected path from the windows side before committing the merge.
#
# Usage: sync-windows.sh <main-ref> <windows-ref> <branch>
set -euo pipefail

if [ "$#" -ne 3 ]; then
  echo "usage: $0 <main-ref> <windows-ref> <branch>" >&2
  exit 64
fi

main_ref=$1
windows_ref=$2
branch=$3

git switch -C "$branch" "$windows_ref"

is_protected_path() {
  case "$(git check-attr merge -- "$1")" in
    *": merge: ours") return 0 ;;
    *) return 1 ;;
  esac
}

set +e
git -c merge.ours.driver=true merge --no-commit --no-ff "$main_ref" \
  > "${MERGE_LOG:-/dev/null}" 2>&1
merge_status=$?
set -e

if [ "$merge_status" -ne 0 ]; then
  conflicted=$(git diff --name-only --diff-filter=U | sort -u)
  unresolved=""
  while IFS= read -r path; do
    [ -z "$path" ] && continue
    if ! is_protected_path "$path"; then
      unresolved+="$path"$'\n'
    fi
  done <<< "$conflicted"

  if [ -z "$conflicted" ] || [ -n "$unresolved" ]; then
    if [ -n "${CONFLICT_FILE:-}" ]; then
      printf '%s\n' "$conflicted" > "$CONFLICT_FILE"
    fi
    if [ -n "$conflicted" ]; then
      printf 'Merge conflicts:\n%s\n' "$conflicted" >&2
    elif [ -n "${MERGE_LOG:-}" ] && [ -f "$MERGE_LOG" ]; then
      cat "$MERGE_LOG" >&2 || true
    fi
    git merge --abort >/dev/null 2>&1 || true
    exit 2
  fi
fi

# `merge=ours` only protects a file when both branches changed it since the
# merge base, and a modify/delete conflict can still appear even with the
# driver. Restore every protected path explicitly from the windows side,
# including paths that main added and paths that windows deleted.
restore_protected_paths() {
  local source=$1
  local path
  local -a protected=()

  while IFS= read -r -d '' path; do
    if is_protected_path "$path"; then
      protected+=("$path")
    fi
  done < <({ git ls-files -z; git ls-tree -r --name-only -z "$source"; } | sort -zu)

  for path in "${protected[@]}"; do
    if ! git cat-file -e "$source:$path" 2>/dev/null; then
      if git ls-files --error-unmatch -- "$path" >/dev/null 2>&1; then
        git rm -f -- "$path" >/dev/null
      fi
      rm -f -- "$path"
    fi
  done

  for path in "${protected[@]}"; do
    if git cat-file -e "$source:$path" 2>/dev/null; then
      git checkout "$source" -- "$path"
    fi
  done
}

restore_protected_paths "$windows_ref"

git commit --no-edit --allow-empty
