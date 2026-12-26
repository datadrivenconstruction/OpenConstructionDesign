# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/ci_skip.py: python tools/test_ci_skip.py"""
import contextlib
import io
import json
import os
import unittest
from unittest import mock

import ci_skip

WIN, LIN = "windows-latest", "ubuntu-latest"


def run(n, **kw):
    return {"id": n, "run_number": n, "head_sha": "a", "status": "completed", "event": "schedule",
            "conclusion": "failure", "html_url": f"u{n}", **kw}


def job(name, conclusion="success"):
    return {"name": name, "conclusion": conclusion}


def jobs(*systems):
    return [job(f"test ddc-app 1/10 ({s})", "failure") for s in systems] + [job("ci ok", "failure")]


def found(runs, js, *systems):
    r = ci_skip.find(runs, lambda i: js, "a", "9", systems)
    return r and r["id"]


class Skip(unittest.TestCase):
    def test_same_scope_skips(self):
        self.assertEqual(found([run(1)], jobs(WIN), WIN), 1)
        self.assertEqual(found([run(1, event="workflow_dispatch")], jobs(WIN, LIN), WIN, LIN), 1)

    def test_the_scope_job_of_a_dispatched_run_is_ignored(self):
        self.assertEqual(found([run(1)], jobs(WIN) + [job("commit already checked", "skipped")], WIN), 1)

    def test_both_systems_cover_windows_but_not_the_reverse(self):
        self.assertEqual(found([run(1)], jobs(WIN, LIN), WIN), 1)
        self.assertIsNone(found([run(1)], jobs(WIN), WIN, LIN))

    def test_newest_wins(self):
        self.assertEqual(found([run(1), run(3), run(2)], jobs(WIN), WIN), 3)

    def test_runs_that_do_not_count(self):
        for kw in ({"conclusion": "cancelled"}, {"status": "in_progress"}, {"event": "pull_request"},
                   {"head_sha": "b"}, {"id": 9}):
            self.assertIsNone(found([run(1, **kw)], jobs(WIN), WIN), kw)

    def test_a_job_that_did_not_finish_spoils_the_run(self):
        for c in ("cancelled", "skipped", "timed_out", None):
            self.assertIsNone(found([run(1)], jobs(WIN) + [job("clippy", c)], WIN), c)
        self.assertIsNone(found([run(1)], [], WIN))

    def output(self, *answers):
        with mock.patch.object(ci_skip, "api", side_effect=answers), contextlib.redirect_stderr(io.StringIO()), \
                contextlib.redirect_stdout(io.StringIO()) as out:
            ci_skip.main(["x", "o/r", "a", "9", WIN])
        return out.getvalue().split()

    def test_output(self):
        self.assertEqual(self.output([run(1)], jobs(WIN)), ["skip=true", "prior=failure", "url=u1"])

    def test_a_failed_call_runs_the_tests(self):
        self.assertEqual(self.output(OSError("no api")), ["skip=false"])
        self.assertEqual(self.output([run(1)], OSError("no api")), ["skip=false"])


SHA = "a" * 40
WANT = {"test": 2, "generator": 1, "heavy": 1}


def gate(**change):
    out = [job(n) for n in ci_skip.REQUIRED] + [job(f"test ddc-{c} (windows-latest)") for c in "ab"]
    out += [job("generator ${{ x }} (non-blocking)", "skipped"), job("timing and heavy ${{ x }}", "skipped"),
            job("macOS build check (beta, advisory)", "skipped"), job("perf budgets", "skipped"), job("fmt (advisory)", "failure")]
    for j in out:
        j["conclusion"] = change.get(j["name"], j["conclusion"])
    return out


def full():
    out = [j for j in gate() if j["conclusion"] != "skipped"] + [job("perf budgets", "skipped")]
    out += [job(f"test ddc-{c} (ubuntu-latest)") for c in "ab"]
    out += [job("generator ddc-gen 1/1 (non-blocking)", "failure")]
    return out + [job(f"timing and heavy ddc-a ({s}, non-blocking)") for s in (WIN, LIN)]


def green(n=1, **kw):
    return run(n, **{"conclusion": "success", "head_sha": SHA, **kw})


class Green(unittest.TestCase):
    def found(self, runs, js, scope="gate"):
        r = ci_skip.find_green(runs, lambda i: js, SHA, "9", scope, WANT)
        return r and r["id"]

    def test_the_same_commit_green(self):
        for event in ("workflow_dispatch", "push", "schedule"):
            self.assertEqual(self.found([green(event=event)], gate()), 1)

    def test_the_same_commit_red_cancelled_or_not_finished(self):
        for kw in ({"conclusion": "failure"}, {"conclusion": "cancelled"}, {"conclusion": None, "status": "in_progress"},
                   {"conclusion": "timed_out"}, {"conclusion": "skipped"}, {"event": "pull_request"},
                   {"head_sha": "b" * 40}, {"id": 9}):
            self.assertIsNone(self.found([green(**kw)], gate()), kw)

    def test_no_run(self):
        self.assertIsNone(self.found([], gate()))
        self.assertIsNone(self.found([green()], []))

    def test_each_required_job_must_be_there_and_green(self):
        for name in ci_skip.REQUIRED + ("test ddc-a (windows-latest)",):
            for c in ("failure", "cancelled", "skipped", "timed_out", None):
                self.assertIsNone(self.found([green()], gate(**{name: c})), (name, c))
            self.assertIsNone(self.found([green()], [j for j in gate() if j["name"] != name]), name)

    def test_a_new_job_that_is_not_known_as_advisory_must_be_green(self):
        self.assertIsNone(self.found([green()], gate() + [job("new check", "failure")]))
        self.assertIsNone(self.found([green()], gate() + [job("new check", "skipped")]))

    def test_a_run_that_was_itself_skipped_does_not_count(self):
        js = [j for j in gate() if not j["name"].startswith("test ")] + [job("test ${{ matrix }}", "skipped")]
        self.assertIsNone(self.found([green()], js))

    def test_an_older_green_run_counts_beside_a_newer_cancelled_one(self):
        self.assertEqual(self.found([green(1), green(2, conclusion="cancelled")], gate()), 1)

    def test_a_newer_red_run_wins_over_an_older_green_one(self):
        self.assertIsNone(self.found([green(1), green(2, conclusion="failure")], gate()))
        self.assertEqual(self.found([green(2), green(1, conclusion="failure")], gate()), 2)

    def test_a_gate_is_not_a_full_run(self):
        self.assertIsNone(self.found([green()], gate(), "full"))
        self.assertEqual(self.found([green()], full(), "full"), 1)
        self.assertEqual(self.found([green()], full(), "gate"), 1)

    def test_a_full_run_that_lacks_a_part(self):
        for start in ("test ddc-a (ubuntu", "generator ", "timing and heavy ddc-a (ubuntu"):
            self.assertIsNone(self.found([green()], [j for j in full() if not j["name"].startswith(start)], "full"), start)
        for start in ("generator ", "timing and heavy "):
            js = full()
            [j.update(conclusion="cancelled") for j in js if j["name"].startswith(start)]
            self.assertIsNone(self.found([green()], js, "full"), start)

    def output(self, *answers, sha=SHA, scope="gate"):
        with mock.patch.object(ci_skip, "api", side_effect=answers), mock.patch.object(ci_skip, "units", return_value=WANT), \
                contextlib.redirect_stderr(io.StringIO()), contextlib.redirect_stdout(io.StringIO()) as out:
            ci_skip.main(["x", "green", scope, "o/r", sha, "9"])
        return out.getvalue().split()

    def test_output(self):
        self.assertEqual(self.output([green()], gate()), ["skip=true", "url=u1"])
        self.assertEqual(self.output([green(conclusion="failure")], gate()), ["skip=false"])

    def test_every_error_runs_the_gate(self):
        for answers in ((OSError("no api"),), ([green()], OSError("no api")), ([{"id": 1}], gate()), ([green()], [{}])):
            self.assertEqual(self.output(*answers), ["skip=false"])
        self.assertEqual(self.output([green()], gate(), sha="short"), ["skip=false"])
        self.assertEqual(self.output([green()], gate(), scope="other"), ["skip=false"])

    def test_the_real_ci_yml_can_be_counted(self):
        with open(ci_skip.os.path.join(ci_skip.os.path.dirname(ci_skip.os.path.dirname(ci_skip.os.path.abspath(ci_skip.__file__))),
                                       ".github", "workflows", "ci.yml"), encoding="utf-8") as f:
            n = ci_skip.units(f.read())
        self.assertTrue(n["test"] > 10 and n["generator"] > 3 and n["heavy"] > 3, n)


class RealRuns(unittest.TestCase):
    """The job lists of two green runs as GitHub gave them, with the job counts of their own ci.yml."""

    def setUp(self):
        with open(os.path.join(os.path.dirname(os.path.abspath(ci_skip.__file__)), "ci_runs_fixture.json"), encoding="utf-8") as f:
            self.runs = json.load(f)
        for r in self.runs.values():
            self.assertFalse(ci_skip.is_green([job(*j) for j in r["jobs"]], "gate", r["want"]))
            # younger than both runs
            r["jobs"].append(["browser editor tests / web acceptance", "success"])

    def green(self, scope, change=None, drop=()):
        r = self.runs[scope]
        js = [job(n, (change or {}).get(n, c)) for n, c in r["jobs"] if n not in drop]
        self.assertTrue(set(change or {}) | set(drop) <= {n for n, _ in r["jobs"]})
        return ci_skip.is_green(js, scope, r["want"])

    def test_green_runs_are_green(self):
        self.assertTrue(self.green("gate"))
        self.assertTrue(self.green("full"))
        for scope, r in self.runs.items():
            self.assertIn(["perf budgets", "skipped"], r["jobs"])
            self.assertTrue(ci_skip.is_finished([job(*j) for j in r["jobs"]], scope, r["want"]))

    def test_only_a_skip_of_the_perf_budgets_is_no_gap(self):
        for scope in self.runs:
            for c in ("failure", "cancelled", "timed_out", None):
                self.assertFalse(self.green(scope, {"perf budgets": c}), (scope, c))
            js = [job(*j) for j in self.runs[scope]["jobs"]]
            self.assertFalse(ci_skip.is_green(js + [job("perf budgets / perf budgets (release)", "skipped")], scope, self.runs[scope]["want"]))

    def test_every_other_job_must_be_green(self):
        for scope, r in self.runs.items():
            for n, c in r["jobs"]:
                if n != "perf budgets" and not n.startswith(ci_skip.ADVISORY):
                    for bad in ("skipped", "cancelled", "failure"):
                        self.assertFalse(self.green(scope, {n: bad}), (scope, n, bad))
            for n in ci_skip.REQUIRED:
                self.assertFalse(self.green(scope, drop=[n]), (scope, n))


    def test_the_jobs_required_by_name_are_in_the_workflows(self):
        root = os.path.dirname(os.path.dirname(os.path.abspath(ci_skip.__file__)))
        text = {n: open(os.path.join(root, ".github", "workflows", n), encoding="utf-8").read() for n in ("ci.yml", "web-editor-tests.yml")}
        for n in ci_skip.REQUIRED:
            caller, _, called = n.partition(" / ")
            self.assertTrue(f"    name: {caller}\n" in text["ci.yml"] or f"\n  {caller}:\n" in text["ci.yml"], n)
            self.assertTrue(not called or f"    name: {called}\n" in text["web-editor-tests.yml"], n)


class Finished(unittest.TestCase):
    def found(self, runs, js, scope="full"):
        r = ci_skip.find_finished(runs, lambda i: js, SHA, "9", scope, WANT)
        return r and (r[0]["id"], r[1])

    def test_green_and_red_are_verdicts(self):
        self.assertEqual(self.found([green()], full()), (1, "success"))
        js = full()
        [j.update(conclusion="failure") for j in js if j["name"] in ("test ddc-a (ubuntu-latest)", "gate ok")]
        self.assertEqual(self.found([green(conclusion="failure")], js), (1, "failure"))

    def test_an_unfinished_run_is_no_verdict(self):
        for kw in ({"conclusion": "cancelled"}, {"conclusion": "timed_out"}, {"status": "in_progress", "conclusion": None},
                   {"event": "pull_request"}, {"head_sha": "b" * 40}, {"id": 9}):
            self.assertIsNone(self.found([green(**kw)], full()), kw)
        for start in ("test ddc-a (ubuntu", "generator ", "timing and heavy ddc-a (ubuntu", "clippy", "gate ok"):
            self.assertIsNone(self.found([green()], [j for j in full() if not j["name"].startswith(start)]), start)
            for c in ("cancelled", "skipped", None):
                js = full()
                [j.update(conclusion=c) for j in js if j["name"].startswith(start)]
                self.assertIsNone(self.found([green()], js), (start, c))

    def test_a_red_of_a_job_that_runs_again_is_not_passed_on(self):
        red = [green(conclusion="failure")]
        skipped = lambda js: ci_skip.find_skipped(red, lambda i: js, SHA, "9", "full", WANT)[1]
        for names, want in ((ci_skip.AGAIN[:1], "success"), (ci_skip.AGAIN, "success"),
                            ((ci_skip.AGAIN[1], "test ddc-a (ubuntu-latest)"), "failure"), (("clippy (warnings allowed)",), "failure"), ((), "failure")):
            js = full()
            [j.update(conclusion="failure") for j in js if j["name"] in (*names, "gate ok")]
            self.assertEqual(skipped(js), want, names)
            # a release asks for the whole verdict of the run
            self.assertEqual(self.found(red, js), (1, "failure"), names)
        self.assertIsNone(ci_skip.find_skipped([], lambda i: [], SHA, "9", "full", WANT))

    def test_a_skipped_night_passes_on_to_the_run_that_tested(self):
        skipped = [job(n) for n in ci_skip.REQUIRED]
        runs = [green(1, conclusion="failure"), green(2, conclusion="failure")]
        red = full()
        [j.update(conclusion="failure") for j in red if j["name"] == "gate ok"]
        r = ci_skip.find_finished(runs, lambda i: skipped if i == 2 else red, SHA, "9", "full", WANT)
        self.assertEqual((r[0]["id"], r[1]), (1, "failure"))

    def test_a_run_without_the_generator_and_timing_jobs_is_no_full_verdict(self):
        js = full()
        js = [j for j in js if not j["name"].startswith(("generator ", "timing and heavy "))]
        js += [job("generator ${{ x }} (non-blocking)", "skipped"), job("timing and heavy ${{ x }}", "skipped")]
        self.assertIsNone(self.found([green()], js))
        self.assertIsNone(ci_skip.find_green([green()], lambda i: js, SHA, "9", "full", WANT))

    def test_output(self):
        def out(*answers):
            with mock.patch.object(ci_skip, "api", side_effect=answers), mock.patch.object(ci_skip, "units", return_value=WANT), \
                    contextlib.redirect_stderr(io.StringIO()), contextlib.redirect_stdout(io.StringIO()) as o:
                ci_skip.main(["x", "finished", "full", "o/r", SHA, "9"])
            return o.getvalue().split()

        self.assertEqual(out([green()], full()), ["skip=true", "prior=success", "url=u1"])
        self.assertEqual(out(OSError("no api")), ["skip=false"])


class Nonblocking(unittest.TestCase):
    def test_red_jobs_are_named_and_the_required_ones_left_out(self):
        js = full() + [job("non-blocking report", None), job("preview plan", "skipped")]
        lines = ci_skip.nonblocking(js)
        self.assertEqual(lines[1:], ["- failure: fmt (advisory)", "- failure: generator ddc-gen 1/1 (non-blocking)"])
        self.assertIn("2 of", lines[0])
        self.assertEqual(len(ci_skip.nonblocking([job("generator a"), job("gate ok", "failure")])), 1)

    def test_the_report_job_does_not_spoil_a_green_run(self):
        self.assertTrue(ci_skip.is_green(full() + [job("non-blocking report", "skipped")], "full", WANT))


if __name__ == "__main__":
    unittest.main()
