# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests for web/bundle_manifest.py: python -m unittest tools/test_bundle_manifest.py (or pytest -q)."""
import json
import re
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "web"))
import bundle_manifest as bm  # noqa: E402

WEB = Path(__file__).resolve().parent / "web"


class BundleManifest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dist = Path(self.tmp.name)
        (self.dist / "ddc-editor.js").write_text("export async function mount() {}\n")
        (self.dist / "ddc_web_editor.js").write_text("// glue\n")
        (self.dist / "ddc_web_editor_bg.wasm").write_bytes(b"\0asm\1\0\0\0" + bytes(100))
        (self.dist / "snippets" / "ddc-app-0").mkdir(parents=True)
        (self.dist / "snippets" / "ddc-app-0" / "inline0.js").write_text("export {}\n")
        self.schema = json.loads(bm.SCHEMA.read_text(encoding="utf-8"))

    def tearDown(self):
        self.tmp.cleanup()

    def write(self, **kw):
        self.assertEqual(bm.main(["write", str(self.dist), "--version", "0.0.1",
                                  "--entry", kw.get("entry", "ddc-editor.js")]), kw.get("code", 0))
        return json.loads((self.dist / bm.MANIFEST).read_text(encoding="utf-8"))

    def test_written_manifest_passes_the_schema_and_lists_every_file(self):
        doc = self.write()
        self.assertEqual(bm.schema_errors(doc, self.schema), [])
        self.assertEqual(bm.check(self.dist), [])
        self.assertEqual({f["path"] for f in doc["files"]},
                         {"ddc-editor.js", "ddc_web_editor.js", "ddc_web_editor_bg.wasm",
                          "snippets/ddc-app-0/inline0.js"})
        wasm = next(f for f in doc["files"] if f["path"].endswith(".wasm"))
        self.assertEqual(wasm["bytes"], 108)
        self.assertEqual(doc["bridge"], [1])

    def test_assets_merge_locale_fragments_and_are_marked_on_demand(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        ui = Path(tmp.name)
        for code, frags in {"en": {"a.json": {"k": "en"}}, "ru": {"a.json": {"k": "ru"}},
                            "de": {"a.json": {"k": "a", "x": "1"}, "b.json": {"k": "b"}}, "fr": {}}.items():
            (ui / "data/i18n" / code).mkdir(parents=True)
            for name, body in frags.items():
                (ui / "data/i18n" / code / name).write_text(json.dumps(body), encoding="utf-8")
        for code in ("en", "de"):
            (ui / "data/help" / code).mkdir(parents=True)
            (ui / "data/help" / code / "walls.md").write_text(f"# {code} wäll\n", encoding="utf-8")
        (ui / "assets/fonts/i18n").mkdir(parents=True)
        for f in ["NotoSansSC.ttf", "NotoEmoji.ttf", "NotoEmojiMarks.ttf"]:
            (ui / "assets/fonts/i18n" / f).write_bytes(b"ttf")
        for f in ["DDCSans-Regular.ttf", "IBMPlexSans-Regular.ttf"]:
            (ui / "assets/fonts" / f).write_bytes(b"ttf")
        self.assertEqual(bm.assets(self.dist, ui), ["i18n/de.json", "i18n/ru.json", "help/de.json", "fonts/NotoEmoji.ttf",
                                                     "fonts/NotoSansSC.ttf",
                                                     "fonts/IBMPlexSans-Regular.ttf"])
        self.assertEqual(json.loads((self.dist / "help/de.json").read_text(encoding="utf-8")), {"walls.md": "# de wäll\n"})
        self.assertEqual(json.loads((self.dist / "i18n/de.json").read_text(encoding="utf-8")), {"k": "b", "x": "1"})
        doc = self.write()
        load = {f["path"]: f.get("load") for f in doc["files"]}
        self.assertEqual((load["i18n/de.json"], load["help/de.json"], load["fonts/NotoSansSC.ttf"],
                          load["ddc_web_editor_bg.wasm"]), ("on_demand", "on_demand", "on_demand", None))

    def test_every_locale_is_compiled_into_the_browser_build_or_in_the_bundle(self):
        ui = Path(__file__).resolve().parents[1] / "crates/ui"
        src = (ui / "src/i18n.rs").read_text(encoding="utf-8")
        codes = dict(re.findall(r'^    (\w+) "([\w-]+)" (?:true|false),', src, re.M))
        self.assertGreaterEqual(len(codes), 45)
        # what the browser build reads from inside itself: the arms of `load_lang` before the bundle's
        arms = src.split("fn load_lang(")[1].split('#[cfg(feature = "external-assets")]')[0]
        built_in = {codes[v] for v in re.findall(r"Lang::(\w+) =>", arms)}
        bundled = set(bm.assets(self.dist, ui))
        self.assertEqual([c for c in codes.values() if c not in built_in and f"i18n/{c}.json" not in bundled], [])

    def test_built_in_fonts_are_the_ones_the_browser_build_embeds(self):
        src = (WEB.parents[1] / "crates/ui/src/i18n_fonts.rs").read_text(encoding="utf-8")
        cfg = src.split('#[cfg(feature = "external-assets")]\n    fn embedded')[1].split("_ =>")[0]
        self.assertEqual(set(re.findall(r'fonts/i18n/([^"]+)"', cfg)), bm.BUILT_IN_FONTS)

    def test_the_second_interface_face_is_in_the_bundle(self):
        src = (WEB.parents[1] / "crates/ui/src/theme.rs").read_text(encoding="utf-8")
        asked = re.findall(r'"(IBMPlexSans-\w+\.ttf)"', src)
        self.assertEqual(len(asked), 3)
        self.assertLessEqual({f"fonts/{f}" for f in asked}, set(bm.assets(self.dist, WEB.parents[1] / "crates/ui")))

    def test_the_contract_example_passes_and_broken_ones_do_not(self):
        ex = json.loads((WEB / "web-editor.example.json").read_text(encoding="utf-8"))
        self.assertEqual(bm.schema_errors(ex, self.schema), [])
        for bad in (
            dict(ex, schema="ddc-web-editor/2"),
            dict(ex, entry="../evil.js"),
            dict(ex, entry="ddc-editor.css"),
            dict(ex, bridge=[]),
            dict(ex, extra=1),
            dict(ex, files=[dict(ex["files"][0], sha256="ABC")]),
            dict(ex, files=[dict(ex["files"][0], path="a/../b.js")]),
            dict(ex, files=[dict(ex["files"][0], bytes=-1)]),
            {k: v for k, v in ex.items() if k != "version"},
        ):
            self.assertNotEqual(bm.schema_errors(bad, self.schema), [], bad)

    def test_a_changed_missing_or_unlisted_file_fails_the_check(self):
        self.write()
        wasm = self.dist / "ddc_web_editor_bg.wasm"
        data = wasm.read_bytes()
        wasm.write_bytes(data[:-1] + b"\1")
        self.assertTrue(any("SHA-256" in p for p in bm.check(self.dist)))
        wasm.write_bytes(data + b"\0")
        self.assertTrue(any("bytes" in p for p in bm.check(self.dist)))
        wasm.write_bytes(data)
        self.assertEqual(bm.check(self.dist), [])
        (self.dist / "stray.js").write_text("x")
        self.assertTrue(any("stray.js" in p for p in bm.check(self.dist)))
        (self.dist / "stray.js").unlink()
        wasm.unlink()
        self.assertTrue(any("missing" in p for p in bm.check(self.dist)))

    def test_an_entry_that_is_not_a_bundle_file_is_refused(self):
        self.write(entry="nope.js", code=1)
        self.assertTrue(any("/entry" in p for p in bm.check(self.dist)))

    def test_the_vendored_schemas_are_the_contract_ones(self):
        schemas = Path(__file__).resolve().parents[1] / "crates" / "io" / "contract" / "schemas"
        for name in ("web-editor.schema.json", "web-release.schema.json"):
            self.assertEqual(json.loads((schemas / name).read_text(encoding="utf-8")),
                             json.loads((WEB / name).read_text(encoding="utf-8")), name)

    def test_release_zip_holds_every_file_precompressed_and_the_feed_matches_it(self):
        try:
            import brotli
        except ImportError:
            self.skipTest("pip install brotli")
        import datetime, gzip, hashlib, zipfile
        self.write()
        out = self.dist / "rel"
        now = datetime.datetime(2026, 11, 20, 12, 0, tzinfo=datetime.timezone.utc)
        feed = bm.release(self.dist, "v0.0.1", out, now=now)
        z = out / "OpenConstructionDesign-v0.0.1-web.zip"
        self.assertEqual(feed["zip"], {"url": "https://github.com/datadrivenconstruction/OpenConstructionDesign"
                                       "/releases/download/v0.0.1/OpenConstructionDesign-v0.0.1-web.zip",
                                       "bytes": z.stat().st_size, "sha256": hashlib.sha256(z.read_bytes()).hexdigest()})
        self.assertEqual(feed["published_at"], "2026-11-20T12:00:00Z")
        self.assertTrue(feed["signature_url"].endswith("-web.zip.minisig"))
        self.assertEqual(json.loads((out / "latest-web.json").read_text(encoding="utf-8")), feed)
        with zipfile.ZipFile(z) as zf:
            names = set(zf.namelist())
            wasm = zf.read("ddc_web_editor_bg.wasm")
            self.assertEqual(brotli.decompress(zf.read("ddc_web_editor_bg.wasm.br")), wasm)
            self.assertEqual(gzip.decompress(zf.read("ddc_web_editor_bg.wasm.gz")), wasm)
        self.assertIn("manifest.json", names)
        self.assertIn("snippets/ddc-app-0/inline0.js.br", names)

    def test_site_adds_the_packed_copies_of_the_same_bundle_only(self):
        try:
            import brotli
        except ImportError:
            self.skipTest("pip install brotli")
        import gzip, shutil
        self.write()
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        app = Path(tmp.name) / "app"
        bm.release(self.dist, "v0.0.1", tmp.name)
        z = Path(tmp.name) / "OpenConstructionDesign-v0.0.1-web.zip"
        shutil.copytree(self.dist, app / "editor")
        (app / "samples").mkdir()
        (app / "samples/a.ddc").write_bytes(b"model" * 100)
        (app / "editor/gone.js.br").write_bytes(b"left from an earlier build")
        (app / "samples/a.ddc.br").write_bytes(brotli.compress(b"an earlier sample"))
        bm.site(z, app)
        self.assertFalse((app / "editor/gone.js.br").exists())
        self.assertEqual(bm.site_problems(app), [])
        wasm = (app / "editor/ddc_web_editor_bg.wasm").read_bytes()
        self.assertEqual(brotli.decompress((app / "editor/ddc_web_editor_bg.wasm.br").read_bytes()), wasm)
        self.assertEqual(gzip.decompress((app / "editor/ddc_web_editor_bg.wasm.gz").read_bytes()), wasm)
        self.assertEqual(brotli.decompress((app / "samples/a.ddc.br").read_bytes()), b"model" * 100)
        self.assertIn("RewriteRule", (app / ".htaccess").read_text(encoding="utf-8"))
        sample = app / "samples/a.ddc"
        sample.write_bytes(b"a new sample under old copies")
        self.assertEqual(bm.site_problems(app), ["samples/a.ddc.br: does not unpack to its file",
                                                 "samples/a.ddc.gz: does not unpack to its file"])
        self.assertEqual(bm.main(["site-check", str(app)]), 1)
        sample.unlink()
        self.assertEqual(bm.site_problems(app), ["samples/a.ddc.br: its file is not there",
                                                 "samples/a.ddc.gz: its file is not there"])
        (app / "editor/ddc_web_editor.js.br").unlink()
        self.assertIn("editor/ddc_web_editor.js.br: missing", bm.site_problems(app))
        bm.site(z, app)
        (app / "editor/ddc_web_editor_bg.wasm").write_bytes(wasm + b"x")
        with self.assertRaises(ValueError):
            bm.site(z, app)

    def test_the_bundle_is_built_with_the_size_profile(self):
        sh = (WEB / "build_bundle.sh").read_text(encoding="utf-8")
        self.assertIn('profile="${BUNDLE_PROFILE:-web}"', sh)
        for y in (WEB.parents[1] / ".github/workflows").glob("web-*.yml"):
            self.assertNotRegex(y.read_text(encoding="utf-8"), r"BUNDLE_PROFILE:\s*release", y.name)

    def test_release_refuses_a_tag_other_than_the_manifest_version(self):
        self.write()
        with self.assertRaises(ValueError):
            bm.release(self.dist, "v9.9.9", self.dist / "rel")


class WasmSize(unittest.TestCase):
    def test_code_goes_to_its_crate_and_data_to_its_file(self):
        import wasm_size as ws

        def part(k, body):
            return bytes([k, len(body)]) + body

        def text(s):
            return bytes([len(s)]) + s.encode()
        names = ["host", "_ZN7ddc_app3run17h0123456789abcdefE", "_ZN4core3ptr28drop_in_place$LT$ddc_io..X$GT$17h0123456789abcdefE"]
        assoc = b"".join(bytes([k]) + text(n) for k, n in enumerate(names))
        names_section = text("name") + b"\x01" + bytes([len(assoc) + 1, 3])
        self.assertLess(len(names_section + assoc), 128 + 64)
        body = names_section + assoc
        custom = b"\x00" + bytes([len(body) & 127 | 128, len(body) >> 7]) + body
        with tempfile.TemporaryDirectory() as tmp:
            face = Path(tmp) / "crates/io/face.ttf"
            face.parent.mkdir(parents=True)
            face.write_bytes(bytes(range(256)))
            data = b"\x01\x00\x41\x00\x0b" + bytes([0x82, 0x02]) + b"a" + face.read_bytes() + b"z"
            wasm = (b"\0asm\x01\0\0\0" + part(2, b"\x01" + text("m") + text("f") + b"\x00\x00")
                    + part(10, b"\x02\x02\x00\x0b\x04\x00\x41\x01\x0b")
                    + b"\x0b" + bytes([len(data) & 127 | 128, len(data) >> 7]) + data + custom)
            (Path(tmp) / "m.wasm").write_bytes(wasm)
            imported, bodies, named, segments, _ = ws.parse(wasm)
            self.assertEqual((imported, [j - i for i, j in bodies], len(named)), (1, [2, 4], 3))
            self.assertEqual([ws.crate(named[k]) for k in (1, 2)], ["ddc_app", "ddc_io"])
            blob = b"".join(wasm[i:j] for i, j in segments)
            self.assertEqual(ws.embedded(blob, Path(tmp), []), [("crates/io/face.ttf", 1, 256)])


if __name__ == "__main__":
    unittest.main()
