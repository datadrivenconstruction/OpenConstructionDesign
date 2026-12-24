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

    def test_a_candidate_without_values_in_most_runs_is_red_unless_the_machine_failed(self):
        self.assertTrue(sg.judge(row([10] * 5, [None] * 5))[0].startswith("RED"))
        self.assertTrue(sg.judge(row([10, 10], [10] * 2 + [None] * 3))[0].startswith("RED"))
        self.assertEqual(sg.judge(row([10] * 5, [10] * 3 + [None] * 2))[0], "ok")
        rows = sg.named({"tower": row([10] * 5, [None] * 5)}, sg.TOWER_ROWS, ["cand run 1: No space left"])
        self.assertIn("machine failed", sg.table(rows)[0])
        rows = sg.named({"tower": row([10] * 5, [None] * 5)}, sg.TOWER_ROWS, ["cand run 1: hung"])
        self.assertEqual(sg.table(rows)[1], [sg.TOWER_ROWS[0][0]])

    def test_a_candidate_killed_for_memory_while_measured_is_red_and_says_so(self):
        lost = {"tower": row([10] * 5, [None] * 5)}
        said = sg.cause("running 1 test\nerror: out of memory (killed by signal 9)\n")
        text, red, _, _ = sg.table(sg.named(lost, sg.TOWER_ROWS, [f"cand run 1: {said}"]))
        self.assertEqual(red, [sg.TOWER_ROWS[0][0]])
        self.assertIn("out of memory", text)
        # the release killed too: the machine had no memory
        both = [f"base run 1: {said}", f"cand run 1: {said}"]
        self.assertEqual(sg.table(sg.named(lost, sg.TOWER_ROWS, both))[1], [])
        # while building it stays the machine's failure
        with tempfile.TemporaryDirectory() as d:
            log = os.path.join(d, "build.log")
            with open(log, "w") as f:
                f.write("error: could not compile `ddc-app`\n  (signal: 9, SIGKILL: kill)\n")
            self.assertEqual(sg.table(sg.named(lost, sg.TOWER_ROWS, [f"cand run 1: {sg.not_built(log)}"]))[1], [])

    def test_complete_is_an_emptied_queue_whose_frame_the_gpu_has_finished(self):
        tris = {"5": 500_000, "8": 500_000}
        q = [[0, 4, 3], [0, 6, 0], [0, 7, 2], [0, 8, 0]]
        s = {"q": q, "tris": tris, "done": {"5": 1500, "8": 4000}}
        self.assertEqual(sg.finished(s, 1000), (500, 3000))
        self.assertEqual(sg.finished({**s, "done": {"5": 1500}}, 1000), (500, None))
        self.assertEqual(sg.finished({**s, "q": [[t, k, p + 1] for t, k, p in q]}, 1000), (500, None))
        self.assertEqual(sg.finished({**s, "q": []}, 1000), (500, None))

    def test_building_visible_is_the_first_presented_frame_with_a_building_colour_pass(self):
        s = {"solid": {"8": 1, "9": 1}, "done": {"5": 1500, "8": 4000, "9": 4200}}
        self.assertEqual(sg.building(s, 1000), 3000)
        self.assertIsNone(sg.building({**s, "solid": {"12": 1}}, 1000))

    def test_building_visible_judges_and_the_first_frame_is_only_reported(self):
        slow = row([3.0] * 5, [3.6] * 5)
        self.assertEqual(sg.table({sg.BUILDING: slow})[1], [sg.BUILDING])
        for r in (slow, row([3.0] * 5, [None] * 5)):
            text, red, unsure, broken = sg.table({sg.FIRST: r})
            self.assertEqual((red, unsure, broken), ([], [], []))
            self.assertIn("report only", text)

    def test_the_self_test_wants_the_delay_seen_and_a_held_chunk_red(self):
        plain = {"building": 3.0, "first": 2.0, "complete": 50.0, "gap": 900}
        late = {"building": 13.2, "first": 12.1, "complete": 60.5, "gap": 10_000}
        held = {"building": 3.0, "first": 2.0, "gap": 900, "error": "held"}
        self.assertEqual(sg.selftest_faults(plain, late, held), [])
        self.assertEqual(len(sg.selftest_faults(plain, plain, held)), 3)
        self.assertEqual(len(sg.selftest_faults(plain, late, plain)), 2)
        self.assertEqual(len(sg.selftest_faults(held, late, held)), 1)

    def test_the_longest_frame_is_only_reported_while_its_release_spread_is_wide(self):
        name = "browser longest frame ms"
        text, red, unsure, _ = sg.table({name: row([10, 10, 13, 8, 12], [30] * 5)})
        self.assertEqual((red, unsure), ([], []))
        self.assertIn("report only", text)
        self.assertEqual(sg.table({name: row([10, 10, 11.4, 10, 10.1], [30] * 5)})[1], [name])
        self.assertEqual(sg.table({name: row([10, 11.3], [10] * 5)})[2], [])

    def test_without_input_a_release_that_never_completes_is_no_bar_and_one_that_does_is(self):
        name = sg.IDLE_ROWS[0][0]
        never = ["base run 1: the 3D picture was not complete without input (13 chunks queued)"]
        rows = sg.named({"idle": row([None] * 5, [15] * 5)}, sg.IDLE_ROWS, never)
        self.assertIn("ok (the release never completes)", sg.table(rows)[0])
        cand = "cand run 1: the 3D picture was not complete without input (13 chunks queued)"
        rows = sg.named({}, sg.IDLE_ROWS, never + [cand])
        self.assertIn("neither completes", sg.table(rows)[0])
        rows = sg.named({}, sg.IDLE_ROWS, never + ["cand run 1: build failed: error"])
        self.assertNotIn("neither completes", sg.table(rows)[0])
        flaky = [15, 15] + [None] * 3
        rows = sg.named({"idle": row(flaky, flaky)}, sg.IDLE_ROWS, never)
        self.assertEqual(sg.table(rows)[1:3], ([], [name]))
        rows = sg.named({"idle": row([15] * 5, [None] * 5)}, sg.IDLE_ROWS, ["cand run 1: was not complete"])
        self.assertEqual(sg.table(rows)[1], [name])

    def test_without_release_values_a_row_is_neither_red_nor_green_and_says_why(self):
        for r in (row([None] * 5, [None] * 5), row([None] * 5, [10] * 5)):
            self.assertTrue(sg.judge(r)[0].startswith("not conclusive"), r)
        text, red, unsure, broken = sg.table(sg.named({}, sg.WEB_ROWS, ["cand run 1: Timeout"]))
        self.assertEqual((red, len(unsure), broken), ([], 0, [sg.BUILDING, sg.COMPLETE]))
        self.assertIn("cand run 1: Timeout", text)

    def test_a_build_log_gives_the_rows_their_reason_and_equal_builds_stop(self):
        with tempfile.TemporaryDirectory() as d:
            log, out, one, two = (os.path.join(d, n) for n in ("log", "out.json", "a", "b"))
            with open(log, "w") as f:
                f.write("Compiling x\nerror[E0425]: no such thing\n  --> a.rs\n")
            self.assertEqual(sg.main(["fail", "tower", log, "--out", out]), 0)
            self.assertIn("E0425", sg.table(json.load(open(out)))[0])
            for path, text in ((one, "a"), (two, "a")):
                with open(path, "w") as f:
                    f.write(text)
            self.assertEqual(sg.main(["same", one, two]), 1)
            with open(two, "w") as f:
                f.write("b")
            self.assertEqual(sg.main(["same", one, two]), 0)

    def test_a_release_without_a_complete_picture_fails_as_a_broken_measurement(self):
        rows = {name: row([1] * 5, [1] * 5) for name, _ in sg.WEB_ROWS}
        rows["browser complete 3D picture s"] = row([None] * 5, [20] * 5)
        text, red, _, broken = sg.table(rows)
        self.assertEqual((red, broken), ([], ["browser complete 3D picture s"]))
        self.assertIn("MEASUREMENT BROKEN", text)
        with tempfile.TemporaryDirectory() as d:
            web = os.path.join(d, "web.json")
            with open(web, "w") as f:
                json.dump(rows, f)
            self.assertEqual(sg.main(["table", web]), 1)

    def test_the_table_fails_on_a_red_row(self):
        with tempfile.TemporaryDirectory() as d:
            web = os.path.join(d, "web.json")
            with open(web, "w") as f:
                json.dump({"browser first frame s": row([1] * 5, [2] * 5)}, f)
            self.assertEqual(sg.main(["table", web]), 1)
            self.assertEqual(sg.main(["table", os.path.join(d, "none.json")]), 1)

    def test_times_are_read_from_the_test_output(self):
        self.assertEqual(sg.tower_time("SPEED turn true 100\nSPEED turn true 2500\n"), {"tower": 2.5})
        out = "OPEN-TIME foreign100k: 9 MB, 5 plan elements | a | total 4.50 s\nOPEN-TIME foreign100k save 1.20 s, 3 MB"
        self.assertEqual(sg.open_times(out + "\nSPEED project save 2.40 s"), {"open": 4.5, "save": 1.2, "project": 2.4})


if __name__ == "__main__":
    unittest.main()
