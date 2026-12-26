# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of the verdict, ledger and dashboard of tools/perf_budget.py (no cargo)."""
import contextlib
import io
import json
import os
import re
import subprocess
import tempfile
import unittest
from unittest import mock

import perf_budget as b


def line(size=100000, calib=0.03, **kw):
    base = {"target": size, "elements": size + 5, "calib_secs": calib, "open_ms": 1000.0, "plan_regen_ms": 200.0,
            "select_click_ms": 30.0, "save_ms": 900.0, "save2_ms": 900.0, "ifc_export_ms": 5000.0, "peak_memory_bytes": 2048 * 1048576}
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

    def test_an_unlike_machine_never_excuses_more_memory(self):
        for calib in (0.02, 0.03, 0.06):
            more = line(calib=calib, peak_memory_bytes=2300 * 1048576)
            self.assertEqual(status(b.judge(line(), more))["peak_memory_mb"], "worse", calib)

    def test_orbit_fps_is_better_when_higher(self):
        base = line(render_elements=20000, orbit_fps=30.0)
        self.assertEqual(status(b.judge(base, line(render_elements=20000, orbit_fps=26.0)))["orbit_fps"], "worse")
        self.assertEqual(status(b.judge(base, line(render_elements=20000, orbit_fps=45.0)))["orbit_fps"], "ok")

    def test_orbit_noise_widens_the_limit(self):
        base = line(render_elements=20000, orbit_fps=30.0)
        self.assertEqual(status(b.judge(base, line(render_elements=20000, orbit_fps=24.0)))["orbit_fps"], "worse")
        self.assertEqual(status(b.judge(base, line(render_elements=20000, orbit_fps=24.0, orbit_noise=0.2)))["orbit_fps"], "ok")
        self.assertEqual(status(b.judge(base, line(render_elements=20000, orbit_fps=15.0, orbit_noise=0.2)))["orbit_fps"], "worse")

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

    def measured(self, *args, scale_test=True, render=None, exe=None, broken=None, old=None, tag="v1.2.3"):
        """main() with cargo and git replaced: exit code, output, trees in the order they ran."""
        trees = []

        def cargo(size, reps, cwd=b.ROOT, target="target"):
            trees.append("this" if cwd == b.ROOT else "other")
            if len(trees) == broken:
                raise SystemExit("scale test failed")
            return line(size, open_ms=1000.0 + len(trees))
        with tempfile.TemporaryDirectory() as d, contextlib.redirect_stdout(io.StringIO()) as out, \
                mock.patch.object(b, "cargo_line", cargo), mock.patch.object(b, "render_lines", render or (lambda size, exes: [None] * len(exes))), \
                mock.patch.object(b, "release_exe", exe or (lambda *a: "exe")), \
                mock.patch.object(b, "ab_worktree", old or (lambda ref: "other" if scale_test else None)), \
                mock.patch.object(b, "last_release", tag if callable(tag) else lambda: tag), mock.patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": ""}):
            code = b.main(["--sizes", "100000", "--ledger", os.path.join(d, "l"), "--dashboard", os.path.join(d, "h"), *args])
            recs = b.read_ledger(os.path.join(d, "l"))
        return code, out.getvalue(), trees, recs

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

    def test_figures_of_100k_are_compared_only_with_100k(self):
        old = line(gpu_first_frame_ms=10.0, orbit_fps=30.0)  # a baseline from before render_elements
        new = line(render_elements=20000, gpu_first_frame_ms=90.0, orbit_fps=3.0, gpu_first_frame_100k_ms=10.0, orbit_100k_fps=20.0)
        got = status(b.judge(old, new))
        self.assertEqual([got[k] for k in ("gpu_first_frame_ms", "orbit_fps", "gpu_first_frame_100k_ms", "orbit_100k_fps")],
                         ["none", "none", "ok", "worse"])
        self.assertEqual(status(b.judge(old, {**new, "orbit_noise_100k": 0.2}))["orbit_100k_fps"], "ok")
        self.assertEqual(status(b.judge(old, {**new, "orbit_noise": 0.2}))["orbit_100k_fps"], "worse")
        self.assertEqual(status(b.judge(old, {**new, "orbit_100k_fps": None}))["orbit_100k_fps"], "gone")

    def test_windows_also_needs_100k_of_this_tree_and_every_run_names_what_3d_leaves_out(self):
        full = {"gpu_full_ms": 9.0, "orbit_fps": 3.0, "render_elements": 20000}
        for system, own, code in (("Windows", full, 0), ("Windows", None, 1), ("Linux", None, 0)):
            asked = []
            def render(size, exes):
                asked.append((size, len(exes)))
                return [own] if size == 100000 else [full, full]
            with mock.patch.object(b.platform, "system", lambda: system):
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
        def once(size, frames, exe):
            ran.append(exe)
            return None if exe == "bad" else {"gpu_full_ms": 5.0, "orbit_fps": 2.0}
        with mock.patch.object(b, "render_once", once):
            both = b.render_lines(7, ["a", "b"], runs=3)
            self.assertEqual(("".join(ran), [x["render_runs"] for x in both], both[0]["render_elements"]), ("abbaab", [3, 3], 7))
            ran.clear()
            self.assertIsNone(b.render_lines(7, ["a", "bad"], runs=3)[1])
            self.assertEqual(ran, ["a", "bad", "a", "a"])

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


if __name__ == "__main__":
    unittest.main()
