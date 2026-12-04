# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/ci_archive.py: python tools/test_ci_archive.py.

The shards of an archive must run exactly what tools/ci_shard.py runs with cargo: the same binaries
with the same libtest arguments."""
import contextlib
import io
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import ci_archive as a  # noqa: E402
import ci_shard  # noqa: E402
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
    def test_sharded_crate_runs_what_cargo_ran(self):
        man = {"ddc-app": {"pkg": APP, "exes": EXES, "bins": {}}}
        for tier in ("fast", "heavy", "all"):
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
                seen += [c for c, _ in a.shard_of(man, k, 3, "fast")]
        self.assertEqual(sorted(seen), sorted(n for n in names if n != "ddc-cli"))

    def test_a_whole_crate_runs_every_binary_with_the_tier_cut(self):
        entry = {"pkg": {"name": "ddc-io"}, "exes": EXES[:3]}
        got = a.calls(entry, [("ddc-io", "crate", None)], "ddc-io", "fast")
        self.assertEqual([e["path"] for e, _ in got], [e["path"] for e in EXES[:3]])
        self.assertEqual({tuple(x) for _, x in got}, {tuple(a.ci_tiers.skips("ddc-io", "fast"))})


class Matrix(unittest.TestCase):
    OLD = {"ddc-bridge-proto", "ddc-model", "ddc-geom", "ddc-solver", "ddc-io", "ddc-render", "ddc-ui", "ddc-ai",
           "ddc-ops", "ddc-fem", "ddc-calc", "ddc-cli", "ddc-script", "ddc-link", "bigfile-bench", "ddc-app"}

    def crates(self, builds, os_):
        return {c.rstrip("!").partition("+")[0] for b in builds if b["os"] == os_ for c in b["crates"].split()}

    def test_every_crate_of_the_old_gate_runs_once(self):
        gate, _ = a.matrix(False)
        win, linux = self.crates(gate, a.WIN), self.crates(gate, a.LINUX)
        self.assertEqual(win | linux, self.OLD)
        self.assertFalse(win & linux)
        self.assertEqual(linux, set(a.GROUPS["libs-any"][1].split()))
        full, tests = a.matrix(True)
        self.assertEqual((self.crates(full, a.WIN), self.crates(full, a.LINUX)), (self.OLD, self.OLD))
        for b in full:
            self.assertEqual(sum(t["os"] == b["os"] and t["group"] == b["name"] for t in tests), a.GROUPS[b["name"]][2])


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

    def test_cargo_environment(self):
        code = ("import os,sys;e=os.environ;ok=(e['CARGO_PKG_VERSION_PRE']=='beta.1' and e['CARGO_PKG_NAME']=='ddc-x'"
                " and os.getcwd()==e['CARGO_MANIFEST_DIR'] and e['CARGO_BIN_EXE_tool'].endswith('tool.exe'));"
                "print('running 1 test');print('test env ... '+('ok' if ok else 'FAILED'));"
                "print('test result: ok. 1 passed; 0 failed;');sys.exit(0 if ok else 101)")
        self.assertEqual(self.outcome(code).passed, {"env"})


if __name__ == "__main__":
    unittest.main()
