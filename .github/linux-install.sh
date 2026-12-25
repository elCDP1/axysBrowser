#!/usr/bin/env bash
# Per-user installer for axysBrowser @VERSION@ (Linux, XDG-compliant).
#
# Installs the browser binary under ~/.local/opt/axysbrowser/@VERSION@/,
# the desktop entry com.axys.axysbrowser.desktop under $XDG_DATA_HOME/applications
# and the axysBrowser icons under $XDG_DATA_HOME/icons/hicolor. No root access
# is needed, existing user data is never touched and the default browser is
# left unchanged unless the user explicitly passes --set-default.
set -euo pipefail

VERSION="@VERSION@"
INSTALL_ROOT="$HOME/.local/opt/axysbrowser"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
INSTALL_DIR="$INSTALL_ROOT/$VERSION"
DESKTOP_ID="com.axys.axysbrowser.desktop"
DESKTOP_DIR="$DATA_HOME/applications"
ICON_ROOT="$DATA_HOME/icons"
SET_DEFAULT=0

usage() {
  cat <<EOF
Usage: ./install.sh [--set-default]

Installs axysBrowser $VERSION for the current user:
  $INSTALL_DIR/axysbrowser
  $DESKTOP_DIR/$DESKTOP_ID
  $ICON_ROOT/hicolor/...

Without --set-default the existing default browser is not changed. Use your
desktop's default applications settings, or re-run with --set-default, to
choose axysBrowser explicitly. User data in ~/.config/axysbrowser,
~/.local/share/axysbrowser and ~/.cache/axysbrowser* is preserved.
EOF
}

while [ $# -gt 0 ]; do
  case "$1" in
    --set-default) SET_DEFAULT=1 ;;
    -h | --help) usage; exit 0 ;;
    *) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
  shift
done

if [ -z "${HOME:-}" ] || [ "${HOME#/}" = "$HOME" ]; then
  echo "install.sh: HOME must be set to an absolute user directory" >&2
  exit 1
fi

SCRIPT_DIR=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
BINARY_SRC="$SCRIPT_DIR/axysbrowser"
TEMPLATE="$SCRIPT_DIR/com.axys.axysbrowser.desktop.in"
UNINSTALL_SRC="$SCRIPT_DIR/uninstall.sh"

for required in "$BINARY_SRC" "$TEMPLATE" "$UNINSTALL_SRC" "$SCRIPT_DIR/icons/hicolor/scalable/apps/axysbrowser.svg"; do
  if [ ! -f "$required" ]; then
    echo "install.sh: archive is incomplete, missing $required" >&2
    exit 1
  fi
done

# Desktop Entry Exec quoting: enclose the executable in double quotes and
# escape the quoting specials (", `, $, \) and then the string-level backslash
# escape, as required by the Desktop Entry specification.
desktop_exec_escape() {
  local value=$1 out='' ch i
  for ((i = 0; i < ${#value}; i++)); do
    ch=${value:i:1}
    case "$ch" in
      '\') out+='\\\\' ;;
      '"') out+='\\"' ;;
      '`') out+='\\`' ;;
      '$') out+='\\$' ;;
      *) out+="$ch" ;;
    esac
  done
  printf '%s' "$out"
}

desktop_tryexec_escape() {
  local value=$1 out='' ch i
  for ((i = 0; i < ${#value}; i++)); do
    ch=${value:i:1}
    case "$ch" in
      '\') out+='\\' ;;
      *) out+="$ch" ;;
    esac
  done
  printf '%s' "$out"
}

mkdir -p "$INSTALL_DIR" "$DESKTOP_DIR" "$ICON_ROOT/hicolor"
install -m 0755 "$BINARY_SRC" "$INSTALL_DIR/axysbrowser"
install -m 0755 "$UNINSTALL_SRC" "$INSTALL_DIR/uninstall.sh"

for rel in \
  hicolor/scalable/apps/axysbrowser.svg \
  hicolor/48x48/apps/axysbrowser.png \
  hicolor/128x128/apps/axysbrowser.png \
  hicolor/256x256/apps/axysbrowser.png; do
  if [ -f "$SCRIPT_DIR/icons/$rel" ]; then
    install -Dm644 "$SCRIPT_DIR/icons/$rel" "$ICON_ROOT/$rel"
  fi
done

EXEC_PATH="$INSTALL_DIR/axysbrowser"
EXEC_QUOTED=$(desktop_exec_escape "$EXEC_PATH")
TRYEXEC_QUOTED=$(desktop_tryexec_escape "$EXEC_PATH")
TMP_DESKTOP=$(mktemp "$DESKTOP_DIR/.$DESKTOP_ID.XXXXXX")
cleanup() { rm -f -- "$TMP_DESKTOP"; }
trap cleanup EXIT

while IFS= read -r line || [ -n "$line" ]; do
  case "$line" in
    'Exec=@EXEC@ %U') printf 'Exec="%s" %%U\n' "$EXEC_QUOTED" ;;
    'TryExec=@EXEC@') printf 'TryExec=%s\n' "$TRYEXEC_QUOTED" ;;
    *) printf '%s\n' "$line" ;;
  esac
done <"$TEMPLATE" >"$TMP_DESKTOP"
chmod 0644 "$TMP_DESKTOP"
mv -f -- "$TMP_DESKTOP" "$DESKTOP_DIR/$DESKTOP_ID"
trap - EXIT

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$DESKTOP_DIR" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$ICON_ROOT/hicolor" >/dev/null 2>&1 || true
fi

echo "Installed axysBrowser $VERSION to $INSTALL_DIR"
echo "Desktop entry: $DESKTOP_DIR/$DESKTOP_ID"

if [ "$SET_DEFAULT" = 1 ]; then
  if command -v xdg-settings >/dev/null 2>&1; then
    xdg-settings set default-web-browser "$DESKTOP_ID"
    echo "Requested $DESKTOP_ID as the default web browser."
  else
    echo "xdg-settings was not found; choose axysBrowser in your desktop's default applications settings." >&2
  fi
else
  echo "The current default browser was not changed. Choose axysBrowser in your"
  echo "desktop's default applications settings, or re-run ./install.sh --set-default."
fi
echo "Uninstall with: $INSTALL_DIR/uninstall.sh"
