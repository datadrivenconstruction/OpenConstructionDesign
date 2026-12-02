# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/autoland.py on fixture run logs: python tools/test_autoland.py"""
import os
import sys
import tempfile
import unittest
from datetime import datetime, timedelta, timezone

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import autoland as a  # noqa: E402


def log(*lines):
    return "\n".join("2026-12-02T10:00:00.0000000Z " + l for l in lines) + "\nCleaning up orphan processes\n"


APP = "test ddc-app 1/8 (windows-latest)"
MODEL = "test ddc-model (windows-latest)"

BASE = a.merge_jobs([
    (APP, "failure", log("test elem::old_red ... FAILED", "test elem::a ... ok", "test elem::b ... ok")),
    (MODEL, "success", log("test m::x ... ok")),
    ("clippy (warnings allowed)", "success", ""),
    ("generator ddc-app 1/4 (non-blocking)", "failure", ""),
])[0]


def run(app_lines, model="test m::x ... ok", extra=()):
    return a.merge_jobs([(APP, "failure" if any("FAILED" in l for l in app_lines) else "success", log(*app_lines)),
                         (MODEL, "success", log(model)), *extra])


class Parse(unittest.TestCase):
    def test_statuses_by_crate_and_name(self):
        self.assertEqual(BASE[("ddc-app", "elem::old_red")], "FAILED")
        self.assertEqual(BASE[("ddc-model", "m::x")], "ok")

    def test_failed_wins_over_ok_in_another_shard(self):
        st, _ = a.merge_jobs([(APP, "failure", log("test t ... FAILED")), ("test ddc-app 2/8 (windows-latest)", "success", log("test t ... ok"))])
        self.assertEqual(st[("ddc-app", "t")], "FAILED")

    def test_should_panic_and_ignored(self):
        st, _ = a.merge_jobs([(MODEL, "success", log("test p - should panic ... ok", "test i ... ignored"))])
        self.assertEqual(st, {("ddc-model", "p"): "ok", ("ddc-model", "i"): "ignored"})

    def test_red_job_without_red_test_is_a_problem(self):
        _, problems = a.merge_jobs([(APP, "failure", log("error[E0425]: cannot find value"))])
        self.assertTrue(problems)

    def test_red_required_job_is_a_problem_advisory_is_not(self):
        _, p = a.merge_jobs([("clippy (warnings allowed)", "failure", ""), ("fmt (advisory)", "failure", ""),
                             ("generator ddc-app 1/4 (non-blocking)", "failure", "")])
        self.assertEqual(p, ["red job: clippy (warnings allowed)"])


class NewRed(unittest.TestCase):
    def test_old_red_is_not_new(self):
        self.assertEqual(a.new_red(BASE, run(["test elem::old_red ... FAILED", "test elem::a ... ok"])[0]), [])

    def test_new_red_by_name(self):
        self.assertEqual(a.new_red(BASE, run(["test elem::a ... FAILED"])[0]), [("ddc-app", "elem::a")])

    def test_flaky_not_counted(self):
        st = run(["test elem::lifecycle::lifecycle_fast ... FAILED"])[0]
        self.assertEqual(a.new_red(BASE, st), [])

    def test_generator_filter_not_counted(self):
        with tempfile.NamedTemporaryFile("w", suffix=".txt", delete=False) as f:
            f.write("# comment\nddc-app ai::eval::tests_h01::\n")
        filters = a.load_filters(f.name)
        os.unlink(f.name)
        st = run(["test ai::eval::tests_h01::case_3 ... FAILED", "test elem::b ... FAILED"])[0]
        self.assertEqual(a.new_red(BASE, st, filters), [("ddc-app", "elem::b")])


class Release(unittest.TestCase):
    def test_flaky_and_listed_reds_do_not_block(self):
        st, pr = run(["test elem::lifecycle::lifecycle_fast ... FAILED", "test ai::eval::tests_h01::c ... FAILED"])
        self.assertEqual(a.blocking_reds(st, pr, [("ddc-app", "ai::eval::tests_h01::")]), [])

    def test_any_other_red_blocks(self):
        st, pr = run(["test elem::old_red ... FAILED"], extra=[("supply chain (required)", "failure", "")])
        self.assertEqual(a.blocking_reds(st, pr), ["red job: supply chain (required)", "ddc-app elem::old_red"])


class Readiness(unittest.TestCase):
    def test_own_new_tests_pass(self):
        ok, why = a.own_tests_pass(BASE, *run(["test elem::a ... ok", "test elem::new ... ok"]))
        self.assertTrue(ok, why)

    def test_own_new_test_red(self):
        ok, why = a.own_tests_pass(BASE, *run(["test elem::new ... FAILED"]))
        self.assertFalse(ok)
        self.assertIn("elem::new", why)

    def test_old_red_on_branch_does_not_block(self):
        self.assertTrue(a.own_tests_pass(BASE, *run(["test elem::old_red ... FAILED"]))[0])

    def test_build_failure_blocks(self):
        self.assertFalse(a.own_tests_pass(BASE, *run([], extra=[("clippy (warnings allowed)", "failure", "")]))[0])


class Bisect(unittest.TestCase):
    T = {"fix/a": {"ddc-app"}, "fix/b": {"ddc-model"}, "fix/c": {"ddc-io"}}

    def test_first_drops_branches_touching_red_crates(self):
        self.assertEqual(a.next_subset(["fix/a", "fix/b", "fix/c"], [("ddc-app", "t")], self.T, 1), ["fix/b", "fix/c"])

    def test_first_halves_when_all_or_none_touch(self):
        self.assertEqual(a.next_subset(["fix/a", "fix/b", "fix/c"], [("ddc-ui", "t")], self.T, 1), ["fix/a"])

    def test_second_halves(self):
        self.assertEqual(a.next_subset(["fix/b", "fix/c"], [("ddc-io", "t")], self.T, 2), ["fix/b"])

    def test_single_branch_has_nothing_left(self):
        self.assertEqual(a.next_subset(["fix/a"], [("ddc-app", "t")], self.T, 1), [])


class Landing(unittest.TestCase):
    def test_message_is_subject_and_at_most_five_bullets(self):
        m = a.commit_message(7, ["fix/%d" % i for i in range(9)]).splitlines()
        self.assertEqual(m[0], "autoland: train/auto-7 (9 branches)")
        self.assertEqual(len([l for l in m if l.startswith("- ")]), 5)
        self.assertEqual(m[-1], "- 5 more")

    def test_train_number(self):
        self.assertEqual(a.train_number(["train/auto-3", "train/auto-12", "train/x"]), 13)
        self.assertEqual(a.train_number([]), 1)

    def test_revert_after_one_hour_only_while_red(self):
        t0 = datetime(2026, 12, 2, 10, 0, tzinfo=timezone.utc)
        self.assertFalse(a.revert_due(t0, t0 + timedelta(minutes=59), True))
        self.assertTrue(a.revert_due(t0, t0 + timedelta(hours=1), True))
        self.assertFalse(a.revert_due(t0, t0 + timedelta(hours=2), False))


if __name__ == "__main__":
    unittest.main()
