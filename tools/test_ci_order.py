# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""The schedule and the job order of ci.yml: python tools/test_ci_order.py"""
import os
import re
import unittest
from datetime import datetime, timedelta, timezone

import preview_tag

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
with open(os.path.join(ROOT, ".github", "workflows", "ci.yml"), encoding="utf-8") as f:
    CI = f.read()


def block(name):
    return re.search(rf"^  {name}:\n(.*?)(?=^  \S|\Z)", CI, re.M | re.S).group(1)


def needs(name):
    m = re.search(r"^    needs: \[?([^\]\n]+)", block(name), re.M)
    return {x.strip() for x in m[1].split(",")} if m else set()


class Order(unittest.TestCase):
    def test_once_a_night_and_well_inside_the_publish_window(self):
        crons = re.findall(r"^    - cron: '(\d+) (\d+) \* \* \*'$", CI, re.M)
        self.assertEqual(len(crons), 1)
        minute, hour = (int(x) for x in crons[0])
        for month in (1, 7):
            start = datetime(2027, month, 15, hour, minute, tzinfo=timezone.utc)
            for h in range(5):
                self.assertTrue(preview_tag.in_window(start + timedelta(hours=h)), (month, h))

    def test_non_blocking_jobs_wait_for_the_blocking_builds_and_still_run_when_one_is_red(self):
        blocking = needs("gate-ok")
        for name in ("generator", "heavy", "uq", "macos-check"):
            self.assertNotIn(name, blocking)
            self.assertLessEqual({"plan", "build", "clippy", "wasm", "release-budgets"}, needs(name), name)
            self.assertIn("if: ${{ !cancelled() && needs.plan.result == 'success'", block(name), name)
        for name in blocking:
            self.assertFalse(needs(name) & {"generator", "heavy", "uq", "macos-check"}, name)

    def test_the_gate_reads_the_result_of_every_job_it_waits_for(self):
        self.assertEqual(set(re.findall(r"needs\.([\w-]+)\.result", block("gate-ok"))), needs("gate-ok"))
        self.assertIn("python-api", needs("gate-ok"))

    def test_the_red_of_the_non_blocking_jobs_is_reported(self):
        self.assertEqual(needs("nonblocking"), {"plan", "gate-ok", "generator", "heavy", "uq", "macos-check"})
        self.assertIn("if: ${{ always()", block("nonblocking"))
        self.assertIn("non-blocking report", block("gate-ok"))

    def test_generator_and_timing_are_left_out_only_when_asked_and_the_report_says_so(self):
        self.assertRegex(CI, r"(?m)^      leave_out_generator_and_timing:\n        description: .*\n        type: boolean\n        default: false$")
        off = "&& inputs.leave_out_generator_and_timing != true"
        using = {n for n in re.findall(r"^  ([a-z][a-z-]*):$", CI.split("\njobs:\n")[1], re.M) if "inputs.leave_out" in block(n)}
        self.assertEqual(using, {"generator", "heavy", "nonblocking"})
        for name in ("generator", "heavy"):
            self.assertIn(off, re.search(r"^    if: (.*)$", block(name), re.M)[1])
        self.assertIn("NOT CHECKED", block("nonblocking"))

    def test_a_skipped_red_commit_stays_red_and_the_preview_release_is_not_skipped_with_the_tests(self):
        self.assertIn('[ "${{ needs.plan.outputs.prior }}" = failure ]', block("gate-ok"))
        self.assertIn("!cancelled() && needs.preview-plan.result == 'success'", block("preview-release"))


if __name__ == "__main__":
    unittest.main()
