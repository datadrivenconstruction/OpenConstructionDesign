# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Export helpers: files the editor writes, and quantities as rows."""
from __future__ import annotations

from typing import Any

from .model import group_rows


def export_ifc(client: Any, file: str) -> Any:
    """IFC into the project's exports folder; `file` is a plain name ending in .ifc."""
    if not file.lower().endswith(".ifc") or "/" in file or "\\" in file:
        raise ValueError("file must be a plain name ending in .ifc, no folders")
    return client.invoke("export_ifc", file=file)


def export_schedule(client: Any, cat: str, **opts: Any) -> Any:
    """A schedule of one category (columns, group, filter, classification ... as export_schedule takes)."""
    return client.invoke("export_schedule", cat=cat, **opts)


def quantities_rows(client: Any, target: str | None = None, group_by: str = "cat") -> list[dict[str, Any]]:
    """Quantities grouped by cat, type, level, material, use or cost, one row per group."""
    return group_rows(client.invoke("quantities", target=target, group_by=group_by))
