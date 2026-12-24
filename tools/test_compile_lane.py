# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/compile_lane.py: python tools/test_compile_lane.py"""
import os
import re
import unittest
from unittest import mock

import compile_lane

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


class Fake:
    def __init__(self, missing=(), conflicts=(), errors=()):
        self.missing, self.conflicts, self.errors = missing, conflicts, errors
        self.branch, self.calls = None, []

    def __call__(self, cmd):
        self.calls.append(cmd)
        if cmd[1] == "rev-parse":
            b = cmd[-1].removeprefix("origin/").removesuffix("^{commit}")
            if b in self.missing:
                return 1, ""
            self.branch = b
            return 0, "0123456789\n"
        if cmd[1] == "merge" and cmd[2] != "--abort":
            return (1, "CONFLICT in x") if self.branch in self.conflicts else (0, "")
        if cmd[0] == "cargo" and self.branch in self.errors:
            return 101, "warning: w\nsrc/a.rs:1:2: error[E0001]: broken\nerror: could not compile\n"
        return 0, ""


def lane(*branches, **kw):
    fake, printed = Fake(**kw), []
    with mock.patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": ""}):
        code = compile_lane.main(["m", *branches], run=fake, out=printed.append)
    return code, "\n".join(printed), fake


class Lane(unittest.TestCase):
    def test_every_branch_is_checked_after_a_red_one(self):
        code, text, fake = lane("a", "b", "c", "d", errors=("a",), conflicts=("b",), missing=("c",))
        self.assertEqual(code, 1)
        self.assertEqual(text.split("== verdicts\n")[1].splitlines(), ["a: ERROR", "b: ERROR", "c: ERROR", "d: OK"])
        self.assertIn("src/a.rs:1:2: error[E0001]: broken", text)
        self.assertNotIn("  warning: w", text)
        # a: every check ran although the first was red; b conflicts and c is missing: nothing compiled
        self.assertEqual(sum(c[0] == "cargo" for c in fake.calls), 2 * len(compile_lane.CHECKS))
        self.assertIn(["git", "merge", "--abort"], fake.calls)

    def test_a_collision_in_the_readme_alone_is_settled(self):
        for unmerged, red in (("README.md\n", 0), ("README.md\ncrates/a.rs\n", 1)):
            fake = Fake(conflicts=("a",))
            run = lambda cmd: (0, unmerged) if "--diff-filter=U" in cmd else fake(cmd)
            with mock.patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": ""}):
                self.assertEqual(compile_lane.main(["m", "a"], run=run, out=lambda _: None), red, unmerged)

    def test_all_green(self):
        self.assertEqual(lane("a", "b")[0], 0)

    def test_an_unexpected_failure_of_one_branch_does_not_end_the_lane(self):
        def run(cmd):
            raise OSError("disk full")

        printed = []
        self.assertEqual(compile_lane.main(["m", "a", "b"], run=run, out=printed.append), 1)
        self.assertIn("b: ERROR", printed)

    def test_the_first_errors_or_else_the_tail(self):
        self.assertEqual(compile_lane.first_errors("a\nerror: no matching package\nb"), ["error: no matching package"])
        self.assertEqual(compile_lane.first_errors("a\nkilled"), ["a", "killed"])

    def test_windows_code_is_named(self):
        with mock.patch.object(compile_lane, "sh", return_value=(0, "#[cfg(windows)]\nfn f() {}")):
            self.assertEqual(compile_lane.windows_only(["x/a.rs", "Cargo.lock", "b.md"], [r"^Cargo\.lock$"]),
                             ["x/a.rs", "Cargo.lock"])

    def test_a_red_headless_build_alone_makes_the_branch_red(self):
        cli = next(cmd for name, cmd in compile_lane.CHECKS if name == "headless ddc-cli (link)")
        self.assertNotIn("ddc-app", cli)

        def run(cmd):
            return (101, "error: headless") if cmd == cli else Fake()(cmd)

        printed = []
        self.assertEqual(compile_lane.main(["m", "a"], run=run, out=printed.append), 1)
        self.assertIn("a: ERROR", printed)

    def test_the_named_features_exist(self):
        for item in compile_lane.FEATURES.split(","):
            crate, feature = item.split("/")
            with open(os.path.join(ROOT, "crates", crate.removeprefix("ddc-"), "Cargo.toml"), encoding="utf-8") as f:
                table = re.search(r"^\[features\]\n(.*?)(?=^\[|\Z)", f.read(), re.M | re.S)[1]
            self.assertRegex(table, re.compile(rf"^{re.escape(feature)} *=", re.M), item)


if __name__ == "__main__":
    unittest.main()
