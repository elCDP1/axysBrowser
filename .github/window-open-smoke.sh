#!/bin/bash
# CI smoke for real window.open / window.opener / target="_blank" POST support.
#
# Drives the real browser under Xvfb with local pages and real XTest clicks
# (xdotool), and lets the pages report what the engine did through beacons to
# a local 127.0.0.1 server:
#
#   A. window.open from a click: one tab, non-null window, opener relation,
#      child -> opener message and window.closed after the child closes;
#   B. window.open() with no URL and window.open("about:blank"): document
#      writes and later navigation keep working in the new tab;
#   C. GET link with target="_blank";
#   D. POST form with target="_blank": POST method, exact body, Content-Type,
#      cookie and redirect are preserved and no GET is sent instead;
#   E. rel="noopener" link and window.open(..., "noopener");
#   F. no-gesture popups blocked, two genuine same-URL openings both open,
#      and the burst limit caps an open() loop.
#
# Local pages only; no network. Usage: window-open-smoke.sh [strict]
set -uo pipefail

STRICT=0
if [ "${1:-}" = "strict" ]; then
  STRICT=1
  echo "strict mode: sandbox enabled"
  export AXYS_FORCE_SANDBOX=1
  unset WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS
else
  export WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1
fi
unset WAYLAND_DISPLAY
export GDK_BACKEND=x11
export WEBKIT_DISABLE_DMABUF_RENDERER=1

if pgrep -x axysbrowser > /dev/null; then
  echo "A browser instance is already running: close it first."
  exit 2
fi

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORK=$(mktemp -d)
WEB="$WORK/site"
mkdir -p "$WEB"
SERVER_LOG="$WORK/server.log"
LOG=""
SERVER_PID=""
BROWSER_PID=""
WID=""
WIN_X=0
WIN_Y=0
WIN_W=0
WIN_H=0
CASE="startup"

cleanup() {
  if [ -n "$BROWSER_PID" ]; then
    kill -TERM -- "-$BROWSER_PID" 2>/dev/null
    sleep 0.5
    kill -KILL -- "-$BROWSER_PID" 2>/dev/null
  fi
  [ -n "$SERVER_PID" ] && kill "$SERVER_PID" 2>/dev/null
  rm -rf "$WORK"
}
trap cleanup EXIT

fail() {
  echo "WINDOW-OPEN SMOKE FAILED ($CASE): $1"
  echo "--- server log (last 60 lines):"
  tail -n 60 "$SERVER_LOG" 2>/dev/null || true
  if [ -n "$LOG" ]; then
    echo "--- browser log:"
    tail -n 60 "$LOG"
  fi
  exit 1
}

count_requests() {
  grep -c -- "$1" "$SERVER_LOG" 2>/dev/null || true
}

wait_for_report() {
  local needle="$1"
  local tries="${2:-40}"
  local i
  for i in $(seq 1 "$tries"); do
    if grep -q -- "$needle" "$SERVER_LOG" 2>/dev/null; then
      return 0
    fi
    kill -0 "$BROWSER_PID" 2>/dev/null || fail "browser died while waiting for $needle"
    sleep 0.25
  done
  return 1
}

write_page() {
  local name="$1"
  cat > "$WEB/$name"
}

write_page case_a.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>case-a</title>
<style>html,body{margin:0;height:100%}button{width:100%;height:100%;font-size:30px}</style>
<button onclick="openIt()">open</button>
<script>
window.addEventListener('message', (event) => {
  if (event.data === 'a-msg') {
    fetch('/report?case=A&parent=message').catch(() => {});
  }
});
function openIt() {
  const w = window.open('/popup_a.html', '_blank');
  fetch('/report?case=A&nonnull=' + (w ? 'yes' : 'no')).catch(() => {});
  if (w) {
    setTimeout(() => {
      fetch('/report?case=A&closed=' + (w.closed ? 'yes' : 'no')).catch(() => {});
    }, 2500);
  }
}
</script>
HTML

write_page popup_a.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>popup-a</title>
<p>popup a</p>
<script>
fetch('/report?case=A&child=loaded&opener=' + (window.opener ? 'yes' : 'no')).catch(() => {});
if (window.opener) {
  window.opener.postMessage('a-msg', '*');
}
setTimeout(() => { window.close(); }, 600);
</script>
HTML

write_page case_b.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>case-b</title>
<style>html,body{margin:0;height:100%}button{width:100%;height:100%;font-size:30px}</style>
<button onclick="openBlank()">open blank</button>
<script>
function openBlank() {
  const w1 = window.open();
  const w2 = window.open('about:blank');
  fetch('/report?case=B&null=' + (!w1 || !w2 ? 'yes' : 'no')).catch(() => {});
  if (w1) {
    w1.document.write('<!doctype html><title>blank-one</title><p id="b1">one</p>');
    w1.document.close();
    fetch('/report?case=B&w1wrote=' + (w1.document.getElementById('b1') ? 'yes' : 'no')).catch(() => {});
    w1.location = '/blank_one.html';
  }
  if (w2) {
    w2.document.write('<!doctype html><title>blank-two</title><p id="b2">two</p>');
    w2.document.close();
    fetch('/report?case=B&w2wrote=' + (w2.document.getElementById('b2') ? 'yes' : 'no')).catch(() => {});
    w2.location = '/blank_two.html';
  }
}
</script>
HTML

write_page blank_one.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>blank-one-target</title>
<script>fetch('/report?case=B&one=loaded&opener=' + (window.opener ? 'yes' : 'no')).catch(() => {});</script>
<p>blank one target</p>
HTML

write_page blank_two.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>blank-two-target</title>
<script>fetch('/report?case=B&two=loaded&opener=' + (window.opener ? 'yes' : 'no')).catch(() => {});</script>
<p>blank two target</p>
HTML

write_page case_c.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>case-c</title>
<style>html,body{margin:0;height:100%}a{display:block;width:100%;height:100%;font-size:30px}</style>
<a href="/get_target.html" target="_blank">open GET</a>
HTML

write_page get_target.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>get-target</title>
<script>fetch('/report?case=C&target=loaded').catch(() => {});</script>
<p>get target</p>
HTML

write_page case_d.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>case-d</title>
<style>html,body{margin:0;height:100%}button{width:100%;height:100vh;font-size:30px}</style>
<form action="/submit" method="POST" target="_blank">
<input type="hidden" name="alpha" value="one">
<input type="hidden" name="beta" value="two">
<button type="submit">send POST</button>
</form>
<script>document.cookie = 'axys_smoke=1; path=/';</script>
HTML

write_page post-result.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>post-result</title>
<script>fetch('/report?case=D&target=loaded').catch(() => {});</script>
<p>post result</p>
HTML

write_page case_e_link.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>case-e-link</title>
<style>html,body{margin:0;height:100%}a{display:block;width:100%;height:100%;font-size:30px}</style>
<a href="/noopener_link.html" target="_blank" rel="noopener">noopener link</a>
HTML

write_page case_e_js.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>case-e-js</title>
<style>html,body{margin:0;height:100%}button{width:100%;height:100%;font-size:30px}</style>
<button onclick="openNoopener()">noopener js</button>
<script>
function openNoopener() {
  const w = window.open('/noopener_js.html', '_blank', 'noopener');
  fetch('/report?case=E&jsreturn=' + (w === null ? 'null' : 'nonnull')).catch(() => {});
}
</script>
HTML

write_page noopener_link.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>noopener-link</title>
<script>fetch('/report?case=E&link=loaded&opener=' + (window.opener ? 'yes' : 'no')).catch(() => {});</script>
<p>noopener link target</p>
HTML

write_page noopener_js.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>noopener-js</title>
<script>fetch('/report?case=E&js=loaded&opener=' + (window.opener ? 'yes' : 'no')).catch(() => {});</script>
<p>noopener js target</p>
HTML

write_page case_f_nogesture.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>case-f-nogesture</title>
<script>
window.open('/ungestured.html', '_blank');
fetch('/report?case=F&nogesture=attempted').catch(() => {});
</script>
<p>no gesture popup attempt</p>
HTML

write_page ungestured.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>ungestured</title>
<script>fetch('/report?case=F&ungestured=loaded').catch(() => {});</script>
<p>must never load</p>
HTML

write_page case_f_same.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>case-f-same</title>
<style>html,body{margin:0;height:100%}button{width:100%;height:100%;font-size:30px}</style>
<button onclick="openSame()">open same URL twice</button>
<script>
function openSame() {
  const a = window.open('/same.html', '_blank');
  const b = window.open('/same.html', '_blank');
  fetch('/report?case=F&same_windows=' + (a ? 'yes' : 'no') + ',' + (b ? 'yes' : 'no')).catch(() => {});
}
</script>
HTML

write_page same.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>same URL</title>
<script>fetch('/report?case=F&same=loaded').catch(() => {});</script>
<p>same url target</p>
HTML

write_page case_f_spam.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>case-f-spam</title>
<style>html,body{margin:0;height:100%}button{width:100%;height:100%;font-size:30px}</style>
<button onclick="spam()">open five windows</button>
<script>
function spam() {
  for (let i = 0; i < 5; i++) {
    window.open('/spam-' + i + '.html', '_blank');
  }
  fetch('/report?case=F&spam=attempted').catch(() => {});
}
</script>
HTML

for i in 0 1 2 3 4; do
  write_page "spam-$i.html" <<HTML
<!doctype html><meta charset="utf-8"><title>spam-$i</title>
<script>fetch('/report?case=F&spam=loaded').catch(() => {});</script>
<p>spam target $i</p>
HTML
done

python3 "$HERE/window-open-server.py" "$WEB" "$WORK/port" > "$SERVER_LOG" 2>&1 &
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
  echo "WINDOW-OPEN SMOKE: server failed to start"
  cat "$SERVER_LOG"
  exit 1
fi

launch_browser() {
  CASE="$1"
  local page="$2"
  local profile="$WORK/profile-$CASE"

  LOG="$WORK/browser-$CASE.log"
  WID=""

  XDG_CONFIG_HOME="$profile/config" XDG_DATA_HOME="$profile/data" XDG_CACHE_HOME="$profile/cache" \
    setsid timeout -s TERM 45 ./target/debug/axysbrowser "http://127.0.0.1:$PORT/$page" \
    > "$LOG" 2>&1 &
  BROWSER_PID=$!

  local i
  for i in $(seq 1 120); do
    sleep 0.1
    kill -0 "$BROWSER_PID" 2>/dev/null || fail "browser died before its window appeared"
    WID=$(xdotool search --onlyvisible --class axysbrowser 2>/dev/null | head -1)
    [ -n "$WID" ] && break
  done
  [ -n "$WID" ] || fail "no browser window appeared"

  xdotool windowfocus "$WID" 2>/dev/null || true

  read -r WIN_X WIN_Y WIN_W WIN_H < <(
    xdotool getwindowgeometry --shell "$WID" |
      awk -F= '/^X=/{x=$2} /^Y=/{y=$2} /^WIDTH=/{w=$2} /^HEIGHT=/{h=$2} END{print x, y, w, h}'
  )
  [ -n "${WIN_H:-}" ] && [ "$WIN_H" -gt 0 ] || fail "could not read window geometry"

  # Let the local page finish loading before any real click.
  sleep 2
}

click_center() {
  xdotool mousemove $((WIN_X + WIN_W / 2)) $((WIN_Y + WIN_H / 2)) click 1
}

stop_browser() {
  kill -0 "$BROWSER_PID" 2>/dev/null || fail "browser died during the case"

  if grep -q "Gtk-CRITICAL" "$LOG"; then
    fail "CRITICAL GTK errors in the browser log"
  fi
  if [ "$STRICT" = 1 ] && grep -Eq "WebKit sandbox unavailable|sandbox disabled" "$LOG"; then
    fail "strict mode fell back to no sandbox"
  fi

  kill -TERM -- "-$BROWSER_PID" 2>/dev/null
  sleep 0.5
  kill -KILL -- "-$BROWSER_PID" 2>/dev/null
  wait "$BROWSER_PID" 2>/dev/null
  BROWSER_PID=""
}

# A. window.open from a real click: one tab, opener, message, close.
launch_browser A case_a.html
click_center
wait_for_report "REPORT case=A&nonnull=yes" || fail "window.open returned null"
wait_for_report "REPORT case=A&child=loaded&opener=yes" || fail "popup did not load with window.opener"
wait_for_report "REPORT case=A&parent=message" || fail "child message never reached the opener"
wait_for_report "REPORT case=A&closed=yes" || fail "window.closed did not become true after child close"
[ "$(count_requests 'GET /popup_a.html')" = 1 ] || fail "one window.open did not open exactly one popup tab"
stop_browser

# B. window.open() and window.open("about:blank") with document writes and navigation.
launch_browser B case_b.html
click_center
wait_for_report "REPORT case=B&null=no" || fail "window.open() returned null"
wait_for_report "REPORT case=B&w1wrote=yes" || fail "window.open() document was not writable"
wait_for_report "REPORT case=B&w2wrote=yes" || fail "about:blank document was not writable"
wait_for_report "REPORT case=B&one=loaded&opener=yes" || fail "window.open() did not navigate with opener"
wait_for_report "REPORT case=B&two=loaded&opener=yes" || fail "about:blank did not navigate with opener"
[ "$(count_requests 'GET /blank_one.html')" = 1 ] || fail "first blank window loaded more than once"
[ "$(count_requests 'GET /blank_two.html')" = 1 ] || fail "second blank window loaded more than once"
stop_browser

# C. GET link with target="_blank".
launch_browser C case_c.html
click_center
wait_for_report "REPORT case=C&target=loaded" || fail "GET target=_blank did not open the target"
[ "$(count_requests 'GET /get_target.html')" = 1 ] || fail "GET target=_blank loaded more than once"
stop_browser

# D. POST form with target="_blank": method, body, Content-Type, cookie and redirect.
launch_browser D case_d.html
click_center
wait_for_report "POST_CHECK body=ok type=ok cookie=ok" || fail "POST target=_blank lost method, body, Content-Type or cookie"
wait_for_report "REPORT case=D&target=loaded" || fail "POST redirect target did not render in the new tab"
[ "$(count_requests 'POST_RECEIVED path=/submit')" = 1 ] || fail "POST /submit was not received exactly once"
[ "$(count_requests 'GET /submit')" = 0 ] || fail "POST target=_blank sent a GET instead"
[ "$(count_requests 'GET /post-result.html')" = 1 ] || fail "POST redirect target loaded more than once"
stop_browser

# E1. rel="noopener" link.
launch_browser E_link case_e_link.html
click_center
wait_for_report "REPORT case=E&link=loaded&opener=no" || fail "rel=noopener child saw an opener or did not load"
[ "$(count_requests 'GET /noopener_link.html')" = 1 ] || fail "noopener link opened more than once"
stop_browser

# E2. window.open(..., "noopener").
launch_browser E_js case_e_js.html
click_center
wait_for_report "REPORT case=E&js=loaded&opener=no" || fail "window.open noopener saw an opener or did not load"
wait_for_report "REPORT case=E&jsreturn=" || fail "noopener window.open did not report its return value"
[ "$(count_requests 'GET /noopener_js.html')" = 1 ] || fail "noopener window.open opened more than once"
stop_browser

# F1. Popup without a user gesture is blocked.
launch_browser F_nogesture case_f_nogesture.html
wait_for_report "REPORT case=F&nogesture=attempted" || fail "no-gesture page did not run"
sleep 1.5
[ "$(count_requests 'GET /ungestured.html')" = 0 ] || fail "popup without a user gesture was opened"
grep -q "Blocked popup without a user gesture" "$LOG" || fail "no-gesture popup was not blocked by the popup policy"
stop_browser

# F2. Two genuine openings of the same URL both open.
launch_browser F_same case_f_same.html
click_center
wait_for_report "REPORT case=F&same_windows=yes,yes" || fail "same-URL window.open returned null"
wait_for_report "REPORT case=F&same=loaded" || fail "same-URL popup did not load"
sleep 1.5
[ "$(count_requests 'GET /same.html')" = 2 ] || fail "two genuine same-URL openings did not produce two popup requests"
[ "$(count_requests 'REPORT case=F&same=loaded')" = 2 ] || fail "two genuine same-URL popups did not both load"
stop_browser

# F3. Burst limit caps one gesture that tries to open five tabs.
launch_browser F_spam case_f_spam.html
click_center
wait_for_report "REPORT case=F&spam=attempted" || fail "spam page did not run"
sleep 2
[ "$(count_requests 'GET /spam-')" = 3 ] || fail "burst limit did not cap five open() calls to three tabs"
grep -q "Blocked popup, too many in a short time" "$LOG" || fail "burst limit did not report blocking the extra popups"
stop_browser

if pgrep -x axysbrowser > /dev/null; then
  fail "browser process still running after cleanup"
fi

echo "WINDOW-OPEN SMOKE OK"
