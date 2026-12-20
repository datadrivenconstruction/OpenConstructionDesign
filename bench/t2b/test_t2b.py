# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Harness tests, no ddc build needed:  python -m unittest discover -s bench/t2b -p "test_*.py"
The stub below stands in for the CLI and answers from a table, so these tests prove the scorer,
the suite files and the page, not the editor."""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import gen_suite  # noqa: E402
import render_leaderboard as lb  # noqa: E402
import run_bench as rb  # noqa: E402

SUITE = json.loads((HERE / "suite" / "prompts.json").read_text(encoding="utf-8"))["prompts"]

STUB = r'''
import json, os, sys
a = sys.argv[1:]
def out(r): print(json.dumps({"result": r}))
cfg = json.loads(os.environ["STUB_CFG"])
if a[:2] == ["tool", "--batch"]:
    if cfg.get("batch_fail"): print(json.dumps({"error": "boom"})); sys.exit(1)
    open(a[a.index("--out") + 1], "w").write("x"); print("{}")
elif a[0] == "tool" and a[1] == "quantities": out({"groups": cfg["groups"]})
elif a[0] == "tool" and a[1] == "list_levels": out({"levels": [{}] * cfg["levels"]})
elif a[0] == "tool" and a[1] == "clash": out({"total": cfg["clash"]})
elif a[0] == "tool" and a[1] == "check_ids": out({"specs_passed": cfg["ids"]})
elif a[0] == "info": print(json.dumps({"bbox": {"max": [1, 1, cfg["top"]]}}))
elif a[0] == "check": print(json.dumps({"counts": {"error": cfg["errors"], "warning": 0, "info": 0}}))
elif a[0] == "open":
    open(a[a.index("--export") + 2], "w").write("ISO-10303-21;\n#1=IFCBUILDINGSTOREY('a');\nEND-ISO-10303-21;\n")
elif a[0] == "--version": print("ddc stub")
'''


class Suite(unittest.TestCase):
    def test_fifty_unique_prompts_in_four_groups(self):
        self.assertEqual(len(SUITE), 50)
        self.assertEqual(len({p["id"] for p in SUITE}), 50)
        self.assertEqual({p["group"] for p in SUITE}, {"building", "structure", "family", "edit"})

    def test_files_match_the_generator(self):
        with tempfile.TemporaryDirectory() as d:
            items = gen_suite.buildings() + gen_suite.structures() + gen_suite.families() + gen_suite.edits()
            self.assertEqual([i["id"] for i in items], [p["id"] for p in SUITE])
            self.assertEqual(json.loads(json.dumps(items)), SUITE, "run bench/t2b/gen_suite.py")

    def test_every_cassette_answers_every_prompt(self):
        for f in (HERE / "cassettes").glob("*.json"):
            c = json.loads(f.read_text(encoding="utf-8"))
            self.assertEqual(set(c["responses"]), {p["id"] for p in SUITE}, f.name)

    def test_specs_name_known_pieces(self):
        for p in SUITE:
            self.assertTrue(p["prompt"].strip() and p["spec"]["counts"] + p["spec"]["rel"] + [p["spec"]["geometry"]], p["id"])
            if p["spec"]["ids"]:
                self.assertTrue((HERE / "ids" / p["spec"]["ids"]).is_file())
            for c in p["calls"] + p["setup"]:
                self.assertTrue(c["tool"] and isinstance(c["args"], dict))


class Scoring(unittest.TestCase):
    spec = {"counts": [{"cat": "room", "min": 3, "max": 3}, {"cat": "floor", "min": 1}], "rel": [],
            "geometry": {"area": [{"cat": "floor", "expect": 48.0, "lo": 0.97, "hi": 1.05}], "top_z": {"min": 2.95, "max": 3.5}, "levels_min": 1},
            "clash": [{"a": ["wall"], "b": ["floor"], "max": 0}], "ids": "x.ids"}
    good = {"cats": {"room": 3, "slab": 1}, "area": {"slab": 48.0}, "levels": 1, "top_z": 3.0, "errors": 0, "clash": [0]}

    def test_full_marks(self):
        c, f = rb.score_measures(self.spec, self.good, None, 1.0, 1.0)
        self.assertEqual(f, [])
        self.assertEqual(rb.total(c), 1.0)

    def test_each_failure_is_named_and_lowers_the_score(self):
        bad = dict(self.good, cats={"room": 2, "slab": 1}, area={"slab": 30.0}, top_z=9.0, errors=2, clash=[4])
        c, f = rb.score_measures(self.spec, bad, None, 0.0, 0.5)
        self.assertEqual(len(f), 7, f)
        self.assertLess(rb.total(c), 0.3)

    def test_missing_answers_fail_not_skip(self):
        none = dict(self.good, errors=None, clash=[None], top_z=None)
        c, f = rb.score_measures(self.spec, none, None, 1.0, None)
        self.assertEqual(c["valid"], 0.0)
        self.assertEqual(c["clash"], 0.0)
        self.assertEqual(c["ids"], 0.0)

    def test_relative_checks(self):
        spec = {"counts": [], "geometry": {}, "rel": [{"cat": "wall", "mult": 2}, {"cat": "roof", "area_ratio": 0.9, "tol": 0.05}]}
        base = {"cats": {"wall": 4}, "area": {"roof": 100.0}}
        ok = {"cats": {"wall": 8}, "area": {"roof": 90.0}, "errors": 0, "levels": 1, "top_z": 1, "clash": []}
        self.assertEqual(rb.score_measures(spec, ok, base, 1.0, None)[1], [])
        no = dict(ok, cats={"wall": 7}, area={"roof": 100.0})
        self.assertEqual(len(rb.score_measures(spec, no, base, 1.0, None)[1]), 2)
        self.assertEqual(len(rb.score_measures(spec, ok, None, 1.0, None)[1]), 2, "no baseline: cannot pass")


class Edits(unittest.TestCase):
    def bx(self, *pts):
        return [((x, y, z), (x + 1, y + 1, z + 3)) for x, y, z in pts]

    def fails(self, change, got, was, **kw):
        m = {"cats": kw.get("cats", {}), "area": {}, "boxes": {"wall": got}}
        return rb.change_fails({"change": change}, m, {"cats": {}, "area": {}, "boxes": {"wall": was}})

    def test_shift_needs_every_element_moved(self):
        was = self.bx((0, 0, 0), (4, 0, 0))
        ch = [{"kind": "shifted", "cat": "wall", "by": [0.5, 0, 0]}]
        self.assertEqual(self.fails(ch, self.bx((0.5, 0, 0), (4.5, 0, 0)), was), [])
        self.assertTrue(self.fails(ch, was, was), "doing nothing must fail")
        self.assertTrue(self.fails(ch, self.bx((0.5, 0, 0), (4, 0, 0)), was), "half moved must fail")

    def test_copies_need_a_copy_of_each(self):
        was = self.bx((0, 0, 0), (4, 0, 0))
        ch = [{"kind": "copies", "cat": "wall", "by": [0, 0, 3]}]
        self.assertEqual(self.fails(ch, was + self.bx((0, 0, 3), (4, 0, 3)), was), [])
        self.assertTrue(self.fails(ch, was, was))
        self.assertTrue(self.fails(ch, was + self.bx((0, 0, 3)), was))

    def test_positions_name_the_final_composition(self):
        ch = [{"kind": "positions", "cat": "wall", "xy": [[0.5, 0.5], [6.5, 0.5]]}]
        self.assertEqual(self.fails(ch, self.bx((0, 0, 0), (6, 0, 0)), []), [])
        self.assertTrue(self.fails(ch, self.bx((0, 0, 0), (3, 0, 0)), []))
        self.assertTrue(self.fails(ch, self.bx((0, 0, 0)), []))
        self.assertTrue(self.fails(ch, [], []))

    def test_unreadable_positions_fail(self):
        self.assertTrue(rb.change_fails({"change": [{"kind": "shifted", "cat": "wall", "by": [1, 0, 0]}]}, {"cats": {}, "area": {}, "boxes": {"wall": None}}, None))

    def test_a_missed_change_scores_zero_in_the_total(self):
        spec = {"counts": [], "geometry": {}, "rel": [], "change": [{"kind": "count", "cat": "window", "min": 0, "max": 0}]}
        m = {"cats": {"window": 3}, "area": {}, "volume": {}, "levels": 1, "top_z": 1, "errors": 0, "clash": [], "boxes": {}}
        comp, fails = rb.score_measures(spec, m, None, 1.0, None)
        self.assertEqual(comp["change"], 0.0)
        self.assertTrue(fails)

    def test_every_edit_in_the_suite_names_a_change(self):
        for p in SUITE:
            if p["group"] == "edit":
                self.assertTrue(p["spec"]["change"], p["id"])


class EndToEnd(unittest.TestCase):
    def run_stub(self, cfg, ids):
        with tempfile.TemporaryDirectory() as d:
            stub = Path(d) / "stub.py"
            stub.write_text(STUB, encoding="utf-8")
            os.environ["T2B_NO_EXTERNAL_IFC"] = "1"
            os.environ["STUB_CFG"] = json.dumps(cfg)
            exe = [sys.executable, str(stub)]
            p = next(p for p in SUITE if p["id"] == "B01")
            resp = json.loads((HERE / "cassettes" / "reference.json").read_text(encoding="utf-8"))["responses"]["B01"]
            return rb.run_prompt(exe, p, resp, Path(d) / "w")

    cfg = {"groups": [{"key": "room", "count": 1, "area": 18.0}, {"key": "door", "count": 1}, {"key": "window", "count": 1},
                      {"key": "wall", "count": 4}, {"key": "slab", "count": 1, "area": 20.0}, {"key": "roof", "count": 1}],
           "levels": 1, "clash": 0, "ids": "2 of 2", "top": 3.0, "errors": 0}

    def test_replay_scores_a_built_model(self):
        r = self.run_stub(self.cfg, "B01")
        self.assertTrue(r["passed"], r["failures"])
        self.assertEqual(r["score"], 1.0)

    def test_a_failed_build_scores_zero_with_the_reason(self):
        r = self.run_stub(dict(self.cfg, batch_fail=True), "B01")
        self.assertEqual((r["score"], r["passed"]), (0.0, False))
        self.assertIn("boom", r["error"])

    def test_missing_cassette_entry_scores_zero(self):
        r = rb.run_prompt([sys.executable, "-c", "pass"], SUITE[0], None, tempfile.mkdtemp())
        self.assertEqual(r["score"], 0.0)

    def test_live_mode_refuses_without_every_guard(self):
        with self.assertRaises(SystemExit):
            rb.main(["--ddc", "x", "--live", "--profile", "p"])


class Page(unittest.TestCase):
    def test_leaderboard_is_static_and_escaped(self):
        rows = [{"id": "B01", "group": "building", "score": 0.5, "passed": False, "failures": ["<b>x</b>"], "components": {}, "time_s": 1, "tokens_in": None, "tokens_out": None, "error": None}]
        s = rb.summarize(rows)
        docs = [{"schema": "t2b-results/1", "model": "m<1>", "kind": "live", "summary": s, "prompts": rows}]
        page = lb.render(docs)
        self.assertNotIn("<script", page)
        self.assertNotIn("<img", page)
        self.assertNotIn("http", page)
        self.assertIn("m&lt;1&gt;", page)
        self.assertIn("&lt;b&gt;x&lt;/b&gt;", page)


if __name__ == "__main__":
    unittest.main()
