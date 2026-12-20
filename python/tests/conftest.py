# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""A fake MCP endpoint for the offline tests: checks what a strict server checks, answers from a script."""
from __future__ import annotations

import json
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any, Callable

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "src"))

TOKEN = "t" * 32


def fenced(value: Any) -> str:
    text = value if isinstance(value, str) else json.dumps(value)
    return json.dumps({"untrusted": "data", "text": text})


class Fake:
    def __init__(self) -> None:
        self.calls: list[tuple[str, dict[str, Any]]] = []
        self.handlers: dict[str, Callable[[dict[str, Any]], Any]] = {}
        self.bad: list[str] = []

    def on(self, name: str, fn: Callable[[dict[str, Any]], Any]) -> None:
        self.handlers[name] = fn


def make_handler(fake: Fake, port_box: list[int]) -> type[BaseHTTPRequestHandler]:
    class H(BaseHTTPRequestHandler):
        def log_message(self, *a: Any) -> None:
            pass

        def reply(self, status: int, body: Any) -> None:
            data = json.dumps(body).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_POST(self) -> None:
            h = self.headers
            if h.get("Authorization") != f"Bearer {TOKEN}":
                self.send_response(401)
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            msg = json.loads(self.rfile.read(int(h["Content-Length"])))
            p = msg["params"]
            meta = p.get("_meta", {})
            checks = [
                h.get("Host") == f"127.0.0.1:{port_box[0]}",
                h.get("MCP-Protocol-Version") == meta.get("io.modelcontextprotocol/protocolVersion") == "2026-07-28",
                h.get("Mcp-Method") == msg["method"],
                "io.modelcontextprotocol/clientCapabilities" in meta,
                msg["method"] != "tools/call" or h.get("Mcp-Name") == p.get("name"),
            ]
            if not all(checks):
                fake.bad.append(str(checks))
                self.reply(400, {"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32602, "message": "bad headers"}})
                return
            if msg["method"] == "tools/list":
                self.reply(200, {"jsonrpc": "2.0", "id": msg["id"], "result": {"tools": [{"name": "get_context"}]}})
                return
            name, args = p["name"], p.get("arguments", {})
            fake.calls.append((name, args))
            fn = fake.handlers.get(name)
            if fn is None:
                result = {"content": [{"type": "text", "text": fenced({"refused": {"code": "unknown_command"}})}],
                          "isError": True,
                          "structuredContent": {"refused": {"code": "unknown_command", "message": f"no {name}", "try": "list tools"}}}
            else:
                out = fn(args)
                result = {"content": [{"type": "text", "text": fenced(out)}], "isError": False}
            self.reply(200, {"jsonrpc": "2.0", "id": msg["id"], "result": result})

    return H


@pytest.fixture
def fake_server():
    fake = Fake()
    box = [0]
    srv = ThreadingHTTPServer(("127.0.0.1", 0), make_handler(fake, box))
    box[0] = srv.server_address[1]
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    fake.port = box[0]  # type: ignore[attr-defined]
    try:
        yield fake
    finally:
        srv.shutdown()
        srv.server_close()
        assert not fake.bad, fake.bad
