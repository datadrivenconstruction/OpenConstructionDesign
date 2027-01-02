# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/ci_archive.py: python tools/test_ci_archive.py.

The shards of an archive must run exactly what tools/ci_shard.py runs with cargo: the same binaries
with the same libtest arguments."""
import contextlib
import io
import json
import os
import re
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import ci_archive as a  # noqa: E402
import ci_shard  # noqa: E402
import ci_timing  # noqa: E402
import known_tests  # noqa: E402


def target(kind, name, **kw):
    return {"kind": [kind], "name": name, "src_path": f"/x/{name}.rs", **kw}


APP = {"name": "ddc-app", "version": "1.7.0", "manifest_path": "/x/crates/app/Cargo.toml", "features": {},
       "targets": [target("lib", "ddc_app"), target("bin", "ddc-app")]
       + [target("test", n) for n in ("app_ai_b", "app_ai_c", "app_e2e_a", "frame_budget", "x1", "x2", "x3")]}
EXES = [{"kind": "lib", "name": "ddc_app", "path": "target/debug/deps/ddc_app-1.exe"},
        {"kind": "bin", "name": "ddc-app", "path": "target/debug/deps/ddc_app-2.exe"}] + [
        {"kind": "test", "name": t["name"], "path": f"target/debug/deps/{t['name']}-3.exe"}
        for t in APP["targets"] if t["kind"] == ["test"]]


def cargo_pairs(crate, shard, tier, exes):
    """(binary path, args) that the cargo commands of ci_shard.commands run."""
    out = []
    for cmd in ci_shard.commands(crate, shard, False, tier):
        if cmd[1] != "test" or "--doc" in cmd:
            continue
        sel, args = (cmd[6:cmd.index("--")], cmd[cmd.index("--") + 1:]) if "--" in cmd else (cmd[6:], [])
        picked = []
        i = 0
        while i < len(sel):
            if sel[i] == "--lib":
                picked += [e for e in exes if e["kind"] == "lib"]
            elif sel[i] == "--tests":
                picked += [e for e in exes if e["kind"] in ("lib", "bin", "test")]
            elif sel[i] in ("--test", "--bin"):
                i += 1
                picked += [e for e in exes if e["kind"] == sel[i - 1][2:] and e["name"] == sel[i]]
            i += 1
        out += [(e["path"], tuple(args)) for e in picked]
    return sorted(out)


class Shards(unittest.TestCase):
    def setUp(self):
        # without measured times a unit is never cut: the shards run what cargo runs
        self.file = ci_shard.TIMING_FILE
        ci_shard.TIMING_FILE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "no_such_timing.json")

    def tearDown(self):
        ci_shard.TIMING_FILE = self.file

    def test_the_window_layout_tests_are_in_the_gate(self):
        names = ["layout_contract::turned::turned_windows_5", "layout_contract::turned::turned_windows_6",
                 "layout_contract::these_dialogs_do_not_read_the_global_language", "layout_fold::x", "layout_looks_tests::x",
                 "layout_contract::keys_tests::the_layer_table_is_mirrored_with_its_columns_in_line"]
        found = [u for u in ci_shard.tier_units(APP, "fast") if u[0] == "lib:layout"]
        self.assertEqual(len(found), 1)
        for n in names:
            self.assertTrue(any(f in n for f in ci_shard.LIB_GROUPS["ddc-app"]["lib:layout"]), n)

    def test_sharded_crate_runs_what_cargo_ran(self):
        man = {"ddc-app": {"pkg": APP, "exes": EXES, "bins": {}}}
        for tier in ("fast", "generator", "heavy", "all"):
            for n in (1, 3, 6):
                shards, _ = ci_shard.assign(APP, n, tier)
                for k in range(1, n + 1):
                    with contextlib.redirect_stdout(io.StringIO()):
                        plan = a.shard_of(man, k, n, tier)
                    got = sorted((e["path"], tuple(args)) for c, u in plan for e, args in a.calls(man[c], u, c, tier))
                    self.assertEqual(got, cargo_pairs("ddc-app", shards[k - 1], tier, EXES), (tier, n, k))

    def test_whole_crates_cover_the_group_once(self):
        pk = lambda n: {"name": n, "version": "1.0.0", "manifest_path": f"/x/{n}/Cargo.toml", "targets": []}
        names = ["ddc-io", "ddc-model", "ddc-geom", "ddc-ui", "ddc-ops", "ddc-cli"]
        man = {n: {"pkg": pk(n), "exes": [], "bins": {}, "here": n == "ddc-cli"} for n in names}
        seen = []
        for k in (1, 2, 3):
            with contextlib.redirect_stdout(io.StringIO()):
                seen += [(c, u[0][0]) for c, u in a.shard_of(man, k, 3, "fast")]
        # every unit once; a crate of CUT is its lib binary and its other binaries
        want = [(n, key) for n in names if n != "ddc-cli" for key in (("lib", "others") if n in ci_shard.CUT else (n,))]
        self.assertEqual(sorted(seen), sorted(want))

    def test_a_whole_crate_runs_every_binary_with_the_tier_cut(self):
        entry = {"pkg": {"name": "ddc-io"}, "exes": EXES[:3]}
        got = a.calls(entry, [("ddc-io", "crate", None)], "ddc-io", "fast")
        self.assertEqual([e["path"] for e, _ in got], [e["path"] for e in EXES[:3]])
        self.assertEqual({tuple(x) for _, x in got}, {tuple(a.ci_tiers.skips("ddc-io", "fast"))})


class Solo(unittest.TestCase):
    """The tests of ci_shard.SOLO run once, each in a process of its own, and never in the gate."""

    def test_each_runs_alone_and_the_rest_runs_the_others(self):
        for binary, solo in ci_shard.SOLO["ddc-app"].items():
            names = [*solo.values(), *(t + "_more" for t in solo.values()), "other::a", "one"]
            for tier in ("heavy", "all"):
                runs = []
                for shard in ci_shard.assign(APP, 4, tier)[0]:
                    for path, args in cargo_pairs("ddc-app", [u for u in shard if u[1] != "filtered"], tier, EXES):
                        if f"/{binary}-" in path:
                            runs.append({args[0]} & set(names) if "--exact" in args else libtest(names, args))
                for t in solo.values():
                    self.assertEqual([r for r in runs if t in r], [{t}], tier)
                rest = [r for r in runs if "one" in r]
                self.assertEqual((len(runs), len(rest)), (len(solo) + 1, 1))
            self.assertFalse([u for u in ci_shard.tier_units(APP, "fast") if u[0].startswith(binary)])

    def test_the_generator_jobs_run_what_the_filters_select(self):
        with open(os.path.join(ci_shard.ci_tiers.ROOT, ".github", "workflows", "ci.yml"), encoding="utf-8") as f:
            job = f.read().split("\n  generator:\n")[1].split("\n  heavy:\n")[0]
        specs = re.findall(r"\{crate: ddc-app, shard: (\d+)/(\d+)\}", job)
        n = len(specs)
        self.assertEqual(specs, [(str(k), str(n)) for k in range(1, n + 1)])
        filters = ci_shard.ci_tiers.filters("ddc-app", "generator")
        solo = {t: b for b, s in ci_shard.SOLO["ddc-app"].items() for t in s.values()}
        # one name per filter, a new test beside the solo tests, and a test that no filter selects
        names = [*solo, *(s + "x" if s.endswith("::") else s for s in filters), "e2e_ai_h01_tower::a_new_test", "no::filter"]
        shards = ci_shard.assign(APP, n, "generator")[0]
        self.assertEqual(sorted(len(s) for s in shards), [1] * n)  # a tower test shares its job with nothing
        for e in EXES:
            mine = [t for t in names if solo.get(t, e["name"]) == e["name"]]
            got = []
            for shard in shards:
                for path, args in cargo_pairs("ddc-app", shard, "generator", EXES):
                    if path == e["path"]:
                        got += [args[0]] if "--exact" in args else libtest(mine, args)
            want = libtest(mine, filters) if e["kind"] in ("lib", "bin", "test") else []
            self.assertEqual(sorted(got), sorted(want), e["name"])
            self.assertIn("e2e_ai_h01_tower::a_new_test", got)

    def test_the_names_are_tests_of_the_binary(self):
        root = os.path.join(ci_shard.ci_tiers.ROOT, "crates", "app", "tests")
        for binary, solo in ci_shard.SOLO["ddc-app"].items():
            every = []
            for m in ci_shard.members(os.path.join(root, binary, "main.rs")):
                with open(os.path.join(root, binary, m + ".rs"), encoding="utf-8") as f:
                    every += [f"{m}::{t}" for t in re.findall(r"#\[test\]\nfn (\w+)", f.read())]
            for t in solo.values():
                self.assertEqual([n for n in every if t in n], [t])  # the skip of the rest is a substring


def fake_names(exe):
    """Test names of a fake binary: modules of uneven size, a name inside another one, a loose test."""
    if exe["kind"] == "lib":
        names = [f"{m}::t{i}" for m, n in [("ai", 40), ("ai::eval", 30), ("ai::eval::tests_h01", 20), ("shell::menu", 25),
                                           ("shell::bar::tests", 25), ("tools", 12), ("editor::levels", 60),
                                           ("editor::walls::tests", 50), ("layout_fold", 9), ("x::ai", 5)] for i in range(n)]
        return names + ["a_split_project_parts_its_slabs_and_roof_on_the_line", "loose_a", "loose_a_more"]
    return [f"{m}::t{i}" for m, n in [("flow", 30), ("flow::deep", 20), ("other", 10)] for i in range(n)] + ["one"]


def libtest(names, args):
    """The names libtest runs for these arguments: any filter, none of the skips, as substrings."""
    pos, skip = [], []
    it = iter(args)
    for x in it:
        (skip if x == "--skip" else pos).append(next(it) if x == "--skip" else x)
    return {n for n in names if (not pos or any(f in n for f in pos)) and not any(f in n for f in skip)}


class Split(unittest.TestCase):
    """A unit measured long is cut into parts that together run exactly the tests of the whole unit."""
    MAN = {"ddc-app": {"pkg": APP, "exes": EXES, "bins": {}}}

    def runs(self, n, split):
        """{binary path: [set of tests of each run]} over every shard of n."""
        out = {}
        for k in range(1, n + 1):
            if split:
                with contextlib.redirect_stdout(io.StringIO()):
                    units = a.shard_of(self.MAN, k, n, "fast")[0][1]
            else:
                units = [u for u in ci_shard.tier_units(APP, "fast") if u[1] not in ("doc", "examples")] if k == 1 else []
            for exe, args in a.calls(self.MAN["ddc-app"], units, "ddc-app", "fast", lambda entry, e: fake_names(e)):
                out.setdefault(exe["path"], []).append(libtest(fake_names(exe), args))
        return out

    def test_parts_run_every_test_once(self):
        whole = self.runs(1, False)
        for n in (2, 6):
            got = self.runs(n, True)
            self.assertGreater(sum(map(len, got.values())), sum(map(len, whole.values())), "no unit was cut")
            for path, sets in got.items():
                want = set().union(*whole[path])
                self.assertEqual(sum(len(x) for x in sets), len(want), (n, path))  # no test twice
                self.assertEqual(set().union(*sets), want, (n, path))  # none lost

    def test_the_cut_is_even_and_does_not_depend_on_the_order(self):
        names = fake_names(EXES[0])
        cut = a.split_filters(names, [], 4)
        self.assertEqual(cut, a.split_filters(list(reversed(names)), [], 4))
        sizes = [len(libtest(names, f)) for f in cut]
        self.assertEqual(sum(sizes), len(names))
        self.assertLess(max(sizes) - min(sizes), len(names) // 4)

    def test_a_timed_module_weighs_its_seconds(self):
        names = [f"big::t{i}" for i in range(2)] + [f"small{j}::t" for j in range(8)]
        cut = a.split_filters(names, [], 2, weights={"big::": 100.0})
        self.assertEqual(sorted(len(libtest(names, f)) for f in cut), [2, 8])

    def test_a_timed_test_weighs_its_seconds(self):
        names = ["slow::t0", "slow::t1"] + [f"m{j}::t" for j in range(8)]
        cut = a.split_filters(names, [], 2, secs={"slow::t0": 100.0})
        self.assertEqual(sorted(len(libtest(names, f)) for f in cut), [1, 9])

    def test_a_module_heavier_than_a_part_is_cut_deeper(self):
        names = ["heavy::a", "heavy::b"] + [f"m{j}::t" for j in range(8)]
        cut = a.split_filters(names, [], 2, secs={"heavy::a": 50.0, "heavy::b": 50.0})
        self.assertEqual(sorted(len(libtest(names, f)) for f in cut), [5, 5])

    def test_modules_that_a_substring_cannot_tell_apart_share_a_part(self):
        names = ["a::b::t1", "a::b::t2", "z::a::b::t3", "y::t4"]
        cut = a.split_filters(names, [], 2)
        self.assertEqual(sorted(sum(len(libtest(names, f)) for f in [x]) for x in cut), [1, 3])

    def test_a_unit_that_cannot_be_cut_runs_whole_in_part_one(self):
        names = ["m::a_t", "m::b"]  # the filter `m::` would also run `m::b`, which the unit does not select
        self.assertIsNone(a.split_filters(names, ["a_t"], 2))
        entry, exe = {"pkg": {"name": "ddc-app"}}, {"kind": "lib", "path": "x"}
        with contextlib.redirect_stdout(io.StringIO()):
            parts = [a.part_args(entry, exe, ["a_t", "--skip", "q"], f"lib:rest#{i}/2", lambda *_: names) for i in (1, 2)]
        self.assertEqual(parts, [["a_t", "--skip", "q"], None])

    def test_every_part_of_a_measured_unit_is_planned_once(self):
        ci_shard.check(APP, 6)


LOG = "﻿" + r"""2026-12-05T07:43:31.7077770Z ==== tests of ddc-app ====
2026-12-05T07:43:31.7458408Z      Running lib ddc_app (target/debug/deps/ddc_app-1.exe)
2026-12-05T07:43:31.7483445Z + D:\a\x\ddc_app-1.exe shell:: --skip ai::eval::tests_h01::
2026-12-05T07:50:32.1175754Z test result: ok. 1050 passed; 0 failed; 4 ignored; 0 measured; 5910 filtered out; finished in 420.29s
2026-12-05T07:50:32.2809279Z      Running test app_e2e_b (target/debug/deps/app_e2e_b-2.exe)
2026-12-05T07:50:32.2831266Z + D:\a\x\app_e2e_b-2.exe --skip ai::eval::tests_h01::
2026-12-05T07:57:35.7527892Z test result: ok. 62 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out; finished in 423.42s
2026-12-05T07:57:35.8243154Z      Running lib ddc_app (target/debug/deps/ddc_app-1.exe)
2026-12-05T07:57:35.8262665Z + D:\a\x\ddc_app-1.exe --skip shell:: --skip tools::
2026-12-05T07:57:45.8262665Z test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 10.00s
"""


class Own(unittest.TestCase):
    NAMES = (["every_command_%d" % i for i in range(4)] + ["drawing_commands_answer_%d" % i for i in range(8)]
             + ["view_sweep::view_commands_answer_%d" % i for i in range(4)] + ["a_small_check"])

    def test_the_jobs_hold_every_test_exactly_once(self):
        for n in (1, 4, 6, len(self.NAMES) + 2):
            parts = a.own_parts(self.NAMES, n, {})
            self.assertEqual(sorted(t for p in parts for t in p), sorted(self.NAMES))
        with self.assertRaises(SystemExit):
            a.own_parts(["a_test", "a_test_more"], 2, {})

    def test_the_binary_runs_in_its_own_jobs_and_in_no_shard(self):
        builds, tests = a.matrix(True)
        own = [t for t in tests if t.get("only") == "command_invariants"]
        self.assertEqual(len(own), 2 * a.OWN["ddc-app"]["command_invariants"])
        pkg = {"name": "ddc-app", "targets": [{"kind": ["test"], "name": b, "src_path": b + ".rs"}
                                             for b in ("command_invariants", "web_draft")]}
        shards, _ = ci_shard.assign(pkg, a.GROUPS["app"][2], "fast", split=True, leave=a.OWN["ddc-app"])
        keys = [u[0] for s in shards for u in s]
        self.assertTrue(keys)
        self.assertFalse([k for k in keys if k.partition("#")[0] == "command_invariants"])


class Timing(unittest.TestCase):
    def test_units_are_timed_from_their_start_to_their_result_line(self):
        got = ci_timing.parse(LOG)["ddc-app"]
        self.assertEqual(got, {"lib:shell": {"s": 420, "tests": 1050}, "app_e2e_b": {"s": 423, "tests": 62},
                               "lib:rest": {"s": 10, "tests": 5}})

    def test_the_big_units_are_measured(self):
        units = ci_shard.timing("ddc-app")
        self.assertTrue(units)
        for key in ("lib:rest", "lib:ai", "lib:shell", "app_e2e_b"):
            self.assertGreater(units[key]["s"], 0, key)
            self.assertGreater(units[key]["tests"], 0, key)


class Cut(unittest.TestCase):
    """The lib of a crate in ci_shard.CUT runs in parts, each in a shard of its own."""

    def test_the_parts_have_their_own_shards_and_run_every_test_once(self):
        pk = lambda n: {"name": n, "version": "1.0.0", "manifest_path": f"/x/{n}/Cargo.toml", "targets": []}
        exes = {"ddc-io": [{"kind": "lib", "name": "ddc_io", "path": "io"},
                           {"kind": "test", "name": "ifc", "path": "ifc"}],
                "ddc-render": [{"kind": "lib", "name": "ddc_render", "path": "render"},
                               {"kind": "test", "name": "later", "path": "later"}],
                "ddc-ui": [{"kind": "lib", "name": "ddc_ui", "path": "ui"}]}
        man = {c: {"pkg": pk(c), "exes": e, "bins": {}} for c, e in exes.items()}
        names = [f"headless::tests::t{i}" for i in range(60)] + [f"city::tests::t{i}" for i in range(9)] + ["a::b", "a::b_more"]
        n, p = a.GROUPS["libs"][2], ci_shard.CUT["ddc-render"]
        runs = {}
        for k in range(1, n + 1):
            with contextlib.redirect_stdout(io.StringIO()):
                plan = a.shard_of(man, k, n, "fast")
            if k > n - p:
                self.assertEqual([c for c, _ in plan], ["ddc-render"], k)
            elif k == n - p:
                self.assertEqual([(c, u[0][0]) for c, u in plan], [("ddc-io", "lib")])
            for c, units in plan:
                for exe, args in a.calls(man[c], units, c, "fast", lambda entry, e: names):
                    runs.setdefault(exe["path"], []).append(libtest(names, args))
        self.assertEqual(set(runs), {"render", "later", "io", "ifc", "ui"})
        self.assertEqual((len(runs["io"]), len(runs["ifc"])), (1, 1))
        want = libtest(names, a.ci_tiers.skips("ddc-render", "fast"))
        self.assertEqual(len(runs["render"]), p)
        self.assertEqual(sorted(x for s in runs["render"] for x in s), sorted(want))
        self.assertEqual(len(runs["later"]), 1)

    def test_the_matrix_names_the_jobs_of_the_cut_crate(self):
        _, tests = a.matrix(False)
        libs = [(t["crate"], t["shard"]) for t in tests if t["group"] == "libs"]
        self.assertEqual(libs, [("libs", "1/8"), ("libs", "2/8"), ("ddc-io", "3/8"), *(("ddc-render", f"{k}/8") for k in range(4, 9))])
        any_ = [(t["crate"], t["shard"]) for t in tests if t["group"] == "libs-any"]
        self.assertEqual(any_, [("libs-any", "1/3"), ("libs-any", "2/3"), ("ddc-model", "3/3")])


class Matrix(unittest.TestCase):
    OLD = {"ddc-bridge-proto", "ddc-model", "ddc-geom", "ddc-solver", "ddc-io", "ddc-render", "ddc-ui", "ddc-ai",
           "ddc-ops", "ddc-fem", "ddc-calc", "ddc-cli", "ddc-script", "ddc-link", "bigfile-bench", "ddc-app",
           "ddc-view"}

    def crates(self, builds, os_):
        return {c.rstrip("!").partition("+")[0] for b in builds if b["os"] == os_ for c in b["crates"].split()}

    def test_every_crate_of_the_old_gate_runs_once(self):
        gate, _ = a.matrix(False)
        win, linux = self.crates(gate, a.WIN), self.crates(gate, a.LINUX)
        self.assertEqual(win | linux, self.OLD)
        self.assertFalse(win & linux)
        self.assertEqual(linux, {c.partition("+")[0] for c in a.GROUPS["libs-any"][1].split()})
        full, tests = a.matrix(True)
        self.assertEqual((self.crates(full, a.WIN), self.crates(full, a.LINUX)), (self.OLD, self.OLD))
        for b in full:
            self.assertEqual(sum(t["os"] == b["os"] and t["group"] == b["name"] and "only" not in t for t in tests), a.GROUPS[b["name"]][2])


class Binary(unittest.TestCase):
    def outcome(self, code):
        exe = {"kind": "test", "name": "t", "path": sys.executable}
        entry = {"pkg": {"name": "ddc-x", "version": "1.2.3-beta.1", "manifest_path": os.path.abspath(__file__)},
                 "bins": {"tool": "target/debug/tool.exe"}}
        o = known_tests.Outcome()
        with contextlib.redirect_stdout(io.TextIOWrapper(io.BytesIO())):
            a.run_binary(o, entry, exe, ["-c", code])
        return o

    def test_green_red_and_crashed_binaries(self):
        ok = self.outcome("print('running 1 test');print('test a::b ... ok');print('test result: ok. 1 passed; 0 failed;')")
        self.assertEqual((ok.passed, ok.failed, ok.problems), ({"a::b"}, set(), []))
        red = self.outcome("import sys;print('running 1 test');print('test a::c ... FAILED');print('failures:');"
                           "print('failures:');print('    a::c');print('test result: FAILED. 0 passed; 1 failed;');sys.exit(101)")
        self.assertEqual((red.failed, red.problems), ({"a::c"}, []))
        crash = self.outcome("import sys;print('running 1 test');sys.exit(3)")
        self.assertTrue(crash.problems)

    def test_a_missing_lib_binary_is_red(self):
        entry = {"pkg": APP, "exes": [e for e in EXES if e["kind"] != "lib"]}
        for unit in (("ddc_app", "lib", None), ("ddc_app", "lib-rest", ["ai::"])):
            with self.assertRaises(SystemExit) as e:
                a.calls(entry, [unit], "ddc-app", "all", None)
            self.assertEqual(e.exception.code, "ci_archive: no lib binary of ddc-app")

    def test_a_shard_that_selects_no_test_is_red(self):
        """One unit, one binary: with a test name the shard is green, with none it is red."""
        exe = {"kind": "lib", "name": "ddc_x", "path": "x.exe"}
        entry = {"pkg": {"name": "ddc-x"}, "exes": [exe], "bins": {}}

        def lines(o, entry, exe, args, timeout=None):
            o.add(["test a ... ok\n", "test result: ok. 1 passed; 0 failed;\n"], 0)
            return ["test a ... ok\n"]

        with tempfile.TemporaryDirectory() as d:
            with open(os.path.join(d, "g.json"), "w", encoding="utf-8") as f:
                json.dump({"ddc-x": entry}, f)
            for names, want in ((["a"], 0), ([], 1)):
                with mock.patch.multiple(a, shard_of=lambda *x: [("ddc-x", [("ddc_x", "lib", None)])],
                                         tar_extract=lambda *x: None, listed=lambda *x: names, run_binary=lines,
                                         ROOT=d), \
                        mock.patch.object(a.known_tests, "report", lambda *x: 0), \
                        contextlib.redirect_stdout(io.StringIO()):
                    self.assertEqual(a.run("g", 1, 1, d, "all", "run"), want, names)

    def test_budget_tests_run_in_their_own_step_alone(self):
        """`--budget skip` leaves them out, `--budget only` runs each alone and unpacks nothing."""
        exe = {"kind": "lib", "name": "ddc_x", "path": "x.exe"}
        entry = {"pkg": {"name": "ddc-x"}, "exes": [exe], "bins": {}}
        calls = []

        def lines(o, entry, exe, args, timeout=None):
            calls.append(args)
            got = ["test b_budget ... ok\n"] if "--exact" in args else ["test a ... ok\n"]
            o.add([*got, "test result: ok. 1 passed; 0 failed;\n"], 0)
            return got

        with tempfile.TemporaryDirectory() as d:
            with open(os.path.join(d, "g.json"), "w", encoding="utf-8") as f:
                json.dump({"ddc-x": entry}, f)
            unpacked = []
            with mock.patch.multiple(a, shard_of=lambda *x: [("ddc-x", [("ddc_x", "lib", None)])],
                                     tar_extract=unpacked.append, listed=lambda *x: ["a", "b_budget"], run_binary=lines,
                                     ROOT=d), \
                    mock.patch.object(a.known_tests, "report", lambda *x: 0), \
                    contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(a.run("g", 1, 1, d, "all", "run", budgets="skip"), 0)
                self.assertEqual((calls, len(unpacked)), ([["--skip", "budget"]], 1))
                calls.clear()
                self.assertEqual(a.run("g", 1, 1, d, "all", "run", budgets="only"), 0)
                self.assertEqual((calls, len(unpacked)), ([["b_budget", "--exact"]], 1))

    def test_a_shard_over_twice_its_estimate_is_red(self):
        self.assertFalse(a.overrun(16, 32))
        self.assertTrue(a.overrun(16, 33))
        self.assertFalse(a.overrun(1, 9))  # under the floor
        self.assertTrue(a.overrun(1, 11))
        self.assertFalse(a.overrun(None, 90))
        # twice a long estimate is past the job's limit: the cap is red first
        self.assertFalse(a.overrun(20, 33))
        self.assertTrue(a.overrun(20, 34))
        self.assertTrue(a.overrun(23.4, 34))

    def test_a_job_that_runs_no_test_is_red(self):
        with tempfile.TemporaryDirectory() as d:
            with open(os.path.join(d, "g.json"), "w", encoding="utf-8") as f:
                json.dump({"ddc-x": {"pkg": {"name": "ddc-x"}, "exes": [], "bins": {}}}, f)
            out = io.StringIO()
            with mock.patch.object(a, "tar_extract"), mock.patch.object(a, "ROOT", d), \
                    mock.patch.object(a.known_tests, "report", return_value=0), contextlib.redirect_stdout(out):
                self.assertEqual(a.run("g", 1, 1, d, "fast", "run"), 1)
            self.assertIn("selected no test", out.getvalue())

    def test_cargo_environment(self):
        code = ("import os,sys;e=os.environ;ok=(e['CARGO_PKG_VERSION_PRE']=='beta.1' and e['CARGO_PKG_NAME']=='ddc-x'"
                " and os.getcwd()==e['CARGO_MANIFEST_DIR'] and e['CARGO_BIN_EXE_tool'].endswith('tool.exe'));"
                "print('running 1 test');print('test env ... '+('ok' if ok else 'FAILED'));"
                "print('test result: ok. 1 passed; 0 failed;');sys.exit(0 if ok else 101)")
        self.assertEqual(self.outcome(code).passed, {"env"})


if __name__ == "__main__":
    unittest.main()
