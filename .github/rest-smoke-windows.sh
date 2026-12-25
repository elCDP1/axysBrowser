#!/usr/bin/env bash
# Runs the PACKAGED Windows build's `AXYS_REST_SMOKE` ladder, the Windows
# counterpart of the tab ladder shared with Linux (`src/ui/restsmoke.rs`):
# first the idle browser, then 1, 5, 10 and 20 tabs in total, every one of them
# the native internal page `axys://resources`. Nothing touches the network.
#
# The executable is launched the way run-axysbrowser.bat launches it - its own
# folder on PATH and GDK_PIXBUF_MODULEDIR pointing at the staged loaders - and
# with an isolated profile, so the package payload and first-run state are
# what CI sees.
#
# What is judged:
#   * every rung reports the expected tab count and `opened=1`, so the ladder
#     itself completed instead of stalling;
#   * no web process is left for the native internal pages (`web=0`);
#   * private commit (`PrivateUsage`, KiB) for the whole browser stays under
#     the measured per-rung ceiling. Servo renders every tab in-process and
#     creates one engine view per tab, so private commit grows with the tab
#     count; the bounds catch a regression that leaks or duplicates that cost.
#   * the self-test ends by quitting: the process must exit on its own after
#     REST_SMOKE_DONE, like the memory smoke requires.
#
# Measured on the packaged build (1.3.0, three runs):
#   idle: 142620-153160 KiB; 1 tab: 142620-153164 KiB;
#   5 tabs: 286520-298224 KiB; 10 tabs: 455076-466236 KiB;
#   20 tabs: 803180-812620 KiB.
# The ceilings below sit about 20-25% above the largest measured value, so
# runner variance fits while an extra 35 MiB view per tab (ten extra views at
# the 20-tab rung) cannot. Re-measure before changing either number.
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
BROWSER_PID=""

# Same native-process teardown as mem-smoke-windows.sh: MSYS `kill` cannot end
# a Windows process; taskkill /T takes Servo's children too, and .NET ends a
# browser stuck in shutdown.
cleanup() {
    if [ -n "$BROWSER_PID" ]; then
        winpid=$(cat "/proc/$BROWSER_PID/winpid" 2>/dev/null) || winpid=""

        if [ -n "$winpid" ]; then
            MSYS2_ARG_CONV_EXCL='*' taskkill /PID "$winpid" /T /F >/dev/null 2>&1
            powershell.exe -NoProfile -Command \
                "Get-Process -Id $winpid -ErrorAction SilentlyContinue | ForEach-Object { \$_.Kill() }" \
                >/dev/null 2>&1
        fi
    fi

    rm -rf "$WORK"
}
trap cleanup EXIT

# First-run profile in a throwaway directory; forward-slash drive paths are
# what the native loader accepts without escaping.
loaders=$(cygpath -m "$dir/lib/gdk-pixbuf-2.0/2.10.0/loaders")
config_home=$(cygpath -m "$WORK/config")
data_home=$(cygpath -m "$WORK/data")
cache_home=$(cygpath -m "$WORK/cache")
export PATH="$dir:$PATH"
export GDK_PIXBUF_MODULEDIR="$loaders"
export XDG_CONFIG_HOME="$config_home"
export XDG_DATA_HOME="$data_home"
export XDG_CACHE_HOME="$cache_home"
export AXYS_REST_SMOKE=1

# The self-test settles 2 s per rung plus 2 s at startup/idle; 240 s is a
# backstop so a stalled run still prints its lines instead of hanging CI.
DEADLINE=$((SECONDS + 240))

"$exe" axys://resources >"$LOG" 2>&1 &
BROWSER_PID=$!

while [ "$SECONDS" -lt "$DEADLINE" ]; do
    grep -aq "REST_SMOKE_DONE" "$LOG" 2>/dev/null && break
    kill -0 "$BROWSER_PID" 2>/dev/null || break
    sleep 1
done

grep -a "REST_SMOKE" "$LOG"

if ! grep -aq "REST_SMOKE_DONE" "$LOG"; then
    echo "REST SMOKE DID NOT FINISH"
    tail -n 40 "$LOG"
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
    echo "the browser did not exit after REST_SMOKE_DONE"
    exit 1
fi

echo "browser exited on its own"

python - "$LOG" <<'PY'
import re
import sys

# Measured ceilings in KiB, private commit of the whole tree. See the comment
# at the top of this script for the three measured runs; re-measure before
# changing them.
IDLE_MAX_KB = 180 * 1024
RUNG_MAX_KB = {
    1: 180 * 1024,
    5: 360 * 1024,
    10: 560 * 1024,
    20: 960 * 1024,
}
EXPECTED_TARGETS = [1, 5, 10, 20]

lines = [l for l in open(sys.argv[1], errors="replace") if "REST_SMOKE_" in l]


def fields(line):
    return {k: int(v) for k, v in re.findall(r"(\w+)=(\d+)", line)}


idle = [fields(l) for l in lines if "REST_SMOKE_IDLE" in l]
rungs = [fields(l) for l in lines if "REST_SMOKE_TABS" in l]
problems = [l.strip() for l in lines if "REST_SMOKE_ERROR" in l]

if len(idle) != 1:
    problems.append(f"expected one idle line, got {len(idle)}")
else:
    i = idle[0]
    print(f"idle: {i['tabs']} tab(s), private commit {i['kb']} KiB")

    if i["tabs"] != 1:
        problems.append(f"idle: expected 1 tab, got {i['tabs']}")
    if i["kb"] <= 0:
        problems.append("idle: private commit could not be read")
    elif i["kb"] > IDLE_MAX_KB:
        problems.append(
            f"idle: private commit {i['kb']} KiB exceeds the {IDLE_MAX_KB} KiB bound"
        )
    if i["web"] != 0:
        problems.append(f"idle: {i['web']} web process(es) on a native internal page")

targets = [r["target"] for r in rungs]
if targets != EXPECTED_TARGETS:
    problems.append(f"expected ladder targets {EXPECTED_TARGETS}, got {targets}")

for r in rungs:
    target = r["target"]
    bound = RUNG_MAX_KB.get(target)
    print(
        f"{r['tabs']} tab(s): opened={r['opened']}, private commit {r['kb']} KiB"
    )

    if r["tabs"] != target:
        problems.append(f"rung {target}: expected {target} tabs, got {r['tabs']}")
    if r["opened"] != 1:
        problems.append(f"rung {target}: the tabs did not open")
    if r["web"] != 0:
        problems.append(
            f"rung {target}: {r['web']} web process(es) on a native internal page"
        )
    if r["kb"] <= 0:
        problems.append(f"rung {target}: private commit could not be read")
    elif bound is not None and r["kb"] > bound:
        problems.append(
            f"rung {target}: private commit {r['kb']} KiB exceeds the {bound} KiB bound"
        )

if problems:
    print("REST SMOKE FAILED")
    for p in problems:
        print(" -", p)
    sys.exit(1)

print("REST SMOKE OK")
PY

RESULT=$?
trap - EXIT
cleanup
exit "$RESULT"
