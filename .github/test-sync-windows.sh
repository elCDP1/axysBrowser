#!/usr/bin/env bash
# Regression test for .github/sync-windows.sh. It checks the case where only
# main changed a protected file: without the explicit restore, merge=ours
# would replace the windows version with main's version.
set -euo pipefail

if [ $# -ne 0 ]; then
  echo "usage: $0" >&2
  exit 64
fi

repo_root=$(cd "$(dirname "$0")/.." && pwd)
script="$repo_root/.github/sync-windows.sh"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

git -C "$work" init -q
git -C "$work" config user.name "Axys Sync Test"
git -C "$work" config user.email "sync-test@example.invalid"
git -C "$work" config core.autocrlf false

cd "$work"
mkdir -p .github .cargo docs/porting src/app

cat > .gitattributes <<'EOF'
README.md merge=ours
docs/porting/** merge=ours
src/app/windows.rs merge=ours
.cargo/audit.toml merge=ours
.github/*-windows.* merge=ours
EOF

echo "windows README" > README.md
echo "base audit" > .cargo/audit.toml
echo "base windows script" > .github/old-windows.sh
echo "base note" > docs/porting/windows.md
echo "shared base" > shared.txt
git add -A
git commit -qm "base"
base=$(git rev-parse HEAD)

# windows: leaves README.md at the merge-base version (so only main changes it),
# deletes .cargo/audit.toml, adds a protected file and edits another protected
# file.
git switch -q -c windows
git rm -q .cargo/audit.toml
echo "windows file" > src/app/windows.rs
echo "windows note" > docs/porting/windows.md
git add -A
git commit -qm "windows side"

# main: changes README.md only among the protected files that windows did not
# change, changes shared code, adds protected paths that windows does not have,
# and also modifies the protected file that windows deleted.
git switch -q -c main "$base"
echo "main README" > README.md
echo "shared main" > shared.txt
echo "main-only note" > docs/porting/from-main.md
echo "new windows script on main" > .github/new-windows.sh
echo "main audit" > .cargo/audit.toml
git add -A
git commit -qm "main side"

bash "$script" main windows sync/main-to-windows

git merge-base --is-ancestor main HEAD
git merge-base --is-ancestor windows HEAD
[ "$(git rev-list --parents -n 1 HEAD | wc -w)" -ge 3 ]

[ "$(cat README.md)" = "windows README" ]
[ "$(cat docs/porting/windows.md)" = "windows note" ]
[ "$(cat src/app/windows.rs)" = "windows file" ]
[ ! -e .cargo/audit.toml ]
[ ! -e docs/porting/from-main.md ]
[ ! -e .github/new-windows.sh ]
[ "$(cat shared.txt)" = "shared main" ]

[ -z "$(git status --porcelain)" ]
echo "sync-windows.sh test OK"
