# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Prints the wall rows of a project file."""
import sqlite3
import sys

c = sqlite3.connect(sys.argv[1])
for (t,) in c.execute("select name from sqlite_master where type='table' and name like '%wall%'").fetchall():
    cur = c.execute(f"select * from {t} limit 3")
    print(t, [d[0] for d in cur.description], cur.fetchall())
