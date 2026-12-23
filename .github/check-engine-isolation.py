#!/usr/bin/env python3
"""Fail when engine crates are named outside the engine seam's allowed paths.

Comments and doc comments are ignored so a note about WebKit or Servo never
counts as a dependency. Imports, paths and identifiers that name an engine
crate outside its backend are what this guard is about.
"""

from __future__ import annotations

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
SRC = ROOT / "src"

# Paths relative to the repository root. Each backend may only be named in its
# own module; `engine/mod.rs` is the seam selector and re-exports the chosen
# backend. Windows-only startup code may name Servo when it needs it.
ALLOWED = {
    "webkit6": (
        "src/browser/engine/webkit.rs",
        "src/browser/engine/webkit/",
    ),
    "webkit6_sys": (
        "src/browser/engine/webkit.rs",
        "src/browser/engine/webkit/",
    ),
    "servo": (
        "src/browser/engine/mod.rs",
        "src/browser/engine/servo.rs",
        "src/browser/engine/servo/",
        "src/app/windows.rs",
    ),
}

PATTERNS = {
    name: re.compile(rf"\b{re.escape(name)}\b") for name in ALLOWED
}


def strip_line_comment(line: str) -> str:
    """Return the code part of a Rust line, dropping a `//` comment."""
    # Good enough for this tree: no string literal in it contains `//` before a
    # crate name, and a line whose first non-space is `//` is a comment.
    return line.split("//", 1)[0]


def allowed(relative: str, crate: str) -> bool:
    return any(
        relative == prefix or relative.startswith(prefix)
        for prefix in ALLOWED[crate]
    )


def main() -> int:
    violations: list[str] = []

    for path in sorted(SRC.rglob("*.rs")):
        relative = path.relative_to(ROOT).as_posix()
        for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            code = strip_line_comment(line)
            if not code.strip():
                continue

            for crate, pattern in PATTERNS.items():
                if pattern.search(code) and not allowed(relative, crate):
                    violations.append(f"{relative}:{number}: {crate}: {line.strip()}")

    if violations:
        print("Engine types leaked outside the engine seam:", file=sys.stderr)

        for violation in violations:
            print(f"  {violation}", file=sys.stderr)

        print(
            "Keep engine crates inside src/browser/engine/<backend>*; the rest of "
            "the tree must use crate::browser::engine (docs/branching.md).",
            file=sys.stderr,
        )

        return 1

    print("Engine isolation OK")

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
