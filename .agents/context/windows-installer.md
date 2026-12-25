# Windows installer and wizard

## Requirement
A graphical Windows installer (wizard) is a project requirement, alongside the portable ZIP. The standard Inno Setup wizard pages must remain (Welcome, License Agreement, Destination, Start Menu folder, Tasks, Ready, Installing, Completed). The approved visual design applies to the app; do not redesign installer pages/styles without an explicit requirement.

## Files (all local uncommitted work at audit time unless noted)
- `.github/axysbrowser.iss` — Inno Setup script (untracked locally).
- `.github/install-inno.ps1` — downloads/verifies/installs pinned Inno Setup (untracked locally).
- `.github/installer-smoke-windows.ps1` — silent install/upgrade/uninstall smoke (untracked locally).
- `.github/package-windows.sh` — stages payload, builds ZIP and setup EXE (modified locally).
- `.github/workflows/ci.yml`, `.github/workflows/release.yml` — installer build/smoke steps (modified locally; metadata pending).

## Current implementation facts
- Compiler: Inno Setup **7.1.1** in `.github/install-inno.ps1` (URL `https://github.com/jrsoftware/issrc/releases/download/is-7_1_1/innosetup-7.1.1-x64.exe`, SHA-256 `8a5a6711c3766a6e5fb74f280ba0e3551e719ce94538d901fdbd1f8f9920b3f0`, signer `CN=Pyrsys B.V.`; script verifies hash + Authenticode and installs per-user under `%LOCALAPPDATA%\Programs\Inno Setup 7`).
- `.github/axysbrowser.iss` header says Inno Setup 7.1.1; `package-windows.sh` searches Inno setup 7 paths first (then a legacy Inno 6 path), and accepts `--iscc FILE` or `--no-installer`.
- Per-user setup: `PrivilegesRequired=lowest`, no HKLM writes, default dir `{localappdata}\Programs\axysBrowser`, `AppId={{8F7D0C1E-3A4B-4F6E-9C2D-5B7A9E1F4C3A}`, x64-compatible, LZMA2/max, `WizardStyle=modern`, English and Spanish languages.
- Wizard: `DisableWelcomePage=no`, `DisableDirPage=no`, Start Menu folder page disabled (`DisableProgramGroupPage=yes`); tasks: Start Menu shortcut (checked), Desktop shortcut (unchecked); optional launch axysBrowser when Setup finishes (checked); optional unchecked Default Apps settings shortcut after setup.
- Default Programs model: writes candidate registration only in HKCU: `Software\axysBrowser`, `Software\RegisteredApplications\axysBrowser`, `Software\axysBrowser\Capabilities` (ApplicationName/Description/Icon, URLAssociations http/https, FileAssociations .htm/.html/.xhtml/.xht), and application-specific ProgIDs `axysBrowserURL` and `axysBrowserHTML` with quoted `"<app>\axysbrowser.exe" "%1"`. It never writes `UserChoice`; Windows keeps the user's default choice.
- Default Apps page: Windows 11 uses `ms-settings:defaultapps?registeredAppUser=axysBrowser`; older Windows uses `ms-settings:defaultapps` (`IsWindows11OrNewer` checks build >= 22000). Both are unchecked post-install options.
- Uninstall: removes AXYS files/shortcuts/HKCU keys created by setup, preserves user profile data (`%APPDATA%\axysbrowser`, `%LOCALAPPDATA%\axysbrowser`); installer smoke verifies this; `SHChangeNotify` refreshes shell associations on install/uninstall.
- Payload staging (`package-windows.sh`): stages exe, GTK DLLs, GLib `gdbus.exe` (with retry helper), gdk-pixbuf loaders, compiled GLib schemas, Adwaita icons, ANGLE `libEGL.dll`/`libGLESv2.dll`, `README.md`, `LICENSE`, `NOTICE`; staging root defaults to `target/package/stage`; ZIP and setup EXE use the same verified staging payload; launcher smoke runs from a disposable copy; kills process tree with `taskkill /T /F`; writes `.sha256` sidecars. Setup EXE name: `axysbrowser-<version>-x86_64-windows-setup.exe`.
- Smoke covers: setup + SHA-256 sidecar; clean silent per-user install (no elevation; HKCU); payload/docs/shortcuts; HKCU registration and quoted commands; cold launch HTTP load; second-launch URL forwarding; registered open command; profile preservation across upgrade; `UserChoice` untouched; uninstall removes only AXYS artifacts while unrelated keys/data survive. Must run only on a clean disposable runner/user, never a real profile with axysBrowser installed; needs `python` on PATH.

## Verified pending issues (do not silently ignore)
1. **Version metadata mismatch:** scripts/ISS say Inno Setup 7.1.1, but `.github/workflows/ci.yml` and `.github/workflows/release.yml` step names/log line say 6.7.4, and `README.md`, `CONTRIBUTING.md`, `docs/porting/windows-servo.md` still document 6.7.4. Align them when the allowed scope includes those files (CI/release echo and docs are stale; actual installed script is 7.1.1).
2. **Missing manual checklist:** `.github/installer-smoke-windows.ps1` points to `docs/windows-installer-wizard-checklist.md`, which does not exist. Silent smoke does not prove wizard UI or the Default Apps page.
3. **Wizard UI not automated:** the visual wizard pages and Windows Default Apps settings page require manual verification (see checklist below).
4. Local installer files are untracked/modified user work; do not overwrite them casually.

## Manual wizard checklist (to be saved at `docs/windows-installer-wizard-checklist.md` when allowed)
Run on clean Windows 10 and Windows 11 test accounts/profiles:
- Setup starts without UAC elevation and shows Welcome → License → Destination → Start Menu folder → Tasks → Ready → Installing → Completed (English and Spanish).
- Destination defaults to `%LOCALAPPDATA%\Programs\axysBrowser`; a custom per-user path works; no HKLM writes.
- Task toggles: Start Menu shortcut checked by default, Desktop unchecked; both match chosen tasks; optional launch axysBrowser works; Default Apps option is unchecked and opens the correct page (`registeredAppUser` on Win11, generic page on Win10).
- axysBrowser appears as a browser candidate in Settings → Default apps; choosing it sets `UserChoice`; setup itself never sets/changes `UserChoice`.
- Cancel before install leaves no partial AXYS files/keys.
- Upgrade over an existing install keeps default choice and profile data.
- Uninstall removes AXYS install files, shortcuts and HKCU keys created by setup, preserves `%APPDATA%\axysbrowser` and `%LOCALAPPDATA%\axysbrowser`, and leaves unrelated registry values intact.
