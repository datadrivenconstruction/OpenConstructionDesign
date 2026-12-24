# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
import json
import os
import tempfile
import unittest

import speed_gate as sg


def row(base, cand, cached=()):
    return {"base": list(base), "cand": list(cand), "cached": list(cached)}


class Verdict(unittest.TestCase):
    def test_over_fifteen_percent_is_red_and_under_is_not(self):
        self.assertEqual(sg.judge(row([10] * 5, [11.6] * 5))[0], "RED")
        self.assertEqual(sg.judge(row([10] * 5, [11.4] * 5))[0], "ok")

    def test_a_wide_release_spread_is_neither_red_nor_green(self):
        self.assertEqual(sg.judge(row([10, 12], [30] * 5))[0], "not conclusive")

    def test_one_outlier_of_five_does_not_count_as_spread(self):
        self.assertEqual(sg.judge(row([11.8, 9.2, 9.0, 9.2, 9.3], [17] * 5))[0], "RED")

    def test_cached_times_of_a_machine_that_differs_are_left_out(self):
        self.assertEqual(sg.judge(row([10, 10], [10] * 5, [5] * 5))[1], 10)

    def test_a_candidate_that_never_finishes_is_red(self):
        self.assertTrue(sg.judge(row([10] * 5, [None] * 5))[0].startswith("RED"))

    def test_the_table_names_the_red_row_and_a_missing_file_is_red(self):
        with tempfile.TemporaryDirectory() as d:
            web = os.path.join(d, "web.json")
            with open(web, "w") as f:
                json.dump({"browser first frame s": row([1] * 5, [2] * 5)}, f)
            self.assertEqual(sg.main(["table", web]), 1)
            self.assertEqual(sg.main(["table", os.path.join(d, "none.json")]), 1)

    def test_times_are_read_from_the_test_output(self):
        self.assertEqual(sg.tower_time("SPEED turn true 100\nSPEED turn true 2500\n"), {"tower": 2.5})
        out = "OPEN-TIME foreign100k: 9 MB, 5 plan elements | a | total 4.50 s\nOPEN-TIME foreign100k save 1.20 s, 3 MB"
        self.assertEqual(sg.open_times(out), {"open": 4.5, "save": 1.2})


if __name__ == "__main__":
    unittest.main()
