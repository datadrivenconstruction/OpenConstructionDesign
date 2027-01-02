# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Bundle entry ddc-editor.js against the ERP bridge ddc-web-bridge/1: every message it posts passes
the contract schema, and it behaves as the host expects (python -m unittest tools/test_web_entry.py).
Needs node; the wasm module and the page are stand-ins (tools/web/entry_harness.mjs)."""
import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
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
        # the entry as a bundle delivers it, with no device.js beside it
        with tempfile.TemporaryDirectory() as tmp:
            entry = Path(tmp) / "ddc-editor.js"
            bm.main(["entry", str(entry), "--version", "0.0.0"])
            out = subprocess.run(["node", str(WEB / "entry_harness.mjs"), str(entry)],
                                 capture_output=True, encoding="utf-8", timeout=300, check=True).stdout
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

    def test_the_editor_download_shows_percentage_and_can_be_cancelled(self):
        card = self.runs["download"]["card"]
        first, cancelled = card["seen"][:2]
        self.assertEqual((first["value"], first["button"]), ("25", "Cancel"), "2 of the manifest's 8 bytes")
        self.assertIn("25%", first["label"])
        self.assertEqual(cancelled["button"], "Try again")
        self.assertFalse(card["mountedAfterCancel"])
        self.assertEqual((card["mounted"], card["tries"], card["gone"]), (True, 2, True), "retried, mounted, card removed")
        self.assertNotEqual(card["hostLoad"], "rejected", "a Cancel is not the host's unhandled error")

    def test_a_file_that_cannot_be_had_is_told_to_the_editor(self):
        failed = {c[0] for c in self.calls("assets", "asset_failed")}
        self.assertEqual(failed, {"fonts/NotoSansSC.ttf", "i18n/xx.json", "i18n/none.json"})

    def test_the_site_page_tells_the_editor_too(self):
        # the page's own functions, with a stand-in fetch: one file arrives, one is offline, one is damaged
        page = (WEB / "site.html").read_text(encoding="utf-8")
        part = page[page.index("  async function bytesOf("):page.index("  try {\n    const sample")]
        script = """
const at = (p) => p, sha = "%s", said = [];
const manifest = Promise.resolve({ files: ["ok", "off", "bad", "gone"].map((path) => ({ path, load: "on_demand", sha256: sha })) });
const answer = { ok: "abc", bad: "abd" };
globalThis.fetch = async (p) => {
  if (p === "off") throw new Error("offline");
  return p in answer ? new Response(answer[p]) : new Response("", { status: 404 });
};
console.warn = () => {};
const ed = { add_asset: (p, b) => said.push(["add", p, b.length]), asset_failed: (p) => said.push(["failed", p]) };
%s
for (const p of ["ok", "off", "bad", "gone", "unknown"]) await asset(ed, p);
console.log(JSON.stringify(said));
""" % (hashlib.sha256(b"abc").hexdigest(), part)
        out = subprocess.run(["node", "--input-type=module", "-"], input=script, capture_output=True, encoding="utf-8", timeout=60, check=True).stdout
        self.assertEqual(json.loads(out), [["add", "ok", 3]] + [["failed", p] for p in ("off", "bad", "gone", "unknown")])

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
        # a narrow window with a mouse edits on; without the mouse: back to view and no more saves
        r = self.runs["edit"]
        self.assertFalse(r["narrowView"])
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
        self.assertEqual(reply["text"], "Im ERP bestätigte Briefing-Werte: 1, gespeichert als Briefing-Version 4. Ein Entwurf zur Prüfung wird erstellt.")
        # a confirmed brief is drafted the desktop assistant's way: a tool call, then preview and Apply
        self.assertEqual(reply["finish"], "tool_calls")
        self.assertEqual([c["name"] for c in reply["tool_calls"]], ["generate_project"])
        self.assertEqual(self.calls("edit", "brief_tool_call"), [[None]], "built by the editor from the ERP brief")
        after = self.runs["edit"]["after"]
        self.assertEqual((after["finish"], after["tool_calls"]), ("stop", []))
        self.assertEqual(after["text"], "Aus dem ERP-Briefing entworfen: Vorschau prüfen, dann „Anwenden“ drücken.")
        self.assertEqual(self.runs["edit"]["asks"], 1, "the tool result does not ask the ERP again")

    def test_the_ai_reads_what_the_erp_holds(self):
        r = self.runs["erp_data"]
        self.assertEqual(r["first"]["topics"], ["estimate", "rules"], "only topics both sides know")
        self.assertEqual(r["first"]["draft_revision_id"], "5b0c7e21-9d3f-4a8e-b6c1-2f4d8a9e0c13")
        self.assertEqual((r["beforeChat"], r["afterChat"]), (1, 2), "a save asks again only once the chat is in use")
        self.assertEqual((r["whileOpen"], r["all"]), (2, 4), "one query at a time, the next one waits")
        told = [json.loads(c[0]) for c in self.calls("erp_data", "set_erp_state")]
        self.assertEqual([t["estimate"]["total"] if "estimate" in t else t for t in told], [1000, 1300, {"failed": True}], "nothing of the project that was closed")
        self.assertEqual(self.calls("erp_data", "set_erp")[-1], ["{}"], "the next project starts without it")

    def test_a_second_open_over_unsaved_edits_changes_the_reply_language(self):
        self.assertEqual(self.runs["keep_edits_lang"]["said"]["error"]["message"], "No hay IA configurada para este proyecto en el ERP.")

    def test_an_older_erp_is_asked_for_nothing(self):
        for name in ("edit", "erp_chat"):
            self.assertNotIn("erp_query", self.types(name))

    def test_the_refusal_note_speaks_the_page_language(self):
        self.assertEqual(self.runs["refused_de"]["note"], "Dieser Browser-Editor spricht Bridge 1, das ERP 2: Öffnen Sie das Projekt im Desktop-Editor.")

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

    def test_reads_asked_at_once_are_not_late_while_answers_keep_coming(self):
        self.assertEqual(self.runs["slow_reads"]["together"], 3)
        self.assertEqual(self.calls("slow_reads", "set_parent_rows"), [["9c1d2e3f-4a5b-4c6d-8e7f-0a1b2c3d4e5f", 30]])
        self.assertEqual(self.calls("slow_reads", "load_package"), [[30]])

    def test_reads_nobody_answers_end_in_a_note(self):
        self.assertTrue(self.runs["silent_reads"]["told"])
        self.assertEqual(self.calls("silent_reads", "load_model"), [])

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

    def test_a_touch_page_lists_the_selection_with_its_remark_in_hit_targets_of_44_px(self):
        r = self.runs["touch_edit"]["shown"]
        self.assertEqual([f["label"] for f in r["fields"]], ["Pset_WallCommon.FireRating", "Pset_WallCommon.Width (mm)", "IFC.Class", "Bemerkung"])
        self.assertEqual([f["value"] for f in r["fields"]], ["EI 60", "", "IfcWall", "check the lintel"])
        self.assertEqual(r["fields"][1]["placeholder"], "unterschiedlich", "a value that differs between the elements says so")
        self.assertEqual([f["readonly"] for f in r["fields"]], [False, False, True, False])
        self.assertEqual(r["fields"][2]["title"], "Diese Eigenschaft lässt sich nicht ändern", "the reason is the hover hint")
        for ctl in r["fields"] + r["buttons"]:
            self.assertGreaterEqual(ctl["height"], 44, ctl)
        self.assertTrue(all(f["font"] == "16" for f in r["fields"]), "16 px text: a phone does not zoom into the field")
        self.assertEqual([b["text"] for b in r["buttons"]], ["2 ausgewählt ▾", "×", "Bemerkung speichern"])
        self.assertEqual((r["label"], r["dir"], r["expanded"]), ("Eigenschaften", "ltr", "true"))

    def test_a_touch_edit_goes_through_the_sheet_only_and_is_saved_as_a_draft(self):
        r = self.runs["touch_edit"]
        self.assertTrue(r["viewOnly"], "the editor itself stays view only")
        self.assertTrue(r["allowed"], "and the sheet may write")
        self.assertEqual(r["wrote"], [["touch_set", "Pset_WallCommon.FireRating", "EI 90"]])
        self.assertEqual(r["saved"], ["dirty", "save"], "the draft goes to the ERP like any edit")
        self.assertEqual(r["remarks"], [["touch_remark", "  new remark "]])
        self.assertEqual(r["sayRemark"], "Gespeichert")

    def test_a_refused_value_says_why_goes_back_and_saves_nothing(self):
        r = self.runs["touch_edit"]["refused"]
        self.assertEqual(r["say"], "Text 'x' is not a number")
        self.assertEqual((r["back"], r["dirty"]), ("", 0))

    def test_the_sheet_folds_and_closes_with_the_selection(self):
        r = self.runs["touch_edit"]
        self.assertEqual((r["folded"]["fields"], r["folded"]["expanded"], r["folded"]["buttons"][0]["title"]), ([], "false", "Eigenschaften zeigen"))
        self.assertEqual(r["closed"], {"sheet": False, "selectKeys": "[]", "told": []})
        self.assertTrue(r["goneAfter"])

    def test_a_project_open_for_viewing_shows_its_properties_but_writes_nothing(self):
        r = self.runs["touch_view"]
        self.assertTrue(all(f["readonly"] for f in r["shown"]["fields"]))
        self.assertEqual(r["shown"]["notes"], ["Nur lesen: Dieses Projekt ist zum Ansehen geöffnet."])
        self.assertEqual([b["text"] for b in r["shown"]["buttons"]], ["1 ausgewählt ▾", "×"], "no save button")
        self.assertFalse(r["allowed"])
        self.assertEqual((r["wrote"], r["saves"], r["back"]), (0, 0, "EI 60"))

    def test_a_device_that_only_looks_says_so_and_edits_when_asked(self):
        r = self.runs["anyway"]
        self.assertEqual(r["note"], ["Auf diesem Gerät nur Ansicht", "Trotzdem bearbeiten", "\u00d7"])
        self.assertEqual((r["before"], r["after"], r["saved"]), (True, False, True))
        self.assertFalse(self.runs["touch_wide"]["note"], "a computer is told nothing")
        r = self.runs["anyway_view"]
        self.assertEqual((r.get("note"), r["after"], r["saved"]), (None, True, False), "nobody edits without the right to")

    def test_the_view_only_line_gives_way_to_the_touch_sheet(self):
        r = self.runs["look_sheet"]
        self.assertEqual((r["first"], r["withSheet"], r["after"]), ("flex", [True, "none"], [False, "flex"]))
        self.assertEqual(r["settings"], ["Editar de todos modos", "none"], "new language, still behind the sheet")
        self.assertTrue(r["closed"], "a closed line stays closed")

    def test_a_wide_screen_has_no_touch_sheet(self):
        r = self.runs["touch_wide"]
        self.assertEqual((r["shown"], r["allowed"]), (False, False))

    def test_the_touch_sheet_speaks_the_page_language(self):
        want = {
            "en": ("Properties", "3 selected ▾", "Remark", "varies", "Save remark"),
            "de": ("Eigenschaften", "3 ausgewählt ▾", "Bemerkung", "unterschiedlich", "Bemerkung speichern"),
            "es": ("Propiedades", "3 seleccionados ▾", "Observación", "varía", "Guardar observación"),
            "ar": ("الخصائص", "3 محدد ▾", "ملاحظة", "تختلف", "حفظ الملاحظة"),
            "ja": ("プロパティ", "3 件を選択中 ▾", "コメント", "異なる値", "コメントを保存"),
            "ru": ("Свойства", "Выбрано: 3 ▾", "Замечание", "различаются", "Сохранить замечание"),
            "xx": ("Properties", "3 selected ▾", "Remark", "varies", "Save remark"),
        }
        for loc, (title, count, remark, varies, save) in want.items():
            r = self.runs["touch_lang_" + loc]["shown"]
            self.assertEqual((r["label"], r["buttons"][0]["text"], r["fields"][-1]["label"], r["fields"][0]["placeholder"], r["buttons"][-1]["text"]), (title, count, remark, varies, save), loc)
            self.assertEqual(r["dir"], "rtl" if loc == "ar" else "ltr", loc)

    def test_a_long_press_opens_the_context_menu_and_the_lift_after_it_is_not_a_second_tap(self):
        r = self.runs["touch_long_press"]
        self.assertEqual([(e["type"], e.get("pointerType"), e["button"]) for e in r["sent"]],
                         [("pointerup", "touch", 0), ("pointerdown", "mouse", 2), ("pointerup", "mouse", 2), ("contextmenu", None, 2)])
        self.assertEqual({(e["x"], e["y"]) for e in r["sent"]}, {(100, 120)}, "at the finger")
        self.assertFalse(r["up"], "the real lift is the page's")
        self.assertTrue(r["tap"], "the next, ordinary tap goes through")
        self.assertIn("touch-action:none", r["canvasStyle"], "the browser does not scroll or zoom the page under the fingers")

    def test_a_drag_or_a_mouse_is_no_long_press(self):
        self.assertEqual(self.runs["touch_drag_is_no_press"]["sent"], [])
        self.assertEqual(self.runs["touch_drag_is_no_press"]["reached"], ["pointerdown:1", "pointermove:1", "pointerup:1"])
        m = self.runs["touch_mouse_untouched"]
        self.assertEqual((m["a"], m["b"], m["sent"]), (True, True, []))

    def test_a_trackpad_pinch_told_by_gestures_zooms_the_editor_and_not_the_page(self):
        r = self.runs["gesture_pinch"]
        self.assertEqual(r["kept"], 6, "the page keeps its zoom")
        self.assertTrue(all((e["type"], e["ctrl"], e["mode"], e["x"], e["y"]) == ("wheel", True, 0, 30, 40) for e in r["sent"]))
        step = 200 * 0.6931471805599453
        for e, want in zip(r["sent"], (-step, step, -step), strict=True):
            self.assertAlmostEqual(e["dy"], want, places=6)

    def test_two_fingers_pinch_and_pan_without_the_editor_seeing_them(self):
        r = self.runs["touch_pinch_pan"]
        self.assertTrue(r["one"], "the first finger goes to the editor")
        self.assertEqual(r["cancelled"], ["pointercancel:1"], "and is called off when the second comes")
        self.assertFalse(r["two"] or r["spread"] or r["lastUp"], "the gesture's events are the page's")
        self.assertTrue(r["swallowedTouch"])
        wheels = [e for e in r["all"] if e["type"] == "wheel"]
        self.assertTrue(all(e["mode"] == 0 for e in wheels), "pixel units: the editor reads them as a touchpad")
        zoom = [e for e in wheels if e["ctrl"]]
        pan = [e for e in wheels if not e["ctrl"]]
        self.assertAlmostEqual(zoom[0]["dy"], -200 * 0.6931471805599453, places=6, msg="spreading is a zoom in (negative, as on a touchpad)")
        self.assertGreater(zoom[-1]["dy"], 0, "pinching in zooms out")
        self.assertEqual((pan[0]["dx"], pan[0]["dy"]), (-50, 0), "content follows the fingers")
        self.assertEqual(pan[1]["dy"], -25)
        self.assertEqual(r["reached"], ["pointerdown:1", "pointerdown:3", "pointerup:3"], "after the gesture a finger is the editor's again")

    def test_unsaved_work_gets_a_local_copy_before_the_save_and_loses_it_when_the_erp_has_it(self):
        r = self.runs["local_copy"]
        self.assertEqual(r["during"], {"v": 1, "draft": "5b0c7e21-9d3f-4a8e-b6c1-2f4d8a9e0c13", "parent": "9c1d2e3f-4a5b-4c6d-8e7f-0a1b2c3d4e5f", "bytes": 100, "recent": True})
        self.assertFalse(r["after"], "saved: the copy goes")
        self.assertTrue(self.runs["local_copy_kept"]["kept"], "the ERP did not take it: the copy stays")

    def test_a_package_over_the_local_limit_leaves_no_copy_and_still_goes_to_the_erp(self):
        r = self.runs["local_copy_cap"]
        self.assertTrue(r["saved"])
        self.assertFalse(r["left"], "the older copy is dropped too")

    def test_the_tab_closing_keeps_the_last_edits(self):
        self.assertEqual(self.runs["pagehide"]["bytes"], 100)

    def test_a_copy_is_offered_in_the_page_language_and_nothing_is_applied_unasked(self):
        title = {"ar": "استعادة العمل غير المحفوظ؟", "de": "Nicht gespeicherte Arbeit wiederherstellen?", "en": "Restore unsaved work?",
                 "es": "¿Restaurar el trabajo sin guardar?", "ja": "未保存の作業を復元しますか？", "ru": "Восстановить несохранённую работу?", "xx": "Restore unsaved work?"}
        for loc, want in title.items():
            shown = self.runs["offer_" + loc]["shown"]
            self.assertEqual(shown["title"], want, loc)
            self.assertEqual(len(shown["buttons"]), 2)
            self.assertNotIn("{time}", shown["body"])
            self.assertTrue(shown["focused"], "keyboard: the first button has focus")
            self.assertTrue(shown["viewOnlyWhileAsking"], "no edit before the person chose")
            self.assertEqual(shown["dir"], "rtl" if loc == "ar" else "ltr")
        self.assertEqual(self.runs["offer_de"]["shown"]["buttons"], ["Wiederherstellen", "Verwerfen"])

    def test_no_offer_in_view_mode_or_for_a_stale_expired_or_foreign_copy(self):
        for name in ["offer_none", "offer_view", "offer_old_layout", "offer_expired"]:
            self.assertFalse(self.runs[name].get("shown"), name)

    def test_a_copy_older_than_the_stored_draft_is_offered_with_a_word_about_it(self):
        # two clocks: the copy may hold edits the draft lacks, so it is never dropped unasked
        self.assertIn("newer draft", self.runs["offer_stale"]["shown"]["body"])

    def test_edits_get_their_copy_soon_and_without_a_second_build(self):
        r = self.runs["copy_soon"]
        self.assertTrue(r["early"], "before the save goes out")
        self.assertGreaterEqual(self.runs["copy_big"]["after"], 1400, "a big model waits for the pause a save waits for")
        self.assertEqual(self.runs["copy_big"]["built"], 1, "the save makes the copy")
        self.assertIn("Paket wird erstellt", self.runs["copy_big"]["saving"], "and says so before the page stops")
        self.assertEqual(r["built"], 1)

    def test_edits_made_while_a_save_is_out_are_kept_and_saved_after_it(self):
        for name in ["leave_while_saving", "copy_while_saving"]:
            r = self.runs[name]
            self.assertEqual(r["bytes"], [120], name)
            self.assertEqual(r["after"], {"copies": 1, "dirty": True, "marked": 0}, name)
            self.assertTrue(r["again"], name)
            self.assertEqual(r["base"], "2026-11-16T10:00:00Z", "the save that went through is not a newer draft")
        self.assertEqual(self.runs["unmount_dirty"]["copies"], 1)
        self.assertEqual((self.runs["leave_untold"]["left"], self.runs["leave_clean"]["left"]), (1, 0))
        self.assertTrue(self.runs["hide_untold"]["dirty"], "and it is saved")

    def test_a_copy_does_not_depend_on_the_database_write_of_a_page_that_goes(self):
        self.assertEqual((self.runs["leave_database_lost"]["asked"], self.runs["leave_database_lost"]["left"]), (0, 1))
        self.assertEqual((self.runs["leave_offered"]["offered"], self.runs["leave_offered"]["left"]), (True, 0))
        self.assertEqual((self.runs["leave_too_big"]["asked"], self.runs["leave_too_big"]["left"]), (1, 0))
        self.assertEqual((self.runs["leave_too_slow"]["asked"], self.runs["leave_too_slow"]["built"]), (1, 0))
        busy = self.runs["leave_busy_machine"]
        self.assertEqual((busy["asked"], busy["left"]), (0, 1), "a small package is slow only on a busy machine")

    def test_a_big_or_slow_model_never_loses_edits_without_a_word(self):
        self.assertTrue(self.runs["touch_big"]["saved"], "a phone saves it too")
        for name in ["slow_unmount", "slow_other_project"]:
            self.assertEqual(self.runs[name]["left"], ["746402cb-14a8-430c-b3b9-9c6908fa75d7"], name)
        for name in ["slow_revision", "failed_revision"]:
            self.assertEqual(self.runs[name]["left"], 1, name)

    def test_an_edit_made_during_a_failed_save_is_copied_before_the_next_try(self):
        r = self.runs["copy_after_failed_save"]
        self.assertEqual((r["copied"], r["saves"]), (1, 1))

    def test_edits_the_publish_checks_refuse_are_kept_and_come_back(self):
        for name in ["checks_killed", "checks_phone"]:
            r = self.runs[name]
            self.assertEqual((r["plain"], r["told"], r["sent"]), ([True], True, False), name)
        r = self.runs["checks_leave"]
        self.assertEqual((r["asked"], r["parted"], r["sent"]), (0, 1, False))
        for name in ["checks_killed_again", "checks_leave_again", "checks_phone_again"]:
            r = self.runs[name]
            self.assertEqual((r["offered"], r["loaded"], r["sent"]), (True, ["load_model"], True), name)

    def test_a_refused_model_too_big_for_a_copy_leaves_the_older_one(self):
        r = self.runs["checks_too_big"]
        self.assertEqual((r["had"], r["left"], r["told"]), ([40], [40], True))

    def test_an_edit_the_page_was_about_to_leave_stays_unsaved(self):
        self.assertTrue(self.runs["checks_stay"]["dirty"])

    def test_a_tab_leaves_the_copies_of_other_tabs_alone(self):
        r = self.runs["other_tab_open"]
        self.assertFalse(r["offered"], "its tab is still open")
        self.assertEqual(r["during"], 2)
        self.assertEqual(r["left"], ["a"])
        self.assertEqual((self.runs["late_release"]["early"], self.runs["late_release"]["later"]), (False, True))
        self.assertEqual((self.runs["late_newest"]["first"], self.runs["late_newest"]["loaded"]), (True, [30, 77]))
        r = self.runs["two_copies"]
        self.assertEqual(r["left"], ["a"], "only the copy that was shown goes")
        self.assertTrue(r["next"], "the other one is offered next")

    def test_the_question_says_what_the_copy_lacks(self):
        self.assertIn("Edits made after that time are not in this copy", self.runs["says_later"]["body"])
        self.assertNotIn("newer draft", self.runs["says_later"]["body"])
        self.assertTrue(self.runs["says_nothing_more"]["body"].endswith("not saved to the ERP."))
        self.assertIn("newer draft", self.runs["says_newer_draft"]["body"])
        self.assertIn("newer draft", self.runs["says_first_draft"]["body"], "it was made before any draft, whatever the clocks say")
        self.assertIn("Another revision", self.runs["says_published"]["body"])
        self.assertNotIn("Another revision", self.runs["says_newer_draft"]["body"])
        self.assertEqual((self.runs["same_as_stored"]["body"], self.runs["same_as_stored"]["left"]), (None, 0))
        self.assertIsNone(self.runs["says_missing"]["body"])
        self.assertIn("no copy of the last edits", self.runs["says_missing"]["told"][0])

    def test_edits_that_are_nowhere_are_said_and_the_browser_asks_before_leaving(self):
        r = self.runs["nowhere"]
        self.assertEqual(r["asked"], 1)
        self.assertIn("Keep this page open", r["told"][0])
        self.assertEqual((r["after"], r["still"]), (0, 0), "saved: no question, no note")

    def test_restore_loads_the_copy_and_saves_it_on_the_same_draft_discard_forgets_it(self):
        yes, no = self.runs["answer_restore"], self.runs["answer_discard"]
        self.assertEqual(yes["loaded"], [30, 77], "the draft, then the copy")
        self.assertEqual(yes["dirty"], [True])
        self.assertEqual(yes["sent"], ["5b0c7e21-9d3f-4a8e-b6c1-2f4d8a9e0c13"])
        self.assertFalse(yes["views"], "editable again")
        self.assertTrue(yes["gone"] and no["gone"])
        self.assertEqual(no["loaded"], [30], "the copy is not loaded")
        self.assertFalse(no["left"], "and is gone")
        self.assertFalse(no["views"])

    def test_a_copy_that_cannot_be_restored_is_reported_and_kept(self):
        r = self.runs["answer_broken"]
        self.assertEqual(r["told"], ["Die gesicherte Kopie konnte nicht wiederhergestellt werden."])
        self.assertTrue(r["kept"])
        self.assertEqual(r["dirty"], 0)

    def test_a_chat_host_gets_the_envelopes_and_its_replies_go_back_as_is(self):
        asks = [m for m in self.runs["erp_chat"]["posted"] if m["type"] == "ai_request"]
        self.assertEqual([(m["action"], m["request"]["op"]) for m in asks], [("models", "models"), ("chat", "chat")])
        self.assertNotIn("text", asks[1])
        self.assertEqual(asks[1]["request"]["messages"][0]["parts"][0]["text"], "Hallo")
        self.assertEqual(self.runs["erp_chat"]["modelsReply"]["models"], ["model-large"])
        self.assertEqual(self.runs["erp_chat"]["chatReply"]["error"]["kind"], "rate_limited")

    def test_hosted_title_row_moves_to_the_host_bar(self):
        self.assertEqual(self.calls("hosted", "set_hosted")[-1], [True])
        states = [(m["undo"], m["redo"]) for m in self.runs["hosted"]["posted"] if m["type"] == "state"]
        self.assertEqual(states, [(False, False), (True, False), (False, False)], "sent on change only")
        self.assertEqual(self.calls("hosted", "run_command"), [["edit.undo"]])
        self.assertEqual(self.calls("own_bar", "set_hosted")[-1], [False], "an older host keeps the editor's row")
        self.assertNotIn("state", self.types("own_bar"))
        self.assertEqual(self.calls("own_bar", "run_command"), [], "commands only when hosted")

    def test_draft_changed_is_final(self):
        self.assertEqual(self.types("draft_changed").count("save"), 1)
        self.assertEqual(self.runs["draft_changed"]["notes"], 1)

    def test_the_erp_messages_pass_the_contract(self):
        # the ERP 20.8 host's own messages (frontend/src/modules/design/bridge/host.test.ts)
        rid = "9c1d2e3f-4a5b-4c6d-8e7f-0a1b2c3d4e5f"
        erp_open = {
            "bridge": 1, "type": "open", "project": {"id": "746402cb-14a8-430c-b3b9-9c6908fa75d7", "name": "Wohnanlage"},
            "brief": None, "brief_version": None,
            "revision": {"revision_id": rid, "number": 2, "status": "published", "files": [
                {"path": "model.ddc", "role": "source", "url": f"/api/v1/design/revisions/{rid}/files/model.ddc", "bytes": 3}]},
            "draft": None, "mode": "edit", "locale": "de", "theme": "light",
            "permissions": {"can_edit": True, "can_accept": False},
            "ai": {"available": True, "chat": True, "model": "vendor/model-large"},
        }
        self.assertEqual(errors(erp_open), [])
        self.assertNotEqual(errors({**erp_open, "ai": {**erp_open["ai"], "key": "sk-x"}}), [])
        chat = {"bridge": 1, "type": "ai_request", "request_id": "c1", "action": "chat",
                "request": {"bridge": "ddc-web-bridge/1", "op": "chat", "messages": []}}
        self.assertEqual(errors(chat), [])
        self.assertEqual(errors({"bridge": 1, "type": "ai_result", "request_id": "c1", "status": "confirmed",
                                 "reply": {"bridge": "ddc-web-bridge/1", "text": "ok", "tool_calls": [], "finish": "stop"}}), [])

    def test_the_vendored_bridge_schema_is_the_contract_one(self):
        contract = Path(__file__).resolve().parents[1] / "crates" / "io" / "contract" / "schemas" / "web-bridge.schema.json"
        self.assertEqual(json.loads(contract.read_text(encoding="utf-8")), SCHEMA)
        for m in json.loads((WEB / "web-bridge.example.json").read_text(encoding="utf-8")):
            self.assertEqual(errors(m), [], m["type"])


@unittest.skipUnless(shutil.which("node"), "node not installed")
class LookOnly(unittest.TestCase):
    STAND_IN = 'lookOnly = () => navigator.maxTouchPoints > 0 && !matchMedia("(any-pointer: fine)").matches'

    def test_only_touch_without_any_fine_pointer_opens_view_only(self):
        # touch points, any-pointer fine, main pointer fine, window width, view only
        cases = {"mouse 1366": (0, 1, 1, 1366, 0), "mouse 683": (0, 1, 1, 683, 0), "touch laptop": (10, 1, 1, 1280, 0),
                 "2-in-1, main pointer coarse": (10, 1, 0, 1180, 0), "tablet": (5, 0, 0, 1180, 1), "phone": (5, 0, 0, 390, 1)}
        script = f"""import {{ lookOnly }} from {json.dumps((WEB / "device.js").as_uri())};
const said = {{}};
for (const [name, [touch, any, main, width]] of Object.entries({json.dumps(cases)}))
  said[name] = lookOnly({{ innerWidth: width, navigator: {{ maxTouchPoints: touch }}, matchMedia: (q) => ({{ matches: !!(q.includes("any-") ? any : main) }}) }});
console.log(JSON.stringify(said));"""
        out = subprocess.run(["node", "--input-type=module", "-e", script], capture_output=True, encoding="utf-8", timeout=60, check=True).stdout
        self.assertEqual(json.loads(out), {k: bool(v[4]) for k, v in cases.items()})

    def test_a_page_out_of_memory_says_so_and_a_drawn_notice_stays(self):
        script = f"""import {{ watchStops }} from {json.dumps((WEB / "device.js").as_uri())};
const on = {{}}, body = [], held = [];
const doc = {{ createElement: () => ({{ kids: [], append(...c) {{ this.kids.push(...c); }}, setAttribute(k, v) {{ this[k] = v; }}, focus() {{ held.push(this.textContent); }} }}),
  getElementById: (id) => body.find((e) => e.id === id) ?? null, body: {{ append: (e) => body.push(e) }} }};
const w = {{ document: doc, addEventListener: (t, f) => (on[t] = f) }};
watchStops(w);
const trap = (where) => Object.assign(new WebAssembly.RuntimeError("unreachable"), {{ stack: where }});
on.error({{ error: trap("at ddc_web_editor_bg.wasm:1") }});
const early = body.splice(0);
w.ddcStopped = {{ lang: "en", dir: "ltr", title: "The editor stopped", body: "Out of memory.", reload: "Reload" }};
on.error({{ error: new Error("ddc_web_editor") }});
on.error({{ error: trap("at other.wasm:1") }});
const others = body.length;
on.error({{ error: trap("at ddc_web_editor_bg.wasm:1") }});
on.unhandledrejection({{ reason: trap("at ddc_web_editor_bg.wasm:2") }});
const first = early.map((e) => e.kids[0].kids[1].textContent.startsWith("The editor could not start"));
console.log(JSON.stringify([first, others, body.length, body[0].kids[0].kids[1].textContent, body[0]["aria-label"], held]));"""
        out = subprocess.run(["node", "--input-type=module", "-e", script], capture_output=True, encoding="utf-8", timeout=60, check=True).stdout
        self.assertEqual(json.loads(out), [[True], 0, 1, "Out of memory.", "The editor stopped", ["Reload", "Reload"]])

    def test_a_stack_overflow_of_a_drawn_page_says_the_editor_stopped(self):
        script = f"""import {{ watchStops }} from {json.dumps((WEB / "device.js").as_uri())};
const on = {{}}, body = [], held = [];
const doc = {{ createElement: () => ({{ kids: [], append(...c) {{ this.kids.push(...c); }}, setAttribute(k, v) {{ this[k] = v; }}, focus() {{ held.push(this.textContent); }} }}),
  getElementById: (id) => body.find((e) => e.id === id) ?? null, body: {{ append: (e) => body.push(e) }} }};
const w = {{ document: doc, addEventListener: (t, f) => (on[t] = f), ddcStopped: {{ lang: "en", dir: "ltr", title: "The editor stopped", body: "Out of memory.", reload: "Reload" }} }};
watchStops(w);
const deep = (message) => Object.assign(new RangeError(message), {{ stack: "at ddc_web_editor_bg.wasm:1" }});
on.error({{ error: deep("invalid array length") }});
const others = body.length;
on.error({{ error: deep("Maximum call stack size exceeded") }});
const chrome = body.splice(0);
on.error({{ error: Object.assign(new Error("too much recursion"), {{ name: "InternalError", stack: "at ddc_web_editor_bg.wasm:1" }}) }});
console.log(JSON.stringify([others, chrome.length, chrome[0]["aria-label"], body.length, held]));"""
        out = subprocess.run(["node", "--input-type=module", "-e", script], capture_output=True, encoding="utf-8", timeout=60, check=True).stdout
        self.assertEqual(json.loads(out), [0, 1, "The editor stopped", 1, ["Reload", "Reload"]])

    def test_only_the_first_save_asks_the_browser_to_keep_the_storage(self):
        line = next(l for l in (WEB / "site.html").read_text(encoding="utf-8").splitlines() if "window.ddcSaved =" in l)
        script = f"""let asked = 0;
globalThis.window = {{}};
Object.defineProperty(globalThis, "navigator", {{ value: {{ storage: {{ persist: async () => asked++ }} }} }});
{line}
const onLoad = asked;
window.ddcSaved?.(); window.ddcSaved?.();
console.log(JSON.stringify([onLoad, asked]));"""
        out = subprocess.run(["node", "--input-type=module", "-e", script], capture_output=True, encoding="utf-8", timeout=60, check=True).stdout
        self.assertEqual(json.loads(out), [0, 1])
        for page in ("demo.html", "index.html", "entry.js"):
            self.assertNotIn("persist(", (WEB / page).read_text(encoding="utf-8"), page)

    def test_two_fingers_on_a_standalone_page_move_the_view_and_press_nothing(self):
        # the order a browser gives: pointer event, then touch event, per finger and step
        script = f"""import {{ attachTouch }} from {json.dumps((WEB / "device.js").as_uri())};
class E {{ constructor(type, init) {{ this.type = type; Object.assign(this, init); }} }}
globalThis.PointerEvent = globalThis.MouseEvent = globalThis.WheelEvent = E;
const on = {{}}, got = [], seen = [];
const canvas = {{ dispatchEvent: (e) => got.push(e) }};
const target = {{ addEventListener: (t, f) => (on[t] ||= []).push(f), removeEventListener() {{}} }};
attachTouch(target, canvas, {{ hold: true }});
const send = (type, id, x, y) => {{
  const e = {{ type, target: canvas, pointerId: id, pointerType: "touch", clientX: x, clientY: y, preventDefault() {{}},
    stopImmediatePropagation() {{ this.taken = true; }} }};
  for (const f of on[type] || []) f(e);
  if (!e.taken) seen.push(type);
}};
const finger = (pointer, touch, id, x, y) => {{ send(pointer, id, x, y); send(touch, id, x, y); }};
const take = () => got.splice(0).map((e) => [e.type, e.pointerType || "", e.clientX, e.clientY, Math.round(e.deltaX || 0), Math.round(e.deltaY || 0), !!e.ctrlKey]);
const wait = () => new Promise((r) => setTimeout(r, 250));
finger("pointerdown", "touchstart", 1, 100, 200);
finger("pointerdown", "touchstart", 2, 200, 200);
await wait();
finger("pointermove", "touchmove", 2, 300, 200);
const pinch = take();
finger("pointerup", "touchend", 2, 300, 200);
finger("pointerup", "touchend", 1, 100, 200);
const end = take();
finger("pointerdown", "touchstart", 3, 10, 10);
finger("pointerup", "touchend", 3, 10, 10);
const tap = take();
finger("pointerdown", "touchstart", 4, 10, 10);
finger("pointermove", "touchmove", 4, 60, 10);
finger("pointerdown", "touchstart", 5, 200, 10);
finger("pointerup", "touchend", 5, 200, 10);
finger("pointerup", "touchend", 4, 60, 10);
const drag = take(), focus = [];
globalThis.document = {{ activeElement: {{ tagName: "INPUT", blur: () => focus.push("blur"), focus: () => focus.push("focus") }} }};
finger("pointerdown", "touchstart", 6, 10, 10);
finger("pointerup", "touchend", 6, 10, 10);
console.log(JSON.stringify({{ pinch, end, tap, drag, seen, focus }}));"""
        out = subprocess.run(["node", "--input-type=module", "-e", script], capture_output=True, encoding="utf-8", timeout=60, check=True).stdout
        run = json.loads(out)
        # fingers 100 -> 200 apart, their middle 50 to the right: nothing pressed, a pan and a zoom of two
        self.assertEqual(run["pinch"], [["mousemove", "mouse", 200, 200, 0, 0, False], ["wheel", "", 200, 200, -50, 0, False],
                                        ["wheel", "", 200, 200, 0, -69, True]])
        self.assertEqual([e[0] for e in run["end"]], ["mouseleave"])
        self.assertEqual([e[:2] for e in run["tap"]], [["pointerdown", "mouse"], ["pointerup", "mouse"], ["mouseleave", "mouse"]])
        # one finger draws; a second one that comes late neither gestures nor presses
        self.assertEqual([e[0] for e in run["drag"]], ["pointerdown", "mousemove", "pointerup", "mouseleave"])
        self.assertEqual(run["seen"], [])
        # a second tap on a focused field: focused again inside the gesture, so iOS shows its keyboard
        self.assertEqual(run["focus"], ["blur", "focus"])

    def test_a_browser_without_graphics_reads_a_message_not_a_blank_page(self):
        page = (WEB / "index.html").read_text(encoding="utf-8")
        code = page.split('<script type="module">')[1].split("</script>")[0]
        code = code.replace('import init, { WebEditor } from "./pkg/ddc_web_editor.js";', "")
        code = code.replace('import("./device.js")', f"import({json.dumps((WEB / 'device.js').as_uri())})")
        script = f"""Object.defineProperty(globalThis, "navigator", {{ value: {{ language: "de-DE", maxTouchPoints: 0 }} }});
const fail = {{ hidden: true }};
const init = async () => ({{}});
class WebEditor {{ async start() {{ throw new Error("no graphics context"); }} }}
globalThis.window = {{}}; globalThis.location = {{ search: "", hash: "" }};
globalThis.document = {{ getElementById: () => fail }};
console.error = () => {{}};
{code}
console.log(JSON.stringify([fail.hidden, fail.lang, fail.textContent.startsWith("Der Editor")]));"""
        out = subprocess.run(["node", "--input-type=module", "-e", script], capture_output=True, encoding="utf-8", timeout=60, check=True).stdout
        self.assertEqual(json.loads(out), [False, "de", True])
        self.assertIn('id="fail" role="alert" hidden', page)

    def test_every_page_asks_the_one_rule(self):
        for page in ("index.html", "site.html", "demo.html", "entry.js"):
            text = (WEB / page).read_text(encoding="utf-8")
            self.assertIn("lookOnly()", text, page)
            if page != "entry.js":  # the bundle may lack the file: the same rule stands in
                self.assertEqual(text.count(self.STAND_IN), 1, page)
                self.assertRegex(text, r'device\.js"?\)?\}?`?"?\)\.catch\(\(\) => \(\{\}\)\)', page)
                text = text.replace(self.STAND_IN, "")
            self.assertNotRegex(text, r"innerWidth\s*<|pointer: *(fine|coarse)|screen\.(width|height)", page)


@unittest.skipUnless(shutil.which("node"), "node not installed")
class WebDemo(unittest.TestCase):
    def test_the_first_picture_waits_for_the_languages_texts_and_script_face(self):
        out = subprocess.run(["node", str(WEB / "demo_harness.mjs"), str(WEB / "demo.html")],
                             capture_output=True, encoding="utf-8", timeout=120, check=True).stdout
        run = json.loads(out)
        self.assertEqual([x for x in run["log"] if x != "frame between"], ["i18n/ar.json", "fonts/NotoSansArabic.ttf", "shown"])
        self.assertEqual(run["fetched"].count("manifest.json"), 1)

    def test_the_program_and_the_sample_are_not_held_back_by_the_manifest(self):
        out = subprocess.run(["node", str(WEB / "demo_harness.mjs"), str(WEB / "demo.html")],
                             capture_output=True, encoding="utf-8", timeout=120, check=True).stdout
        early = json.loads(out)["early"]
        self.assertIn("ddc_web_editor_bg.wasm", early)
        self.assertIn("samples/housing.ddc", early)

    def test_the_page_draws_a_frame_between_reading_the_sample_and_showing_it(self):
        out = subprocess.run(["node", str(WEB / "demo_harness.mjs"), str(WEB / "demo.html")],
                             capture_output=True, encoding="utf-8", timeout=120, check=True).stdout
        self.assertIn("frame between", json.loads(out)["log"])

    def test_the_program_compiles_while_it_downloads(self):
        out = subprocess.run(["node", str(WEB / "demo_harness.mjs"), str(WEB / "demo.html")],
                             capture_output=True, encoding="utf-8", timeout=120, check=True).stdout
        self.assertEqual(json.loads(out)["order"], ["compile", "arrived"])

    def test_a_bundle_without_the_device_rule_still_starts(self):
        for touch in ([], ["touch"]):
            out = subprocess.run(["node", str(WEB / "demo_harness.mjs"), str(WEB / "demo.html"), "no-rule", *touch],
                                 capture_output=True, encoding="utf-8", timeout=120, check=True).stdout
            run = json.loads(out)
            self.assertIn("shown", run["log"])
            self.assertEqual(run["view"], bool(touch))


if __name__ == "__main__":
    unittest.main()
