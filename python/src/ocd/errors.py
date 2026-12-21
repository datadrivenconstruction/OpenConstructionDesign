# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Errors: a refused command carries the registry's code; transport faults are apart."""
from __future__ import annotations

from typing import Any


class OcdError(Exception):
    """Base of every error of this package."""


class ConnectionFailed(OcdError):
    """No editor listens, or it refused the token."""


class ProtocolError(OcdError):
    def __init__(self, code: Any, message: str):
        super().__init__(f"{message} ({code})")
        self.code = code


class ToolError(OcdError):
    """A command refused: `code` is one of the registry's error codes (invalid_args, not_found, ...)."""

    def __init__(self, tool: str, code: str, message: str, path: str | None = None,
                 refs: list[str] | None = None, raw: Any = None):
        super().__init__(f"{tool}: {message} [{code}]" + (f" at {path}" if path else ""))
        self.tool, self.code, self.message, self.path = tool, code, message, path
        self.refs = refs or []
        self.raw = raw
        self.hint: str | None = None

    @classmethod
    def from_refusal(cls, tool: str, refused: Any, raw: Any) -> "ToolError":
        if not isinstance(refused, dict):
            return cls(tool, "failed", str(refused or raw), raw=raw)
        code = str(refused.get("code") or "failed")
        message = str(refused.get("error") or refused.get("message") or refused.get("text") or raw)
        e = cls(tool, code, message, refused.get("path"), refused.get("refs"), raw)
        e.hint = refused.get("try")
        return e
