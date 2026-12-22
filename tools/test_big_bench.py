# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/big_bench.py and tools/big_cases.py: python tools/test_big_bench.py"""
import hashlib
import io
import json
import os
import tempfile
import unittest
import zipfile

import big_bench as bench
import big_cases as cases


def closed_and_outward(pts, tris):
    edges = {}
    for t in tris:
        for i in range(3):
            e = (t[i], t[(i + 1) % 3])
            edges[e] = edges.get(e, 0) + 1
    closed = all(n == 1 and edges.get((b, a)) == 1 for (a, b), n in edges.items())
    volume = sum(
        a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])
        for a, b, c in ([pts[i] for i in t] for t in tris)) / 6
    return closed, volume


class Cases(unittest.TestCase):
    def test_bodies_are_closed_and_wound_outward(self):
        for mesh, volume in ((cases.cylinder(0.1, 1.0), 0.0314), (cases.bend(0.1, 0.3), 0.0148),
                             (cases.box(0, 0, 0, 1, 2, 3), 6.0), (cases.body(13), None)):
            closed, got = closed_and_outward(*mesh)
            self.assertTrue(closed)
            self.assertGreater(got, 0)
            if volume:
                self.assertAlmostEqual(got, volume, delta=volume * 0.01)

    def write(self, storeys, at, make):
        out = io.StringIO()
        step = cases.Step(out, at, storeys)
        make(step)
        step.finish()
        return out.getvalue(), step

    def test_services_reach_the_triangles_they_report(self):
        text, step = self.write(1, (0, 0, 0), lambda s: cases.services(s, 20_000))
        self.assertGreaterEqual(step.triangles, 20_000)
        counted = sum(row.split(",.T.,(", 1)[1].count("(") for row in text.splitlines() if "FACESET" in row)
        self.assertEqual(counted, step.triangles)
        self.assertIn("IFCPIPEFITTING", text)

    def test_furniture_is_shifted_turned_tilted_and_mirrored(self):
        text, step = self.write(1, (0, 0, 0), lambda s: cases.furniture(s, 200))
        self.assertEqual(step.products, 200)
        self.assertEqual(text.count("IFCREPRESENTATIONMAP("), 50)
        self.assertEqual(text.count("IFCMAPPEDITEM("), 200)
        mirror = [r for r in text.splitlines() if "OPERATOR3D(#" in r][0].split("=")[0]
        self.assertEqual(sum(r.endswith(f",{mirror});") for r in text.splitlines() if "MAPPEDITEM" in r), 50)
        # tilted: a placement axis that is not vertical
        self.assertIn("IFCDIRECTION((0.049979,0.,0.99875))", text)

    def test_the_far_building_differs_only_in_the_site_point(self):
        near, _ = self.write(2, (0, 0, 0), cases.building)
        far, _ = self.write(2, cases.FAR, cases.building)
        changed = [(a, b) for a, b in zip(near.splitlines(), far.splitlines()) if a != b]
        self.assertEqual(len(changed), 1)
        self.assertIn("(3000000.,4000000.,0.)", changed[0][1])

    def test_the_same_case_gives_the_same_bytes(self):
        a, _ = self.write(2, (0, 0, 0), cases.building)
        b, _ = self.write(2, (0, 0, 0), cases.building)
        self.assertEqual(a, b)


class Driver(unittest.TestCase):
    def test_every_model_is_pinned_and_attributed(self):
        for m in bench.models().values():
            self.assertRegex(m["sha256"], "^[0-9a-f]{64}$")
            self.assertTrue(m["url"].startswith("https://"), m["id"])
            self.assertIn(m["licence"], ("CC-BY-4.0", "MIT", "unrestricted"))
            self.assertTrue(m["licence_words"] and m["attribution"] and m["source"])
            self.assertGreater(m["bytes"], 0)

    def test_a_download_is_checked_and_kept(self):
        with tempfile.TemporaryDirectory() as d:
            src = os.path.join(d, "a.zip")
            with zipfile.ZipFile(src, "w") as z:
                z.writestr("../in.ifc", "ISO")
            data = open(src, "rb").read()
            url = "file:///" + src.replace("\\", "/").lstrip("/")
            model = {"id": "m", "url": url, "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest(),
                     "member": "../in.ifc"}
            cache = os.path.join(d, "cache")
            got = bench.fetch(model, cache)
            self.assertEqual(got, os.path.join(cache, "m", "model.ifc"))
            self.assertEqual(open(got, "rb").read(), b"ISO")
            for wrong in ({"sha256": "0" * 64}, {"bytes": len(data) - 1}):
                with self.assertRaises(SystemExit):
                    bench.fetch({**model, "id": "n", **wrong}, cache)

    def test_a_line_has_bytes_per_triangle_peak_and_the_adapter_note(self):
        text = ("running 1 test\nIMPORT-BENCH file_bytes 3000000\nIMPORT-BENCH triangles_cached 7\n"
                "IMPORT-BENCH elements 2\nIMPORT-BENCH meshes 2\nIMPORT-BENCH view_peak_memory_bytes 5\n"
                "IMPORT-BENCH triangles_drawn_total 1000\nIMPORT-BENCH import_peak_memory_bytes 9\n"
                "IMPORT-BENCH software_gpu 1\n"
                "IMPORT-BENCH gpu_adapter llvmpipe (Vulkan)\n")
        r = bench.record("x", bench.parse_lines(text), 2_000_000)
        self.assertEqual((r["schema"], r["model"], r["ifc_mb"], r["file_mb"]), ("ddc-perf-ledger/1", "x", 2.0, 3.0))
        self.assertEqual((r["bytes_per_triangle"], r["import_peak_memory_bytes"], r["view_peak_memory_bytes"]),
                         (3000.0, 9, 5))
        self.assertNotIn("failed", r)
        self.assertEqual(r["gpu_adapter"], "llvmpipe (Vulkan)")
        self.assertIn("nothing about a real GPU", r["note"])
        self.assertIn("nothing about a real GPU", bench.table("x", None, r))

    def test_stage_times_and_a_failed_phase(self):
        text = "OPEN-TIME local: 2.0 MB, 3 plan elements | parse 0.10 | index 0.20 | ui_ready 1.50 | total 1.80 s"
        self.assertEqual(bench.parse_stages(text), {"stage_parse_s": 0.1, "stage_index_s": 0.2,
                                                    "stage_ui_ready_s": 1.5, "stage_total_s": 1.8})
        r = bench.record("x", {}, 1, "view: no result in 45 min")
        self.assertIn("FAILED view", bench.table("x", None, r))

    def test_lost_geometry_never_looks_like_speed(self):
        good = {"elements": 4, "meshes": 4, "file_bytes": 10, "triangles_cached": 100, "import_ms": 9.0}
        before = bench.record("x", good, 1)
        after = bench.record("x", {**good, "triangles_cached": 50, "import_ms": 3.0}, 1)
        text = bench.table("x", before, after)
        self.assertIn("GEOMETRY DIFFERS in triangles", text)
        self.assertIn("n/c", text)
        for key in ("elements", "meshes", "triangles_cached"):
            self.assertIn("no ", bench.record("x", {**good, key: 0}, 1)["failed"])
        self.assertIn("rest", bench.record("x", {**good, "unsettled": 1}, 1)["failed"])
        two = [bench.record("x", good, 1), bench.record("x", {**good, "meshes": 3}, 1)]
        self.assertIn("rounds differ", bench.median_of(two)["failed"])

    def test_one_failed_case_does_not_stop_the_others(self):
        calls = []

        def measure(case, ifc, tree, exes, timeout, deadline, cold):
            calls.append((case, exes, cold))
            return bench.record(case, {"elements": 1, "meshes": 1, "file_bytes": 5, "triangles_cached": 1}, 1)

        def fetch(model, cache):
            raise SystemExit("sha256 differs")

        kept = bench.measure, bench.fetch, bench.build_tree, bench.overlay, bench.too_big
        bench.measure, bench.fetch = measure, fetch
        bench.build_tree = lambda side, tree, work: side
        bench.overlay = lambda tree: None
        bench.too_big = lambda size, work: "disk: no" if size == bench.GEN_BYTES["services-10m"] else None
        try:
            with tempfile.TemporaryDirectory() as d:
                ledger = os.path.join(d, "l.jsonl")
                code = bench.main(["run", "--cases", "kit-fzk,gen:services-10m,gen:building", "--work", d,
                                   "--before", d, "--ledger", ledger])
                lines = [json.loads(row) for row in open(ledger, encoding="utf-8")]
                self.assertEqual(code, 1)
                self.assertEqual([x["side"] for x in lines if x["model"] == "kit-fzk"], ["before", "after"])
                self.assertTrue(all("skipped" in x and "failed" not in x
                                    for x in lines if x["model"] == "gen:services-10m"))
                self.assertEqual([c[1] for c in calls], ["before", "after", "after", "before", "before", "after"])
                self.assertEqual([c[2] for c in calls], [False] * 6)
                self.assertEqual(bench.main(["close", "--cases", "kit-fzk,gen:building", "--compare",
                                             "--ledger", ledger]), 0)
                self.assertEqual(bench.main(["close", "--cases", "clinic-hvac", "--ledger", ledger]), 1)
                self.assertIn("stopped after 0 of 3", open(ledger, encoding="utf-8").read())
        finally:
            bench.measure, bench.fetch, bench.build_tree, bench.overlay, bench.too_big = kept

    def test_the_inputs_are_checked_and_sizes_estimated(self):
        for bad in (["plan", "--cases", "x"], ["plan", "--cases", "kit-fzk", "--before-sha", "main"],
                    ["plan", "--cases", ",", "--before-sha", "a" * 40]):
            with self.assertRaises(SystemExit):
                bench.main(bad)
        self.assertIsNone(bench.too_big(10, ".", disk=10**9, memory=10**9))
        self.assertIn("memory", bench.too_big(10**9, ".", disk=10**12, memory=10**9))
        self.assertIn("disk", bench.too_big(10**9, ".", disk=10**9, memory=10**12))
        self.assertEqual(set(bench.GEN_BYTES), set(cases.CASES))

    def test_the_harness_goes_into_an_older_tree_once(self):
        with tempfile.TemporaryDirectory() as d:
            elem = os.path.join(d, os.path.dirname(bench.HARNESS))
            os.makedirs(elem)
            with open(os.path.join(elem, "mod.rs"), "w") as f:
                f.write("mod a;\n")
            bench.overlay(d)
            bench.overlay(d)
            self.assertEqual(open(os.path.join(elem, "mod.rs")).read().count("mod import_bench;"), 1)
            self.assertTrue(os.path.exists(os.path.join(d, bench.HARNESS)))


if __name__ == "__main__":
    unittest.main()
