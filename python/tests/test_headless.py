# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""The client against a real headless `ddc tool serve` (DDC_BIN). CI sets OCD_REQUIRE_DDC=1, so a
missing binary fails there instead of passing over these tests."""
from __future__ import annotations

import asyncio
import os
import sqlite3
import subprocess

import pytest

import ocd


def ddc_bin() -> str:
    try:
        return ocd.find_ddc()
    except ocd.OcdError:
        if os.environ.get("OCD_REQUIRE_DDC") == "1":
            raise
        pytest.skip("no ddc binary (set DDC_BIN)")


WALL = {"title": "Wall", "cat": "wall", "items": [{"a": [0, 0], "b": [5, 0]}]}


@pytest.fixture
def house(tmp_path):
    """A project with one 5 m wall, made by the CLI itself."""
    exe = ddc_bin()
    base, src = tmp_path / "base.ddc", tmp_path / "house.ddc"
    subprocess.run([exe, "new", str(base), "--quiet"], check=True, timeout=120)
    with ocd.Client.serve(base, out=src, ddc=exe) as c:
        c.create_elements(**WALL)
    assert src.is_file()
    return exe, src


def walls_in(path) -> int:
    with sqlite3.connect(path) as db:
        return db.execute("SELECT count(*) FROM wall").fetchone()[0]


def test_serve_prints_a_ready_line_and_stops_when_stdin_closes(tmp_path):
    exe = ddc_bin()
    env = {**os.environ, "DDC_MCP_TOKEN": "k" * 32}
    p = subprocess.Popen([exe, "tool", "serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env)
    line = p.stdout.readline()
    assert '"ready":true' in line.replace(" ", ""), line
    p.stdin.close()
    assert p.wait(timeout=30) == 0
    assert '"calls":0' in p.stdout.read().replace(" ", "")


def test_serve_without_a_token_refuses_to_start():
    exe = ddc_bin()
    env = {k: v for k, v in os.environ.items() if k != "DDC_MCP_TOKEN"}
    r = subprocess.run([exe, "tool", "serve"], capture_output=True, text=True, env=env, input="", timeout=60)
    assert r.returncode != 0 and "DDC_MCP_TOKEN" in (r.stdout + r.stderr)


def test_a_write_with_out_is_applied_and_saved(house):
    _, src = house
    assert walls_in(src) == 1


def test_rows_and_dataframe_read_the_open_project(house):
    exe, src = house
    with ocd.Client.serve(src, ddc=exe) as c:
        rows = list(c.rows("category=wall", ["name"]))
        assert len(rows) == 1 and rows[0]["ref"].startswith("wall:"), rows
        assert {"ref", "type", "lvl", "name"} <= set(rows[0]), rows
        df = c.dataframe("category=wall")
        assert len(df) == 1


def test_writes_without_out_stay_queued_and_later_reads_see_them(house):
    exe, src = house
    with ocd.Client.serve(src, ddc=exe) as c:
        c.create_elements(title="Wall", cat="wall", items=[{"a": [0, 4], "b": [5, 4]}])
        assert len(list(c.rows("category=wall"))) == 2
    assert walls_in(src) == 1, "the source project is never written"


def test_successive_writes_each_land_in_the_saved_file(house, tmp_path):
    exe, src = house
    out = tmp_path / "out.ddc"
    with ocd.Client.serve(src, out=out, ddc=exe) as c:
        for y in (3, 6, 9):
            c.create_elements(title="Wall", cat="wall", items=[{"a": [0, y], "b": [4, y]}])
            assert len(list(c.rows("category=wall"))) == 1 + y // 3
    assert walls_in(out) == 4 and walls_in(src) == 1


def test_quantities_come_back_as_rows(house):
    exe, src = house
    with ocd.Client.serve(src, ddc=exe) as c:
        rows = ocd.quantities_rows(c, group_by="cat")
        wall = [r for r in rows if r.get("key") == "wall"]
        assert wall and wall[0]["volume"] > 0, rows


def test_a_bad_filter_is_a_tool_error_with_a_code(house):
    exe, src = house
    with ocd.Client.serve(src, ddc=exe) as c:
        with pytest.raises(ocd.ToolError) as e:
            c.query_elements(filter="category=wall AND ((")
        assert e.value.code and e.value.tool == "query_elements"


def test_async_client_on_the_headless_server(house):
    exe, src = house
    with ocd.Client.serve(src, ddc=exe) as c:
        a = ocd.AsyncClient.from_client(c)

        async def main():
            return await asyncio.gather(a.get_context(), a.query_elements(filter="category=wall"))

        ctx, q = asyncio.run(main())
        assert ctx is not None and q["total"] == 1


def test_the_server_lists_the_registry_commands(house):
    exe, src = house
    with ocd.Client.serve(src, ddc=exe) as c:
        names = {t["name"] for t in c.list_tools()}
    assert {"query_elements", "create_elements", "quantities"} <= names
    assert len(names & set(ocd.COMMANDS)) >= 100, sorted(names)
