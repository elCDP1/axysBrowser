#!/usr/bin/env bash
# GUI smoke for the PACKAGED Windows build (Servo backend), the Windows
# counterpart of `.github/gui-smoke.sh`.
#
# Drives the real exe with native keyboard input (keybd_event +
# SendInput KEYEVENTF_UNICODE) on the current desktop and checks facts
# observable from outside the browser against local pages served over HTTP:
#
#   * the browser opens a real visible window and loads the start page
#     (its own script reports back to the local server, and the window title
#     names the page);
#   * navigating through the address bar (Ctrl+L, type URL, Enter) replaces
#     the page and the new page really loads;
#   * Ctrl+T opens a new tab, which can be navigated to another page;
#   * Ctrl+Tab switches between the two live tabs (the window title follows
#     the active tab);
#   * Ctrl+W closes the active tab and reveals the other one;
#   * Ctrl+Shift+T reopens the closed tab;
#   * closing the window (WM_CLOSE, same as the close button) ends the
#     process on its own with exit status 0 and no Gtk-CRITICAL in the log.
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
<!doctype html><meta charset="utf-8"><title>gui-a</title>
<script>
window.addEventListener('load', () => { fetch('/loaded-a').catch(() => {}); });
</script>
<p style="margin:100px;font-size:40px">gui page A</p>
HTML

cat >"$WORK/b.html" <<'HTML'
<!doctype html><meta charset="utf-8"><title>gui-b</title>
<script>
window.addEventListener('load', () => { fetch('/loaded-b').catch(() => {}); });
</script>
<p style="margin:100px;font-size:40px">gui page B</p>
HTML

cat >"$WORK/c.html" <<'HTML'
<!doctype html><meta charset="utf-8"><title>gui-c</title>
<script>
window.addEventListener('load', () => { fetch('/loaded-c').catch(() => {}); });
</script>
<p style="margin:100px;font-size:40px">gui page C</p>
HTML

python "$root/.github/smoke-server.py" "$WORK" "$WORK/port" >"$SERVER_LOG" 2>&1 &
SERVER_PID=$!

# The server picks its own port and publishes it: no probe-then-release race.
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

# Isolated profile so the smoke never touches real user data.
loaders=$(cygpath -m "$dir/lib/gdk-pixbuf-2.0/2.10.0/loaders")
export PATH="$dir:$PATH"
export GDK_PIXBUF_MODULEDIR="$loaders"
config_home=$(cygpath -m "$WORK/config")
data_home=$(cygpath -m "$WORK/data")
cache_home=$(cygpath -m "$WORK/cache")
export XDG_CONFIG_HOME="$config_home"
export XDG_DATA_HOME="$data_home"
export XDG_CACHE_HOME="$cache_home"

python "$root/.github/gui-smoke-windows.py" \
    "$exe" "http://127.0.0.1:$PORT/" "$LOG" "$SERVER_LOG"
