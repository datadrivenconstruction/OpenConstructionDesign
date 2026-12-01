# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/ci_skip.py: python tools/test_ci_skip.py"""
import contextlib
import io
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


if __name__ == "__main__":
    unittest.main()
