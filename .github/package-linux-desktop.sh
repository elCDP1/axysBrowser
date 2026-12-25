#!/usr/bin/env bash
# Build the Linux per-user desktop-integration archive.
#
# Usage: .github/package-linux-desktop.sh [--binary FILE] [--out DIR]
#
# The archive contains the executable, desktop entry template, icons, user
# install/uninstall scripts and README. The raw executable is also published
# separately by the release workflow for Linux package maintainers.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
binary=""
out="$root/target/dist"

while [ $# -gt 0 ]; do
  case "$1" in
    --binary) binary=$2; shift 2 ;;
    --out) out=$2; shift 2 ;;
    -h | --help) sed -n '2,9p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

version=$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' "$root/Cargo.toml" | head -n1)
if [ -z "$version" ]; then
  echo "cannot read the version from $root/Cargo.toml" >&2
  exit 1
fi

if [ -z "$binary" ]; then
  for candidate in "$root/target/release/axysbrowser" "$root/target/debug/axysbrowser"; do
    if [ -x "$candidate" ]; then
      binary=$candidate
      break
    fi
  done
fi
if [ -z "$binary" ] || [ ! -f "$binary" ]; then
  echo "no Linux executable found; run cargo build first or pass --binary FILE" >&2
  exit 1
fi
if [ "$(uname -s)" = "Darwin" ]; then
  echo "package-linux-desktop.sh builds the Linux x86_64 bundle and must run on Linux" >&2
  exit 1
fi

stage_name="axysbrowser-$version-x86_64-linux"
stage="$out/$stage_name"
archive="$out/$stage_name.tar.gz"

rm -rf "$stage" "$archive" "$archive.sha256"
mkdir -p "$stage/icons/hicolor" "$out"

install -m 0755 "$binary" "$stage/axysbrowser"
sed "s/@VERSION@/$version/g" "$root/.github/linux-install.sh" >"$stage/install.sh"
sed "s/@VERSION@/$version/g" "$root/.github/linux-uninstall.sh" >"$stage/uninstall.sh"
sed "s/@VERSION@/$version/g" "$root/.github/linux-README.md" >"$stage/README.md"
chmod 0755 "$stage/install.sh" "$stage/uninstall.sh"
cp "$root/assets/com.axys.axysbrowser.desktop.in" "$stage/com.axys.axysbrowser.desktop.in"
cp -R "$root/assets/icons/hicolor/." "$stage/icons/hicolor/"

for required in \
  "$stage/axysbrowser" \
  "$stage/install.sh" \
  "$stage/uninstall.sh" \
  "$stage/README.md" \
  "$stage/com.axys.axysbrowser.desktop.in" \
  "$stage/icons/hicolor/scalable/apps/axysbrowser.svg"; do
  if [ ! -f "$required" ]; then
    echo "Linux archive staging is missing $required" >&2
    exit 1
  fi
done

tar -C "$out" -czf "$archive" "$stage_name"
(cd "$out" && sha256sum "$stage_name.tar.gz" >"$stage_name.tar.gz.sha256")
(cd "$out" && sha256sum -c "$stage_name.tar.gz.sha256")

echo "linux desktop archive: $(cd "$out" && pwd)/$stage_name.tar.gz"
cat "$archive.sha256"
