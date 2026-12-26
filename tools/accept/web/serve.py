# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Local test server: /bundle/* from the unzipped release, /host.html, and one saved draft (PUT /draft)."""
import hashlib, json, mimetypes
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import unquote, urlparse


def serve(bundle, store):
    bundle, store = Path(bundle).resolve(), Path(store)
    store.mkdir(parents=True, exist_ok=True)
    meta, pkg = store / "draft.json", store / "draft.ddcrev"

    class H(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def out(self, code, body=b"", ct="text/plain"):
            self.send_response(code)
            self.send_header("Content-Type", ct)
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            if self.command != "HEAD":
                self.wfile.write(body)

        def do_GET(self):
            p = unquote(urlparse(self.path).path)
            if p == "/host.html":
                return self.out(200, (Path(__file__).parent / "host.html").read_bytes(), "text/html")
            if p == "/draft.json":
                return self.out(200, meta.read_bytes() if meta.exists() else b"null", "application/json")
            if p == "/draft.ddcrev":
                return self.out(200, pkg.read_bytes()) if pkg.exists() else self.out(404)
            if p.startswith("/bundle/"):
                f = (bundle / p[8:]).resolve()
                if bundle in f.parents and f.is_file():
                    ct = {".js": "text/javascript", ".wasm": "application/wasm"}.get(f.suffix) or mimetypes.guess_type(f.name)[0] or "application/octet-stream"
                    return self.out(200, f.read_bytes(), ct)
            self.out(404)

        def do_PUT(self):
            b = self.rfile.read(int(self.headers["Content-Length"]))
            if hashlib.sha256(b).hexdigest() != self.headers.get("x-sha256"):
                return self.out(400)
            pkg.write_bytes(b)
            rid = "99999999-2222-4333-8444-555555555555"
            meta.write_text(json.dumps({"revision_id": rid, "parent_revision_id": None, "updated_at": "2026-01-01T00:00:00Z", "element_count": 1}))
            self.out(200)

        def log_message(self, *a):
            pass

    s = ThreadingHTTPServer(("127.0.0.1", 0), H)
    return s, s.server_address[1]
