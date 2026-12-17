#!/bin/bash
# CI rest-memory smoke: with only an internal page (axys://resources) open,
# assert the browser is cheap while idle, from facts observable outside the
# app:
#
#   * where every render node is software (or there is none), the window
#     chrome really picked cairo: the startup line says so; and it picked gl
#     as soon as any render node has a real driver, so a virtual device
#     cannot hide a working GPU;
#   * no web process runs for a native internal page (there is no web content
#     to render, so none may be left over);
#   * the whole tree (main process + WebKit helpers) stays under a PSS bound.
#     Measured with one internal page: 197 MiB with GTK's GL renderer on WSLg
#     and ~269 MiB under Xvfb, against 93 MiB and ~134 MiB with cairo. The
#     bound is 160 MiB: comfortably above every cairo figure (runner variance
#     included) and well below the old software-GL one, so falling back to
#     software GL fails the build instead of silently doubling idle memory.
set -uo pipefail

BOUND_KB=$((160 * 1024))

# Same single-instance trap as the other smokes: a running browser would
# absorb this launch (activate + exit at once) and look like a startup crash.
if pgrep -x axysbrowser > /dev/null; then
  echo "A browser instance is already running: close it first."
  exit 2
fi

WORK=$(mktemp -d)
LOG="$WORK/browser.log"
PID=""
cleanup() {
  # The browser runs in its own process group (setsid below): kill the whole
  # group, or a failed run would leave it and its helpers orphaned.
  if [ -n "$PID" ]; then
    kill -TERM -- "-$PID" 2>/dev/null
    sleep 1
    kill -KILL -- "-$PID" 2>/dev/null
  fi
  rm -rf "$WORK"
}
trap cleanup EXIT

# Isolated profile so the smoke never touches real user data.
export XDG_CONFIG_HOME="$WORK/config" XDG_DATA_HOME="$WORK/data" XDG_CACHE_HOME="$WORK/cache"
export WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1
export WEBKIT_DISABLE_DMABUF_RENDERER=1

setsid ./target/debug/axysbrowser axys://resources > "$LOG" 2>&1 &
PID=$!

sleep 2
if ! kill -0 "$PID" 2>/dev/null; then
  echo "BROWSER DIED AT STARTUP"
  cat "$LOG"
  exit 1
fi

# Let the window map and the profile loads settle before reading memory.
sleep 8
if ! kill -0 "$PID" 2>/dev/null; then
  echo "BROWSER DIED WHILE IDLE"
  cat "$LOG"
  exit 1
fi

if grep -q "Gtk-CRITICAL" "$LOG"; then
  echo "CRITICAL GTK ERRORS AT REST"
  cat "$LOG"
  exit 1
fi

# The app logs its decision together with the evidence for it, e.g.
#   Interface renderer: cairo (software GL: faux_driver on renderD128).
#   Interface renderer: gl (hardware GL: amdgpu on renderD128).
# The evidence is recomputed here, independently of the app, so a wrong
# verdict inside the app cannot make this smoke pass.
DECISION=$(grep -m1 -o "Interface renderer: [a-z]*" "$LOG" | awk '{print $3}')

usable_gl=0
software_gl=0
DRIVER=""

case "${LIBGL_ALWAYS_SOFTWARE:-}" in
  "" | 0 | false | FALSE | no | off) ;;
  *) software_gl=1 ;;
esac

case "${GALLIUM_DRIVER:-${MESA_LOADER_DRIVER_OVERRIDE:-}}" in
  llvmpipe | softpipe | swrast | swiftshader) software_gl=1 ;;
esac

# A render node is not proof of a 3D engine: WSLg exposes renderD128 backed by
# faux_driver, and vgem/vkms are virtual devices. Only a readable, non-virtual
# driver counts, and ANY usable node means GL is available: the app prefers a
# real node over a virtual one, so the smoke applies the same rule instead of
# marking software for the whole machine because one node is virtual.
if [ -z "$(ls /dev/dri/renderD* 2>/dev/null)" ]; then
  DRIVER="no render node"
else
  for node in /dev/dri/renderD*; do
    name=$(basename "$node")
    driver=$(basename "$(readlink -f "/sys/class/drm/$name/device/driver" 2>/dev/null)")

    DRIVER="${DRIVER:+$DRIVER, }$name=${driver:-unknown}"

    case "$driver" in
      "" | faux_driver | vgem | vkms) ;;
      *) usable_gl=1 ;;
    esac
  done
fi

if [ -n "${GSK_RENDERER:-}" ] || [ -n "${AXYS_GSK:-}" ]; then
  echo "renderer forced by the environment ($DECISION): the choice is not asserted"
elif [ "$software_gl" = 1 ]; then
  if [ "$DECISION" != cairo ]; then
    echo "THE ENVIRONMENT FORCES SOFTWARE GL (${DRIVER}) BUT THE INTERFACE RENDERER IS '${DECISION:-none}'"
    cat "$LOG"
    exit 1
  fi
  echo "interface renderer: cairo (software GL forced by the environment; ${DRIVER})"
elif [ "$usable_gl" = 1 ]; then
  if [ "$DECISION" != gl ]; then
    echo "A USABLE RENDER NODE IS AVAILABLE (${DRIVER}) BUT THE INTERFACE RENDERER IS '${DECISION:-none}'"
    cat "$LOG"
    exit 1
  fi
  echo "interface renderer: gl (usable render node: ${DRIVER})"
else
  if [ "$DECISION" != cairo ]; then
    echo "NO USABLE RENDER NODE (${DRIVER}) BUT THE INTERFACE RENDERER IS '${DECISION:-none}'"
    cat "$LOG"
    exit 1
  fi
  echo "interface renderer: cairo (no usable render node: ${DRIVER})"
fi

python3 - "$PID" "$BOUND_KB" <<'PY'
import os
import sys

root = int(sys.argv[1])
bound = int(sys.argv[2])


def name_of(pid):
    try:
        with open(f"/proc/{pid}/comm") as handle:
            return handle.read().strip()
    except OSError:
        return "?"


def pss_kb(pid):
    try:
        with open(f"/proc/{pid}/smaps_rollup") as handle:
            for line in handle:
                if line.startswith("Pss:"):
                    return int(line.split()[1])
    except (OSError, ValueError):
        return 0
    return 0


def children_of(pid):
    found = []
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        try:
            with open(f"/proc/{entry}/stat") as handle:
                # The command name is parenthesised and may contain spaces.
                fields = handle.read().rsplit(")", 1)[1].split()
            if int(fields[1]) == pid:
                found.append(int(entry))
        except (OSError, IndexError, ValueError):
            continue
    return found


tree, queue = {}, [root]
while queue:
    pid = queue.pop()
    if pid in tree:
        continue
    tree[pid] = name_of(pid)
    queue.extend(children_of(pid))

for pid, label in sorted(tree.items()):
    print(f"  {pid:>7} {label:<20} {pss_kb(pid) / 1024:>7.1f} MiB PSS")

total = sum(pss_kb(pid) for pid in tree)
print(
    f"total at rest: {total / 1024:.1f} MiB PSS over {len(tree)} process(es) "
    f"(bound {bound / 1024:.0f} MiB)"
)

problems = []

web = [pid for pid, label in tree.items() if label.startswith("WebKitWebProc")]
if web:
    problems.append(f"{len(web)} web process(es) idle on a native internal page")

if total > bound:
    problems.append(
        f"idle memory {total / 1024:.1f} MiB exceeds the {bound / 1024:.0f} MiB bound"
    )

if problems:
    print("REST SMOKE FAILED")
    for problem in problems:
        print(" -", problem)
    sys.exit(1)

print("REST SMOKE OK")
PY

# Report the measurement's own status: CI fails on it, so it must not depend
# on how the EXIT trap above unwinds.
RESULT=$?

if [ "$RESULT" -ne 0 ]; then
  trap - EXIT
  cleanup
  exit "$RESULT"
fi

# The idle browser has served its purpose; stop its whole group before the
# ladder opens more tabs.
kill -TERM -- "-$PID" 2>/dev/null
sleep 1
kill -KILL -- "-$PID" 2>/dev/null
PID=""

# Tab ladder: the same self-test the Windows rest smoke runs (`AXYS_REST_SMOKE`,
# src/ui/restsmoke.rs): idle, then 1 / 5 / 10 / 20 tabs of axys://resources.
# The idle PSS bound above already gates the browser's baseline; this phase
# checks that every rung opens, keeps the native internal pages free of web
# processes and reports a readable memory figure.
LADDER_LOG="$WORK/ladder.log"
export AXYS_REST_SMOKE=1
DEADLINE=$((SECONDS + 180))
setsid ./target/debug/axysbrowser axys://resources > "$LADDER_LOG" 2>&1 &
PID=$!

while [ "$SECONDS" -lt "$DEADLINE" ]; do
  grep -aq "REST_SMOKE_DONE" "$LADDER_LOG" 2>/dev/null && break
  kill -0 "$PID" 2>/dev/null || break
  sleep 1
done

grep -a "REST_SMOKE" "$LADDER_LOG" || true

if ! grep -aq "REST_SMOKE_DONE" "$LADDER_LOG"; then
  echo "REST LADDER DID NOT FINISH"
  tail -n 40 "$LADDER_LOG"
  RESULT=1
else
  ENDED=""
  for _ in $(seq 1 30); do
    if ! kill -0 "$PID" 2>/dev/null; then
      ENDED=1
      break
    fi
    sleep 1
  done

  if grep -q "Gtk-CRITICAL" "$LADDER_LOG"; then
    echo "CRITICAL GTK ERRORS IN THE REST LADDER"
    cat "$LADDER_LOG"
    RESULT=1
  elif [ -z "$ENDED" ]; then
    echo "THE BROWSER DID NOT EXIT AFTER REST_SMOKE_DONE"
    RESULT=1
  else
    python3 - "$LADDER_LOG" <<'PY'
import re
import sys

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
    print(f"ladder idle: {i['tabs']} tab(s), {i['kb'] / 1024:.1f} MiB PSS")

    if i["tabs"] != 1:
        problems.append(f"idle: expected 1 tab, got {i['tabs']}")
    if i["kb"] <= 0:
        problems.append("idle: memory could not be read")
    if i["web"] != 0:
        problems.append(f"idle: {i['web']} web process(es) on a native internal page")

expected = [1, 5, 10, 20]
if [r["target"] for r in rungs] != expected:
    problems.append(
        f"expected ladder targets {expected}, got {[r['target'] for r in rungs]}"
    )

for r in rungs:
    target = r["target"]
    print(
        f"ladder {r['tabs']} tab(s): opened={r['opened']}, "
        f"{r['kb'] / 1024:.1f} MiB PSS"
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
        problems.append(f"rung {target}: memory could not be read")

if problems:
    print("REST LADDER FAILED")
    for p in problems:
        print(" -", p)
    sys.exit(1)

print("REST LADDER OK")
PY
    RESULT=$?
  fi
fi

trap - EXIT
cleanup
exit "$RESULT"
