# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""The schedule and the job order of ci.yml: python tools/test_ci_order.py"""
import os
import re
import unittest
from datetime import datetime, timedelta, timezone

import ci_archive
import preview_tag

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
with open(os.path.join(ROOT, ".github", "workflows", "ci.yml"), encoding="utf-8") as f:
    CI = f.read()


def block(name):
    return re.search(rf"^  {name}:\n(.*?)(?=^  \S|\Z)", CI, re.M | re.S).group(1)


def needs(name):
    m = re.search(r"^    needs: \[?([^\]\n]+)", block(name), re.M)
    return {x.strip() for x in m[1].split(",")} if m else set()


BUILDS = {"build-app", "build-libs", "build-any", "build-cli"}
TESTS = {"test-app": "build-app", "test-libs": "build-libs", "test-any": "build-any"}


class Order(unittest.TestCase):
    def test_every_group_has_its_jobs_and_each_is_required(self):
        jobs = set(re.findall(r"^  ((?:build|test)-[a-z]+):$", CI, re.M))
        self.assertEqual(jobs, BUILDS | set(TESTS))
        self.assertLessEqual(jobs, needs("gate-ok"))
        for name in sorted(jobs):
            self.assertIn(f'"${{{{ needs.{name}.result }}}}"', block("gate-ok"), name)
        used = {g for j in jobs for g in re.findall(r"groups\)\['([a-z-]+)'\]", block(j))}
        self.assertEqual(used, set(ci_archive.GROUPS))
        for name in {j for j in jobs if j.startswith("build")} - set(TESTS.values()):
            group = re.search(r"groups\)\['([a-z-]+)'\]", block(name))[1]
            self.assertEqual(ci_archive.GROUPS[group][2], 0, "a group with shards needs a test job")

    def test_tests_wait_for_their_own_build_only(self):
        for name, build in TESTS.items():
            self.assertEqual(needs(name), {"plan", build})

    def test_a_run_of_some_groups_is_never_a_green_gate(self):
        self.assertIn('if [ -n "${{ inputs.only }}" ]; then echo "gate: only ${{ inputs.only }} ran, this is no gate"; exit 1; fi', block("gate-ok"))

    def test_only_main_saves_caches_unless_asked(self):
        self.assertIn("CACHE_WRITE: ${{ github.ref == 'refs/heads/main' || inputs.fill_cache == true }}", CI)
        self.assertIn("save-if: ${{ env.CACHE_WRITE }}", block("build-app"))
        with open(os.path.join(ROOT, ".github", "workflows", "branch-check.yml"), encoding="utf-8") as f:
            check = f.read()
        self.assertEqual(check.count("uses: Swatinem/rust-cache"), check.count("github.ref == 'refs/heads/main'"))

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
            self.assertLessEqual({"plan", *BUILDS, "clippy", "wasm", "release-budgets"}, needs(name), name)
            self.assertIn("if: ${{ !cancelled() && needs.plan.result == 'success'", block(name), name)
        for name in blocking:
            self.assertFalse(needs(name) & {"generator", "heavy", "uq", "macos-check"}, name)

    def test_the_red_of_the_non_blocking_jobs_is_reported(self):
        self.assertEqual(needs("nonblocking"), {"plan", "gate-ok", "generator", "heavy", "uq", "macos-check"})
        self.assertIn("if: ${{ always()", block("nonblocking"))
        self.assertIn("non-blocking report", block("gate-ok"))

    def test_a_skipped_red_commit_stays_red_and_the_preview_release_is_not_skipped_with_the_tests(self):
        self.assertIn('[ "${{ needs.plan.outputs.prior }}" = failure ]', block("gate-ok"))
        self.assertIn("!cancelled() && needs.preview-plan.result == 'success'", block("preview-release"))


if __name__ == "__main__":
    unittest.main()
