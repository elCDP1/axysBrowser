#!/usr/bin/env python3
"""Local server for the window.open / opener / POST target=_blank smoke.

Usage: window-open-server.py DIRECTORY PORT_FILE

Binds an OS-chosen port on 127.0.0.1 and atomically writes it to PORT_FILE.
Test pages beacon their observations to /report?<synthetic markers>; the
server logs those markers and never logs POST bodies, cookies or headers.
POST /submit verifies the synthetic form body, Content-Type and cookie and
answers with a redirect to /post-result.html when they match.
"""

import http.server
import os
import sys
import urllib.parse

directory, port_file = sys.argv[1], sys.argv[2]


def log(line):
    sys.stderr.write(line + "\n")
    sys.stderr.flush()


class Handler(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=directory, **kwargs)

    def log_message(self, fmt, *args):
        log("REQ " + (fmt % args))

    def do_GET(self):
        parsed = urllib.parse.urlsplit(self.path)

        if parsed.path == "/report":
            # Only synthetic test markers travel in the query string.
            log("REPORT " + parsed.query)
            self.send_response(204)
            self.end_headers()
            return

        super().do_GET()

    def do_POST(self):
        parsed = urllib.parse.urlsplit(self.path)

        if parsed.path != "/submit":
            self.send_response(404)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return

        length = int(self.headers.get("Content-Length", "0"))
        body = self.rfile.read(length)
        content_type = self.headers.get("Content-Type", "")
        cookies = [part.strip() for part in self.headers.get("Cookie", "").split(";")]

        body_ok = body == b"alpha=one&beta=two"
        type_ok = (
            content_type.split(";", 1)[0].strip().lower()
            == "application/x-www-form-urlencoded"
        )
        cookie_ok = "axys_smoke=1" in cookies

        log("POST_RECEIVED path=/submit")
        log(
            "POST_CHECK body=%s type=%s cookie=%s"
            % (
                "ok" if body_ok else "bad",
                "ok" if type_ok else "bad",
                "ok" if cookie_ok else "bad",
            )
        )

        if body_ok and type_ok and cookie_ok:
            self.send_response(303)
            self.send_header("Location", "/post-result.html")
        else:
            self.send_response(400)
        self.send_header("Content-Length", "0")
        self.end_headers()


server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)

tmp = port_file + ".tmp"
with open(tmp, "w") as out:
    out.write(str(server.server_address[1]))
os.replace(tmp, port_file)

server.serve_forever()
