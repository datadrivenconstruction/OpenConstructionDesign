# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/bench_page.py and of the two benchmark schema files: python tools/test_bench_page.py."""
import copy
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import bench_page as b  # noqa: E402

SCHEMA = next(d for d in (os.path.join(HERE, "..", "bench", "schema"), os.path.join(HERE, "..", "schema")) if os.path.isdir(d))


def task(i, solved, cp, ct, status="pass"):
    return {"id": i, "version": 1, "discipline": "structure", "difficulty": 2, "country": None, "complete": True, "status": status,
            "solved": solved, "checks_passed": cp, "checks_total": ct, "usd": 0.01,
            "failed_checks": [] if solved else [{"name": "count wall", "expected": ">= 4", "measured": "<x>"}]}


def result(model, mode="live", tasks=None, commit="c1"):
    tasks = tasks or [task("a_one", True, 1, 1), task("b_two", False, 1, 2)]
    ran = [t for t in tasks if t["status"] != "not_run"]
    return {
        "schema": "ddc-bench-result", "schema_version": 1,
        "run": {"id": f"{model}-1", "mode": mode, "commit": commit, "started_unix": 1, "wall_s": 1.0, "tools_only": True},
        "model": {"name": model, "provider": "p"},
        "task_set": {"name": "t", "hash": "a" * 64, "tasks": len(tasks)},
        "summary": {"tasks": len(tasks), "ran": len(ran), "not_run": len(tasks) - len(ran),
                    "solved_fully": sum(t["solved"] for t in ran), "checks_passed": sum(t["checks_passed"] for t in ran),
                    "checks_total": sum(t["checks_total"] for t in ran), "usd_total": 0.02, "usd_per_task": 0.01},
        "tasks": tasks,
    }


class BenchPage(unittest.TestCase):
    def test_page_shows_the_numbers_of_the_files_and_no_total(self):
        h = b.page([result("zeta"), result("alpha")])
        self.assertIn("1 of 2", h)
        self.assertIn("2 of 3", h)
        self.assertLess(h.index("alpha"), h.index("zeta"))
        self.assertIn("no combined score", h.lower())

    def test_text_from_files_is_escaped(self):
        r = result("<b>m</b>")
        h = b.page([r])
        self.assertNotIn("<b>m</b>", h)
        self.assertIn("&lt;x&gt;", h)

    def test_different_commits_do_not_share_a_table(self):
        h = b.page([result("m", commit="c1"), result("m", commit="c2")])
        self.assertEqual(h.count("<table>"), 2)

    def test_free_checks_are_apart_from_models(self):
        h = b.page([result("m"), result("ref", mode="reference")])
        self.assertIn("Checks of the tasks themselves", h)
        self.assertEqual(h.count("<table>"), 2)

    def test_not_run_is_not_a_failure(self):
        h = b.page([result("m", tasks=[task("a_one", True, 1, 1), task("b_two", False, 0, 0, "not_run")])])
        self.assertIn("n/r", h)
        self.assertNotIn("*</td>", h)
        self.assertIn("1 of 1", h)

    def test_a_task_with_unmade_checks_is_starred(self):
        t = task("a_one", False, 1, 2)
        t["complete"] = False
        self.assertIn("1/2*", b.page([result("m", tasks=[t])]))

    def test_empty_folder_gives_a_page(self):
        self.assertIn("No model runs yet", b.page([]))

    def test_bad_files_are_refused(self):
        r = result("m")
        for mutate in (lambda j: j.pop("model"), lambda j: j["model"].update(name=""),
                       lambda j: j["summary"].update(solved_fully=9), lambda j: j.update(schema_version=2),
                       lambda j: j["summary"].update(tasks=5)):
            j = copy.deepcopy(r)
            mutate(j)
            with self.assertRaises(ValueError):
                b.check(j)
        b.check(r)

    def test_main_writes_index(self):
        with tempfile.TemporaryDirectory() as src, tempfile.TemporaryDirectory() as out:
            with open(os.path.join(src, "r.json"), "w", encoding="utf-8") as f:
                json.dump(result("m"), f)
            self.assertEqual(b.main(["x", src, out]), 0)
            self.assertTrue(os.path.getsize(os.path.join(out, "index.html")) > 500)


class Schemas(unittest.TestCase):
    def load(self, name):
        with open(os.path.join(SCHEMA, name), encoding="utf-8") as f:
            return json.load(f)

    def test_result_schema_lists_what_the_page_requires(self):
        s = self.load("result.schema.json")
        self.assertEqual(set(b.REQUIRED), set(s["required"]))
        for k in s["required"]:
            self.assertIn(k, s["properties"])
        self.assertNotIn("score", json.dumps(s["properties"]["summary"]).lower())

    def test_task_schema_requires_version_discipline_and_split(self):
        s = self.load("task.schema.json")
        for k in ("version", "discipline", "difficulty", "split", "oracle", "turn"):
            self.assertIn(k, s["required"])
            self.assertIn(k, s["properties"])


if __name__ == "__main__":
    unittest.main()
