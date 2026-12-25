#!/usr/bin/env bash
# Runs the PACKAGED Windows build's `AXYS_MEM_SMOKE` self-test against a local
# page, so a Servo backend that never loads a URL fails CI instead of reaching
# a release zip.
#
# The executable is launched the way run-axysbrowser.bat launches it — its own
# folder on PATH and GDK_PIXBUF_MODULEDIR pointing at the staged loaders — so a
# payload that only works in the loose build tree fails here.
#
# Three things are judged. Load: every page the self-test opens must have REALLY
# loaded (the page sets its title to a marker from script, so a blank view
# cannot pass), in each open/close cycle and in the last-tab and window-close
# phases. Views: every closed tab's `View` must be freed (weak reference dead),
# like the Linux smoke's `views_freed`/`view_freed` checks. Retention: Servo
# renders in this process, so the self-test's figure is private commit
# (`PrivateUsage`) for the whole browser — memory nobody else can reclaim.
# Closing the tabs must give back most of what their pages committed, judged
# as a ratio of the measured growth (never an absolute size), the same way the
# Linux script judges PSS.
#
# The self-test finishes by quitting the application, so the run also has to
# END: the last line is followed by `app::run` returning, and a packaged build
# once hung there, waiting in the DLL teardown that follows `std::process::exit`
# (see `exit_after_shutdown` in src/main.rs). A build that survives its own
# quit fails this step. Run it after `.github/package-windows.sh`, from Git Bash
# on Windows.
set -uo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
version=$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' "$root/Cargo.toml" | head -1)

# Same layout the packager stages, so the two steps need not share a path.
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

# Isolated profile so the smoke never touches real user data.
config_home=$(cygpath -m "$WORK/config")
data_home=$(cygpath -m "$WORK/data")
cache_home=$(cygpath -m "$WORK/cache")
export XDG_CONFIG_HOME="$config_home"
export XDG_DATA_HOME="$data_home"
export XDG_CACHE_HOME="$cache_home"

# Both programs started here are native ones, which the MSYS `kill` builtin
# does not end. `taskkill /T` takes Servo's child processes with the browser,
# but refuses a browser that is already hanging in shutdown
# (docs/porting/windows-servo.md); .NET ends that one too.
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

# Same page as the Linux smoke: it allocates memory and only then marks itself
# loaded, so the title cannot be set by a view that never ran the document.
cat >"$WORK/mem.html" <<'HTML'
<!doctype html><meta charset="utf-8"><title>loading</title>
<script>
  const keep = [];
  for (let i = 0; i < 8; i++) { const b = new Uint8Array(4 * 1024 * 1024); b.fill(i + 1); keep.push(b); }
  window.__keep = keep;
  document.title = "axys-smoke-ready";
</script>
<p>axys memory smoke page</p>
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

# The launcher's environment, point for point; a drive-letter path with
# forward slashes is what the native loader wants and needs no escaping.
loaders=$(cygpath -m "$dir/lib/gdk-pixbuf-2.0/2.10.0/loaders")
export PATH="$dir:$PATH"
export GDK_PIXBUF_MODULEDIR="$loaders"
export AXYS_MEM_SMOKE=1
export AXYS_MEM_SMOKE_URL="http://127.0.0.1:$PORT/mem.html"

# A backstop above the self-test's own worst-case budget (40 s per load wait;
# three cycles plus the last-tab and window-close phases), so a run that loads
# nothing still reports its lines instead of hanging the job.
DEADLINE=$((SECONDS + 600))

"$exe" >"$LOG" 2>&1 &
BROWSER_PID=$!

while [ "$SECONDS" -lt "$DEADLINE" ]; do
    grep -aq "MEM_SMOKE_DONE" "$LOG" 2>/dev/null && break
    kill -0 "$BROWSER_PID" 2>/dev/null || break
    sleep 1
done

grep -a "MEM_SMOKE" "$LOG"

if ! grep -aq "MEM_SMOKE_DONE" "$LOG"; then
    echo "MEM SMOKE DID NOT FINISH"
    tail -n 40 "$LOG"
    echo "--- page server ---"
    tail -n 20 "$SERVER_LOG"
    exit 1
fi

# Quitting has to end the process, not just stop reporting: the browser used
# to stay alive after its window closed, and a shell that kills it afterwards
# would hide exactly that from this gate.
ENDED=""
for _ in $(seq 1 30); do
    if ! kill -0 "$BROWSER_PID" 2>/dev/null; then
        ENDED=1
        break
    fi
    sleep 1
done

if [ -z "$ENDED" ]; then
    echo "the browser did not exit after MEM_SMOKE_DONE"
    exit 1
fi

echo "browser exited on its own"

python - "$LOG" <<'PY'
import re
import sys

# Measured on the packaged build, three runs (docs/porting/windows-servo.md,
# section 6): four loaded pages commit 313688-340488 KiB more than the idle
# browser, and closing them leaves 1-10% of that behind (one cycle gave back
# more than the tabs had added). The floor sits at roughly a fifth of the
# measured growth, so a page that stops allocating fails, while the ceiling
# leaves 2.5x headroom over the worst measured residue. Re-measure before
# changing either number.
MIN_GROWTH_KB = 65536
MAX_RESIDUE_PERCENT = 25

lines = [l for l in open(sys.argv[1], errors="replace") if "MEM_SMOKE_" in l]


def fields(line):
    return {k: int(v) for k, v in re.findall(r"(\w+)=(\d+)", line)}


cycles = [fields(l) for l in lines if "MEM_SMOKE_CYCLE" in l]
last = [fields(l) for l in lines if "MEM_SMOKE_LASTTAB" in l]
window = [fields(l) for l in lines if "MEM_SMOKE_WINDOW" in l]
governor = [fields(l) for l in lines if "MEM_SMOKE_GOVERNOR" in l]
problems = [l.strip() for l in lines if "MEM_SMOKE_ERROR" in l]

if len(cycles) < 3:
    problems.append(f"expected at least 3 open/close cycles, got {len(cycles)}")

for c in cycles:
    n = c["cycle"]

    print(f"cycle {n}: {c['loaded']}/{c['opened']} pages loaded")

    if c["loaded"] != c["opened"]:
        problems.append(f"cycle {n}: only {c['loaded']}/{c['opened']} pages loaded")
        continue

    # A closed tab whose View is still alive means our own code still holds
    # it (or a signal does): deterministic, no memory threshold involved.
    if c["views_freed"] != c["opened"]:
        problems.append(
            f"cycle {n}: {c['opened'] - c['views_freed']} closed WebView(s) were never freed"
        )

    # 0 KiB is a refused `GetProcessMemoryInfo`, not an empty browser: a fake
    # zero would turn the ratio into nonsense in either direction.
    if min(c["base_kb"], c["peak_kb"], c["after_kb"]) <= 0:
        problems.append(
            f"cycle {n}: private commit could not be read (base {c['base_kb']}, "
            f"peak {c['peak_kb']}, after {c['after_kb']} KiB)"
        )
        continue

    grown = c["peak_kb"] - c["base_kb"]
    residue = c["after_kb"] - c["base_kb"]

    print(
        f"cycle {n}: private commit {c['base_kb']} -> {c['peak_kb']} -> {c['after_kb']} KiB, "
        f"grew {grown} KiB, residue {residue} KiB, WebViews freed {c['views_freed']}/{c['opened']}"
    )

    # A page that never allocated would make the ratio meaningless, so the
    # growth has to be real before the residue is worth judging.
    if grown < MIN_GROWTH_KB:
        problems.append(
            f"cycle {n}: private commit grew only {grown} KiB for {c['opened']} loaded pages "
            f"(expected at least {MIN_GROWTH_KB} KiB)"
        )
        continue

    if residue > 0:
        print(f"cycle {n}: residue is {100 * residue / grown:.0f}% of the growth")
    else:
        print(f"cycle {n}: the pages' memory was given back completely")

    # Cycle 1 pays one-off costs (loaders, caches, allocator arenas), so only
    # the repeated cycles are held to the residue ceiling.
    if n >= 2 and residue * 100 > grown * MAX_RESIDUE_PERCENT:
        problems.append(
            f"cycle {n}: residue {residue} KiB is {100 * residue / grown:.0f}% of the "
            f"{grown} KiB the pages added (limit {MAX_RESIDUE_PERCENT}%)"
        )

if len(last) != 1:
    problems.append("last-tab phase did not report")
else:
    t = last[0]
    if t["loaded"] != 1:
        problems.append("last tab: the page did not load after navigating to it")
    if t["tracked"] != 1 or t["view_freed"] != 1:
        problems.append("last tab: the closed tab's WebView was not freed (still referenced)")
    if t["tabs_left"] != 1:
        problems.append(f"last tab: expected 1 fresh tab afterwards, found {t['tabs_left']}")
    print(
        f"last tab: {t['before_kb']} -> {t['after_kb']} KiB, "
        f"WebView freed: {t['view_freed']}/{t['tracked']}"
    )

if len(window) != 1:
    problems.append("window-close phase did not report")
else:
    w = window[0]
    if w["loaded"] != 2:
        problems.append("window close: the tabs opened before closing did not both load")
    if w["views_freed"] != w["tracked"]:
        problems.append(
            f"window close: {w['tracked'] - w['views_freed']} of {w['tracked']} WebView(s) "
            "were never freed after closing the window (reference cycle)"
        )
    print(f"window close: {w['views_freed']}/{w['tracked']} WebViews freed")

if len(governor) != 1:
    problems.append("governor phase did not report")
else:
    g = governor[0]
    for key in ("oldest_suspended", "active_untouched", "cooldown_hold", "disabled_hold"):
        if g.get(key) != 1:
            problems.append(f"governor: {key} is {g.get(key)!r}, expected 1")
    print("governor: memory-pressure suspension, active exclusion, cooldown and Off verified")

if problems:
    print("MEM SMOKE FAILED")
    for p in problems:
        print(" -", p)
    sys.exit(1)

print("MEM SMOKE OK")
PY
