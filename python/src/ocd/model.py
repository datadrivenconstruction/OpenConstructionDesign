# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Model queries as rows: dicts keyed by column, ready for pandas.DataFrame or csv.DictWriter."""
from __future__ import annotations

from typing import Any, Iterable, Iterator, Protocol


class _Invoker(Protocol):
    def invoke(self, tool: str, /, **args: Any) -> Any: ...


def table_rows(reply: Any) -> list[dict[str, Any]]:
    """`{cols, rows}` (query_elements, page) as dicts; a list of dicts passes through."""
    if isinstance(reply, list):
        return [r if isinstance(r, dict) else {"value": r} for r in reply]
    if not isinstance(reply, dict):
        return []
    cols = reply.get("cols") or reply.get("columns") or reply.get("head")
    rows = reply.get("rows")
    if rows is None and isinstance(reply.get("table"), dict):
        return table_rows(reply["table"])
    if rows is None:
        return []
    out = []
    for r in rows:
        if isinstance(r, dict):
            out.append(r)
        elif isinstance(r, list) and cols:
            names = [str(c) for c in cols]
            row = {names[i] if i < len(names) else f"col{i}": v for i, v in enumerate(r)}
            out.append(row)
        else:
            out.append({"value": r})
    return out


def iter_rows(client: _Invoker, filter: str, fields: list[str] | None = None, *,
              page_size: int = 200) -> Iterator[dict[str, Any]]:
    """Every element the filter finds, page by page through the frozen set the first query made."""
    reply = client.invoke("query_elements", filter=filter, fields=fields, limit=page_size)
    seen = 0
    while True:
        rows = table_rows(reply)
        yield from rows
        seen += len(rows)
        nxt = reply.get("next") if isinstance(reply, dict) else None
        if not nxt or not rows:
            return
        set_id = str(nxt).split("@", 1)[0]
        reply = client.invoke("page", set=set_id, cursor=str(nxt))


def group_rows(reply: Any) -> list[dict[str, Any]]:
    """`quantities` groups (or any `{groups: [...]}`) as flat rows."""
    if isinstance(reply, dict) and isinstance(reply.get("groups"), list):
        return [g for g in reply["groups"] if isinstance(g, dict)]
    return table_rows(reply)


def to_dataframe(rows: Iterable[dict[str, Any]]) -> Any:
    """A pandas DataFrame when pandas is installed (pip install ocd[pandas]), else the list of rows."""
    rows = list(rows)
    try:
        import pandas as pd
    except ImportError:
        return rows
    return pd.DataFrame(rows)
