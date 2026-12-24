# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/compile_lane.py: python tools/test_compile_lane.py"""
import json
import os
import re
import shutil
import stat
import tempfile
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

    def test_the_named_features_exist(self):
        for item in compile_lane.FEATURES.split(","):
            crate, feature = item.split("/")
            with open(os.path.join(ROOT, "crates", crate.removeprefix("ddc-"), "Cargo.toml"), encoding="utf-8") as f:
                table = re.search(r"^\[features\]\n(.*?)(?=^\[|\Z)", f.read(), re.M | re.S)[1]
            self.assertRegex(table, re.compile(rf"^{re.escape(feature)} *=", re.M), item)


class Batch(unittest.TestCase):
    """Real git branches in a small repository; only cargo is replaced. A file crates/<c>/<x>.t holds
    `test <name>` and `red <name>` lines, a file with `broken` does not compile."""

    def setUp(self):
        self.home, self.dir = os.getcwd(), tempfile.mkdtemp()
        os.chdir(self.dir)
        self.env = mock.patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": "", "GITHUB_ENV": os.path.join(self.dir, "env")})
        self.env.start()
        self.cargo = []
        self.git("init", "-q", "-b", "main")
        for k, v in (("user.name", "t"), ("user.email", "t@t"), ("core.autocrlf", "false"), ("commit.gpgsign", "false")):
            self.git("config", k, v)
        self.commit("main", {"README.md": "main\n", "crates/geom/base.t": "test base_ok\n", "crates/app/base.t": "test app_ok\n"}, new=False)
        self.main = self.git("rev-parse", "HEAD").strip()

    def tearDown(self):
        self.env.stop()
        os.chdir(self.home)
        shutil.rmtree(self.dir, onerror=lambda f, p, e: (os.chmod(p, stat.S_IWRITE), f(p)))

    def git(self, *a):
        code, out = compile_lane.sh(["git", *a])
        self.assertEqual(code, 0, out)
        return out

    def commit(self, branch, files, new=True):
        if new:
            self.git("checkout", "-q", "-f", "-b", branch, self.main)
        for path, text in files.items():
            os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
            with open(path, "w", encoding="utf-8", newline="\n") as f:
                f.write(text)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", branch)

    def run_(self, cmd):
        if cmd[0] == "git":
            return compile_lane.sh(cmd)
        self.cargo.append(cmd)
        crates = [cmd[i + 1][4:] for i, w in enumerate(cmd) if w == "-p"]
        lines = []
        for c in os.listdir("crates"):
            for name in sorted(os.listdir(f"crates/{c}")):
                with open(f"crates/{c}/{name}", encoding="utf-8") as f:
                    lines += [x for x in f.read().splitlines() if c in crates or x == "broken"]
        if "broken" in lines:
            return 101, "src/a.rs:1:2: error[E0001]: broken\n"
        if "--exact" not in cmd:
            return 0, ""
        out, code = [], 0
        for t in cmd[cmd.index("--exact") + 1:]:
            if f"test {t}" in lines:
                code = 101 if f"red {t}" in lines else code
                out.append(f"test {t} ... {'FAILED' if f'red {t}' in lines else 'ok'}")
        return code, "\n".join(out)

    def batch(self, text, log=""):
        said = []
        st = compile_lane.merge(self.main, text, self.run_)
        compile_lane.settle(st, self.run_, said.append)
        self.cargo.clear()
        compile_lane.blame(st, log, self.run_, said.append)
        return st, compile_lane.verdicts(st)

    @staticmethod
    def log(crate, *failed):
        return (f"== cargo test -p {crate}\n==== test verdict for {crate} ====\nFailed tests: {len(failed)}\n"
                + "".join(f"    {t}\n" for t in failed) + f"verdict: FAILED\n[{crate}] exit 1\n")

    def many(self, n, red):
        for i in range(1, n + 1):
            text = f"test t{i}\n" + (red.get(i, ""))
            self.commit(f"b{i}", {f"crates/geom/f{i}.t": text})
        return "; ".join(f"b{i}" for i in range(1, n + 1))

    def test_each_red_test_names_its_branch_and_only_the_reds_run_again(self):
        text = self.many(9, {3: "red t3\n", 8: "red base_ok\n"})
        st, lines = self.batch(text, self.log("ddc-geom", "t3", "base_ok"))
        self.assertEqual(st["red"], {"b3": ["ddc-geom t3"], "b8": ["ddc-geom base_ok"]})
        self.assertEqual(sum(x.startswith("GREEN") for x in lines), 7)
        named = {t for c in self.cargo if "--exact" in c for t in c[c.index("--exact") + 1:]}
        self.assertEqual(named, {"t3", "base_ok"})
        # the whole batch, main alone, then at most log2(9) states per red
        self.assertLessEqual(sum("--exact" in c for c in self.cargo), 2 + 2 * 4)
        self.assertEqual(self.git("ls-files").count("crates/geom/f"), 9, "the whole batch is checked out again")

    def test_a_red_of_main_blames_no_branch(self):
        self.git("checkout", "-q", "main")
        self.commit("main", {"crates/geom/old.t": "test old\nred old\n"}, new=False)
        self.main = self.git("rev-parse", "HEAD").strip()
        st, lines = self.batch(self.many(3, {}), self.log("ddc-geom", "old"))
        self.assertEqual(st["red"], {})
        self.assertIn("NOTE red on main without any branch: ddc-geom old", lines)

    def test_reds_of_a_base_the_branches_share_are_named_once_and_keep_the_batch_red(self):
        main = self.main
        self.commit("train", {"crates/geom/tr.t": "test tr\nred tr\n"})
        self.main = self.git("rev-parse", "HEAD").strip()
        text = self.many(4, {3: "red t3\n"})
        self.main = main
        st, lines = self.batch(text, self.log("ddc-geom", "tr", "t3"))
        self.assertEqual(st["red"], {"b3": ["ddc-geom t3"]})
        self.assertEqual(st["base"][1], ["ddc-geom tr"])
        self.assertEqual(st["unplaced"], [])
        self.assertIn("RED BASE", lines[0])
        self.assertTrue(any(x.startswith("GREEN BUT FOR ITS BASE b1") for x in lines))

    def test_a_test_red_only_once_is_noted(self):
        st, lines = self.batch(self.many(3, {}), self.log("ddc-geom", "t2"))
        self.assertIn("NOTE red once, green when run again alone: ddc-geom t2", lines)
        self.assertEqual(st["red"], {})

    def test_branches_that_break_the_build_are_left_out_and_the_rest_is_tested(self):
        st, lines = self.batch(self.many(6, {1: "broken\n", 5: "broken\n"}))
        self.assertEqual([r["branch"] for r in st["in"]], ["b2", "b3", "b4", "b6"])
        self.assertEqual(sorted(b for b, _ in st["out"]), ["b1", "b5"])
        self.assertIn("error[E0001]: broken", "\n".join(lines))

    def test_main_that_does_not_compile_is_said(self):
        self.git("checkout", "-q", "main")
        self.commit("main", {"crates/geom/x.t": "broken\n"}, new=False)
        self.main = self.git("rev-parse", "HEAD").strip()
        with self.assertRaisesRegex(RuntimeError, "main itself does not compile"):
            self.batch(self.many(2, {}))

    def test_conflicts_are_left_out_and_the_readme_alone_is_none(self):
        self.commit("a", {"crates/geom/base.t": "test base_ok\ntest a\n", "README.md": "a\n"})
        self.commit("b", {"crates/geom/base.t": "test base_ok\ntest b\n"})
        self.commit("c", {"README.md": "c\n", "crates/geom/c.t": "test c\n"})
        st, lines = self.batch("a; b; c; gone")
        self.assertEqual([r["branch"] for r in st["in"]], ["a", "c"])
        self.assertEqual(st["out"], [["gone", "no such ref"], ["b", "conflict with an earlier branch of the list: crates/geom/base.t"]])
        self.assertTrue(all(any(x.startswith(f"RED {b}") for x in lines) for b in ("b", "gone")))

    def test_a_red_that_cannot_be_placed_leaves_no_branch_green(self):
        log = "[independent dwg reader] exit 1\n"
        _, lines = self.batch(self.many(2, {}), log)
        self.assertEqual([x.split()[0] for x in lines], ["UNCLEAR", "UNCLEAR", "NOT"])

    def test_a_crash_beside_a_named_red_is_not_lost(self):
        log = self.log("ddc-geom", "t1").replace("verdict:", "Problems: 1\n    ddc-geom: 1 test targets failed (crash?)\nverdict:")
        st, _ = self.batch(self.many(2, {1: "red t1\n"}), log)
        self.assertEqual(st["red"], {"b1": ["ddc-geom t1"]})
        self.assertEqual(st["unplaced"], ["ddc-geom: 1 test targets failed (crash?)"])

    def test_a_compile_error_of_the_tests_step_is_not_lost(self):
        _, lines = self.batch(self.many(2, {}), "[check app] exit 101\n")
        self.assertNotIn("GREEN", " ".join(lines))

    def test_a_filter_without_a_test_belongs_to_the_branch_that_names_it(self):
        self.many(2, {})
        st, _ = self.batch("b1 word; b2 app_ok", "no test of ddc-app matches the filter 'word'\n[ddc-app filter] exit 0\n")
        self.assertEqual(list(st["red"]), ["b1"])

    def test_what_is_compiled_is_what_the_tests_step_runs(self):
        self.commit("a", {"crates/app/x.t": "test x\n", "crates/geom/x.t": "test y\n"})
        self.commit("b", {"crates/cli/x.t": "test z\n"})
        st = compile_lane.merge(self.main, "a x; b", self.run_)
        self.assertEqual(compile_lane.packages(st["in"]), ["ddc-geom"])
        self.assertIn(["cargo", "test", "--no-run", "--locked", "-p", "ddc-app"], compile_lane.build_commands(st["in"]))
        st = compile_lane.merge(self.main, "b ddc-cli", self.run_)
        self.assertEqual(compile_lane.packages(st["in"]), ["ddc-cli"])

    def test_the_command_line_keeps_the_state_and_ends_red_without_branches(self):
        self.many(2, {2: "broken\n"})
        said = []
        self.assertEqual(compile_lane.main(["merge", self.main, "b1 word; b2"], self.run_, said.append), 0)
        self.assertEqual(compile_lane.main(["settle"], self.run_, said.append), 0)
        with open("env", encoding="utf-8") as f:
            self.assertEqual(f.read(), "pkgs=ddc-geom\nBATCH_CRATES=\nBATCH_FILTER=word\n")
        with open("batch.json", encoding="utf-8") as f:
            self.assertEqual(json.load(f)["out"][0][0], "b2")
        self.assertEqual(compile_lane.main(["merge", self.main, "gone"], self.run_, said.append), 1)

    def test_the_plan_parts_the_windows_branches(self):
        self.commit("w", {"crates/geom/w.rs": "#[cfg(windows)]\nfn f() {}\n"})
        self.commit("u", {"crates/geom/u.t": "test u\n"})
        rows = compile_lane.plan(self.main, "auto", "w x y; u ddc-geom", self.run_)
        self.assertEqual([(r["os"], r["batch"], r["sfx"]) for r in rows],
                         [("ubuntu-latest", "u ddc-geom", ""), ("windows-latest", "w x y", "-2")])
        for bad in ("", "a; a", "a ddc-app"):
            with self.assertRaises(SystemExit):
                compile_lane.parse_list(bad)


class Part(unittest.TestCase):
    def test_the_parts_hold_every_test_once_and_agree_on_both_sides(self):
        names = [f"m::t{i}" for i in range(400)]
        secs = {names[i]: 100.0 - i for i in range(40)}
        got = [compile_lane.part(names, k, 4, secs) for k in (1, 2, 3, 4)]
        self.assertEqual(sorted(sum(got, [])), sorted(names))
        load = [sum(secs.get(t, 0) for t in g) for g in got]
        self.assertLess(max(load) - min(load), 60)
        # a side that lacks some of the tests still has the others in the same part
        for k, g in enumerate(got, 1):
            self.assertEqual(compile_lane.part(names[::3], k, 4, secs), [t for t in names[::3] if t in g])


if __name__ == "__main__":
    unittest.main()
