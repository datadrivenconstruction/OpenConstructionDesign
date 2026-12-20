# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""MCP over Streamable HTTP, current revision: stateless requests, metadata in body and headers."""
from __future__ import annotations

import http.client
import json
from dataclasses import dataclass, field
from typing import Any

from . import __version__
from .errors import ConnectionFailed, ProtocolError, ToolError

PROTOCOL = "2026-07-28"
FENCE_KEY = "untrusted"


@dataclass
class Endpoint:
    port: int
    token: str = field(repr=False)
    host: str = "127.0.0.1"
    path: str = "/mcp"
    timeout: float = 180.0
    client_name: str = "ocd-python"

    def meta(self) -> dict[str, Any]:
        return {
            "io.modelcontextprotocol/protocolVersion": PROTOCOL,
            "io.modelcontextprotocol/clientInfo": {"name": self.client_name, "version": __version__},
            "io.modelcontextprotocol/clientCapabilities": {},
        }


def request_bytes(ep: Endpoint, method: str, params: dict[str, Any], rid: int) -> tuple[bytes, dict[str, str]]:
    params = dict(params)
    params["_meta"] = ep.meta()
    body = json.dumps({"jsonrpc": "2.0", "id": rid, "method": method, "params": params}).encode()
    headers = {
        "Host": f"{ep.host}:{ep.port}",
        "Authorization": f"Bearer {ep.token}",
        "Content-Type": "application/json",
        "Accept": "application/json, text/event-stream",
        "MCP-Protocol-Version": PROTOCOL,
        "Mcp-Method": method,
    }
    if method == "tools/call":
        headers["Mcp-Name"] = params["name"]
    return body, headers


def post(ep: Endpoint, method: str, params: dict[str, Any], rid: int = 1) -> dict[str, Any]:
    """One JSON-RPC request on a fresh connection; the `result` object or an exception."""
    body, headers = request_bytes(ep, method, params, rid)
    try:
        conn = http.client.HTTPConnection(ep.host, ep.port, timeout=ep.timeout)
        try:
            conn.request("POST", ep.path, body=body, headers=headers)
            resp = conn.getresponse()
            status, data = resp.status, resp.read()
        finally:
            conn.close()
    except OSError as e:
        raise ConnectionFailed(f"no editor at {ep.host}:{ep.port}: {e}") from e
    return parse_response(status, data)


def parse_response(status: int, data: bytes) -> dict[str, Any]:
    if status == 401:
        raise ConnectionFailed("the token was refused (401): copy it again from the editor's settings")
    if status == 429:
        raise ProtocolError(429, "too many requests: slow down")
    if not data:
        raise ProtocolError(status, f"empty reply with HTTP {status}")
    try:
        msg = json.loads(data)
    except ValueError as e:
        raise ProtocolError(status, f"reply is not JSON: {data[:200]!r}") from e
    if "error" in msg:
        err = msg["error"] or {}
        raise ProtocolError(err.get("code", status), err.get("message", "error"))
    if status != 200 or "result" not in msg:
        raise ProtocolError(status, f"unexpected reply: {str(msg)[:200]}")
    return msg["result"]


def unfence(text: str) -> Any:
    """The server wraps every answer as {"untrusted": "data", ...}; plain text comes back as `text`."""
    try:
        v = json.loads(text)
    except ValueError:
        return text
    if isinstance(v, dict) and v.get(FENCE_KEY) == "data":
        v = {k: x for k, x in v.items() if k != FENCE_KEY}
        if set(v) == {"text"}:
            inner = v["text"]
            try:
                parsed = json.loads(inner)
            except (ValueError, TypeError):
                return inner
            return parsed if isinstance(parsed, (dict, list)) else inner
    return v


def tool_result(name: str, result: dict[str, Any]) -> Any:
    """The answer of a tools/call result, or ToolError with the typed refusal."""
    content = result.get("content") or []
    texts = [c.get("text", "") for c in content if c.get("type") == "text"]
    images = [c for c in content if c.get("type") == "image"]
    value = unfence(texts[0]) if texts else None
    if result.get("isError"):
        refused = (result.get("structuredContent") or {}).get("refused") or {}
        if not refused and isinstance(value, dict):
            refused = value.get("refused") or value
        raise ToolError.from_refusal(name, refused, value)
    if images:
        if isinstance(value, dict):
            value = {**value, "_images": images}
        else:
            value = {"text": value, "_images": images}
    return value
