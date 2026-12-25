# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""python tools/test_repo_checks.py"""
import os
import unittest

import repo_checks as r


def read(name):
    with open(os.path.join(r.ROOT, ".github", "workflows", name), encoding="utf-8") as f:
        return f.read()


class Checks(unittest.TestCase):
    def test_every_script_of_the_lint_job_is_found(self):
        ci = read("ci.yml")
        got = [c[0] for c in r.commands(ci)]
        for name in ("name_lint", "readme_paths", "test_release_notes", "test_repo_checks"):
            self.assertIn(f"tools/{name}.py", got)
        job = ci.split("\n  names:\n")[1].split("\n  build:\n")[0]
        self.assertEqual(len(got), job.count("python tools/"))

    def test_a_job_without_checks_is_an_error(self):
        with self.assertRaises(SystemExit):
            r.commands("jobs:\n  names:\n    steps: []\n")

    def test_every_push_to_main_is_checked(self):
        flow = read("readme-paths.yml")
        self.assertIn("python tools/repo_checks.py", flow)
        self.assertIn("  push:\n    branches: [main]\n", flow)
        self.assertNotIn("paths", flow.split("permissions:")[0].replace("name: readme paths", ""))


if __name__ == "__main__":
    unittest.main()
