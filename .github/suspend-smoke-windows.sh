#!/usr/bin/env bash
# Runs the PACKAGED Windows build's `AXYS_SUSPEND_SMOKE` self-test, the Windows
# counterpart of `.github/suspend-smoke.sh`: navigates A -> B -> C, suspends the
# tab while another tab is active, reactivates it and checks that the URL, title,
# zoom and history (stack, cursor and actual Back/Forward navigation) survive.
#
# The executable is launched the way run-axysbrowser.bat launches it - its own
# folder on PATH and GDK_PIXBUF_MODULEDIR pointing at the staged loaders - with
# an isolated profile. Run it after `.github/package-windows.sh`, from Git Bash
# on Windows.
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

for page in a b c; do
    cat >"$WORK/$page.html" <<HTML
<!doctype html><meta charset="utf-8"><title>loading</title>
<script>document.title = "axys-suspend-$page";</script>
<p>axys suspend smoke page $page</p>
<div style="height:3000px"></div>
HTML
done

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
config_home=$(cygpath -m "$WORK/config")
data_home=$(cygpath -m "$WORK/data")
cache_home=$(cygpath -m "$WORK/cache")
BASE="http://127.0.0.1:$PORT/"
export PATH="$dir:$PATH"
export GDK_PIXBUF_MODULEDIR="$loaders"
export XDG_CONFIG_HOME="$config_home"
export XDG_DATA_HOME="$data_home"
export XDG_CACHE_HOME="$cache_home"
export AXYS_SUSPEND_SMOKE=1
export AXYS_SUSPEND_SMOKE_BASE="$BASE"

DEADLINE=$((SECONDS + 180))

"$exe" axys://newtab >"$LOG" 2>&1 &
BROWSER_PID=$!

while [ "$SECONDS" -lt "$DEADLINE" ]; do
    grep -aq "SUSPEND_SMOKE_DONE" "$LOG" 2>/dev/null && break
    kill -0 "$BROWSER_PID" 2>/dev/null || break
    sleep 1
done

grep -a "SUSPEND_SMOKE" "$LOG" || true

if ! grep -aq "SUSPEND_SMOKE_DONE" "$LOG"; then
    echo "SUSPEND SMOKE DID NOT FINISH"
    tail -n 60 "$LOG"
    exit 1
fi

ENDED=""
for _ in $(seq 1 30); do
    if ! kill -0 "$BROWSER_PID" 2>/dev/null; then
        ENDED=1
        break
    fi
    sleep 1
done

if [ -z "$ENDED" ]; then
    echo "the browser did not exit after SUSPEND_SMOKE_DONE"
    exit 1
fi

echo "browser exited on its own"

python - "$LOG" "$BASE" <<'PY'
import sys

log_path, base = sys.argv[1], sys.argv[2]
a_url, b_url, c_url = (base + page for page in ("a.html", "b.html", "c.html"))
a_title, b_title, c_title = ("axys-suspend-a", "axys-suspend-b", "axys-suspend-c")

lines = [line.strip() for line in open(log_path, errors="replace")]

problems = [line for line in lines if "SUSPEND_SMOKE_ERROR" in line]
phases = {}

for line in lines:
    if "SUSPEND_SMOKE_PHASE" not in line:
        continue

    fields = {}
    for token in line.split():
        if "=" in token:
            key, value = token.split("=", 1)
            fields[key] = value

    phase = fields.get("phase", "?")
    if phase in phases:
        problems.append(f"duplicate phase {phase}")
    phases[phase] = fields

expected_phases = [
    "initial",
    "reset",
    "zoom_in",
    "zoom_out",
    "reset_default",
    "loaded",
    "suspended",
    "reactivated",
    "back",
    "back2",
    "forward",
    "forward2",
    "suspended2",
    "reactivated2",
    "closed",
]
for phase in expected_phases:
    if phase not in phases:
        problems.append(f"missing phase {phase}")

if problems:
    print("SUSPEND SMOKE FAILED")
    for problem in problems:
        print(" -", problem)
    sys.exit(1)


def require(phase, key, expected, actual):
    if actual != expected:
        problems.append(f"{phase}: {key} is {actual!r}, expected {expected!r}")


def number(phase, key):
    try:
        return int(phase[key])
    except (KeyError, ValueError):
        problems.append(f"missing or invalid {key}")
        return None


def as_float(phase, key):
    try:
        return float(phase.get(key, "0"))
    except ValueError:
        problems.append(f"{phase.get('phase', '?')}: invalid {key}")
        return 0.0


initial = phases["initial"]
initial_zoom = as_float(initial, "zoom")
initial_dpr = as_float(initial, "dpr")
if abs(initial_zoom - 1.0) > 0.01:
    problems.append(f"initial: a fresh tab did not start at 100% zoom ({initial_zoom})")
if initial_dpr <= 0.0:
    problems.append(f"initial: devicePixelRatio was not readable ({initial_dpr})")

reset = phases["reset"]
reset_zoom = as_float(reset, "zoom")
reset_dpr = as_float(reset, "dpr")
if abs(reset_zoom - 1.1) > 0.02:
    problems.append(f"reset: did not restore the configured 110% default zoom ({reset_zoom})")
if initial_dpr > 0.0 and abs(reset_dpr / initial_dpr - 1.1) > 0.06:
    problems.append(
        f"reset: content was not really scaled to 110% (devicePixelRatio {initial_dpr} -> {reset_dpr})"
    )

for phase_name, expected in (("zoom_in", 1.2), ("zoom_out", 1.1), ("reset_default", 1.0)):
    value = as_float(phases[phase_name], "zoom")
    if abs(value - expected) > 0.02:
        problems.append(f"{phase_name}: zoom is {value}, expected {expected}")


loaded = phases["loaded"]
require("loaded", "url", c_url, loaded.get("url"))
require("loaded", "view_url", c_url, loaded.get("view_url"))
require("loaded", "title", c_title, loaded.get("title"))
require("loaded", "want", c_url, loaded.get("want"))
require("loaded", "want_title", c_title, loaded.get("want_title"))
require("loaded", "contains_abc", "1", loaded.get("contains_abc"))
loaded_history = number(loaded, "history")
loaded_index = number(loaded, "index")
require("loaded", "back", "1", loaded.get("back"))
require("loaded", "forward", "0", loaded.get("forward"))
if loaded_history is None or loaded_history < 4:
    problems.append(f"loaded: expected at least 4 history entries, got {loaded_history}")
if loaded_index is None or loaded_history is None or loaded_index != loaded_history - 1:
    problems.append(f"loaded: history cursor {loaded_index} does not point at the last entry")
try:
    zoom = float(loaded.get("zoom", "0"))
except ValueError:
    zoom = 0.0
    problems.append("loaded: invalid zoom")

if abs(zoom - 1.0) < 0.01:
    problems.append(f"loaded: zoom was not changed before suspension ({zoom})")

loaded_dpr = as_float(loaded, "dpr")
if initial_dpr > 0.0:
    if loaded_dpr <= 0.0:
        problems.append("loaded: devicePixelRatio was not readable")
    elif abs(loaded_dpr / initial_dpr - zoom) > 0.06:
        problems.append(
            f"loaded: content was not really scaled to {zoom} (devicePixelRatio {initial_dpr} -> {loaded_dpr})"
        )

try:
    loaded_scroll = float(loaded.get("scroll", "0"))
except ValueError:
    loaded_scroll = 0.0
    problems.append("loaded: invalid scroll")

if not 350.0 <= loaded_scroll <= 450.0:
    problems.append(f"loaded: page C was not scrolled to the known position ({loaded_scroll})")

suspended = phases["suspended"]
require("suspended", "suspended", "1", suspended.get("suspended"))
require("suspended", "view_present", "0", suspended.get("view_present"))
require("suspended", "placeholder", "1", suspended.get("placeholder"))
require("suspended", "url", c_url, suspended.get("url"))
require("suspended", "history", str(loaded_history), suspended.get("history"))
require("suspended", "index", str(loaded_index), suspended.get("index"))
try:
    suspended_zoom = float(suspended.get("zoom", "0"))
    if abs(suspended_zoom - zoom) > 0.05:
        problems.append(f"suspended: zoom changed from {zoom} to {suspended_zoom}")
except ValueError:
    problems.append("suspended: invalid zoom")

try:
    suspended_scroll = float(suspended.get("scroll", "0"))
    if abs(suspended_scroll - loaded_scroll) > 5.0:
        problems.append(
            f"suspended: scroll {suspended_scroll} was not captured from {loaded_scroll}"
        )
except ValueError:
    problems.append("suspended: invalid scroll")

reactivated = phases["reactivated"]
require("reactivated", "suspended", "0", reactivated.get("suspended"))
require("reactivated", "view_present", "1", reactivated.get("view_present"))
require("reactivated", "url", c_url, reactivated.get("url"))
require("reactivated", "view_url", c_url, reactivated.get("view_url"))
require("reactivated", "title", c_title, reactivated.get("title"))
require("reactivated", "want", c_url, reactivated.get("want"))
require("reactivated", "want_title", c_title, reactivated.get("want_title"))
require("reactivated", "history", str(loaded_history), reactivated.get("history"))
require("reactivated", "index", str(loaded_index), reactivated.get("index"))
require("reactivated", "back", "1", reactivated.get("back"))
require("reactivated", "forward", "0", reactivated.get("forward"))
require("reactivated", "contains_abc", "1", reactivated.get("contains_abc"))
try:
    reactivated_zoom = float(reactivated.get("zoom", "0"))
    if abs(reactivated_zoom - zoom) > 0.05:
        problems.append(f"reactivated: zoom {reactivated_zoom} was not restored to {zoom}")
except ValueError:
    problems.append("reactivated: invalid zoom")

try:
    reactivated_scroll = float(reactivated.get("scroll", "0"))
    if abs(reactivated_scroll - loaded_scroll) > 8.0:
        problems.append(
            f"reactivated: scroll {reactivated_scroll} was not restored to {loaded_scroll}"
        )
except ValueError:
    problems.append("reactivated: invalid scroll")

checks = [
    ("back", b_url, b_title, (loaded_index or 0) - 1, "1", "1"),
    ("back2", a_url, a_title, (loaded_index or 0) - 2, "1", "1"),
    ("forward", b_url, b_title, (loaded_index or 0) - 1, "1", "1"),
    ("forward2", c_url, c_title, loaded_index, "1", "0"),
]

for phase_name, url, title, index, back, forward in checks:
    phase = phases.get(phase_name)
    if phase is None:
        continue

    require(phase_name, "url", url, phase.get("url"))
    require(phase_name, "view_url", url, phase.get("view_url"))
    require(phase_name, "title", title, phase.get("title"))
    require(phase_name, "want", url, phase.get("want"))
    require(phase_name, "want_title", title, phase.get("want_title"))
    require(phase_name, "history", str(loaded_history), phase.get("history"))
    require(phase_name, "index", str(index), phase.get("index"))
    require(phase_name, "back", back, phase.get("back"))
    require(phase_name, "forward", forward, phase.get("forward"))

for phase_name in ("suspended2", "reactivated2"):
    phase = phases.get(phase_name)
    if phase is None:
        continue

    if phase_name == "suspended2":
        require(phase_name, "suspended", "1", phase.get("suspended"))
        require(phase_name, "view_present", "0", phase.get("view_present"))
        require(phase_name, "placeholder", "1", phase.get("placeholder"))
    else:
        require(phase_name, "suspended", "0", phase.get("suspended"))
        require(phase_name, "view_present", "1", phase.get("view_present"))
        require(phase_name, "view_url", c_url, phase.get("view_url"))
        require(phase_name, "title", c_title, phase.get("title"))

    require(phase_name, "url", c_url, phase.get("url"))
    require(phase_name, "history", str(loaded_history), phase.get("history"))
    require(phase_name, "index", str(loaded_index), phase.get("index"))
    try:
        second_zoom = float(phase.get("zoom", "0"))
        if abs(second_zoom - zoom) > 0.05:
            problems.append(f"{phase_name}: zoom {second_zoom} is not {zoom}")
    except ValueError:
        problems.append(f"{phase_name}: invalid zoom")
    try:
        second_scroll = float(phase.get("scroll", "0"))
        if abs(second_scroll - loaded_scroll) > 8.0:
            problems.append(
                f"{phase_name}: scroll {second_scroll} is not {loaded_scroll}"
            )
    except ValueError:
        problems.append(f"{phase_name}: invalid scroll")

closed = phases["closed"]
require("closed", "first_gone", "1", closed.get("first_gone"))
require("closed", "tabs", "0", closed.get("tabs"))
require("closed", "views", "0", closed.get("views"))

if problems:
    print("SUSPEND SMOKE FAILED")
    for problem in problems:
        print(" -", problem)
    sys.exit(1)

print("SUSPEND SMOKE OK")
PY
RESULT=$?

trap - EXIT
cleanup
exit "$RESULT"
