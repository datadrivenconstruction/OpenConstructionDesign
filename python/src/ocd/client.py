# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Clients: `Client` (blocking) and `AsyncClient` talk to a running editor or to `ddc tool serve`."""
from __future__ import annotations

import asyncio
import itertools
import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path
from typing import Any, Iterator

from . import _wire
from ._tools import ARGS, COMMANDS, AsyncTools, Tools
from .errors import ConnectionFailed, OcdError, ToolError


def _clean(name: str, args: dict[str, Any]) -> dict[str, Any]:
    """Drops unset arguments and checks names locally, so a typo fails before the round trip."""
    a = {k: v for k, v in args.items() if v is not None}
    spec = ARGS.get(name)
    if spec is None:
        return a
    required, allowed = spec
    unknown = sorted(set(a) - allowed)
    if unknown:
        raise ToolError(name, "invalid_args", f"unknown argument(s) {unknown}; allowed: {sorted(allowed)}")
    missing = sorted(required - set(a))
    if missing:
        raise ToolError(name, "invalid_args", f"missing argument(s) {missing}")
    return a


def _endpoint(port: int | None, token: str | None, host: str, timeout: float) -> _wire.Endpoint:
    port = port or int(os.environ.get("DDC_MCP_PORT") or 0)
    token = token or os.environ.get("DDC_MCP_TOKEN") or ""
    if not port:
        raise ConnectionFailed("no port: pass port= or set DDC_MCP_PORT (shown in the editor's MCP settings)")
    if not token:
        raise ConnectionFailed("no token: pass token= or set DDC_MCP_TOKEN (copy it from the editor's MCP settings)")
    return _wire.Endpoint(port=port, token=token, host=host, timeout=timeout)


class Client(Tools):
    """Blocking client. Every registry command is a typed method: `c.query_elements(filter="wall")`.

    Writes from an external client land in a draft the person applies in the editor;
    against `ddc tool serve --out f.ddc` they are applied and saved when the client closes.
    """

    def __init__(self, port: int | None = None, token: str | None = None, *, host: str = "127.0.0.1",
                 timeout: float = 180.0):
        self.endpoint = _endpoint(port, token, host, timeout)
        self._ids = itertools.count(1)
        self._server: Server | None = None

    def _run(self, name: str, args: dict[str, Any]) -> Any:
        a = _clean(name, args)
        res = _wire.post(self.endpoint, "tools/call", {"name": name, "arguments": a}, next(self._ids))
        return _wire.tool_result(name, res)

    def invoke(self, tool: str, /, **args: Any) -> Any:
        """Any command by name; unset (None) arguments are left out."""
        return self._run(tool, args)

    def list_tools(self) -> list[dict[str, Any]]:
        """The server's own tool list (names, descriptions, input schemas)."""
        return _wire.post(self.endpoint, "tools/list", {}, next(self._ids)).get("tools", [])

    def close(self) -> None:
        if self._server is not None:
            srv, self._server = self._server, None
            done = srv.stop()
            if done.get("error"):
                raise OcdError(f"ddc tool serve did not save: {done['error']}")

    def __enter__(self) -> "Client":
        return self

    def __exit__(self, *exc: Any) -> None:
        self.close()

    # helpers that page, shape and save; see ocd.model / ocd.export for the details
    def rows(self, filter: str, fields: list[str] | None = None, *, page_size: int = 200) -> Iterator[dict[str, Any]]:
        from .model import iter_rows
        return iter_rows(self, filter, fields, page_size=page_size)

    def dataframe(self, filter: str, fields: list[str] | None = None) -> Any:
        from .model import to_dataframe
        return to_dataframe(self.rows(filter, fields))

    @classmethod
    def serve(cls, project: str | os.PathLike[str] | None = None, *, out: str | os.PathLike[str] | None = None,
              ddc: str | None = None, timeout: float = 180.0, force: bool = False) -> "Client":
        """Starts `ddc tool serve` (no window) on `project` and connects. `close()` stops it and,
        with `out`, saves every queued write there as one undo step (OcdError if that fails).
        An `out` that exists is refused unless `force`."""
        srv = Server(project, out=out, ddc=ddc, force=force)
        try:
            c = cls(srv.port, srv.token, timeout=timeout)
        except BaseException:
            srv.stop()
            raise
        c._server = srv
        return c


class AsyncClient(AsyncTools):
    """The same methods as `Client`, awaitable: `await c.query_elements(filter="wall")`.

    Requests run on worker threads, so several can be awaited together with asyncio.gather;
    the editor still executes them one after another.
    """

    def __init__(self, port: int | None = None, token: str | None = None, *, host: str = "127.0.0.1",
                 timeout: float = 180.0):
        self._sync = Client(port, token, host=host, timeout=timeout)

    @classmethod
    def from_client(cls, c: Client) -> "AsyncClient":
        a = cls.__new__(cls)
        a._sync = c
        return a

    async def _run(self, name: str, args: dict[str, Any]) -> Any:
        return await asyncio.to_thread(self._sync._run, name, args)

    async def invoke(self, tool: str, /, **args: Any) -> Any:
        return await self._run(tool, args)

    async def list_tools(self) -> list[dict[str, Any]]:
        return await asyncio.to_thread(self._sync.list_tools)

    async def close(self) -> None:
        self._sync.close()

    async def __aenter__(self) -> "AsyncClient":
        return self

    async def __aexit__(self, *exc: Any) -> None:
        await self.close()


def find_ddc(explicit: str | None = None) -> str:
    """The `ddc` command line: argument, DDC_BIN, or PATH."""
    for cand in (explicit, os.environ.get("DDC_BIN"), shutil.which("ddc")):
        if cand and Path(cand).exists():
            return str(cand)
    raise OcdError("ddc not found: install OpenConstructionDesign, put ddc on PATH or set DDC_BIN")


class Server:
    """A headless `ddc tool serve` child process; it ends when we close its stdin."""

    def __init__(self, project: str | os.PathLike[str] | None = None, *, out: str | os.PathLike[str] | None = None,
                 ddc: str | None = None, start_timeout: float = 120.0, force: bool = False):
        self.token = _wire_token()
        cmd = [find_ddc(ddc), "tool", "serve", "--port", "0"]
        if project is not None:
            cmd += ["--project", os.fspath(project)]
        if out is not None:
            cmd += ["--out", os.fspath(out)]
        if force:
            cmd += ["--force"]
        env = {**os.environ, "DDC_MCP_TOKEN": self.token}
        # stderr goes to a file: a pipe nobody reads would stall a chatty server
        self._log = tempfile.TemporaryFile()
        self.proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self._log,
                                     env=env, text=True, encoding="utf-8")
        line = _read_line(self.proc, start_timeout)
        try:
            ready = json.loads(line)
        except ValueError:
            ready = {}
        if not ready.get("ready"):
            self.stop()
            self._log.seek(0)
            err = self._log.read().decode("utf-8", "replace")
            raise OcdError(f"ddc tool serve did not start: {(line or err).strip()[:400]}")
        self.port = int(ready["port"])

    def stop(self, timeout: float = 600.0) -> dict:
        """Closes the server's stdin and waits while it saves; its last line as a dict."""
        p = self.proc
        if p.poll() is None:
            try:
                if p.stdin:
                    p.stdin.close()
                p.wait(timeout=timeout)
            except (OSError, subprocess.TimeoutExpired):
                p.kill()
                p.wait()
        tail = ""
        if p.stdout and not p.stdout.closed:
            tail = p.stdout.read()
            p.stdout.close()
        try:
            done = json.loads(tail.strip().splitlines()[-1]) if tail.strip() else {}
        except ValueError:
            done = {}
        self.done = done
        return done


def _wire_token() -> str:
    import secrets
    return secrets.token_urlsafe(32)


def _read_line(proc: subprocess.Popen[str], timeout: float) -> str:
    import threading
    box: list[str] = []
    t = threading.Thread(target=lambda: box.append(proc.stdout.readline() if proc.stdout else ""), daemon=True)
    t.start()
    t.join(timeout)
    return box[0] if box else ""
