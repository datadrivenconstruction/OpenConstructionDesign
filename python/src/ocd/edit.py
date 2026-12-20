# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Element edits as one reviewable change: a ChangeSet groups writes, `Ops` builds an ops envelope.

    with ocd.ChangeSet(c, "Raise parapets") as cs:
        c.elem_set(title="Parapet", ref="wall:12", name="height", value=1.1)
    # committed on success, aborted when the block raises

    ops = ocd.Ops("Move doors", why="fire exit width")
    ops.group("g1", "Doors", [op, ...])   # op objects as in docs/schema/ops.v1.json
    ops.dry_run(c)                        # ops_dry_run: what would change, nothing written
    ops.propose(c)                        # ops_propose: a draft the person applies
"""
from __future__ import annotations

from typing import Any

from .errors import ToolError


class ChangeSet:
    """changeset_begin / commit / abort around a block of writes."""

    def __init__(self, client: Any, title: str = "", *, atomic: bool = True):
        self.client, self.title, self.atomic = client, title, atomic
        self.handle: str | None = None
        self.result: Any = None

    def __enter__(self) -> "ChangeSet":
        r = self.client.invoke("changeset_begin", title=self.title or None, atomic=self.atomic)
        self.handle = _handle(r)
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        if self.handle is None:
            return
        if exc_type is None:
            self.result = self.client.invoke("changeset_commit", changeset=self.handle)
        else:
            try:
                self.client.invoke("changeset_abort", changeset=self.handle)
            except ToolError:
                pass


def _handle(reply: Any) -> str:
    if isinstance(reply, dict):
        for k in ("changeset", "handle", "id"):
            if isinstance(reply.get(k), str):
                return reply[k]
    if isinstance(reply, str):
        return reply
    raise ToolError("changeset_begin", "failed", f"no changeset handle in {reply!r}")


class Ops:
    """An ops envelope v1: {v, actor, title, why, groups: [{id, title, ops, depends_on}]}."""

    def __init__(self, title: str, *, why: str = "", actor: dict[str, Any] | None = None):
        who = actor or {"kind": "script", "name": "python"}
        self.envelope: dict[str, Any] = {"v": 1, "actor": who, "title": title, "why": why, "groups": []}

    def group(self, gid: str, title: str, ops: list[dict[str, Any]], depends_on: list[str] | None = None) -> "Ops":
        self.envelope["groups"].append({"id": gid, "title": title, "ops": ops, "depends_on": depends_on or []})
        return self

    def dry_run(self, client: Any) -> Any:
        return client.invoke("ops_dry_run", envelope=self.envelope)

    def propose(self, client: Any) -> Any:
        return client.invoke("ops_propose", envelope=self.envelope)
