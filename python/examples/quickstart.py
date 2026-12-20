# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Start a headless ddc, draw a small floor plan, read it back as rows, total its quantities.

    DDC_BIN=/path/to/ddc python quickstart.py
Against the open editor instead: replace Client.serve(...) by ocd.connect().
"""
import subprocess
import tempfile
from pathlib import Path

import ocd

work = Path(tempfile.mkdtemp())
base, out = work / "base.ddc", work / "plan.ddc"
subprocess.run([ocd.find_ddc(), "new", str(base), "--quiet"], check=True)

with ocd.Client.serve(base, out=out) as c:
    # a 6 x 4 m outline as one write: each write against --out is one undo step, saved at once
    corners = [(0, 0), (6, 0), (6, 4), (0, 4)]
    items = [{"a": list(corners[i]), "b": list(corners[(i + 1) % 4])} for i in range(4)]
    c.create_elements(title="Outline", cat="wall", items=items)

    walls = c.dataframe("category=wall", ["name"])
    print(walls)

    for row in ocd.quantities_rows(c, group_by="type"):
        print(row)

    try:
        c.query_elements(filter="category=wall AND ((")
    except ocd.ToolError as e:
        print("refused as expected:", e.code)

print("saved", out, out.stat().st_size, "bytes")
