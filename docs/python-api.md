# Python API

The package `ocd` (distribution `openconstructiondesign`, folder `python/`) gives Python the
same commands the assistant and MCP agents use, as typed methods, blocking or async.

## Design

| | (a) client over MCP | (b) CPython in the desktop app | (c) Pyodide in the web editor |
|---|---|---|---|
| How | pure-Python package speaks the editor's MCP endpoint (Streamable HTTP, loopback, token) | pyo3 links an interpreter into `ddc-app` | WebAssembly CPython in the page, calls the editor in-process |
| Install | `pip install`, no native parts | ships with the app; user packages need a managed venv | ~10 MB download per page; only pure or Pyodide-built wheels |
| Works with | any Python 3.10+, Jupyter, CI, servers, the user's own venv and pandas | only inside the app | only inside the browser |
| Safety | the server's existing checks: token, loopback, schema validation, drafts the person applies | Python runs with the app's rights; a crash takes the editor down | browser sandbox |
| Cost to us | one generated client, kept in step with `commands.v1.json` by a check | interpreter ABI per OS, signing, bigger installers, GIL vs. the UI thread | Pyodide bundle size and startup, a second binding layer |

Chosen: **(a)** as the primary API. No heavy native dependencies, nothing new in the security
model (writes from a client are drafts the person applies), and it works wherever Python works.
`ddc tool serve` runs the same MCP endpoint with no window, so scripts and CI need no editor.
Later: (b) only if users need Python *inside* the app (custom panels); Lua already covers
in-app scripting (`crates/script`). (c) when the web editor needs notebooks in the page; it can
reuse the generated layer of (a) with a different transport.

## Use

```python
import ocd

c = ocd.connect()                          # open editor: DDC_MCP_PORT, DDC_MCP_TOKEN
c = ocd.Client.serve("house.ddc", out="edited.ddc")   # or headless, no window

c.query_elements(filter="category=wall")   # any command: typed keyword arguments
df = c.dataframe("category=wall", ["name"])   # all pages, one row per element
ocd.quantities_rows(c, group_by="type")    # quantities as rows
c.invoke("get_context")                    # any command by name
c.close()
```

- **Typed methods**: `python/src/ocd/_tools.py` is generated from
  `crates/ai/tests/data/commands.v1.json` by `python python/tools/gen_api.py`; CI fails when it
  is stale. Required arguments have no default; unknown or missing names fail before the call.
- **Async**: `ocd.AsyncClient` has the same methods as coroutines; `asyncio.gather` overlaps the
  waiting, the editor runs the commands one after another.
- **Rows**: `c.rows(filter, fields)` pages through the frozen set of `query_elements` and yields
  dicts keyed by column (`ref`, `type`, `lvl`, then the fields). `ocd.to_dataframe` gives a
  pandas DataFrame when pandas is installed (`pip install "./python[pandas]"`).
- **Edits**: in the editor every write of an external client becomes a draft the person applies.
  `with ocd.ChangeSet(c, "title"):` groups writes into one change (aborted if the block raises);
  `ocd.Ops(...)` builds an ops envelope (`docs/schema/ops.v1.json`) for `ops_dry_run` and
  `ops_propose`. These session commands exist only in the editor, not in `ddc tool serve`.
- **Headless**: `ddc tool serve [--project in.ddc] [--out out.ddc] [--force]` (an existing `--out` is kept unless `--force`; unsaved work is mirrored in `<out>.unsaved-<process>.ddc`) prints one ready line with
  the port and stops when its standard input closes. Writes queue in the session and later
  reads see them; with `--out` the queue is applied as one undo step and saved there when the
  server stops (`Client.close()` waits for it and raises if saving failed).
  The token comes from `DDC_MCP_TOKEN` (the client sets a fresh one) or `--token-file`.
- **Export**: `ocd.export_ifc(c, "house.ifc")` (editor), `ocd.export_schedule(c, "door", ...)`.
- **Errors**: `ocd.ToolError` carries the registry code (`invalid_args`, `not_found`, ...),
  message and hint; `ocd.ConnectionFailed` when nothing listens or the token is refused.

Examples: `python/examples/quickstart.py` (runs in CI), `async_queries.py`, `reviewed_edit.py`
and the notebook `ocd_quickstart.ipynb`. Tests: `python/tests` (offline against a strict fake
endpoint, and against a headless `ddc`), workflow `.github/workflows/python-api.yml`.

The package is ready to publish (`python -m build python`) but is not on PyPI yet; install it
from a checkout with `pip install ./python`.
