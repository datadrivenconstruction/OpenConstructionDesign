# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of the verdict, ledger and dashboard of tools/perf_budget.py (no cargo)."""
import json
import os
import tempfile
import unittest

import perf_budget as b


def line(size=100000, calib=0.03, **kw):
    base = {"target": size, "elements": size + 5, "calib_secs": calib, "open_ms": 1000.0, "plan_regen_ms": 200.0,
            "select_click_ms": 10.0, "ifc_export_ms": 5000.0, "peak_memory_bytes": 2048 * 1048576}
    base.update(kw)
    return base


def status(rows):
    return {r[0]: r[4] for r in rows}


class Judge(unittest.TestCase):
    def test_same_numbers_pass(self):
        self.assertEqual(set(status(b.judge(line(), line())).values()), {"ok"})

    def test_ten_percent_is_the_line(self):
        self.assertEqual(status(b.judge(line(), line(open_ms=1099.0)))["open_ms"], "ok")
        self.assertEqual(status(b.judge(line(), line(open_ms=1101.0)))["open_ms"], "worse")

    def test_memory_regression_fails_and_less_memory_passes(self):
        self.assertEqual(status(b.judge(line(), line(peak_memory_bytes=2300 * 1048576)))["peak_memory_mb"], "worse")
        self.assertEqual(status(b.judge(line(), line(peak_memory_bytes=1000 * 1048576)))["peak_memory_mb"], "ok")

    def test_slower_machine_is_not_a_regression_but_slower_code_is(self):
        slow = line(calib=0.036, open_ms=1200.0, plan_regen_ms=240.0, select_click_ms=12.0, ifc_export_ms=6000.0)
        self.assertEqual(set(status(b.judge(line(), slow)).values()), {"ok"})
        self.assertEqual(status(b.judge(line(), line(calib=0.036, open_ms=1500.0)))["open_ms"], "worse")

    def test_the_limit_widens_with_the_machine_difference_and_stays_capped(self):
        # a runner 33 % faster whose times fell only 25 %: normalised +12 %, inside 10 % + 16 points
        self.assertEqual(status(b.judge(line(), line(calib=0.02, open_ms=750.0)))["open_ms"], "ok")
        # the same machines with the code 40 % slower: red
        self.assertEqual(status(b.judge(line(), line(calib=0.02, open_ms=1050.0)))["open_ms"], "worse")
        # twice as slow a machine does not excuse more than 40 % in all
        self.assertEqual(status(b.judge(line(), line(calib=0.06, open_ms=3000.0)))["open_ms"], "worse")

    def test_orbit_fps_is_better_when_higher(self):
        base = line(orbit_fps=30.0)
        self.assertEqual(status(b.judge(base, line(orbit_fps=26.0)))["orbit_fps"], "worse")
        self.assertEqual(status(b.judge(base, line(orbit_fps=45.0)))["orbit_fps"], "ok")

    def test_orbit_noise_widens_the_limit(self):
        base = line(orbit_fps=30.0)
        self.assertEqual(status(b.judge(base, line(orbit_fps=24.0)))["orbit_fps"], "worse")
        self.assertEqual(status(b.judge(base, line(orbit_fps=24.0, orbit_noise=0.2)))["orbit_fps"], "ok")
        self.assertEqual(status(b.judge(base, line(orbit_fps=15.0, orbit_noise=0.2)))["orbit_fps"], "worse")

    def test_render_runs_are_reduced_to_the_median_with_their_spread(self):
        got = [{"orbit_fps": f, "gpu_first_frame_ms": 100.0 + f, "render_adapter": "x"} for f in (10.0, 12.0, 11.0, 30.0, 9.0)]
        out = b.aggregate_render(got)
        self.assertEqual((out["orbit_fps"], out["render_runs"], out["gpu_first_frame_ms"]), (11.0, 5, 111.0))
        self.assertAlmostEqual(out["orbit_noise"], (30.0 - 9.0) / 11.0, places=2)

    def test_paired_runs_take_the_best_value_and_ignore_the_machine(self):
        ref = b.best([line(open_ms=100.0, orbit_fps=10.0), line(open_ms=90.0, orbit_fps=12.0)])
        self.assertEqual((ref["open_ms"], ref["orbit_fps"], ref["calib_secs"]), (90.0, 12.0, 1.0))
        same = b.best([line(open_ms=95.0), line(open_ms=96.0)])
        self.assertNotIn("worse", status(b.judge(ref, same)).values())
        slower = b.best([line(open_ms=125.0), line(open_ms=130.0)])
        self.assertEqual(status(b.judge(ref, slower))["open_ms"], "worse")

    def test_a_metric_without_baseline_passes_and_is_named(self):
        rows = b.judge(None, line())
        self.assertEqual(set(status(rows).values()), {"none"})
        self.assertIn("no baseline", b.table(100000, rows))

    def test_a_couple_of_ms_on_a_fast_metric_is_noise(self):
        self.assertEqual(status(b.judge(line(select_click_ms=3.0), line(select_click_ms=4.5)))["select_click_ms"], "ok")
        self.assertEqual(status(b.judge(line(select_click_ms=10.0), line(select_click_ms=14.0)))["select_click_ms"], "worse")


class Ledger(unittest.TestCase):
    def run_check(self, d, lines, **kw):
        src = os.path.join(d, "lines.jsonl")
        with open(src, "w", encoding="utf-8") as f:
            f.writelines(json.dumps(x) + "\n" for x in lines)
        args = ["--check", src, "--ledger", os.path.join(d, "l.jsonl"), "--dashboard", os.path.join(d, "d.html")]
        return b.main(args + (["--set-baseline"] if kw.get("base") else []))

    def test_baseline_run_then_regression_fails_and_ledger_keeps_every_run(self):
        with tempfile.TemporaryDirectory() as d:
            self.assertEqual(self.run_check(d, [line(), line(250000)], base=True), 0)
            self.assertEqual(self.run_check(d, [line(open_ms=1050.0), line(250000)]), 0)
            self.assertEqual(self.run_check(d, [line(open_ms=1300.0), line(250000)]), 1)
            recs = b.read_ledger(os.path.join(d, "l.jsonl"))
            self.assertEqual(len(recs), 6)
            self.assertEqual([r["baseline"] for r in recs], [True, True, False, False, False, False])
            self.assertEqual(b.baseline_of(recs, 100000)["open_ms"], 1000.0)

    def test_baselines_are_per_operating_system(self):
        with tempfile.TemporaryDirectory() as d:
            self.assertEqual(self.run_check(d, [line(os="Linux")], base=True), 0)
            self.assertEqual(self.run_check(d, [line(os="Windows", open_ms=5000.0)]), 0)
            self.assertEqual(self.run_check(d, [line(os="Linux", open_ms=5000.0)]), 1)

    def test_dashboard_names_metrics_sizes_and_verdict(self):
        with tempfile.TemporaryDirectory() as d:
            self.run_check(d, [line()], base=True)
            self.run_check(d, [line(open_ms=1500.0)])
            page = open(os.path.join(d, "d.html"), encoding="utf-8").read()
            for s in ("100,000 elements", "open_ms", "class=worse", "<svg", "plan_regen_ms"):
                self.assertIn(s, page)


if __name__ == "__main__":
    unittest.main()
