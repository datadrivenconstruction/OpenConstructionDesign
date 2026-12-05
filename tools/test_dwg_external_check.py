# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/dwg_external_check.py. Run: python tools/test_dwg_external_check.py"""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import dwg_external_check as ec  # noqa: E402

DUMP = {
    "OBJECTS": [
        {"object": "BLOCK_HEADER", "name": "*Model_Space"},
        {"entity": "BLOCK"},
        {"entity": "ENDBLK"},
        {"entity": "LINE"},
        {"entity": "LINE"},
        {"entity": "TEXT"},
        {"object": "LAYOUT", "layout_name": "Model"},
        {"object": "LAYOUT", "layout_name": "Sheet A"},
        {"object": "STYLE", "name": "Vertical", "is_vertical": 1, "is_shape": 0},
        {"object": "STYLE", "name": "Shapes", "flag": 1},
    ]
}
EXPECT = {
    "entities": 3,
    "by_kind": {"LINE": 2, "TEXT": 1},
    "layouts": ["Sheet A", "Model"],
    "styles": {"Vertical": 4, "Shapes": 1},
}


class Check(unittest.TestCase):
    def test_summary_skips_block_frames(self):
        kinds, layouts, styles = ec.summarise(DUMP)
        self.assertEqual(kinds, {"LINE": 2, "TEXT": 1})
        self.assertEqual(layouts, ["Model", "Sheet A"])
        self.assertEqual(styles, {"Vertical": 4, "Shapes": 1})

    def test_equal_files_have_no_difference(self):
        self.assertEqual(ec.compare(EXPECT, ec.summarise(DUMP)), [])

    def test_each_difference_is_named(self):
        bad = dict(EXPECT, by_kind={"LINE": 3, "TEXT": 1}, layouts=["Model"], styles={"Vertical": 1})
        out = ec.compare(bad, ec.summarise(DUMP))
        self.assertEqual(len(out), 3, out)
        self.assertTrue(out[2].startswith("style 'Vertical'"), out)


if __name__ == "__main__":
    unittest.main()
