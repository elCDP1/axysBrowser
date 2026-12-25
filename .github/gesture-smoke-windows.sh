#!/usr/bin/env bash
# Mouse-gesture smoke for the PACKAGED Windows build (Servo backend).
#
# Drives the real exe with native mouse input (SetCursorPos + mouse_event, the
# same path a real mouse takes) on an isolated Windows desktop when one can be
# created, so the user's pointer is never moved. Checks facts observable from
# outside the browser, against deterministic local pages:
#
#   * a short right-click opens Servo's context menu and does not navigate,
#     reload or close the tab/window;
#   * the menu closes again without leaving input grabbed;
#   * right-drag left goes Back, right goes Forward, up reloads, down closes
#     the tab (the page's heartbeat stops);
#   * no gesture leaves a context menu open, and the browser stays alive.
#
# Run after `.github/package-windows.sh`, from Git Bash on Windows.
set -uo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
version=$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' "$root/Cargo.toml" | head -1)

dir=${AXYS_STAGE_DIR:-${CARGO_TARGET_DIR:-$root/target}/package/stage/axysbrowser-$version-x86_64-windows}
exe=$dir/axysbrowser.exe

if [ ! -f "$exe" ]; then
    echo "no packaged axysbrowser.exe at $dir; run package-windows.sh first" >&2
    exit 1
fi

WORK=$(mktemp -d)
LOG=$WORK/browser.log
SERVER_LOG=$WORK/server.log
SERVER_PID=""

cleanup() {
    local winpid

    if [ -n "$SERVER_PID" ]; then
        winpid=$(cat "/proc/$SERVER_PID/winpid" 2>/dev/null) || winpid=""
        if [ -n "$winpid" ]; then
            MSYS2_ARG_CONV_EXCL='*' taskkill /PID "$winpid" /T /F >/dev/null 2>&1
        fi
    fi

    rm -rf "$WORK"
}
trap cleanup EXIT

cat >"$WORK/a.html" <<'HTML'
<!doctype html><meta charset="utf-8"><title>gesture-a</title>
<script>
window.addEventListener('pageshow', (event) => {
  if (event.persisted) fetch('/gesture-back').catch(() => {});
});
if (!sessionStorage.getItem('gesture-started')) {
  sessionStorage.setItem('gesture-started', '1');
  setTimeout(() => { location.href = '/b.html'; }, 1200);
} else {
  fetch('/gesture-back').catch(() => {});
}
</script>
<p style="margin:100px;font-size:40px">gesture page a</p>
HTML

cat >"$WORK/b.html" <<'HTML'
<!doctype html><meta charset="utf-8"><title>gesture-b</title>
<script>
window.addEventListener('pageshow', (event) => {
  if (event.persisted) fetch('/gesture-forward').catch(() => {});
});
if (sessionStorage.getItem('gesture-b-seen')) {
  fetch('/gesture-forward').catch(() => {});
} else {
  sessionStorage.setItem('gesture-b-seen', '1');
}
setInterval(() => { fetch('/alive').catch(() => {}); }, 250);
</script>
<p style="margin:100px;font-size:40px">gesture page b</p>
HTML

python "$root/.github/smoke-server.py" "$WORK" "$WORK/port" >"$SERVER_LOG" 2>&1 &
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
    echo "SMOKE SERVER FAILED TO START"
    cat "$SERVER_LOG"
    exit 1
fi

loaders=$(cygpath -m "$dir/lib/gdk-pixbuf-2.0/2.10.0/loaders")
export PATH="$dir:$PATH"
export GDK_PIXBUF_MODULEDIR="$loaders"
config_home=$(cygpath -m "$WORK/config")
data_home=$(cygpath -m "$WORK/data")
cache_home=$(cygpath -m "$WORK/cache")
export XDG_CONFIG_HOME="$config_home"
export XDG_DATA_HOME="$data_home"
export XDG_CACHE_HOME="$cache_home"

python "$root/.github/gesture-smoke-windows.py" \
    "$exe" "http://127.0.0.1:$PORT/" "$LOG" "$SERVER_LOG"
