#!/usr/bin/env bash
# Linux desktop-integration smoke test in an isolated HOME/XDG environment.
#
# Verifies the per-user archive and installer:
#   * desktop-file-validate accepts the installed desktop entry;
#   * the desktop ID is com.axys.axysbrowser.desktop, icon is axysbrowser and
#     Exec/TryExec point at the installed absolute executable with %U;
#   * HTTP, HTTPS and HTML MIME types are advertised and the browser is visible
#     through gio mime / xdg-mime as a candidate;
#   * installation leaves an existing default browser unchanged;
#   * gio launch of the installed desktop entry delivers a local URL to AXYS;
#   * uninstallation removes the desktop integration and binary but preserves
#     user data.
#
# The real user's XDG directories and default browser are never touched.
# Run under Xvfb when no display is available:
#   xvfb-run -a bash .github/desktop-smoke.sh
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root"

version=$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' Cargo.toml | head -n1)

if ! command -v desktop-file-validate >/dev/null 2>&1; then
  echo "desktop-file-validate is required (desktop-file-utils package)" >&2
  exit 1
fi
for tool in gio python3; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "$tool is required for desktop-smoke.sh" >&2
    exit 1
  fi
done

binary=${AXYSBROWSER_BIN:-}
if [ -z "$binary" ]; then
  for candidate in target/release/axysbrowser target/debug/axysbrowser; do
    if [ -x "$candidate" ]; then
      binary=$candidate
      break
    fi
  done
fi
if [ -z "$binary" ] || [ ! -x "$binary" ]; then
  echo "no Linux executable found; build the browser first or set AXYSBROWSER_BIN" >&2
  exit 1
fi
binary=$(cd "$(dirname "$binary")" && pwd)/$(basename "$binary")

WORK=$(mktemp -d)
SERVER_PID=""
cleanup() {
  if [ -n "$SERVER_PID" ]; then
    kill "$SERVER_PID" 2>/dev/null || true
  fi
  if [ -n "${INSTALLED_BIN:-}" ]; then
    pkill -f -- "$INSTALLED_BIN" 2>/dev/null || true
  fi
  rm -rf "$WORK"
}
trap cleanup EXIT

# HOME contains spaces on purpose: both the installer and the desktop entry
# must handle user-selected paths with spaces.
BASE="$WORK/home with spaces"
export HOME="$BASE"
export XDG_CONFIG_HOME="$WORK/config"
export XDG_DATA_HOME="$WORK/data"
export XDG_CACHE_HOME="$WORK/cache"
export XDG_STATE_HOME="$WORK/state"
mkdir -p "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME/applications" "$XDG_CACHE_HOME"
export WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1
export WEBKIT_DISABLE_DMABUF_RENDERER=1

# Build and unpack the release archive.
OUT="$WORK/dist"
bash .github/package-linux-desktop.sh --binary "$binary" --out "$OUT" >"$WORK/package.log"
ARCHIVE="$OUT/axysbrowser-$version-x86_64-linux.tar.gz"
test -f "$ARCHIVE"
(cd "$OUT" && sha256sum -c "$(basename "$ARCHIVE").sha256")
tar -xzf "$ARCHIVE" -C "$WORK"
BUNDLE="$WORK/axysbrowser-$version-x86_64-linux"

# A pre-existing browser and default selection that installation must not alter.
cat >"$XDG_DATA_HOME/applications/other-browser.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Other Browser
Exec=/bin/true %U
MimeType=x-scheme-handler/http;x-scheme-handler/https;text/html;application/xhtml+xml;
DESKTOP
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$XDG_DATA_HOME/applications" >/dev/null 2>&1 || true
fi
cat >"$XDG_CONFIG_HOME/mimeapps.list" <<'MIMEAPPS'
[Default Applications]
x-scheme-handler/http=other-browser.desktop
x-scheme-handler/https=other-browser.desktop
text/html=other-browser.desktop
MIMEAPPS
gio_default() {
  gio mime "$1" 2>/dev/null | sed -n 's/^Default application for .*: //p' | head -n1
}
test "$(gio_default x-scheme-handler/http)" = "other-browser.desktop"
test "$(gio_default x-scheme-handler/https)" = "other-browser.desktop"
test "$(gio_default text/html)" = "other-browser.desktop"

# Existing AXYS profile data that must survive install and uninstall.
mkdir -p "$XDG_CONFIG_HOME/axysbrowser" "$XDG_DATA_HOME/axysbrowser" "$XDG_CACHE_HOME/axysbrowser-cache"
for marker in \
  "$XDG_CONFIG_HOME/axysbrowser/desktop-smoke-keep" \
  "$XDG_DATA_HOME/axysbrowser/desktop-smoke-keep" \
  "$XDG_CACHE_HOME/axysbrowser-cache/desktop-smoke-keep"; do
  printf 'keep\n' >"$marker"
done

(cd "$BUNDLE" && ./install.sh) >"$WORK/install.log"

INSTALL_ROOT="$HOME/.local/opt/axysbrowser/$version"
INSTALLED_BIN="$INSTALL_ROOT/axysbrowser"
DESKTOP="$XDG_DATA_HOME/applications/com.axys.axysbrowser.desktop"
test -x "$INSTALLED_BIN"
test -f "$INSTALL_ROOT/uninstall.sh"
test -f "$DESKTOP"
test -f "$XDG_DATA_HOME/icons/hicolor/scalable/apps/axysbrowser.svg"
test -f "$XDG_DATA_HOME/icons/hicolor/48x48/apps/axysbrowser.png"

desktop-file-validate "$DESKTOP"
grep -Fx 'Name=axysBrowser' "$DESKTOP" >/dev/null
grep -Fx 'Icon=axysbrowser' "$DESKTOP" >/dev/null
grep -Fx 'Type=Application' "$DESKTOP" >/dev/null
grep -Fx "Exec=\"$INSTALLED_BIN\" %U" "$DESKTOP" >/dev/null
grep -Fx "TryExec=$INSTALLED_BIN" "$DESKTOP" >/dev/null
! grep -q '^DBusActivatable=true' "$DESKTOP"
mime_line=$(grep '^MimeType=' "$DESKTOP")
for mime in x-scheme-handler/http x-scheme-handler/https text/html application/xhtml+xml; do
  case "$mime_line" in
    *"$mime"*) ;;
    *) echo "desktop entry does not advertise $mime" >&2; exit 1 ;;
  esac
done

# The default browser must stay unchanged after a normal install.
test "$(gio_default x-scheme-handler/http)" = "other-browser.desktop"
test "$(gio_default x-scheme-handler/https)" = "other-browser.desktop"
test "$(gio_default text/html)" = "other-browser.desktop"
if [ -f "$XDG_CONFIG_HOME/mimeapps.list" ]; then
  ! grep -q 'com.axys.axysbrowser.desktop' "$XDG_CONFIG_HOME/mimeapps.list"
fi

# AXYS must be visible as a registered browser candidate.
gio_http=$(gio mime x-scheme-handler/http 2>&1 || true)
case "$gio_http" in
  *com.axys.axysbrowser.desktop*) ;;
  *)
    echo "gio mime x-scheme-handler/http does not list axysBrowser:" >&2
    echo "$gio_http" >&2
    exit 1
    ;;
esac
mimeinfo="$XDG_DATA_HOME/applications/mimeinfo.cache"
if [ -f "$mimeinfo" ]; then
  grep -F 'x-scheme-handler/http=' "$mimeinfo" | grep -F 'com.axys.axysbrowser.desktop' >/dev/null
fi

# Launch the installed desktop entry itself: gio launch must execute AXYS
# from the installed absolute Exec path.
gio launch "$DESKTOP" >"$WORK/launch.log" 2>&1 || {
  echo "gio launch of the installed desktop entry failed" >&2
  cat "$WORK/launch.log" >&2
  exit 1
}
launched=0
for _ in $(seq 1 90); do
  if pgrep -f -- "$INSTALLED_BIN" >/dev/null; then
    launched=1
    break
  fi
  sleep 0.2
done
if [ "$launched" != 1 ]; then
  echo "gio launch did not start the installed AXYS executable" >&2
  cat "$WORK/launch.log" >&2 || true
  exit 1
fi
pkill -f -- "$INSTALLED_BIN" 2>/dev/null || true
sleep 1

# Opening a local URL through the desktop's handler chain (in this isolated
# XDG profile only) must reach the running browser's navigation pipeline.
cat >"$WORK/desktop.html" <<'HTML'
<!doctype html><meta charset="utf-8"><title>axys desktop smoke</title>
<p>axys desktop smoke</p>
<script>fetch("/__desktop_loaded").catch(() => {});</script>
HTML
python3 .github/smoke-server.py "$WORK" "$WORK/port" >"$WORK/server.log" 2>&1 &
SERVER_PID=$!
PORT=""
for _ in $(seq 1 100); do
  if [ -s "$WORK/port" ]; then
    PORT=$(cat "$WORK/port")
    break
  fi
  kill -0 "$SERVER_PID" 2>/dev/null || break
  sleep 0.1
done
if [ -z "$PORT" ]; then
  echo "desktop smoke server failed to start" >&2
  cat "$WORK/server.log" >&2
  exit 1
fi
gio mime x-scheme-handler/http com.axys.axysbrowser.desktop >/dev/null
gio open "http://127.0.0.1:$PORT/desktop.html" >"$WORK/open.log" 2>&1 || {
  echo "gio open of the local URL failed" >&2
  cat "$WORK/open.log" >&2
  exit 1
}
loaded=0
for _ in $(seq 1 180); do
  if grep -q 'GET /__desktop_loaded' "$WORK/server.log" 2>/dev/null; then
    loaded=1
    break
  fi
  sleep 0.5
done
if [ "$loaded" != 1 ]; then
  echo "the installed desktop entry did not load the local URL" >&2
  echo "--- server log ---" >&2
  cat "$WORK/server.log" >&2 || true
  echo "--- launch log ---" >&2
  cat "$WORK/open.log" >&2 || true
  exit 1
fi
pgrep -f -- "$INSTALLED_BIN" >/dev/null
pkill -f -- "$INSTALLED_BIN" 2>/dev/null || true
sleep 1
# Restore the isolated test default before checking uninstall behaviour.
gio mime x-scheme-handler/http other-browser.desktop >/dev/null

# Uninstall: desktop entry, icon and binary go; user data stays.
"$INSTALL_ROOT/uninstall.sh" >"$WORK/uninstall.log"
test ! -e "$INSTALLED_BIN"
test ! -e "$INSTALL_ROOT"
test ! -e "$DESKTOP"
test ! -e "$XDG_DATA_HOME/icons/hicolor/scalable/apps/axysbrowser.svg"
test ! -e "$XDG_DATA_HOME/icons/hicolor/48x48/apps/axysbrowser.png"
for marker in \
  "$XDG_CONFIG_HOME/axysbrowser/desktop-smoke-keep" \
  "$XDG_DATA_HOME/axysbrowser/desktop-smoke-keep" \
  "$XDG_CACHE_HOME/axysbrowser-cache/desktop-smoke-keep"; do
  test -f "$marker"
done
test "$(gio_default x-scheme-handler/http)" = "other-browser.desktop"
test "$(gio_default x-scheme-handler/https)" = "other-browser.desktop"
test "$(gio_default text/html)" = "other-browser.desktop"
if [ -f "$mimeinfo" ]; then
  ! grep -F 'x-scheme-handler/http=' "$mimeinfo" | grep -F 'com.axys.axysbrowser.desktop' >/dev/null
fi

echo "DESKTOP SMOKE OK"
