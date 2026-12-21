# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""The client against a fake endpoint: wire format, typed methods, errors, paging, async, edits."""
from __future__ import annotations

import asyncio
import inspect
import json
import subprocess
import sys
from pathlib import Path

import pytest
from conftest import TOKEN

import ocd
from ocd import _tools

ROOT = Path(__file__).resolve().parents[2]
SNAPSHOT = ROOT / "crates" / "ai" / "tests" / "data" / "commands.v1.json"


def client(fake) -> ocd.Client:
    return ocd.Client(fake.port, TOKEN, timeout=10)


def test_generated_methods_match_the_registry_snapshot():
    r = subprocess.run([sys.executable, str(ROOT / "python" / "tools" / "gen_api.py"), "--check"],
                       capture_output=True, text=True)
    assert r.returncode == 0, r.stdout + r.stderr
    reg = json.loads(SNAPSHOT.read_text(encoding="utf-8"))
    ids = {c["id"] for c in reg["commands"]}
    assert ids == set(_tools.COMMANDS)
    for i in ids:
        assert callable(getattr(ocd.Client, i)), i
        assert inspect.iscoroutinefunction(getattr(ocd.AsyncClient, i)), i


def test_required_arguments_are_keyword_only_and_have_no_default():
    sig = inspect.signature(ocd.Client.create_elements)
    for name in ("title", "cat", "items"):
        p = sig.parameters[name]
        assert p.kind is inspect.Parameter.KEYWORD_ONLY and p.default is inspect.Parameter.empty
    assert sig.parameters["level"].default is None


def test_a_typed_call_sends_only_the_set_arguments_with_the_current_revision_headers(fake_server):
    fake_server.on("query_elements", lambda a: {"set": "s1", "total": 1, "cols": ["ref", "type", "lvl"],
                                                 "rows": [["wall:1", "W200", "L0"]]})
    v = client(fake_server).query_elements(filter="category=wall")
    assert fake_server.calls == [("query_elements", {"filter": "category=wall"})]
    assert v["rows"] == [["wall:1", "W200", "L0"]] and "untrusted" not in v


def test_a_refusal_becomes_a_tool_error_with_code_and_hint(fake_server):
    with pytest.raises(ocd.ToolError) as e:
        client(fake_server).invoke("get_context")
    assert e.value.code == "unknown_command" and e.value.hint == "list tools"


def test_wrong_argument_names_fail_before_the_round_trip(fake_server):
    c = client(fake_server)
    with pytest.raises(ocd.ToolError, match="unknown argument"):
        c.invoke("query_elements", filter="wall", colour="red")
    with pytest.raises(ocd.ToolError, match="missing"):
        c.invoke("get_element")
    assert fake_server.calls == []


def test_a_bad_token_is_named(fake_server):
    with pytest.raises(ocd.ConnectionFailed, match="token"):
        ocd.Client(fake_server.port, "x" * 32, timeout=5).get_context()


def test_no_listener_is_a_connection_error():
    with pytest.raises(ocd.ConnectionFailed):
        ocd.Client(1, TOKEN, timeout=2).get_context()


def test_rows_page_through_the_whole_set(fake_server):
    total = 450

    def page(start: int) -> dict:
        end = min(start + 200, total)
        out = {"set": "s7", "total": total, "cols": ["ref", "type", "lvl", "length"],
               "rows": [[f"wall:{i}", "W", "L0", i / 10] for i in range(start, end)]}
        if end < total:
            out["next"] = f"s7@{end}"
        return out

    fake_server.on("query_elements", lambda a: page(0))
    fake_server.on("page", lambda a: page(int(a["cursor"].split("@")[1])))
    rows = list(client(fake_server).rows("category=wall", ["length"]))
    assert len(rows) == total and rows[0] == {"ref": "wall:0", "type": "W", "lvl": "L0", "length": 0.0}
    assert rows[-1]["ref"] == "wall:449"
    assert [n for n, _ in fake_server.calls] == ["query_elements", "page", "page"]


def test_an_empty_model_gives_no_rows(fake_server):
    fake_server.on("query_elements", lambda a: {"set": "s1", "total": 0, "cols": ["ref"], "rows": []})
    assert list(client(fake_server).rows("category=wall")) == []
    df = client(fake_server).dataframe("category=wall")
    assert len(df) == 0


def test_dataframe_has_one_column_per_field(fake_server):
    pd = pytest.importorskip("pandas")
    fake_server.on("query_elements", lambda a: {"set": "s1", "total": 2, "cols": ["ref", "length"],
                                                 "rows": [["wall:1", 5.0], ["wall:2", 3.5]]})
    df = client(fake_server).dataframe("category=wall", ["length"])
    assert isinstance(df, pd.DataFrame) and list(df.columns) == ["ref", "length"]
    assert df["length"].sum() == 8.5


def test_quantities_rows_flatten_groups(fake_server):
    fake_server.on("quantities", lambda a: {"groups": [{"key": "wall", "volume": 3.0}, {"key": "slab", "volume": 9.0}]})
    rows = ocd.quantities_rows(client(fake_server))
    assert [r["key"] for r in rows] == ["wall", "slab"]
    assert fake_server.calls == [("quantities", {"group_by": "cat"})]


def test_async_calls_run_together(fake_server):
    fake_server.on("get_element", lambda a: {"ref": a["ref"]})

    async def main():
        async with ocd.AsyncClient(fake_server.port, TOKEN, timeout=10) as c:
            return await asyncio.gather(*(c.get_element(ref=f"wall:{i}") for i in range(20)))

    out = asyncio.run(main())
    assert [o["ref"] for o in out] == [f"wall:{i}" for i in range(20)]


def test_a_changeset_commits_on_success_and_aborts_on_error(fake_server):
    fake_server.on("changeset_begin", lambda a: {"status": "open", "changeset": "cs1", "atomic": a.get("atomic")})
    fake_server.on("changeset_commit", lambda a: {"status": "committed"})
    fake_server.on("changeset_abort", lambda a: {"status": "aborted"})
    fake_server.on("elem_set", lambda a: {"item": 1, "changes": {"created": 0, "changed": 1, "deleted": 0}})
    c = client(fake_server)
    with ocd.ChangeSet(c, "Parapets") as cs:
        c.elem_set(title="Parapet", ref="wall:1", name="height", value=1.1)
    assert cs.result == {"status": "committed"}
    with pytest.raises(RuntimeError):
        with ocd.ChangeSet(c, "Broken"):
            raise RuntimeError("stop")
    names = [n for n, _ in fake_server.calls]
    assert names == ["changeset_begin", "elem_set", "changeset_commit", "changeset_begin", "changeset_abort"]
    assert fake_server.calls[2][1] == {"changeset": "cs1"}


def test_an_ops_envelope_is_proposed_as_built(fake_server):
    fake_server.on("ops_dry_run", lambda a: {"ok": True})
    fake_server.on("ops_propose", lambda a: {"draft": 1})
    ops = ocd.Ops("Doors", why="exit width").group("g1", "Doors", [{"op": "noop"}])
    c = client(fake_server)
    assert ops.dry_run(c) == {"ok": True} and ops.propose(c) == {"draft": 1}
    env = fake_server.calls[1][1]["envelope"]
    assert env["v"] == 1 and env["actor"] == {"kind": "script", "name": "python"}
    assert env["groups"] == [{"id": "g1", "title": "Doors", "ops": [{"op": "noop"}], "depends_on": []}]


def test_export_ifc_takes_a_plain_name_only(fake_server):
    fake_server.on("export_ifc", lambda a: {"path": "exports/" + a["file"]})
    c = client(fake_server)
    assert ocd.export_ifc(c, "house.ifc") == {"path": "exports/house.ifc"}
    for bad in ("../x.ifc", "a/b.ifc", "house.txt"):
        with pytest.raises(ValueError):
            ocd.export_ifc(c, bad)


def test_plain_text_answers_and_very_long_names_pass_through(fake_server):
    long = "N" * 5000
    fake_server.on("get_context", lambda a: "just text")
    fake_server.on("get_element", lambda a: {"name": long})
    c = client(fake_server)
    assert c.get_context() == "just text"
    assert c.get_element(ref="wall:1")["name"] == long


def test_connect_reads_the_environment(monkeypatch, fake_server):
    monkeypatch.setenv("DDC_MCP_PORT", str(fake_server.port))
    monkeypatch.setenv("DDC_MCP_TOKEN", TOKEN)
    assert ocd.connect().list_tools() == [{"name": "get_context"}]
    monkeypatch.delenv("DDC_MCP_PORT")
    with pytest.raises(ocd.ConnectionFailed, match="port"):
        ocd.connect()
