# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/big_bench.py and tools/big_cases.py: python tools/test_big_bench.py"""
import hashlib
import io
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
                "IMPORT-BENCH triangles_drawn_total 1000\nIMPORT-BENCH import_peak_memory_bytes 9\n"
                "IMPORT-BENCH peak_memory_bytes 5\nIMPORT-BENCH software_gpu 1\n"
                "IMPORT-BENCH gpu_adapter llvmpipe (Vulkan)\n")
        r = bench.record("x", bench.parse_lines(text), 2_000_000)
        self.assertEqual((r["schema"], r["model"], r["ifc_mb"], r["file_mb"]), ("ddc-perf-ledger/1", "x", 2.0, 3.0))
        self.assertEqual((r["bytes_per_triangle"], r["peak_memory_bytes"]), (3000.0, 9))
        self.assertEqual(r["gpu_adapter"], "llvmpipe (Vulkan)")
        self.assertIn("nothing about a real GPU", r["note"])
        self.assertIn("nothing about a real GPU", bench.table("x", None, r))

    def test_stage_times_and_a_failed_phase(self):
        text = "OPEN-TIME local: 2.0 MB, 3 plan elements | parse 0.10 | index 0.20 | ui_ready 1.50 | total 1.80 s"
        self.assertEqual(bench.parse_stages(text), {"stage_parse_s": 0.1, "stage_index_s": 0.2,
                                                    "stage_ui_ready_s": 1.5, "stage_total_s": 1.8})
        r = bench.record("x", {}, 1, "view: no result in 45 min")
        self.assertIn("FAILED view", bench.table("x", None, r))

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
