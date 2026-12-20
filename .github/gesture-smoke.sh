#!/bin/bash
# CI mouse-gesture smoke under Xvfb.
#
# Drives the real window with XTest (xdotool) and checks facts observable from
# outside the browser:
#
#   * a short right-click on a page opens WebKit's native context menu and
#     activating Reload from that menu reloads the page, without navigating
#     Back/Forward, closing the tab or reloading on its own;
#   * a right-button drag left navigates Back (the page's bfcache restore
#     callback beacons to the local server);
#   * a right-button drag right navigates Forward;
#   * a right-button drag up reloads the page;
#   * a right-button drag down closes the tab (the page's heartbeat stops);
#   * the drags close the context menu instead of leaving it grabbing input.
#
# Local pages only; no network. Needs `xdotool` and a display (Xvfb in CI).
set -uo pipefail

unset WAYLAND_DISPLAY
export GDK_BACKEND=x11
export WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1
export WEBKIT_DISABLE_DMABUF_RENDERER=1

if pgrep -x axysbrowser > /dev/null; then
  echo "A browser instance is already running: close it first."
  exit 2
fi

WORK=$(mktemp -d)
LOG="$WORK/browser.log"
SERVER_LOG="$WORK/server.log"
SERVER_PID=""
BROWSER_PID=""

cleanup() {
  if [ -n "$BROWSER_PID" ]; then
    kill -TERM -- "-$BROWSER_PID" 2>/dev/null
    sleep 1
    kill -KILL -- "-$BROWSER_PID" 2>/dev/null
  fi
  [ -n "$SERVER_PID" ] && kill "$SERVER_PID" 2>/dev/null
  rm -rf "$WORK"
}
trap cleanup EXIT

export XDG_CONFIG_HOME="$WORK/config" XDG_DATA_HOME="$WORK/data" XDG_CACHE_HOME="$WORK/cache"

cat > "$WORK/a.html" <<'HTML'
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

cat > "$WORK/b.html" <<'HTML'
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

python3 "$(dirname "${BASH_SOURCE[0]}")/smoke-server.py" "$WORK" "$WORK/port" > "$SERVER_LOG" 2>&1 &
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
  echo "GESTURE SMOKE: server failed to start"
  cat "$SERVER_LOG"
  exit 1
fi

fail() {
  echo "$1"
  echo "--- browser log:"
  cat "$LOG"
  echo "--- server log:"
  grep -v "GET /alive" "$SERVER_LOG" | tail -n 40
  exit 1
}

window_count() {
  xdotool search --onlyvisible --class axysbrowser 2>/dev/null | grep -c . || true
}

setsid timeout -s TERM 90 ./target/debug/axysbrowser "http://127.0.0.1:$PORT/a.html" > "$LOG" 2>&1 &
BROWSER_PID=$!

# Page A redirects to B; wait until B has been requested and rendered.
B_READY=0
for _ in $(seq 1 150); do
  sleep 0.1
  kill -0 "$BROWSER_PID" 2>/dev/null || fail "BROWSER DIED BEFORE PAGE B LOADED"
  if grep -q "GET /b.html" "$SERVER_LOG"; then
    B_READY=1
    break
  fi
done
[ "$B_READY" = 1 ] || fail "PAGE B NEVER LOADED"
sleep 2

WID=""
for _ in $(seq 1 50); do
  WID=$(xdotool search --onlyvisible --class axysbrowser 2>/dev/null | head -1)
  [ -n "$WID" ] && break
  sleep 0.2
done
[ -n "$WID" ] || fail "NO BROWSER WINDOW FOUND"

xdotool windowfocus "$WID" 2>/dev/null || true

read -r WIN_X WIN_Y WIN_W WIN_H < <(
  xdotool getwindowgeometry --shell "$WID" |
    awk -F= '/^X=/{x=$2} /^Y=/{y=$2} /^WIDTH=/{w=$2} /^HEIGHT=/{h=$2} END{print x, y, w, h}'
)
[ -n "${WIN_H:-}" ] || fail "COULD NOT READ WINDOW GEOMETRY"

PX=$((WIN_X + WIN_W / 2))
PY=$((WIN_Y + WIN_H / 2))

count_requests() {
  grep -c "$1" "$SERVER_LOG" || true
}

wait_for_count() {
  local pattern="$1"
  local before="$2"
  local now="$before"
  for _ in $(seq 1 50); do
    now=$(count_requests "$pattern")
    [ "$now" -gt "$before" ] && break
    sleep 0.1
  done
  echo "$now"
}

# Right-button drag helper: three motion steps so the drag tracker sees motion
# both before and after its threshold.
right_drag() {
  local dx="$1"
  local dy="$2"
  local step
  xdotool mousemove "$PX" "$PY"
  xdotool mousedown 3
  sleep 0.15
  for step in 1 2 3; do
    xdotool mousemove $((PX + dx * step / 3)) $((PY + dy * step / 3))
    sleep 0.08
  done
  sleep 0.1
  xdotool mouseup 3
}

# 1. A short right-click opens the native context menu (a popup X window).
#    No gesture may run: no Back/Forward, no close and no reload before the
#    menu item does it. Reload is activated from the open menu with the
#    keyboard (Down, Return) and must reload B; the menu then closes.
B_BEFORE=$(count_requests "GET /b.html")
BACK_BEFORE=$(count_requests "GET /gesture-back")
FWD_BEFORE=$(count_requests "GET /gesture-forward")
WINDOWS_BEFORE=$(window_count)
xdotool mousemove "$PX" "$PY"
xdotool click 3
sleep 0.7
WINDOWS_MENU=$(window_count)
if [ "$WINDOWS_MENU" -le "$WINDOWS_BEFORE" ]; then
  fail "SHORT RIGHT-CLICK DID NOT OPEN THE CONTEXT MENU (windows before=$WINDOWS_BEFORE after=$WINDOWS_MENU)"
fi
if [ "$(count_requests "GET /gesture-back")" -gt "$BACK_BEFORE" ]; then
  fail "SHORT RIGHT-CLICK NAVIGATED BACK"
fi
if [ "$(count_requests "GET /gesture-forward")" -gt "$FWD_BEFORE" ]; then
  fail "SHORT RIGHT-CLICK NAVIGATED FORWARD"
fi
if [ "$(count_requests "GET /b.html")" -gt "$B_BEFORE" ]; then
  fail "SHORT RIGHT-CLICK RELOADED THE PAGE ON ITS OWN"
fi
if ! kill -0 "$BROWSER_PID" 2>/dev/null; then
  fail "SHORT RIGHT-CLICK CLOSED THE BROWSER OR TAB"
fi
xdotool key Down
sleep 0.2
xdotool key Return
sleep 1
B_AFTER=$(count_requests "GET /b.html")
if [ "$B_AFTER" -le "$B_BEFORE" ]; then
  fail "CONTEXT MENU RELOAD DID NOT RELOAD THE PAGE (before=$B_BEFORE after=$B_AFTER)"
fi
if [ "$(window_count)" -gt "$WINDOWS_BEFORE" ]; then
  fail "CONTEXT MENU STAYED OPEN AFTER ACTIVATING RELOAD"
fi

# 2. Right-drag left goes Back to A. The restored page beacons /gesture-back.
BACK_BEFORE=$(count_requests "GET /gesture-back")
right_drag -120 0
BACK_AFTER=$(wait_for_count "GET /gesture-back" "$BACK_BEFORE")
if [ "$BACK_AFTER" -le "$BACK_BEFORE" ]; then
  fail "RIGHT-DRAG LEFT DID NOT NAVIGATE BACK"
fi

# 3. Right-drag right goes Forward to B again.
FWD_BEFORE=$(count_requests "GET /gesture-forward")
right_drag 120 0
FWD_AFTER=$(wait_for_count "GET /gesture-forward" "$FWD_BEFORE")
if [ "$FWD_AFTER" -le "$FWD_BEFORE" ]; then
  fail "RIGHT-DRAG RIGHT DID NOT NAVIGATE FORWARD"
fi

# 4. Back to A again, so Reload can be observed on A's request count.
BACK_BEFORE=$(count_requests "GET /gesture-back")
right_drag -120 0
BACK_AFTER=$(wait_for_count "GET /gesture-back" "$BACK_BEFORE")
if [ "$BACK_AFTER" -le "$BACK_BEFORE" ]; then
  fail "SECOND RIGHT-DRAG LEFT DID NOT NAVIGATE BACK"
fi

# 5. Right-drag up reloads A.
A_BEFORE=$(count_requests "GET /a.html")
sleep 0.5
right_drag 0 -120
A_AFTER=$(wait_for_count "GET /a.html" "$A_BEFORE")
if [ "$A_AFTER" -le "$A_BEFORE" ]; then
  fail "RIGHT-DRAG UP DID NOT RELOAD THE PAGE (before=$A_BEFORE after=$A_AFTER)"
fi

# 6. Right-drag down closes the tab, so B's (or A's) heartbeat stops. The last
#    tab is replaced by a blank tab, so the browser process stays alive.
right_drag 0 120
sleep 1.2
ALIVE_BEFORE=$(count_requests "GET /alive")
sleep 1.5
ALIVE_AFTER=$(count_requests "GET /alive")
if [ "$ALIVE_AFTER" -gt "$ALIVE_BEFORE" ]; then
  fail "RIGHT-DRAG DOWN DID NOT CLOSE THE TAB (alive before=$ALIVE_BEFORE after=$ALIVE_AFTER)"
fi

kill -0 "$BROWSER_PID" 2>/dev/null || fail "BROWSER DIED DURING GESTURE SMOKE"
if grep -q "Gtk-CRITICAL" "$LOG"; then
  fail "CRITICAL GTK ERRORS DURING GESTURE SMOKE"
fi

echo "GESTURE SMOKE OK"
