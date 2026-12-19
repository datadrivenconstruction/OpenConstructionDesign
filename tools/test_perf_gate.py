# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of the verdict logic of tools/perf_gate.py (no cargo)."""
import unittest

import perf_gate as g

OUT = "plan click: 4.100 ms, target 5 ms bench_secs=0.004100\nmove one wall: 160.5 ms, target 150 ms bench_secs=0.160500\n"


class Gate(unittest.TestCase):
    def test_parse(self):
        self.assertEqual(g.parse_budgets(OUT), {"plan click": (5.0, 0.0041), "move one wall": (150.0, 0.1605)})

    def test_median_decides(self):
        runs = [{"a": (5.0, s)} for s in (0.004, 0.009, 0.0045)]
        rows, f = g.judge(runs, None, None)
        self.assertTrue(rows[0][3] and f == 1.0)
        rows, _ = g.judge([{"a": (5.0, s)} for s in (0.004, 0.009, 0.0085)], None, None)
        self.assertFalse(rows[0][3])
        self.assertIn("+70%", g.table(rows))

    def test_slow_machine_scales_limit_fast_does_not(self):
        runs = [{"a": (5.0, 0.0075)}] * 3
        self.assertTrue(g.judge(runs, 1.0, 2.0)[0][0][3])
        self.assertFalse(g.judge(runs, 1.0, 0.5)[0][0][3])

    def test_reports_take_the_median_and_have_no_limit(self):
        outs = [f"x\nreport wall_flags of 1 x 220 walls: {ms} ms\nreport b: 1.0 ms\n" for ms in (9.0, 2.0, 3.5)]
        rows = g.reports(outs)
        self.assertEqual(len(rows), 2)
        self.assertRegex(rows[0], r"^wall_flags of 1 x 220 walls +3\.500  9\.000, 2\.000, 3\.500$")
        self.assertEqual(g.reports(["test result: ok"]), [])

    def test_missing_run_fails(self):
        rows, _ = g.judge([{"a": (5.0, 0.001)}, {}], None, None)
        self.assertFalse(rows[0][3])


if __name__ == "__main__":
    unittest.main()
