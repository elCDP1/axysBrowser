#!/usr/bin/env bash
# Per-user uninstaller for axysBrowser @VERSION@ (Linux).
#
# Removes only the installed binary/version directory, the AXYS desktop entry
# and the AXYS icons. User data in ~/.config/axysbrowser,
# ~/.local/share/axysbrowser and ~/.cache/axysbrowser* is preserved.
set -euo pipefail

VERSION="@VERSION@"
INSTALL_ROOT="$HOME/.local/opt/axysbrowser"
INSTALL_DIR="$INSTALL_ROOT/$VERSION"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
DESKTOP_ID="com.axys.axysbrowser.desktop"
DESKTOP_DIR="$DATA_HOME/applications"
ICON_ROOT="$DATA_HOME/icons"

if [ -z "${HOME:-}" ] || [ "${HOME#/}" = "$HOME" ]; then
  echo "uninstall.sh: HOME must be set to an absolute user directory" >&2
  exit 1
fi

rm -f -- "$DESKTOP_DIR/$DESKTOP_ID"
rm -f -- \
  "$ICON_ROOT/hicolor/scalable/apps/axysbrowser.svg" \
  "$ICON_ROOT/hicolor/48x48/apps/axysbrowser.png" \
  "$ICON_ROOT/hicolor/128x128/apps/axysbrowser.png" \
  "$ICON_ROOT/hicolor/256x256/apps/axysbrowser.png"
rm -rf -- "$INSTALL_DIR"
rmdir -- "$INSTALL_ROOT" 2>/dev/null || true

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$DESKTOP_DIR" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$ICON_ROOT/hicolor" >/dev/null 2>&1 || true
fi

echo "Removed axysBrowser $VERSION ($INSTALL_DIR and desktop integration)."
echo "User data was preserved (~/.config/axysbrowser, ~/.local/share/axysbrowser, ~/.cache/axysbrowser*)."
