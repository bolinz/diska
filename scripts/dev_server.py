#!/usr/bin/env python3
from __future__ import annotations

import mimetypes
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlparse


ROOT = Path(__file__).resolve().parents[1]
SRC_DIR = ROOT / "src"


class DiskaDevHandler(SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=str(SRC_DIR), **kwargs)

    def end_headers(self):
        self.send_header("Cache-Control", "no-store, no-cache, must-revalidate, max-age=0")
        self.send_header("Pragma", "no-cache")
        self.send_header("Expires", "0")
        super().end_headers()

    def do_GET(self):
        route = urlparse(self.path).path
        if route in {"/", "/index.html"}:
            self.path = "/index.html"
        elif route == "/main.js":
            self.path = "/main.js"
        elif route == "/styles/app.css":
            self.path = "/styles/app.css"
        return super().do_GET()

    def guess_type(self, path):
        if path.endswith(".js"):
            return "text/javascript; charset=utf-8"
        if path.endswith(".css"):
            return "text/css; charset=utf-8"
        guessed, _ = mimetypes.guess_type(path)
        return guessed or "application/octet-stream"


def main() -> int:
    server = ThreadingHTTPServer(("127.0.0.1", 4173), DiskaDevHandler)
    print("Diska dev server listening on http://127.0.0.1:4173")
    server.serve_forever()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
