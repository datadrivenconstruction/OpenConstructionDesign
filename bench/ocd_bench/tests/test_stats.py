# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
import math
import unittest

from ocd_bench import recorder as R
from ocd_bench import stats as S


def run(task, status="pass", usd=1.0, rep=0, passed=None, total=None):
    ok = status == "pass"
    return {"task_id": task, "repeat": rep, "status": status,
            "oracles": {"passed": passed if passed is not None else (4 if ok else 1), "total": total or 4},
            "cost": {"usd": usd}, "time_s": {"total": 10.0, "model": 6.0, "tool": 2.0},
            "tokens": {"input_tokens": 100, "output_tokens": 10, "cache_read_tokens": 0},
            "calls": {"tool": 5}, "refused": {"model": 1, "tool": 0, "unclassified": 0},
            "retries": {"total": 0}, "flags": []}


def many(spec, usd=1.0):
    """spec: {task: "ppf"} p = pass, f = fail, c = crash."""
    names = {"p": "pass", "f": "fail", "c": "crash", "t": "timeout", "n": "not_run"}
    return [run(t, names[ch], usd, i) for t, s in spec.items() for i, ch in enumerate(s)]


class StatsTests(unittest.TestCase):
    def test_pass_rate_is_macro_over_tasks(self):
        tasks, _ = S.group(many({"a": "ppp", "b": "f"}))
        self.assertAlmostEqual(S.pass_rate(tasks), 0.5)  # not 3/4

    def test_pass_hat_k_matches_hand_count(self):
        tasks, _ = S.group(many({"a": "ppf"}))  # n=3, c=2
        self.assertAlmostEqual(S.pass_hat_k(tasks, 1)[0], 2 / 3)
        self.assertAlmostEqual(S.pass_hat_k(tasks, 2)[0], 1 / 3)   # C(2,2)/C(3,2)
        self.assertAlmostEqual(S.pass_hat_k(tasks, 3)[0], 0.0)
        tasks, _ = S.group(many({"a": "ppp", "b": "fff"}))
        self.assertAlmostEqual(S.pass_hat_k(tasks, 3)[0], 0.5)

    def test_pass_hat_k_leaves_out_short_tasks_and_says_so(self):
        tasks, _ = S.group(many({"a": "ppp", "b": "p"}))
        v, left = S.pass_hat_k(tasks, 3)
        self.assertEqual((v, left), (1.0, 1))
        self.assertEqual(S.pass_hat_k(tasks, 4), (None, 2))

    def test_unreliable_model_falls_with_k_reliable_does_not(self):
        flaky, _ = S.group(many({t: "ppf" for t in "abcdef"}))
        steady, _ = S.group(many({**{t: "ppp" for t in "abcd"}, **{t: "fff" for t in "ef"}}))
        self.assertAlmostEqual(S.pass_rate(flaky), S.pass_rate(steady))
        self.assertGreater(S.pass_hat_k(steady, 3)[0], S.pass_hat_k(flaky, 3)[0] + 0.4)

    def test_crash_timeout_count_as_failures_not_skips(self):
        tasks, skipped = S.group(many({"a": "pcft", "b": "n"}))
        self.assertEqual(skipped, 1)
        self.assertNotIn("b", tasks)
        self.assertAlmostEqual(S.pass_rate(tasks), 0.25)
        s = S.summarize(many({"a": "pcft", "b": "n"}), b=200)
        self.assertEqual(s["failed_runs_by_status"]["crash"], 1)
        self.assertEqual(s["not_run"], 1)

    def test_ci_is_deterministic_and_wider_with_fewer_tasks(self):
        big, _ = S.group(many({str(i): "ppf" if i % 2 else "pff" for i in range(40)}))
        small, _ = S.group(many({str(i): "ppf" if i % 2 else "pff" for i in range(6)}))
        a = S.bootstrap_ci(big, S.pass_rate, b=1000)
        self.assertEqual(a, S.bootstrap_ci(big, S.pass_rate, b=1000))
        b = S.bootstrap_ci(small, S.pass_rate, b=1000)
        self.assertGreater(b[1] - b[0], a[1] - a[0])
        p = S.pass_rate(big)
        self.assertLessEqual(a[0], p)
        self.assertGreaterEqual(a[1], p)

    def test_ci_resamples_runs_inside_a_task_too(self):
        one, _ = S.group(many({"only": "ppffpfpf"}))
        lo, hi = S.bootstrap_ci(one, S.pass_rate, b=1000)
        self.assertLess(lo, 0.5)
        self.assertGreater(hi, 0.5)

    def test_ci_of_all_equal_tasks_is_a_point(self):
        t, _ = S.group(many({str(i): "ppp" for i in range(5)}))
        self.assertEqual(S.bootstrap_ci(t, S.pass_rate, b=200), (1.0, 1.0))

    def test_cost_per_solved_counts_failed_spend(self):
        recs = many({"a": "pf", "b": "ff"}, usd=2.0)
        t, _ = S.group(recs)
        self.assertAlmostEqual(S.cost_per_solved(t), 8.0)  # 4 runs * 2.0 / 1 solved
        t, _ = S.group(many({"a": "ff"}))
        self.assertIsNone(S.cost_per_solved(t))

    def test_one_unpriced_run_makes_totals_unknown_not_smaller(self):
        recs = many({"a": "pp"})
        recs[1]["cost"]["usd"] = None
        t, _ = S.group(recs)
        self.assertEqual(S.spend(t), (None, 1))
        self.assertIsNone(S.cost_per_solved(t))
        s = S.summarize(recs, b=100)
        self.assertIsNone(s["usd_per_run"])
        self.assertEqual(s["runs_unpriced"], 1)

    def test_pareto_front(self):
        pts = [(1.0, 0.5), (2.0, 0.7), (2.0, 0.6), (3.0, 0.7), (0.5, 0.2), (None, 0.9), (1.0, 0.5)]
        # (1,.5) twice: neither dominates the other; (2,.6) and (3,.7) are dominated; None is unplaceable
        self.assertEqual(sorted(S.pareto_front(pts)), [0, 1, 4, 6])

    def test_paired_difference_and_verdict(self):
        a, _ = S.group(many({str(i): "ppp" for i in range(10)}))
        b, _ = S.group(many({str(i): "fff" for i in range(10)}))
        d, ci, n = S.paired_diff_ci(a, b, b=500)
        self.assertEqual((d, n), (1.0, 10))
        self.assertEqual(S.verdict(d, ci), "A better")
        self.assertEqual(S.verdict(*S.paired_diff_ci(b, a, b=500)[:2]), "B better")
        same = S.paired_diff_ci(a, a, b=500)
        self.assertEqual(S.verdict(same[0], same[1]), "no distinguishable difference")

    def test_overlapping_models_get_no_winner(self):
        a, _ = S.group(many({str(i): "pf" if i % 2 else "pp" for i in range(4)}))
        b, _ = S.group(many({str(i): "pf" if i % 2 else "pf" for i in range(4)}))
        d, ci, _ = S.paired_diff_ci(a, b, b=800)
        self.assertGreater(d, 0)
        self.assertEqual(S.verdict(d, ci), "no distinguishable difference")

    def test_summary_fields(self):
        s = S.summarize(many({"a": "ppf", "b": "fff"}), b=300)
        self.assertEqual((s["tasks"], s["runs"]), (2, 6))
        self.assertAlmostEqual(s["solved"], (2 / 3 + 0) / 2)
        self.assertAlmostEqual(s["usd_total"], 6.0)
        self.assertAlmostEqual(s["cost_per_solved"], 3.0)
        self.assertEqual(s["pass_hat_k"][3]["tasks_with_fewer_runs"], 0)
        self.assertAlmostEqual(s["checks_passed"], (2 * 4 + 4 * 1) / 24)
        self.assertEqual(s["time_s_per_run"]["total"], 10.0)

    def test_svg_is_valid_and_names_unplotted(self):
        rows = [{"name": "A&B", "cost": 0.1, "quality": 0.5, "quality_ci": (0.3, 0.7)},
                {"name": "C", "cost": 1.0, "quality": 0.8, "quality_ci": None},
                {"name": "Free?", "cost": None, "quality": 0.9}]
        svg = S.svg_pareto(rows)
        import xml.dom.minidom
        xml.dom.minidom.parseString(svg)
        self.assertIn("A&amp;B", svg)
        self.assertIn("not plotted, no price: Free?", svg)


if __name__ == "__main__":
    unittest.main()
