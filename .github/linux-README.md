# axysBrowser @VERSION@ for Linux x86_64

This archive is a per-user installation bundle for axysBrowser @VERSION@.
It is **not** a universal self-contained binary or AppImage: the executable
links dynamically against the system GTK 4 and WebKitGTK 6 libraries.

## Requirements

Runtime dependencies (system packages; installation requires no root access
for AXYS itself, but these libraries must already be installed by the OS):

- GTK 4.10 or newer
- WebKitGTK 6.0 (2.52 or newer) with JavaScriptCoreGTK 6.0
- GLib/GIO, Pangocairo, gdk-pixbuf and a desktop icon theme
- `bubblewrap` (optional, recommended: enables the WebKit sandbox)
- `desktop-file-utils` and `gtk-update-icon-cache` (optional, used to refresh
  the desktop database and icon cache after installation)

Package names on common distributions:

- Ubuntu 24.04 / Debian: `libgtk-4-1 libwebkitgtk-6.0-4 libjavascriptcoregtk-6.0-1 bubblewrap desktop-file-utils libgtk-4-bin`
- Fedora: `gtk4 webkitgtk6.0 javascriptcoregtk6.0 bubblewrap desktop-file-utils`
- Arch Linux: `gtk4 webkitgtk-6.0 bubblewrap desktop-file-utils`

You can inspect the exact shared-library dependencies with `ldd axysbrowser`.

## Install (current user only)

```sh
tar -xzf axysbrowser-@VERSION@-x86_64-linux.tar.gz
cd axysbrowser-@VERSION@-x86_64-linux
./install.sh
```

The installer puts the files here:

- `~/.local/opt/axysbrowser/@VERSION@/axysbrowser` — browser executable
- `~/.local/opt/axysbrowser/@VERSION@/uninstall.sh` — uninstaller
- `${XDG_DATA_HOME:-$HOME/.local/share}/applications/com.axys.axysbrowser.desktop` — desktop entry
- `${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/.../axysbrowser.{svg,png}` — application icons

It runs `update-desktop-database` and `gtk-update-icon-cache` when available,
never uses `sudo` and never edits `mimeapps.list` silently. Existing AXYS user
data and the current default browser are left unchanged.

## Choose axysBrowser as the default browser

After installation AXYS is listed as a browser candidate in GNOME, KDE, XFCE
and other XDG-compliant desktop environments. Choose it explicitly through
your desktop's Default Applications settings, or run:

```sh
./install.sh --set-default
# or:
xdg-settings set default-web-browser com.axys.axysbrowser.desktop
```

## Uninstall

```sh
~/.local/opt/axysbrowser/@VERSION@/uninstall.sh
```

(or run `./uninstall.sh` from the extracted archive). Uninstallation removes
only the AXYS executable/version directory, its desktop entry and its icons.
It keeps `~/.config/axysbrowser`, `~/.local/share/axysbrowser` and
`~/.cache/axysbrowser-cache` (and other profile data).

## Contents

- `axysbrowser` — Linux x86_64 executable
- `com.axys.axysbrowser.desktop.in` — desktop entry template
- `icons/hicolor/...` — axysBrowser icons
- `install.sh` — per-user installer
- `uninstall.sh` — per-user uninstaller
- `README.md` — this file
