# Security policy

axysBrowser is a small, privacy-first browser: the goal is to show the web
with as little data leaving the machine as possible, not to sandbox untrusted
native code. WebKitGTK renders on Linux and Servo renders on Windows; this
project owns the policy layer (popups, permissions, downloads, storage,
external schemes). That layer is complete on Linux and partial on Windows: the
Windows build denies permission requests, blocks popups it cannot police, has
no download handler, and accepts the cookie, tracking-prevention and
private-window settings without being able to apply them (see **Platform gaps
on Windows** below).

## Reporting a vulnerability

Please **do not open a public issue** for a security problem.

Use GitHub's private reporting flow:
[Security advisories](https://github.com/elCDP1/axysBrowser/security/advisories/new).

Include the version (`axysBrowser <version>` in *axys://about*), the steps to
reproduce, and what an attacker gains. You can expect an initial reply within
a week; fixes ship as patch releases.

## What is in scope

- Permission prompts bypassed or attributed to the wrong origin.
- Popups, dialogs or external-scheme launches that fire without a gesture or
  beyond their limits.
- Download filenames escaping the chosen directory, or files written outside
  it.
- Private-window data (history, cookies, permissions) reaching disk or a
  normal window.
- Credentials, tokens or full URLs leaking into logs or the journal.
- Clipboard reads or writes without the configured gate.
- Internal pages (`axys://…`) injecting unescaped page data.

## What is out of scope

- Vulnerabilities in WebKitGTK, Servo, GTK or the GPU stack (ANGLE on
  Windows): report those upstream (the engine ones affect every browser built
  on that engine).
- A compromised local account, malicious extensions (there is no extension
  system) or physical access.
- Sites knowing their own data: a site always sees what you type into it.

## Privacy defaults

On Linux, with WebKitGTK:

- Third-party cookies blocked by default; ITP on.
- Per-origin permission prompts, remembered only when asked.
- Clipboard reads prompt per origin (the "allow without asking" setting never
  covers hostless pages); clipboard writes need a user gesture.
- `mailto:`/`tel:`/`sms:` links open the desktop app; every other external
  scheme asks first, and none can launch without a gesture.
- Private windows use an ephemeral session and an in-memory permission store.
- Logs keep only scheme, host and port — never paths, queries or credentials.

## Platform gaps on Windows

Servo 0.7 is one engine with one profile and no embedder policy API, so the
Windows build is honest about what it cannot do instead of pretending:

- **Private windows are not isolated.** They open, but they share the single
  profile's cookie jar, cache and site data with normal windows.
- **The cookie-policy and ITP settings are accepted and ignored.**
  Third-party cookies are not blocked, because the engine exposes no accept
  policy, and the Settings page still reads back what was chosen.
- **Permission requests are denied, not prompted.** A site asking for the
  camera, geolocation or notifications gets a refusal; there is no store to
  remember an answer in.
- **There is no download handling.** No download can be started from a page,
  so the filename-escape class of bug cannot occur on this backend.
- **Clipboard reads are not gated by origin** on this backend.
- **Log redaction and the external-scheme rule still apply**: both are shared
  code, not engine features, so `mailto:`/`tel:`/`sms:` still ask first and
  need a gesture, and logs still keep only scheme, host and port.

Each of these is listed in `docs/porting/windows-servo.md`; a Windows build
that behaves differently from this section is a documentation bug.
