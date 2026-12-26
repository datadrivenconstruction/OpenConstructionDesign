# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of the verdict, ledger and dashboard of tools/perf_budget.py (no cargo)."""
import contextlib
import io
import json
import os
import random
import re
import subprocess
import tempfile
import unittest
from unittest import mock

import perf_budget as b


def line(size=100000, calib=0.03, **kw):
    base = {"target": size, "elements": size + 5, "calib_secs": calib, "open_ms": 1000.0, "plan_regen_ms": 200.0,
            "select_click_ms": 30.0, "save_ms": 900.0, "later_saves_ms": [900.0], "ifc_export_ms": 5000.0, "peak_memory_bytes": 2048 * 1048576,
            "peak_private_bytes": 1024 * 1048576}
    base.update(kw)
    return base


def status(rows):
    return {r[0]: r[4] for r in rows}


WIDE_ORBIT = [0.7265, 0.9533, 1.0129, 1.0124, 0.9801]
# 24 runs of 33 saves on each of two Windows machines, 100k elements, run 51945998104
with open(os.path.join(b.ROOT, "tools", "save_samples_fixture.json"), encoding="utf-8") as f:
    SAVED = json.load(f)
# Runs 1 to 8 of the same program one after the other, run 51924261878
UBUNTU = {"open_ms": [80.1, 79.7, 79.4, 79.3, 79.0, 78.7, 79.2, 79.9], "open_plan_ms": [244.7, 248.2, 244.2, 244.2, 245.0, 242.1, 248.0, 246.4],
          "first_frame_ms": [1006.1, 997.5, 1001.2, 997.1, 1012.8, 999.6, 988.0, 996.4],
          "plan_regen_ms": [455.5, 442.9, 436.1, 434.6, 438.3, 433.2, 430.5, 434.9],
          "save_ms": [527.3, 352.6, 357.8, 579.4, 409.4, 346.7, 656.8, 356.8], "later_saves_ms": [[396.3], [389.1], [354.7], [448.8], [353.2], [344.7], [350.3], [352.6]]}
WINDOWS = {"open_ms": [109.7, 106.5, 108.1, 105.5, 107.8, 110.1, 105.9, 109.0], "open_plan_ms": [346.9, 338.3, 335.2, 335.9, 332.3, 331.9, 332.4, 334.7],
           "first_frame_ms": [1115.7, 1121.3, 1116.3, 1085.0, 1103.9, 1099.2, 1159.6, 1114.1],
           "plan_regen_ms": [504.8, 502.1, 494.8, 499.6, 503.4, 503.9, 500.9, 503.2],
           "save_ms": [r[0] for r in SAVED[0][:8]], "later_saves_ms": [r[1:] for r in SAVED[0][:8]]}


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

    def test_an_unlike_machine_never_excuses_more_memory(self):
        for calib in (0.02, 0.03, 0.06):
            more = line(calib=calib, peak_memory_bytes=2300 * 1048576)
            self.assertEqual(status(b.judge(line(), more))["peak_memory_mb"], "worse", calib)

    def test_orbit_fps_is_better_when_higher(self):
        base = line(render_elements=20000, orbit_fps=30.0)
        self.assertEqual(status(b.judge(base, line(render_elements=20000, orbit_fps=26.0)))["orbit_fps"], "worse")
        self.assertEqual(status(b.judge(base, line(render_elements=20000, orbit_fps=45.0)))["orbit_fps"], "ok")

    def test_a_wide_orbit_scatter_never_passes_a_loss(self):
        def got(was, now):
            side = lambda v: line(calib=1.0, render_elements=20000, **b.aggregate_render([{"orbit_fps": x} for x in v]))
            return status(b.judge(side(was), side(now)))["orbit_fps"]
        # run 51944482294, Windows, 20k elements: v2.0.8 (scatter 29 %) against v2.1.2 and the join of 2.1.3
        for now in ([0.3061, 0.3103, 0.2934, 0.3125, 0.3034], [0.6022, 0.5860, 0.5792, 0.5851, 0.5869]):
            self.assertEqual(got(WIDE_ORBIT, now), "worse")
            self.assertEqual(got(now, WIDE_ORBIT), "ok")
        steady = [1.00, 1.02, 0.98, 1.01, 1.03]
        self.assertEqual(got(steady, steady), "ok")
        self.assertEqual(got(steady, [x * 0.92 for x in steady]), "ok")
        self.assertEqual(got(steady, [x * 0.85 for x in steady]), "worse")
        wide = [1.0, 1.2, 0.9, 1.1, 0.95]
        self.assertEqual(got(wide, wide), "open")
        self.assertEqual(got(wide, [x * 0.85 for x in wide]), "open")
        self.assertEqual(got(wide, [x * 0.70 for x in wide]), "worse")
        self.assertEqual(got([x * 0.70 for x in wide], wide), "ok")
        self.assertEqual(got([1.0, 1.0, 1.05, 1.1], [1.0, 1.0, 1.05, 1.1]), "ok", "9.8 % of scatter")
        base = line(render_elements=20000, orbit_fps=30.0)  # a line without its runs
        self.assertEqual(status(b.judge(base, line(render_elements=20000, orbit_fps=24.0, orbit_noise=0.2)))["orbit_fps"], "worse")
        self.assertEqual(status(b.judge(base, line(render_elements=20000, orbit_fps=29.0, orbit_noise=0.2)))["orbit_fps"], "open")

    def test_render_runs_are_reduced_to_the_median_with_their_spread(self):
        got = [{"orbit_fps": f, "gpu_first_frame_ms": 100.0 + f, "render_adapter": "x"} for f in (10.0, 12.0, 11.0, 30.0, 9.0)]
        out = b.aggregate_render(got)
        self.assertEqual((out["orbit_fps"], out["render_runs"], out["gpu_first_frame_ms"]), (11.0, 5, 111.0))
        self.assertAlmostEqual(out["orbit_noise"], (30.0 - 9.0) / 11.0, places=2)

    def test_paired_runs_take_the_best_value_and_ignore_the_machine(self):
        ref = b.best([line(open_ms=100.0, render_elements=20000, orbit_fps=10.0), line(open_ms=90.0, render_elements=20000, orbit_fps=12.0)])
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
    def setUp(self):
        p = mock.patch.object(b.platform, "system", lambda: "Linux")
        p.start()
        self.addCleanup(p.stop)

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

    def verdict(self, base, cur, **kw):
        with tempfile.TemporaryDirectory() as d:
            ledger, out = os.path.join(d, "l.jsonl"), io.StringIO()
            with open(ledger, "w", encoding="utf-8") as f:
                f.write(json.dumps({**base, "baseline": True}) + "\n")
            with contextlib.redirect_stdout(out), mock.patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": ""}):
                return b.run_check([cur], ledger, False, None, **kw), out.getvalue()

    def test_baseline_and_pair_each_fail_the_run_and_name_themselves(self):
        slow = line(open_ms=1300.0)
        self.assertEqual(self.verdict(line(), line(), ab={100000: ("v1.2.3", line(), line())})[0], 0)
        code, out = self.verdict(line(), line(), ab={100000: ("v1.2.3", line(), slow)})
        self.assertEqual(code, 1)
        self.assertIn("open_ms +30% (v1.2.3 1000.0, now 1300.0, limit +10%)", out)
        code, out = self.verdict(line(), slow, ab={100000: ("v1.2.3", slow, slow)})
        self.assertEqual(code, 1)
        self.assertIn("open_ms +30% (baseline 1000.0, now 1300.0, limit +10%)", out)

    def test_the_printed_limit_is_the_one_that_was_used(self):
        out = self.verdict(line(), line(calib=0.036, open_ms=1500.0))[1]
        self.assertIn("open_ms +25% (baseline 1000.0, now 1500.0, limit +20%)", out)

    def test_what_was_not_measured_fails(self):
        self.assertEqual(b.not_rendered(5, line(gpu_full_ms=10.0, orbit_fps=2.0)), [])
        self.assertIn("orbit_fps NOT MEASURED", b.not_rendered(5, line(gpu_full_ms=10.0))[0])
        gone = b.not_rendered(100000, line())
        self.assertIn("gpu_full_ms, orbit_fps NOT MEASURED", gone[0])
        self.assertEqual(self.verdict(line(), line(), missing=gone)[0], 1)

    def test_a_figure_of_the_baseline_that_is_missing_now_fails_and_is_named(self):
        for gone in ("open_ms", "peak_memory_bytes"):
            code, out = self.verdict(line(), {**line(), gone: None})
            self.assertEqual(code, 1, gone)
            self.assertRegex(out, rf"100000: {gone.replace('bytes', 'mb')} NOT MEASURED \(baseline \d")
        self.assertEqual(self.verdict({**line(), "open_ms": None}, line())[0], 0)
        self.assertIn("class=gone", b.dashboard([{**line(), "baseline": True}, {**line(), "open_ms": None}], {}))

    def measured(self, *args, scale_test=True, render=None, exe=None, sides=None, broken=None, old=None, tag="v1.2.3", cargo=None, starts=("app", "app"), lean=True):
        """main() with cargo and git replaced: exit code, output, trees in the order they ran."""
        trees = []

        def plain(size, reps, cwd=b.ROOT, target="target"):
            trees.append("this" if cwd == b.ROOT else "other")
            if len(trees) == broken:
                raise SystemExit("scale test failed")
            return line(size, open_ms=1000.0 + len(trees), **(sides or {}).get(trees[-1], {}))

        def drawn(size, exes, runs=5, start="app"):
            if start != "app" or not render:  # the old start has its own test
                return [None] * len(exes)
            return [x and {"render_start": s, **x} for x, s in zip(render(size, exes), starts)]
        with tempfile.TemporaryDirectory() as d, contextlib.redirect_stdout(io.StringIO()) as out, \
                mock.patch.object(b, "cargo_line", cargo or plain), mock.patch.object(b, "render_lines", drawn), \
                mock.patch.object(b, "release_exe", exe or (lambda *a: "exe")), \
                mock.patch.object(b, "start_like_app", lambda tree: lean), \
                mock.patch.object(b, "ab_worktree", old or (lambda ref: "other" if scale_test else None)), \
                mock.patch.object(b, "last_release", tag if callable(tag) else lambda: tag), mock.patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": ""}):
            code = b.main(["--sizes", "100000", "--ledger", os.path.join(d, "l"), "--dashboard", os.path.join(d, "h"), *args])
            recs = b.read_ledger(os.path.join(d, "l"))
        return code, out.getvalue(), trees, recs

    def on_real_samples(self, runs, system, slower=None, by=1.0, side="this"):
        """A pair whose eight runs took the times of eight real runs; `slower` is stretched on one side."""
        n = []

        def cargo(size, reps, cwd=b.ROOT, target="target"):
            of, i = "this" if cwd == b.ROOT else "other", len(n)
            n.append(of)
            grow = ("save_ms", "later_saves_ms") if slower == "save_ms" else (slower,)
            more = lambda k: by if k in grow and of == side else 1.0
            return line(size, **{k: [x * more(k) for x in v[i]] if isinstance(v[i], list) else v[i] * more(k) for k, v in runs.items()})
        with mock.patch.object(b.platform, "system", lambda: system):
            return self.measured("--ab-ref", "last-release", cargo=cargo)[:2]

    def test_real_scatter_passes_and_fifteen_percent_on_top_of_it_does_not(self):
        self.assertEqual(self.on_real_samples(UBUNTU, "Linux")[0], 0)
        self.assertEqual(self.on_real_samples(WINDOWS, "Windows")[0], 0)
        for runs, system in ((UBUNTU, "Linux"), (WINDOWS, "Windows")):
            for side in ("this", "other"):
                for k in runs:
                    if k == "later_saves_ms":
                        continue
                    _, out = self.on_real_samples(runs, system, k, 1.15, side)
                    red = [x.split()[1] for x in out.split("SCALE BUDGET FAILED")[-1].splitlines() if "(v1.2.3" in x and "save_p90_ms" not in x]
                    self.assertEqual(red, [k] if side == "this" else [], (system, side, k, out))

    def test_a_slower_other_side_hides_no_loss_of_this_one(self):
        runs = {**UBUNTU, "open_ms": [v * (1.15 if i in (1, 2, 5, 6) else 1.0) for i, v in enumerate(UBUNTU["open_ms"])]}
        self.assertRegex(self.on_real_samples(runs, "Linux", "open_ms", 1.33)[1].split("FAILED")[-1], r"open_ms \+1[56]%")

    def test_saving_on_windows_prints_every_figure_and_every_sample(self):
        out = self.on_real_samples(WINDOWS, "Windows")[1]
        for row in (r"save_ms .* ok", r"save_median_ms .* printed only", r"save_p90_ms .* ok", r"save_first_ms .* ok"):
            self.assertRegex(out, r"(?m)^" + row + "$")
        mine = next(x for x in out.splitlines() if x.startswith("save_ms ") and " this " in x).split("|")[0].split()[2:]
        self.assertEqual([float(x) for x in mine], [float(x) for i in (0, 3, 4, 7) for x in SAVED[0][i]])

    def test_a_first_save_or_a_slow_tail_alone_is_red_on_windows(self):
        first = self.on_real_samples({**WINDOWS, "save_ms": [v * (1.4 if i in (0, 3, 4, 7) else 1) for i, v in enumerate(WINDOWS["save_ms"])]}, "Windows")
        self.assertRegex(first[1].split("FAILED")[-1], r"^:\n  100000: save_first_ms \+\d+% \(v1.2.3 .*, limit \+25%\)\n$")
        tail = [[x * 1.6 if i in (0, 3, 4, 7) and x >= sorted(r)[-4] else x for x in r] for i, r in enumerate(WINDOWS["later_saves_ms"])]
        code, out = self.on_real_samples({**WINDOWS, "later_saves_ms": tail}, "Windows")
        self.assertEqual(code, 1)
        self.assertRegex(out.split("FAILED")[-1], r"^:\n  100000: save_p90_ms .*limit \+10% and the runs lie apart\)\n$")

    def test_a_save_that_is_missing_is_not_compared(self):
        code, out, _, _ = self.measured("--ab-ref", "last-release", sides={"other": {"later_saves_ms": None}})
        self.assertEqual(code, 1)
        self.assertIn("100000: save_ms NOT COMPARED: 4 of 8 samples of v1.2.3", out)

    def test_nothing_is_started_that_the_step_would_cut_off(self):
        clock = [b.STARTED]
        with mock.patch.object(b.time, "time", lambda: clock[0]):
            def cargo(size, reps, cwd=b.ROOT, target="target"):
                clock[0] += 45 * 60
                return line(size)
            code, out, trees, recs = self.measured("--ab-ref", "last-release", cargo=cargo)
        self.assertEqual((code, len(recs)), (1, 1))
        self.assertIn("100000: v1.2.3 NOT COMPARED: 225 min used, the next run needs up to 45, limit 240 min", out)
        with open(os.path.join(b.ROOT, ".github", "workflows", "perf.yml"), encoding="utf-8") as f:
            step = f.read().split("- name: scale budget\n")[1].split("- name:")[0]
        self.assertGreaterEqual(int(re.search(r"timeout-minutes: (\d+)", step)[1]), b.STEP_MIN + 10)

    def test_a_3d_part_that_does_not_fit_any_more_is_not_measured_and_red(self):
        full, asked = {"gpu_full_ms": 9.0, "orbit_fps": 3.0}, []
        for used, scenes in ((100, [20000, 100000]), (200, [100000]), (230, [])):
            asked.clear()
            with mock.patch.object(b.platform, "system", lambda: "Windows"), mock.patch.object(b, "LATER_SAVES", {}), \
                    mock.patch.object(b, "STARTED", b.time.time() - 60 * used):
                code, out, _, recs = self.measured("--render", "--ab-ref", "last-release",
                                                   render=lambda size, exes: asked.append(size) or [full] * len(exes))
            self.assertEqual((asked, code, len(recs)), (scenes, int(used > 100), 1), out)
            self.assertEqual("20000: v1.2.3 3D NOT COMPARED: no time left" in out, used > 100)
            self.assertEqual("20000: gpu_full_ms, orbit_fps NOT MEASURED" in out, used > 100)
            self.assertEqual("100000: gpu_full_ms, orbit_fps NOT MEASURED" in out, used > 200)

    def test_the_two_commits_take_turns_and_the_baseline_gets_one_plain_run(self):
        code, out, trees, recs = self.measured("--ab-ref", "last-release")
        self.assertEqual((code, trees), (0, ["this", "other", "other", "this"] * 2))
        self.assertIn("against v1.2.3, same machine", out)
        self.assertEqual([(r["open_ms"], r["calib_secs"]) for r in recs], [(1001.0, 0.03)])

    def test_a_pair_that_could_not_be_made_fails(self):
        code, out, trees, _ = self.measured("--ab-ref", "abc", scale_test=False)
        self.assertEqual((code, trees), (1, ["this"]))
        self.assertIn("abc NOT COMPARED", out)

    def test_this_tree_is_judged_and_recorded_when_the_other_commit_fails(self):
        def refused(*_):
            raise subprocess.CalledProcessError(128, "git", stderr="no such ref")
        for kw, ran in (({"broken": 2}, 2), ({"broken": 3}, 3), ({"old": refused}, 1), ({"tag": refused}, 1)):
            code, out, trees, recs = self.measured("--ab-ref", "last-release", **kw)
            self.assertEqual((code, len(trees), len(recs)), (1, ran, 1), kw)
            self.assertIn("100000 elements against baseline", out)
            self.assertIn("NOT COMPARED: ", out)
        with self.assertRaises(SystemExit):
            self.measured("--ab-ref", "last-release", broken=1)

    def test_private_memory_is_judged_in_the_pair(self):
        def pair(**sides):
            return self.measured("--ab-ref", "last-release", sides=sides)[:2]
        more = {"peak_private_bytes": 1024 * 1048576 * 1.15}
        self.assertEqual(pair()[0], 0)
        code, out = pair(this=more)
        self.assertEqual(code, 1)
        self.assertIn("100000: peak_private_mb +15% (v1.2.3 1024.0, now 1177.6, limit +10%)", out)
        self.assertEqual(pair(other=more)[0], 0)
        none = {"peak_private_bytes": None}
        for sides, of in (({"this": none}, "this tree"), ({"other": none}, "v1.2.3"), ({"this": none, "other": none}, "v1.2.3")):
            code, out = pair(**sides)
            self.assertEqual(code, 1)
            self.assertIn(f"100000: peak_private_mb NOT MEASURED for {of}", out)
        self.assertEqual(self.measured(sides={"this": none})[0], 1)

    def test_a_render_bench_without_a_result_fails(self):
        self.assertEqual(self.measured("--render")[0], 1)
        full = {"gpu_full_ms": 9.0, "orbit_fps": 3.0}
        self.assertEqual(self.measured("--render", render=lambda size, exes: [full])[0], 0)
        self.assertEqual(self.measured("--render", render=lambda size, exes: [{"gpu_first_frame_ms": 9.0, "orbit_fps": 3.0}])[0], 1)

    def test_the_3d_part_is_compared_with_the_same_scene_of_the_other_commit(self):
        full = {"gpu_full_ms": 1000.0, "orbit_fps": 3.0, "render_elements": 20000}
        def got(other, mine=full):
            asked = []
            code, out, _, recs = self.measured("--render", "--ab-ref", "last-release",
                                               render=lambda size, exes: asked.append((size, len(exes))) or [mine, other])
            self.assertEqual(asked[0][1], 2)
            return code, out, recs
        with mock.patch.object(b.platform, "system", lambda: "Linux"):
            code, out, recs = got(full)
            self.assertEqual((code, recs[0]["render_elements"], recs[0]["target"]), (0, 20000, 100000))
            self.assertIn("gpu_full_ms +30% (v1.2.3 1000.0, now 1300.0", got(full, {**full, "gpu_full_ms": 1300.0})[1])
            for other in (None, {**full, "orbit_fps": None}):
                code, out, _ = got(other)
                self.assertEqual(code, 1)
                self.assertRegex(out, r"20000: .*orbit_fps NOT MEASURED for v1.2.3")
            def no_build(*a):
                if a:
                    raise subprocess.CalledProcessError(101, "cargo", stderr="does not build")
                return "exe"
            code, out, _, _ = self.measured("--render", "--ab-ref", "x", exe=no_build, render=lambda size, exes: [full])
            self.assertEqual(code, 1)
            self.assertIn("20000: x 3D NOT COMPARED", out)

    def test_an_open_orbit_gets_one_more_set_in_the_same_job_and_then_fails(self):
        side = lambda *v, start="app": b.aggregate_render([{"orbit_fps": x, "gpu_full_ms": 9.0, "render_start": start} for x in v])
        still, wide, less = side(1.0, 1.01), side(0.9, 1.1), side(0.8, 0.81)
        def run(*sets):
            asked = []
            def render(size, exes):
                asked.append(size)
                return [{**x, "render_elements": size} if x else None for x in sets[len(asked) - 1]]
            with mock.patch.object(b.platform, "system", lambda: "Linux"):
                code, out, _, recs = self.measured("--render", "--ab-ref", "last-release", render=render)
            return code, len(asked), out, recs[0]
        self.assertEqual(run([still, still])[:2], (0, 1))
        self.assertEqual(run([less, still])[:2], (1, 1), "a red is never measured again")
        code, sets, out, rec = run([wide, wide], [still, still])
        self.assertEqual((code, sets, rec["orbit_samples"]), (0, 2, [1.0, 1.01]))
        for part in ("set 1, this tree: full picture ms [9.0, 9.0], orbit fps [0.9, 1.1], scatter 20 %", "set 2 for the orbit, v1.2.3: "):
            self.assertIn(part, out)
        self.assertEqual(run([wide, wide], [less, still])[:2], (1, 2))
        code, _, out, _ = run([wide, wide], [side(1.0, 1.01, start="full"), still])
        self.assertEqual((code, "the bench started as mixed" in out), (1, True))
        code, sets, out, _ = run([wide, still], [wide, still])
        self.assertEqual((code, sets), (1, 2))
        self.assertIn("100000: orbit_fps NOT JUDGED, scatter 20 % (v1.2.3 1.005, now 1.000)", out)
        self.assertEqual(run([wide, wide], [None, still])[:2], (1, 2))
        notes, asked = [], []
        with mock.patch.object(b, "STARTED", b.time.time() - 60 * b.STEP_MIN - 1), \
                mock.patch.object(b, "render_lines", lambda size, exes: asked.append(size) or [wide, wide]):
            self.assertEqual((b.render_judged(7, ["a", "b"], ["this", "v"], None, notes), asked), ([wide, wide], [7]))
        self.assertIn("no time for a second set", notes[-1])
        # open against the baseline and a loss in the pair: the loss stays
        scattered = {"orbit_fps": 0.9801, "orbit_samples": WIDE_ORBIT, "calib_secs": 0.03, "calib_secs_now": 0.03}
        sets = [[less, still], [side(0.99, 1.0), still]]
        asked.clear()
        with mock.patch.object(b, "render_lines", lambda size, exes: asked.append(size) or sets[len(asked) - 1]):
            got = b.render_judged(7, ["a", "b"], ["this", "v"], scattered, [])
        self.assertEqual((len(asked), got[0]["orbit_samples"]), (1, [0.8, 0.81]))
        self.assertEqual(status(b.judge(scattered, {**less, "calib_secs": 0.03}))["orbit_fps"], "open")
        alone = {**wide, "orbit_fps": 1.0}
        for base, sets in (({"orbit_fps": 1.0, "calib_secs": 0.03, "calib_secs_now": 0.03}, 2), ({"orbit_fps": 0.5, "calib_secs": 0.03, "calib_secs_now": 0.03}, 1), (None, 1)):
            asked.clear()
            with mock.patch.object(b, "render_lines", lambda size, exes: asked.append(size) or [alone]):
                b.render_judged(7, ["a"], ["this"], base, [])
            self.assertEqual(len(asked), sets, base)

    def test_figures_of_100k_are_compared_only_with_100k(self):
        old = line(gpu_first_frame_ms=10.0, orbit_fps=30.0)  # a baseline from before render_elements
        new = line(render_elements=20000, gpu_first_frame_ms=90.0, orbit_fps=3.0, gpu_first_frame_100k_ms=10.0, orbit_100k_fps=20.0)
        got = status(b.judge(old, new))
        self.assertEqual([got[k] for k in ("gpu_first_frame_ms", "orbit_fps", "gpu_first_frame_100k_ms", "orbit_100k_fps")],
                         ["none", "none", "ok", "worse"])
        self.assertEqual(status(b.judge(old, {**new, "orbit_100k_fps": 29.0, "orbit_noise_100k": 0.2}))["orbit_100k_fps"], "open")
        self.assertEqual(status(b.judge(old, {**new, "orbit_100k_fps": 29.0, "orbit_noise": 0.2}))["orbit_100k_fps"], "ok")
        self.assertEqual(status(b.judge(old, {**new, "orbit_100k_fps": None}))["orbit_100k_fps"], "gone")

    def test_windows_also_needs_100k_of_this_tree_and_every_run_names_what_3d_leaves_out(self):
        full = {"gpu_full_ms": 9.0, "orbit_fps": 3.0, "render_elements": 20000}
        for system, own, code in (("Windows", full, 0), ("Windows", None, 1), ("Linux", None, 0)):
            asked = []
            def render(size, exes):
                asked.append((size, len(exes)))
                return [own] if size == 100000 else [full, full]
            with mock.patch.object(b.platform, "system", lambda: system), mock.patch.object(b, "LATER_SAVES", {}):
                got, out, _, recs = self.measured("--render", "--ab-ref", "last-release", render=render)
            self.assertEqual(got, code, (system, own))
            self.assertEqual(asked, [(20000, 2)] + [(100000, 1)] * (system == "Windows"))
            self.assertEqual(recs[0].get("gpu_full_100k_ms"), own and 9.0)
            self.assertEqual("100000: gpu_full_ms, orbit_fps NOT MEASURED" in out, code == 1)
            self.assertIn("250000 elements: not measured in 3D", out)
            self.assertEqual("100000 elements: not measured in 3D" in out, system == "Linux")
        self.assertIn("250000 elements: not measured in 3D", self.measured()[1])

    def test_the_full_picture_counts_not_the_first_frame(self):
        r = {"cold_first_frame_ms": 1500.0, "first_frame_ms": 1000.0, "settle_ms": 236000.0, "settle_frames": 77, "moving": {"p50_ms": 500.0}}
        self.assertEqual([b.render_figures(r)[k] for k in ("gpu_full_ms", "orbit_fps")], [236500.0, 2.0])
        for gone in ({"settle_frames": b.SETTLE_MAX}, {"settle_ms": None}):
            self.assertIsNone(b.render_figures({**r, **gone})["gpu_full_ms"])
        with open(os.path.join(b.ROOT, "crates", "render", "src", "synth.rs"), encoding="utf-8") as f:
            self.assertIn(f"const MAX: u32 = {b.SETTLE_MAX};", f.read())

    def test_the_builds_render_in_turn_and_one_that_fails_drops_out(self):
        ran = []
        def once(size, frames, exe, start):
            ran.append(exe)
            return None if exe == "bad" else {"gpu_full_ms": 5.0, "orbit_fps": 2.0}
        with mock.patch.object(b, "render_once", once):
            both = b.render_lines(7, ["a", "b"], runs=3)
            self.assertEqual(("".join(ran), [x["render_runs"] for x in both], both[0]["render_elements"]), ("abbaab", [3, 3], 7))
            ran.clear()
            self.assertIsNone(b.render_lines(7, ["a", "bad"], runs=3)[1])
            self.assertEqual(ran, ["a", "bad", "a", "a"])

    def test_a_bench_that_did_not_start_as_the_app_is_not_measured(self):
        both = lambda size, exes: [{"gpu_full_ms": 5000.0, "orbit_fps": 2.0, "orbit_samples": [2.0] * 5} for _ in exes]
        for starts, lean, red in ((("app", "app"), True, ""), (("app", None), False, ""), ((None, "app"), True, "20000: 3D NOT MEASURED"),
                                  (("full", "app"), True, "20000: 3D NOT MEASURED"), (("app", None), True, "v1.2.3: 20000: 3D NOT MEASURED"),
                                  (("mixed", "app"), True, "20000: 3D NOT MEASURED")):
            code, out = self.measured("--render", "--ab-ref", "last-release", render=both, starts=starts, lean=lean)[:2]
            self.assertEqual((code, red in out, "3D NOT MEASURED" in out), (int(bool(red)), True, bool(red)), (starts, lean, out[-400:]))

    def test_the_old_start_is_printed_with_both_numbers_and_never_judged(self):
        def side(full):
            return {"gpu_full_ms": full, "orbit_fps": 2.0, "orbit_samples": [2.0] * 5, "render_elements": 20000}
        notes = []
        with mock.patch.object(b, "render_lines", lambda size, exes, runs, start: [side(8000.0), side(5000.0)] if start == "full" else 1 / 0):
            b.old_start(20000, ["a", "b"], "v1", [side(5200.0), side(5000.0)], notes)
        said = "\n".join(notes)
        self.assertIn("v1 -> this tree: gpu_full_ms 5000.0 -> 8000.0 (+60 %)", said)
        self.assertIn("gpu_full_ms is RED with the old start and not with the app's: old 5000.0 -> 8000.0 (+60 %), app 5000.0 -> 5200.0 (+4 %, ok)", said)
        self.assertEqual(said.count("RED"), 1)

    def test_a_3d_baseline_of_the_old_start_never_counts_as_passed_and_a_loss_stays_red(self):
        old = {**line(), "render_elements": 20000, "orbit_fps": 2.0, "gpu_full_ms": 5000.0}
        new = {**old, "render_start": "app"}
        def told(base, now):
            with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"GITHUB_OUTPUT": os.path.join(d, "o")}):
                code, out = self.verdict(base, now)
                got = os.path.exists(os.path.join(d, "o")) and "baseline_3d=judged" in open(os.path.join(d, "o"), encoding="utf-8").read()
            return code, out.count("NOT JUDGED (mixed start)"), "NOT CHECKED: 100000: 3D against the stored baseline" in out, got
        self.assertEqual(told(old, new), (0, 2, True, False))
        self.assertEqual(told(old, {**new, "orbit_fps": 1.0}), (1, 1, True, False))
        self.assertEqual(told(line(), new), (0, 0, True, False), "no 3D baseline at all")
        for same in (old, new):
            self.assertEqual(told(same, same), (0, 0, False, True))
        self.assertEqual(told(line(), line()), (0, 0, False, False), "a size without 3D says nothing")

    def test_only_a_whole_3d_pair_with_the_last_release_is_told_to_the_release(self):
        both = lambda size, exes: [{"gpu_full_ms": 5000.0, "orbit_fps": 2.0, "orbit_samples": [2.0] * 5} for _ in exes]
        half = lambda size, exes: [both(size, exes)[0], None][:len(exes)]
        for ref, render, starts, lean, want in (("last-release", both, ("app", "app"), True, True), ("last-release", both, ("app", None), False, True),
                                                ("8b5ee24c", both, ("app", None), False, False), ("last-release", half, ("app", "app"), True, False),
                                                ("last-release", both, ("full", "app"), True, False), ("last-release", both, ("app", None), True, False)):
            with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"GITHUB_OUTPUT": os.path.join(d, "o")}):
                self.measured("--render", "--ab-ref", ref, render=render, starts=starts, lean=lean)
                got = os.path.exists(os.path.join(d, "o")) and "pair_3d=last-release" in open(os.path.join(d, "o"), encoding="utf-8").read()
            self.assertEqual(got, want, (ref, starts, lean))

    def test_a_release_bench_starts_as_its_own_app_does(self):
        def tree(d, shell, synth):
            for path, text in ((("app", "src", "shell.rs"), shell), (("render", "src", "synth.rs"), synth)):
                os.makedirs(os.path.join(d, "crates", *path[:-1]), exist_ok=True)
                with open(os.path.join(d, "crates", *path), "w", encoding="utf-8") as f:
                    f.write(text)
            return lambda: open(os.path.join(d, "crates", "render", "src", "synth.rs"), encoding="utf-8").read()
        with tempfile.TemporaryDirectory() as d:
            read = tree(d, "Renderer::new(", b.OLD_RIG)
            self.assertEqual((b.start_like_app(d), read()), (False, b.OLD_RIG))
            read = tree(d, "Renderer::new_on(", b.OLD_RIG)
            self.assertEqual((b.start_like_app(d), read()), (True, b.APP_RIG))
            self.assertEqual((b.start_like_app(d), read()), (True, b.APP_RIG))
            for shell, synth in (("Renderer::new_on(", ""), ("Renderer::new_on( set_placement_cull(", b.OLD_RIG)):
                read = tree(d, shell, synth)
                self.assertRaises(ValueError, b.start_like_app, d)
                self.assertEqual(read(), synth)

    def test_the_last_release_is_the_newest_tag_of_another_commit(self):
        rows = ["a1 refs/tags/v2.9.0", "a2 refs/tags/v2.10.0", "a3 refs/tags/v2.10.0^{}", "a4 refs/tags/v2.11.0-web.1", "a5 refs/tags/v2.8.9"]
        for head, want in (("ff", "v2.10.0"), ("a3", "v2.9.0")):
            self.assertEqual(b.last_release(lambda *a: head if a[0] == "rev-parse" else "\n".join(rows)), want)
        with self.assertRaises(SystemExit):
            b.last_release(lambda *a: "a1" if a[0] == "rev-parse" else rows[0])

    def test_dashboard_names_metrics_sizes_and_verdict(self):
        with tempfile.TemporaryDirectory() as d:
            self.run_check(d, [line()], base=True)
            self.run_check(d, [line(open_ms=1500.0)])
            page = open(os.path.join(d, "d.html"), encoding="utf-8").read()
            for s in ("100,000 elements", "open_ms", "class=worse", "<svg", "plan_regen_ms"):
                self.assertIn(s, page)


class Workflow(unittest.TestCase):
    def test_every_night_has_a_pair_and_the_weekly_one_names_a_whole_commit(self):
        with open(os.path.join(b.ROOT, ".github", "workflows", "perf.yml"), encoding="utf-8") as f:
            flow = f.read()
        ref = re.search(r"AB_REF: (.*)", flow)[1]
        weekly = re.search(r"github\.event\.schedule == '([^']+)' && '([0-9a-f]+)'", ref)
        self.assertIn(f"- cron: '{weekly[1]}'", flow)
        self.assertEqual(len(weekly[2]), 40, "a server gives a commit only by its whole name")
        self.assertIn("'last-release'", ref)
        self.assertIn("github.event.schedule != '" + weekly[1], flow)

    def test_a_run_of_only_another_part_does_not_start_the_scale_jobs(self):
        with open(os.path.join(b.ROOT, ".github", "workflows", "perf.yml"), encoding="utf-8") as f:
            flow = f.read()
        only = re.findall(r"^      (\w+):\n        description: (?:>-\n +)?only ", flow, re.M)
        self.assertGreater(len(only), 6)
        cond = re.search(r"^  scale:\n    name: .*\n(?: *#.*\n)*    if: (.*)", flow, re.M)[1]
        self.assertTrue(cond.startswith("${{ inputs.scale || ("), cond)
        for name in set(only) - {"scale"}:
            self.assertRegex(cond, rf"!inputs\.{name}\b|inputs\.{name} == ''")


class SaveOnWindows(unittest.TestCase):
    """The error rates of the rule on real runs: 2000 pairs of 4 whole runs a side from each machine."""

    def rates(self, slower):
        out = []
        for runs in SAVED:
            draw, hits = random.Random(7), dict.fromkeys(("any", "save_ms", "save_p90_ms", "save_first_ms"), 0)
            for _ in range(2000):
                eight = draw.sample(runs, 8)
                ref, cur = (b.best([line(os="Windows", save_ms=r[0] * f, later_saves_ms=[v * f for v in r[1:]]) for r in side])
                            for side, f in ((eight[:4], 1.0), (eight[4:], slower)))
                red = {r[0] for r in b.judge(ref, cur) if r[4] == "worse"}
                for k in hits:
                    hits[k] += bool(red) if k == "any" else k in red
            out.append({k: v / 2000 for k, v in hits.items()})
        return out

    def test_identical_code_is_red_in_at_most_five_percent(self):
        for r in self.rates(1.0):
            self.assertLessEqual(r["any"], 0.05, r)

    def test_a_loss_the_limit_allows_is_seldom_red(self):
        for r in self.rates(1.05):
            self.assertLessEqual(r["any"], 0.10, r)

    def test_fifteen_percent_more_is_found_and_forty_percent_also_by_the_first_save_and_the_tail(self):
        for r in self.rates(1.15):
            self.assertGreaterEqual(r["save_ms"], 0.95, r)
        for r in self.rates(1.4):
            self.assertGreaterEqual(min(r.values()), 0.95, r)


if __name__ == "__main__":
    unittest.main()
