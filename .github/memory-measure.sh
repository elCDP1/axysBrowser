#!/usr/bin/env bash
# Measure idle Linux PSS for one axysBrowser window (default New Tab).
#
# Usage: xvfb-run -a bash .github/memory-measure.sh [binary]
#
# The reported value is the sum of Pss from /proc/<pid>/smaps_rollup over the
# browser process and every descendant (web/renderer/network processes).
# The run uses isolated XDG directories, waits for startup to settle, takes
# six samples two seconds apart and prints min/median/max in MiB.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root"

binary=${1:-}
if [ -z "$binary" ]; then
  for candidate in target/release/axysbrowser target/debug/axysbrowser; do
    if [ -x "$candidate" ]; then
      binary=$candidate
      break
    fi
  done
fi
if [ -z "$binary" ] || [ ! -x "$binary" ]; then
  echo "no Linux executable found; build first or pass the binary path" >&2
  exit 1
fi
if pgrep -x axysbrowser >/dev/null; then
  echo "a browser instance is already running: close it first" >&2
  exit 2
fi

WORK=$(mktemp -d)
PID=""
cleanup() {
  if [ -n "$PID" ]; then
    kill -TERM -- "-$PID" 2>/dev/null || kill -TERM "$PID" 2>/dev/null || true
    sleep 1
    kill -KILL -- "-$PID" 2>/dev/null || true
  fi
  rm -rf "$WORK"
}
trap cleanup EXIT

export XDG_CONFIG_HOME="$WORK/config" XDG_DATA_HOME="$WORK/data" XDG_CACHE_HOME="$WORK/cache"
export WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1
export WEBKIT_DISABLE_DMABUF_RENDERER=1
LOG="$WORK/browser.log"

tree_pids() {
  local queue=("$1") pid child
  while [ "${#queue[@]}" -gt 0 ]; do
    pid=${queue[0]}
    queue=("${queue[@]:1}")
    printf '%s\n' "$pid"
    while IFS= read -r child; do
      [ -n "$child" ] && queue+=("$child")
    done < <(pgrep -P "$pid" 2>/dev/null || true)
  done
}

pss_kb() {
  local total=0 pid value
  while IFS= read -r pid; do
    value=$(awk '/^Pss:/ {print $2; exit}' "/proc/$pid/smaps_rollup" 2>/dev/null || true)
    total=$((total + ${value:-0}))
  done < <(tree_pids "$1")
  printf '%s' "$total"
}

setsid "$binary" >"$LOG" 2>&1 &
PID=$!
sleep 8
if ! kill -0 "$PID" 2>/dev/null; then
  echo "browser exited during startup" >&2
  cat "$LOG" >&2
  exit 1
fi

samples=()
for _ in 1 2 3 4 5 6; do
  kb=$(pss_kb "$PID")
  samples+=("$kb")
  sleep 2
done

printf 'PID: %s\n' "$PID"
printf 'Log: %s\n' "$LOG"
printf 'Environment: XDG_SESSION_TYPE=%s DISPLAY=%s WAYLAND_DISPLAY=%s LIBGL_ALWAYS_SOFTWARE=%s AXYS_GSK=%s\n' \
  "${XDG_SESSION_TYPE:-}" "${DISPLAY:-}" "${WAYLAND_DISPLAY:-}" "${LIBGL_ALWAYS_SOFTWARE:-}" "${AXYS_GSK:-}"
printf 'Renderer/startup lines:\n'
grep -Ei 'render|GSK|cairo|GL |software|hardware|memory|sandbox' "$LOG" | head -n 30 || true
printf 'Process tree:\n'
while IFS= read -r pid; do
  awk '{printf "  %s %s %s", $1, $2, $3}' "/proc/$pid/stat" 2>/dev/null || true
  printf ' pss_kb='
  awk '/^Pss:/ {print $2; exit}' "/proc/$pid/smaps_rollup" 2>/dev/null || printf '0'
  printf '\n'
done < <(tree_pids "$PID")

printf 'Samples (KiB):'
printf ' %s' "${samples[@]}"
printf '\n'
mapfile -t sorted < <(printf '%s\n' "${samples[@]}" | sort -n)
count=${#sorted[@]}
min=${sorted[0]}
max=${sorted[$((count - 1))]}
if [ $((count % 2)) -eq 1 ]; then
  median=${sorted[$((count / 2))]}
else
  median=$(((sorted[$((count / 2 - 1))] + sorted[$((count / 2))]) / 2))
fi
awk -v min="$min" -v med="$median" -v max="$max" \
  'BEGIN { printf "Idle PSS: min=%.2f MiB median=%.2f MiB max=%.2f MiB\n", min/1024, med/1024, max/1024 }'
