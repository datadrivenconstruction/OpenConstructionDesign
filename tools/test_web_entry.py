# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Bundle entry ddc-editor.js against the ERP bridge ddc-web-bridge/1: every message it posts passes
the contract schema, and it behaves as the host expects (python -m unittest tools/test_web_entry.py).
Needs node; the wasm module and the page are stand-ins (tools/web/entry_harness.mjs)."""
import json
import shutil
import subprocess
import sys
import unittest
from pathlib import Path

WEB = Path(__file__).resolve().parent / "web"
sys.path.insert(0, str(WEB))
import bundle_manifest as bm  # noqa: E402

SCHEMA = json.loads((WEB / "web-bridge.schema.json").read_text(encoding="utf-8"))


def errors(msg):
    shape = {k: ("" if isinstance(v, str) and v.endswith(" bytes>") else v) for k, v in msg.items()}
    return bm.schema_errors(shape, {"$ref": f"#/$defs/{msg['type']}"}, "", SCHEMA)


@unittest.skipUnless(shutil.which("node"), "node not installed")
class WebEntry(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        out = subprocess.run(["node", str(WEB / "entry_harness.mjs"), str(WEB / "entry.js")],
                             capture_output=True, text=True, timeout=120, check=True).stdout
        cls.runs = {r["name"]: r for r in json.loads(out)}

    def types(self, name):
        return [m["type"] for m in self.runs[name]["posted"]]

    def calls(self, name, what):
        return [c[1:] for c in self.runs[name]["calls"] if c[0] == what]

    def test_every_posted_message_passes_the_bridge_schema(self):
        for name, r in self.runs.items():
            for m in r["posted"]:
                self.assertEqual(errors(m), [], f"{name}: {m}")

    def test_ready_first_then_the_model_only_through_read_file(self):
        for name in self.runs:
            self.assertEqual(self.types(name)[0], "ready")
        files = [m["path"] for m in self.runs["edit"]["posted"] if m["type"] == "read_file"]
        self.assertEqual(files, ["model.ddc", "elements.parquet", "draft.ddcrev"], "the tip, its rows, then the person's draft")
        self.assertEqual(self.calls("edit", "set_parent_rows"), [["9c1d2e3f-4a5b-4c6d-8e7f-0a1b2c3d4e5f", 40]])
        self.assertEqual(self.calls("view", "set_parent_rows"), [["9c1d2e3f-4a5b-4c6d-8e7f-0a1b2c3d4e5f", 40]], "classes and types in view mode too")
        self.assertEqual(self.calls("edit", "load_package"), [[30]])
        self.assertEqual(self.calls("view", "load_model"), [[10]])
        self.assertEqual(self.calls("edit", "init"), [["ddc_web_editor_bg.wasm"]], "wasm beside the entry")

    def test_the_project_keeps_its_name_after_the_load(self):
        for name, load in [("edit", "load_package"), ("view", "load_model")]:
            done = [c[0] for c in self.runs[name]["calls"]]
            self.assertIn("set_project_name", done)
            self.assertGreater(done.index("set_project_name"), done.index(load), "a load resets the name")
            self.assertEqual(self.calls(name, "set_project_name")[0], ["Wohnhaus"])

    def test_an_edit_makes_dirty_then_one_autosave_then_clean(self):
        r = self.runs["edit"]
        p = r["posted"]
        self.assertEqual([m["type"] for m in p[r["dirtyAt"] - 1:r["dirtyAt"] + 2]], ["dirty", "save", "dirty"])
        self.assertEqual([m["dirty"] for m in p if m["type"] == "dirty"], [True, False])
        save = next(m for m in p if m["type"] == "save")
        self.assertEqual((save["package"], save["package_bytes"], save["package_sha256"]), ("<100 bytes>", 100, r["digest"]))
        # the draft keeps its id; the tip's rows come from its elements.parquet, so no model rows
        self.assertEqual(self.calls("edit", "save_package")[0][1], "5b0c7e21-9d3f-4a8e-b6c1-2f4d8a9e0c13")
        self.assertEqual(self.calls("edit", "set_parent_model"), [])
        # a tip without elements.parquet: its rows are computed from the model before the package
        names = [c[0] for c in self.runs["edit_no_rows"]["calls"]]
        self.assertLess(names.index("set_parent_model"), names.index("save_package"))

    def test_view_narrow_and_refused_never_save(self):
        for name in ("view", "narrow", "refused"):
            self.assertNotIn("save", self.types(name), name)
            self.assertNotIn("dirty", self.types(name), name)
            self.assertNotIn([False], self.calls(name, "set_view_only"), f"{name} stays view-only")
        # wide, then narrowed: back to view and no more saves
        r = self.runs["edit"]
        self.assertEqual(self.calls("edit", "set_view_only")[-1], [True])
        self.assertEqual(len(r["posted"]), r["afterNarrow"])
        self.assertNotIn("save", [m["type"] for m in r["posted"][r["afterNarrow"]:]])

    def test_selection_goes_out_as_element_keys_and_comes_in_highlighted(self):
        sel = next(m for m in self.runs["edit"]["posted"] if m["type"] == "select")
        # the editor's elements go out as they are: class and type when its rows know the key
        self.assertEqual(sel["elements"], [{"element_key": "b1/s01/wall", "ifc_class": "IfcWall", "type_key": "wall/brick"}, {"element_key": "x/slab/0f"}])
        self.assertEqual(self.calls("edit", "select_keys"), [['["b1/s02/wall"]']])
        self.assertEqual(self.calls("edit", "set_locale")[-1], ["ru"])
        self.assertEqual(self.calls("edit", "set_theme")[-1], ["dark"])

    def test_ai_goes_through_the_erp_only(self):
        ask = [m for m in self.runs["edit"]["posted"] if m["type"] == "ai_request"]
        self.assertEqual([(m["action"], m["text"]) for m in ask], [("brief_from_text", "Fuenf Geschosse, Mauerwerk")])
        reply = self.runs["edit"]["reply"]
        self.assertEqual(reply["bridge"], "ddc-web-bridge/1")
        self.assertIn("brief version 4", reply["text"])
        # a confirmed brief is drafted the desktop assistant's way: a tool call, then preview and Apply
        self.assertEqual(reply["finish"], "tool_calls")
        self.assertEqual([c["name"] for c in reply["tool_calls"]], ["generate_project"])
        self.assertEqual(self.calls("edit", "brief_tool_call"), [[None]], "built by the editor from the ERP brief")
        after = self.runs["edit"]["after"]
        self.assertEqual((after["finish"], after["tool_calls"]), ("stop", []))
        self.assertIn("Apply", after["text"])
        self.assertEqual(self.runs["edit"]["asks"], 1, "the tool result does not ask the ERP again")

    def test_refused_shows_the_note_and_ignores_open(self):
        r = self.runs["refused"]
        self.assertEqual(self.types("refused"), ["ready"])
        self.assertIn("alert", [c["role"] for c in r["el"]])

    def test_unmount_leaves_no_canvas_listener_or_editor(self):
        for name, r in self.runs.items():
            self.assertTrue(all(c["removed"] for c in r["el"]), name)
            self.assertEqual(r["listeners"], 0, name)
            self.assertEqual([c[0] for c in r["calls"][-2:]], ["destroy", "free"], name)

    def test_a_failed_load_never_saves_over_the_draft(self):
        self.assertNotIn("save", self.types("load_failed"))
        self.assertNotIn("dirty", self.types("load_failed"))
        self.assertNotIn([False], self.calls("load_failed", "set_view_only"), "stays view-only")
        self.assertEqual(self.runs["load_failed"]["notes"], 1, "the person is told")

    def test_open_again_keeps_unsaved_edits(self):
        self.assertEqual(self.runs["reopen_dirty"]["reloaded"], 0)
        self.assertIn("save", self.types("reopen_dirty"))

    def test_edits_after_an_own_revision_build_on_it_with_a_new_draft_id(self):
        draft = "5b0c7e21-9d3f-4a8e-b6c1-2f4d8a9e0c13"
        self.assertEqual(self.calls("reopen_own_revision", "set_parent_rows")[-1], [draft, 40])
        self.assertNotEqual(self.calls("reopen_own_revision", "save_package")[-1][1], draft)

    def test_edits_are_never_moved_onto_another_persons_revision(self):
        tips = {c[0] for c in self.calls("reopen_other_revision", "set_parent_rows")}
        self.assertEqual(tips, {"9c1d2e3f-4a5b-4c6d-8e7f-0a1b2c3d4e5f"})
        self.assertEqual(self.calls("reopen_other_revision", "save_package")[-1][1], "5b0c7e21-9d3f-4a8e-b6c1-2f4d8a9e0c13")

    def test_a_package_that_cannot_be_built_is_shown_until_a_save_works(self):
        r = self.runs["package_failed"]
        self.assertEqual((r["shown"], r["after"]), (1, 0))
        self.assertIn("save", self.types("package_failed"))

    def test_a_silent_host_does_not_stop_saving(self):
        self.assertGreaterEqual(self.types("silent_host").count("save"), 2)

    def test_steady_editing_is_saved_within_the_longest_wait(self):
        self.assertGreaterEqual(self.runs["busy_person"]["saves"], 1)

    def test_on_demand_files_are_added_only_when_the_manifest_vouches(self):
        added = [c[1:] for c in self.runs["assets"]["calls"] if c[0] == "add_asset"]
        self.assertEqual(added, [["i18n/de.json", 9]], "altered font and unlisted files are dropped")

    def test_a_big_package_is_checked_in_a_worker_while_the_page_keeps_ticking(self):
        r = self.runs["worker_save"]
        self.assertEqual(r["workers"], 1, "the check ran in a Web Worker")
        self.assertEqual(r["bytes"], r["size"], "the package comes back from the worker whole")
        self.assertEqual(r["sent"], r["want"], "and its digest is the real SHA-256")
        self.assertLess(r["gap"], 250, "no page stall longer than a quarter second")
        self.assertIn("Paket wird erstellt …", r["labels"])
        pct = [x for x in r["labels"] if x.startswith("Paket wird geprüft")]
        self.assertGreater(len(pct), 10, "progress moves in steps")
        self.assertIsNone(r["cardAfter"], "the card goes when the save is out")

    def test_without_a_worker_the_same_check_runs_in_slices_with_the_same_digest(self):
        r = self.runs["inline_digests"]
        self.assertEqual(r["workers"], 0)
        self.assertEqual(len(r["sums"]), 7, "sizes around the 64-byte block edges")
        self.assertGreater(r["checked"], 0, "the card shows the step while it runs")
        for s in r["sums"]:
            self.assertEqual(s["sent"], s["want"], s["size"])

    def test_cancel_while_the_package_is_checked_sends_nothing_and_the_next_edit_saves(self):
        for name, workers in [("worker_cancel", 1), ("inline_cancel", 0)]:
            r = self.runs[name]
            self.assertTrue(r["started"], name)
            self.assertEqual(r["workers"], workers, name)
            self.assertEqual(r["during"]["cancel"], "Abbrechen")
            self.assertEqual(r["during"]["locked"], "false", "this step can be stopped")
            self.assertIn("44px", r["during"]["minHeight"], "a hit target of at least 44 px")
            self.assertEqual(r["sent"], 0, name)
            self.assertEqual(r["told"], "Das Speichern wurde abgebrochen. Die Änderungen bleiben auf diesem Bildschirm und werden mit der nächsten Änderung gespeichert.")
            self.assertFalse(r["cardLeft"], name)
            self.assertTrue(r["again"], name + ": editing goes on and saves")

    def test_the_progress_card_and_cancel_speak_the_page_language(self):
        want = {
            "en": ("Reading files (1 of 3): model.ddc", "Cancel", "Opening was cancelled. Reload the page to open the project."),
            "de": ("Dateien werden gelesen (1 von 3): model.ddc", "Abbrechen", "Das Öffnen wurde abgebrochen. Seite neu laden, um das Projekt zu öffnen."),
            "es": ("Leyendo archivos (1 de 3): model.ddc", "Cancelar", "Se canceló la apertura. Recargue la página para abrir el proyecto."),
            "ar": ("جارٍ قراءة الملفات (1 من 3): model.ddc", "إلغاء", "أُلغي فتح المشروع. أعد تحميل الصفحة لفتحه."),
            "ja": ("ファイルを読み込み中（1/3）：model.ddc", "キャンセル", "プロジェクトを開く操作をキャンセルしました。ページを再読み込みして開き直してください。"),
            "ru": ("Чтение файлов (1 из 3): model.ddc", "Отмена", "Открытие отменено. Перезагрузите страницу, чтобы открыть проект."),
            "xx": ("Reading files (1 of 3): model.ddc", "Cancel", "Opening was cancelled. Reload the page to open the project."),
        }
        for loc, (label, cancel, told) in want.items():
            r = self.runs["open_cancel_" + loc]
            self.assertEqual((r["shown"]["label"], r["shown"]["cancel"], r["told"]), (label, cancel, told), loc)
            self.assertEqual(r["shown"]["title"], cancel, "a hover hint on the button")
            self.assertEqual(r["shown"]["dir"], "rtl" if loc == "ar" else "ltr", loc)

    def test_cancel_while_opening_loads_nothing_and_never_saves_over_the_stored_model(self):
        for loc in ["en", "de", "ar"]:
            r = self.runs["open_cancel_" + loc]
            self.assertEqual(r["loads"], 0, "the late answers of the ERP change nothing")
            self.assertFalse(r["cardLeft"])
            self.assertTrue(r["viewLast"], "view only")
            self.assertEqual(r["saves"], 0, "an edit after the cancel is not saved")

    def test_opening_walks_through_the_files_and_the_load_step_cannot_be_stopped(self):
        r = self.runs["open_steps"]
        labels = [x["label"] for x in r["states"]]
        self.assertEqual(labels, ["Dateien werden gelesen (1 von 3): model.ddc", "Dateien werden gelesen (2 von 3): elements.parquet",
                                  "Dateien werden gelesen (3 von 3): draft.ddcrev", "Modell wird geladen …"])
        self.assertEqual([x["value"] for x in r["states"]], ["0", "33", "67", None], "the last step has no percent")
        load = r["states"][-1]
        self.assertEqual(load["locked"], "true")
        self.assertEqual(load["title"], "Dieser Schritt lässt sich nicht stoppen; er endet gleich.", "the reason is the hover hint")
        self.assertEqual(r["loads"], 1)
        self.assertFalse(r["left"], "the card goes when the model is in")

    def test_a_quick_step_shows_no_card_but_a_long_one_does(self):
        self.assertEqual(self.runs["quick_no_card"]["seen"], 0)
        self.assertTrue(self.runs["quick_no_card"]["shownWithoutDelay"], "and does show once the delay is off")

    def test_the_vendored_bridge_schema_is_the_contract_one(self):
        contract = Path(__file__).resolve().parents[1] / "crates" / "io" / "contract" / "schemas" / "web-bridge.schema.json"
        self.assertEqual(json.loads(contract.read_text(encoding="utf-8")), SCHEMA)
        for m in json.loads((WEB / "web-bridge.example.json").read_text(encoding="utf-8")):
            self.assertEqual(errors(m), [], m["type"])


if __name__ == "__main__":
    unittest.main()
