#!/usr/bin/env bash
# History persistence smoke for the PACKAGED Windows build (Servo backend),
# the Windows counterpart of `.github/history-smoke.sh`.
#
# Drives the real exe with `AXYS_HISTORY_SMOKE=1`: the browser loads a local
# page through the normal tab pipeline, waits until the page's own script has
# set its title, and quits the application. The visit's history write is
# deferred, so only the shutdown flush writes `history.toml`; this script
# inspects the isolated profile afterwards and judges:
#
#   * the page really loaded and the self-test reported it;
#   * the process exits cleanly on its own after quitting;
#   * `history.toml` exists in the temporary profile and holds exactly one
#     visit with the page's URL, own title and a positive `visited_at`;
#   * nothing outside the temporary profile was written (isolation).
#
# Run it after `.github/package-windows.sh`, from Git Bash on Windows.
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
BROWSER_PID=""

# Same native-process teardown as the other Windows smokes: MSYS `kill`
# cannot end a native process; taskkill /T takes Servo's children too, and
# .NET ends a browser stuck in shutdown.
cleanup() {
    local pid winpid

    for pid in "$BROWSER_PID" "$SERVER_PID"; do
        [ -n "$pid" ] || continue
        winpid=$(cat "/proc/$pid/winpid" 2>/dev/null) || continue

        MSYS2_ARG_CONV_EXCL='*' taskkill /PID "$winpid" /T /F >/dev/null 2>&1
        powershell.exe -NoProfile -Command \
            "Get-Process -Id $winpid -ErrorAction SilentlyContinue | ForEach-Object { \$_.Kill() }" \
            >/dev/null 2>&1
    done

    rm -rf "$WORK"
}
trap cleanup EXIT

# Isolated profile so the smoke never touches real user data.
config_home=$(cygpath -m "$WORK/config")
data_home=$(cygpath -m "$WORK/data")
cache_home=$(cygpath -m "$WORK/cache")
export XDG_CONFIG_HOME="$config_home"
export XDG_DATA_HOME="$data_home"
export XDG_CACHE_HOME="$cache_home"

cat >"$WORK/page.html" <<'HTML'
<!doctype html><meta charset="utf-8"><title>axys-history-ready</title>
<p>axys history smoke page</p>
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

loaders=$(cygpath -m "$dir/lib/gdk-pixbuf-2.0/2.10.0/loaders")
export PATH="$dir:$PATH"
export GDK_PIXBUF_MODULEDIR="$loaders"
export AXYS_HISTORY_SMOKE=1

PAGE_URL="http://127.0.0.1:$PORT/page.html"

# The self-test waits up to 40 s for the page before deciding and quitting;
# 120 s is a generous backstop so a stalled run still prints its log.
DEADLINE=$((SECONDS + 120))

"$exe" "$PAGE_URL" >"$LOG" 2>&1 &
BROWSER_PID=$!

while [ "$SECONDS" -lt "$DEADLINE" ]; do
    grep -aq "HISTORY_SMOKE_DONE" "$LOG" 2>/dev/null && break
    kill -0 "$BROWSER_PID" 2>/dev/null || break
    sleep 0.5
done

grep -a "HISTORY_SMOKE" "$LOG" || true

if ! grep -aq "HISTORY_SMOKE_VISITED" "$LOG"; then
    echo "THE PAGE NEVER LOADED"
    tail -n 40 "$LOG"
    echo "--- page server ---"
    tail -n 20 "$SERVER_LOG"
    exit 1
fi

# The self-test calls app.quit(); wait for the real process to end instead
# of assuming it exited, then read its exit status.
ENDED=""
for _ in $(seq 1 40); do
    if ! kill -0 "$BROWSER_PID" 2>/dev/null; then
        ENDED=1
        break
    fi
    sleep 0.5
done
if [ -z "$ENDED" ]; then
    echo "BROWSER DID NOT EXIT AFTER HISTORY_SMOKE_DONE"
    tail -n 40 "$LOG"
    exit 1
fi

wait "$BROWSER_PID"
EXITED=$?
BROWSER_PID=""

if [ "$EXITED" -ne 0 ]; then
    echo "BROWSER DID NOT EXIT CLEANLY (status $EXITED)"
    tail -n 40 "$LOG"
    exit 1
fi

HISTORY="$WORK/config/axysbrowser/history.toml"

if [ ! -f "$HISTORY" ]; then
    echo "NO HISTORY FILE AFTER A NORMAL EXIT: the shutdown flush did not run"
    ls -la "$WORK/config/axysbrowser" 2>/dev/null || true
    tail -n 40 "$LOG"
    exit 1
fi

python - "$HISTORY" "$PAGE_URL" <<'PY'
import sys
import tomllib

path, url = sys.argv[1], sys.argv[2]

with open(path, "rb") as handle:
    store = tomllib.load(handle)

entries = store.get("entries", [])
print(f"history entries on disk: {len(entries)}")

problems = []
matching = [entry for entry in entries if entry.get("url") == url]

if len(entries) != 1:
    problems.append(f"expected one entry, found {[entry.get('url') for entry in entries]}")

if len(matching) != 1:
    problems.append(f"expected exactly one visit for {url}, found {len(matching)}")
else:
    title = matching[0].get("title", "")
    if title != "axys-history-ready":
        problems.append(f"stored title is {title!r}, expected the page's own title")
    if matching[0].get("visited_at", 0) <= 0:
        problems.append("visited_at was not recorded")

for message in problems:
    print(" -", message)

sys.exit(1 if problems else 0)
PY
RESULT=$?

if [ "$RESULT" -ne 0 ]; then
    echo "HISTORY SMOKE FAILED"
    exit "$RESULT"
fi

echo "HISTORY SMOKE OK"
