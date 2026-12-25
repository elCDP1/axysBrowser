---
name: windows-installer
description: "Use when working on Windows packaging, the Inno Setup graphical wizard, Default Programs candidate registration, installer smoke tests, or installer documentation/metadata in axysBrowser."
---

# Windows installer and wizard

Read `.agents/context/windows-installer.md` first.

## Guardrails
- The graphical wizard is a project requirement. Keep standard Inno Setup pages (Welcome, License, Destination, Start Menu folder, Tasks, Ready, Installing, Completed); do not redesign visuals/styles without an explicit request.
- Per-user only: `PrivilegesRequired=lowest`, HKCU writes only, default `%LOCALAPPDATA%\Programs\axysBrowser`. Register axysBrowser as a **candidate** under RegisteredApplications/Capabilities/ProgIDs; never write `UserChoice` or silently change the default.
- Preserve README/LICENSE/NOTICE and needed GTK runtime files (`gdbus.exe`, DLLs, pixbuf loaders, schemas, Adwaita icons, ANGLE libs) in staging; ZIP and setup share one payload.
- Current scripts truly install/use Inno Setup **7.1.1** (`install-inno.ps1`, `axysbrowser.iss`, `package-windows.sh`). CI/release log labels and README/CONTRIBUTING/docs still say 6.7.4: pending stale metadata, not permission to downgrade the scripts.
- `.github/installer-smoke-windows.ps1` references missing `docs/windows-installer-wizard-checklist.md`; manual wizard/Default Apps verification is still required. Local installer files are untracked/modified user work; never overwrite or discard them.

## Workflow
1. Read the relevant scripts before editing; keep `--no-installer` and `--iscc` local paths working.
2. For packaging changes, preserve one verified staging tree, checksum sidecars, and failure on missing payload/startup smoke.
3. Installer smoke is destructive by design: run only on a clean disposable runner/account with `python`, never on a real profile with axysBrowser installed. It checks clean install, shortcuts, HKCU registration, URL delivery/forwarding, upgrade, UserChoice untouched, and uninstall preserving user data.
4. Manual wizard checklist must cover both English/Spanish wizard pages, tasks, default/custom per-user paths, optional launch/Default Apps buttons (Win10 vs Win11 URI), candidate listing in Settings, cancel before install, upgrade, and uninstall; see context doc for the full list.
5. Report what was actually verified on Windows; CI logs cannot prove visual wizard UI.
