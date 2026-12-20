# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Python client for OpenConstructionDesign: every editor command as a typed method.

    import ocd
    c = ocd.connect()                      # the running editor (DDC_MCP_PORT, DDC_MCP_TOKEN)
    c = ocd.Client.serve("house.ddc")      # or a headless ddc tool serve, no window
    df = c.dataframe("category=wall", ["name", "length"])
"""
from __future__ import annotations

__version__ = "0.1.0"

from ._tools import COMMANDS, REGISTRY_VERSION  # noqa: E402
from .client import AsyncClient, Client, Server, find_ddc  # noqa: E402
from .edit import ChangeSet, Ops  # noqa: E402
from .errors import ConnectionFailed, OcdError, ProtocolError, ToolError  # noqa: E402
from .export import export_ifc, export_schedule, quantities_rows  # noqa: E402
from .model import group_rows, iter_rows, table_rows, to_dataframe  # noqa: E402


def connect(port: int | None = None, token: str | None = None, **kw: object) -> Client:
    """A client for the editor's MCP server (Settings > AI > MCP server shows port and token)."""
    return Client(port, token, **kw)  # type: ignore[arg-type]


__all__ = [
    "AsyncClient", "COMMANDS", "ChangeSet", "Client", "ConnectionFailed", "OcdError", "Ops", "ProtocolError",
    "REGISTRY_VERSION", "Server", "ToolError", "connect", "export_ifc", "export_schedule", "find_ddc",
    "group_rows", "iter_rows", "quantities_rows", "table_rows", "to_dataframe",
]
