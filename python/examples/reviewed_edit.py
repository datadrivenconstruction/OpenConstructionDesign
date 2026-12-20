# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Edits as one reviewable change in the running editor: a ChangeSet groups the writes, the
person sees one draft and applies it. Pass a wall reference: python reviewed_edit.py wall:12"""
import sys

import ocd

ref = sys.argv[1] if len(sys.argv) > 1 else "wall:1"
c = ocd.connect()
print(c.elem_describe(ref=ref))
with ocd.ChangeSet(c, "Raise one wall") as cs:
    c.elem_set(title="Wall height", ref=ref, name="height", value=3.2)
print(cs.result)
