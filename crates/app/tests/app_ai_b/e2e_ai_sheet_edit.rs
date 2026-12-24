// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Requests a person makes about the sheets, each done in one `edit_sheets` (or
//! `annotate_plans`) call on an applied drawing set, then the project's text documents.

use crate::e2e_ai_common;

use ddc_app::editor::Editor;
use ddc_io::sheets::dset_fixture::build_into;
use ddc_io::sheets::{self as io, Reach, SheetArea};
use ddc_model::{AnnoView, SheetDef, ViewKey, ViewKind, ViewRef, ViewportDef};
use e2e_ai_common::*;
use serde_json::{json, Value as J};

/// The fixture's drawing set, applied.
fn with_set() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    build_into(&mut ed.model, 2).unwrap();
    ed.reload().unwrap();
    done(&mut ed, "create_drawing_set", json!({"title": "Drawings", "language": "en"}));
    ed
}

/// One call, which must succeed, applied; its answer.
fn done(ed: &mut Editor, name: &str, args: J) -> J {
    let (mut s, p) = run(ed, vec![tool(name, args.clone())]);
    let r = tool_results(&p);
    assert!(!r[0].1, "{args}: {}", r[0].0);
    apply_and_check(&mut s, ed);
    parsed(&r[0].0)
}

fn refused(ed: &mut Editor, name: &str, args: J) -> J {
    let (_s, p) = run(ed, vec![tool(name, args.clone())]);
    let r = tool_results(&p);
    assert!(r[0].1, "{args}: {}", r[0].0);
    parsed(&r[0].0)
}

fn edit(ed: &mut Editor, mut args: J) -> J {
    args["title"] = json!("Sheets");
    let r = done(ed, "edit_sheets", args);
    nothing_overlaps(ed);
    r
}

fn sheets(ed: &Editor) -> Vec<(i64, SheetDef)> {
    ed.model.sheets().unwrap()
}

fn numbers(ed: &Editor) -> Vec<String> {
    sheets(ed).into_iter().map(|s| s.1.number).collect()
}

fn sheet_of(ed: &Editor, number: &str) -> i64 {
    sheets(ed).into_iter().find(|s| s.1.number == number).unwrap_or_else(|| panic!("no sheet {number}")).0
}

fn views(ed: &Editor) -> Vec<ViewportDef> {
    sheets(ed).iter().flat_map(|s| ed.model.viewports(s.0).unwrap()).map(|v| v.1).collect()
}

fn plans(ed: &Editor) -> Vec<ViewportDef> {
    views(ed).into_iter().filter(|v| matches!(v.view, ViewRef::Plan { .. })).collect()
}

fn of_kind(ed: &Editor, k: ViewKind) -> Vec<i64> {
    ed.model.view_defs().unwrap().into_iter().filter(|d| d.1.kind == k).map(|d| d.0).collect()
}

fn tables(ed: &Editor) -> Vec<(i64, String)> {
    let on = |id: i64| ed.model.schedule_places(id).unwrap().into_iter().map(move |p| (id, p.1.schedule));
    sheets(ed).iter().flat_map(|s| on(s.0)).collect()
}

/// Every view stands inside its sheet's drawing area and clear of the others beside it.
fn nothing_overlaps(ed: &Editor) {
    let text = |k: &str| k.to_string();
    let none = |_: &str| None;
    let ctx = io::Ctx { units: io::LengthUnits::Metric, schedules: &none, index: None, paper: None, text: &text, refs: None };
    for (id, s) in sheets(ed) {
        let area = SheetArea::of(&ed.model, id).unwrap();
        let mut boxes: Vec<[f64; 4]> = vec![];
        for (_, v) in ed.model.viewports(id).unwrap() {
            let f = io::view_foot(&ed.model, &s, &v, None, 0.0, &ctx).unwrap();
            let c = v.center;
            let reach = Reach { l: f.l, r: f.r, b: f.b, t: f.t };
            assert!(area.centres(&reach).is_some(), "{}: {v:?} fits the sheet", s.number);
            let b = [c.0 - f.l, c.1 - f.b, c.0 + f.r, c.1 + f.t];
            let a = area.frame;
            assert!(b[0] > a[0] - 0.5 && b[1] > a[1] - 0.5 && b[2] < a[2] + 0.5 && b[3] < a[3] + 0.5, "{}: {b:?} in {a:?}", s.number);
            for o in &boxes {
                let hit = b[0] < o[2] - 0.5 && o[0] < b[2] - 0.5 && b[1] < o[3] - 0.5 && o[1] < b[3] - 0.5;
                assert!(!hit, "{}: {b:?} over {o:?}", s.number);
            }
            boxes.push(b);
        }
    }
}

#[test]
fn a_section_through_the_stair_is_dimensioned_and_put_on_a_sheet() {
    let mut ed = with_set();
    let stair: i64 = ed.model.sql().query_row("SELECT id FROM stair", [], |r| r.get(0)).unwrap();
    let before = of_kind(&ed, ViewKind::Section);
    let r = edit(&mut ed, json!({"section_through": format!("stair:{stair}"), "dimension": true, "sheet": "A-901"}));
    let new: Vec<i64> = of_kind(&ed, ViewKind::Section).into_iter().filter(|i| !before.contains(i)).collect();
    assert_eq!(new.len(), 1, "{r}");
    let on = ed.model.viewports(sheet_of(&ed, "A-901")).unwrap();
    assert_eq!(on.len(), 1);
    assert_eq!(on[0].1.view, ViewRef::View(new[0]), "{r}");
    // the cut runs up the flight and through it
    let d = ed.model.view_def(new[0]).unwrap();
    let s = ed.model.stair(stair).unwrap();
    let (u, up) = ((d.b.0 - d.a.0, d.b.1 - d.a.1), (s.angle.cos(), s.angle.sin()));
    assert!((u.0 * up.1 - u.1 * up.0).abs() < 1e-6, "{d:?} along {up:?}");
    let off = (s.origin.0 - d.a.0) * u.1 - (s.origin.1 - d.a.1) * u.0;
    assert!(off.abs() < 1e-6, "{d:?} through {:?}", s.origin);
    let chains = ed.model.annos(AnnoView::Section(new[0])).unwrap().len();
    assert!(chains >= 2, "height and width chains, {chains}");
    assert!(r["sheets"][0]["views"][0].as_str().unwrap().contains(&format!("view:{}", new[0])), "{r}");
}

#[test]
fn door_numbers_show_on_all_plans_where_no_door_had_a_mark() {
    let mut ed = with_set();
    let ids: Vec<i64> = {
        let sql = ed.model.sql();
        let mut st = sql.prepare("SELECT id FROM opening WHERE kind='door'").unwrap();
        let v = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        v
    };
    for id in &ids {
        ed.model.set_mark(ddc_model::TagHost::Opening(*id), "").unwrap();
    }
    ed.reload().unwrap();
    let all: Vec<i64> = ed.model.level_list().unwrap().iter().map(|l| l.0).collect();
    assert_eq!(ed.model.unmarked_openings(&all).unwrap(), ids.len());
    done(&mut ed, "annotate_plans", json!({"title": "Doors", "tags": ["door"], "dimensions": false, "number": true}));
    assert_eq!(ed.model.unmarked_openings(&all).unwrap(), 0, "every tag has a number to print");
}

#[test]
fn all_plans_take_a_scale_and_the_sheets_are_packed_again() {
    let mut ed = with_set();
    let n = plans(&ed).len();
    let r = refused(&mut ed, "edit_sheets", json!({"title": "Plans", "views": ["plans"], "scale": 5}));
    assert_eq!(r["code"], "invalid_args", "a scale no paper holds: {r}");
    assert!(r["error"].as_str().unwrap().contains("too large for sheet"), "{r}");
    edit(&mut ed, json!({"views": ["plans"], "scale": 50, "paper": "fit", "arrange": true}));
    let now = plans(&ed);
    assert_eq!(now.len(), n, "no plan is lost");
    assert!(now.iter().all(|v| v.scale == 50.0), "{now:?}");
    let again = refused(&mut ed, "edit_sheets", json!({"title": "Plans", "views": ["plans"], "scale": 50, "arrange": true}));
    assert_eq!(again["code"], "no_effect", "{again}");
}

#[test]
fn a_door_schedule_goes_on_a_new_sheet() {
    let mut ed = with_set();
    let r = edit(&mut ed, json!({"views": ["doors"], "sheet": "A-905", "name": "Doors"}));
    let id = sheet_of(&ed, "A-905");
    assert_eq!(ed.model.sheet(id).unwrap().name, "Doors");
    let on: Vec<String> = tables(&ed).into_iter().filter(|t| t.0 == id).map(|t| t.1).collect();
    assert!(on.iter().all(|k| k.starts_with("doors")) && !on.is_empty(), "{on:?} {r}");
}

#[test]
fn sheets_are_renumbered_from_a_number() {
    let mut ed = with_set();
    let n = numbers(&ed).len();
    edit(&mut ed, json!({"renumber_from": "B-200"}));
    let want: Vec<String> = (0..n).map(|k| format!("B-{}", 200 + k)).collect();
    assert_eq!(numbers(&ed), want);
}

#[test]
fn an_elevation_moves_to_the_sheet_of_the_sections() {
    let mut ed = with_set();
    let (el, sec) = (of_kind(&ed, ViewKind::Elevation)[0], of_kind(&ed, ViewKind::Section)[0]);
    let to = ed.model.placements(ViewRef::View(sec)).unwrap()[0].1;
    let was = ed.model.placements(ViewRef::View(el)).unwrap();
    assert_ne!(was[0].1, to);
    let number = ed.model.sheet(to).unwrap().number;
    edit(&mut ed, json!({"views": [format!("view:{el}")], "sheet": number, "paper": "fit"}));
    assert_eq!(ed.model.placements(ViewRef::View(el)).unwrap(), [(was[0].0, to)], "the same viewport on the other sheet");
}

#[test]
fn every_sheet_takes_a_paper_and_a_title_block_text() {
    let mut ed = with_set();
    let n = views(&ed).len();
    edit(&mut ed, json!({"paper": "A0", "standard": "iso", "fields": [{"name": "client", "value": "North Trust"}]}));
    for (_, s) in sheets(&ed) {
        assert_eq!((s.paper.as_str(), s.standard.as_str()), ("A0", "iso"), "{}", s.number);
        assert_eq!(s.fields.get("client").map(String::as_str), Some("North Trust"), "{}", s.number);
    }
    assert_eq!(views(&ed).len(), n);
    let r = refused(&mut ed, "edit_sheets", json!({"title": "x", "fields": [{"name": "weather", "value": "rain"}]}));
    assert!(r["error"].as_str().unwrap().contains("client"), "the fields there are: {r}");
}

#[test]
fn a_view_is_taken_off_its_sheet() {
    let mut ed = with_set();
    let el = of_kind(&ed, ViewKind::Elevation)[0];
    edit(&mut ed, json!({"views": [format!("view:{el}")], "remove": true}));
    assert!(ed.model.placements(ViewRef::View(el)).unwrap().is_empty());
    assert!(of_kind(&ed, ViewKind::Elevation).contains(&el), "the view itself stays");
}

#[test]
fn the_last_and_a_middle_sheet_are_deleted_and_the_others_stay_as_they_are() {
    let mut ed = with_set();
    for middle in [false, true] {
        let mut want = sheets(&ed);
        let (_, s) = want.remove(if middle { 1 } else { want.len() - 1 });
        edit(&mut ed, json!({"sheet": s.number, "remove": true}));
        assert_eq!(sheets(&ed), want, "only {} is gone", s.number);
    }
}

#[test]
fn a_delete_never_edits_the_sheet_after_it() {
    let mut ed = with_set();
    let before = sheets(&ed);
    let gone = before[1].1.number.clone();
    let fields = json!([{"name": "client", "value": "Wrong"}]);
    for more in [json!({"fields": fields}), json!({"name": "Wrong"}), json!({"paper": "A0"})] {
        let mut args = json!({"title": "Delete", "sheet": gone, "remove": true});
        args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let r = refused(&mut ed, "edit_sheets", args);
        assert!(r["code"] == "invalid_args" && r["error"].as_str().unwrap().contains("args.remove"), "{r}");
        assert_eq!(sheets(&ed), before);
    }
    // numbers close up after the sheet that went, from the first sheet on
    edit(&mut ed, json!({"sheet": gone, "remove": true, "renumber_from": "C-1"}));
    let want: Vec<(i64, String)> =
        before.iter().filter(|s| s.1.number != gone).enumerate().map(|(k, s)| (s.0, format!("C-{}", k + 1))).collect();
    assert_eq!(sheets(&ed).into_iter().map(|s| (s.0, s.1.number)).collect::<Vec<_>>(), want);
}

#[test]
fn a_note_is_written_on_a_plan() {
    let mut ed = with_set();
    let level = ed.model.level_list().unwrap()[0].0;
    let args = json!({"title": "Note", "kind": "text", "level": format!("level:{level}"), "at": [2.0, -1.5], "text": "All sizes to be checked on site"});
    let r = done(&mut ed, "add_annotation", args);
    let all = ed.model.annos(AnnoView::Plan(level)).unwrap();
    assert!(format!("{all:?}").contains("All sizes to be checked on site"), "{r}");
}

#[test]
fn a_room_is_enlarged_on_a_new_sheet() {
    let mut ed = with_set();
    let (room, level): (i64, i64) =
        ed.model.sql().query_row("SELECT id, level FROM room ORDER BY id", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    let n = plans(&ed).len();
    edit(&mut ed, json!({"crop": format!("room:{room}"), "scale": 20, "sheet": "A-910", "paper": "fit"}));
    let on = ed.model.viewports(sheet_of(&ed, "A-910")).unwrap();
    assert_eq!(on.len(), 1);
    let v = &on[0].1;
    assert!(matches!(v.view, ViewRef::Plan { level: l, .. } if l == level), "{v:?}");
    let c = v.crop.expect("cut to the room");
    assert!(c[2] - c[0] < 8.5 && c[3] - c[1] < 8.5, "a 6 x 6 m room and its margin: {c:?}");
    assert_eq!((v.scale, plans(&ed).len()), (20.0, n + 1), "the whole plan stays where it was");
}

#[test]
fn furniture_is_hidden_on_all_plans() {
    let mut ed = with_set();
    edit(&mut ed, json!({"views": ["plans"], "hide": ["furniture"]}));
    let placed = plans(&ed);
    assert!(!placed.is_empty());
    for v in placed {
        let ViewRef::Plan { level, .. } = v.view else { continue };
        let g = ed.model.view_gfx(ViewKey::Plan(level)).unwrap();
        assert!(!g.effective.categories["comp"].visible, "level {level}");
    }
    let r = refused(&mut ed, "edit_sheets", json!({"title": "x", "views": ["plans"], "hide": ["furniture"]}));
    assert_eq!(r["code"], "no_effect", "{r}");
}

#[test]
fn title_block_texts_go_to_one_sheet_when_it_is_named() {
    let mut ed = with_set();
    let first = numbers(&ed)[0].clone();
    edit(&mut ed, json!({"sheet": first, "fields": [{"name": "client", "value": "Tower Co"}]}));
    let with: Vec<String> =
        sheets(&ed).into_iter().filter(|s| s.1.fields.get("client").is_some_and(|c| c == "Tower Co")).map(|s| s.1.number).collect();
    assert_eq!(with, [first]);
}

#[test]
fn documents_are_written_from_the_model() {
    let mut ed = with_set();
    let (_s, p) = run(&mut ed, vec![tool("write_documents", json!({"title": "Read"}))]);
    let r = tool_results(&p);
    assert!(!r[0].1, "{}", r[0].0);
    let seen = parsed(&r[0].0);
    let gaps: Vec<&str> = seen["gaps"].as_array().unwrap().iter().filter_map(J::as_str).collect();
    assert!(gaps.contains(&"site.ground"), "{seen}");
    drop(_s);
    let typed = json!({"title": "Text", "texts": [{"section": "building", "text": "An office of 2 storeys."}]});
    let e = refused(&mut ed, "write_documents", typed);
    assert!(e["error"].as_str().unwrap().contains("typed figure"), "{e}");
    let args = json!({
        "title": "Text",
        "texts": [{"section": "building", "text": "An office with {building.storeys} storeys."}],
        "stated": [{"field": "site.ground", "value": "Dense sand"}]
    });
    let r = done(&mut ed, "write_documents", args);
    assert!(!r["gaps"].as_array().unwrap().contains(&json!("site.ground")), "{r}");
    edit(&mut ed, json!({"views": ["doc:description"], "sheet": "A-001", "name": "Description"}));
    assert!(tables(&ed).iter().any(|t| t.1.starts_with("doc:description")), "{:?}", tables(&ed));
    let pdf = ddc_app::doc_export::pdf(&ed, &io::DOCUMENTS).unwrap();
    assert!(pdf.starts_with(b"%PDF"), "a PDF of both documents");
}

#[test]
fn a_template_pack_gives_the_texts_and_the_register_and_the_call_overrides_it() {
    let mut ed = with_set();
    let e = refused(&mut ed, "write_documents", json!({"title": "Pack", "pack": "xx"}));
    assert!(e["error"].as_str().unwrap().contains("no template pack 'xx'"), "{e}");
    assert!(ed.model.doc_texts().unwrap().documents.is_empty(), "a refused pack writes nothing");
    let r = done(&mut ed, "write_documents", json!({"title": "Pack", "pack": "de"}));
    assert!(r["next"].is_string() || r["gaps"].is_array(), "{r}");
    let t = ed.model.doc_texts().unwrap();
    assert!(t.documents.contains_key("doc:register"), "the register comes with the pack: {:?}", t.documents.keys());
    assert!(t.texts.contains_key("summary") && t.texts.values().all(|v| !v.trim().is_empty()));
    let own = json!({"title": "Own", "pack": "de", "texts": [{"section": "site", "text": "Own text at {site.address}."}]});
    done(&mut ed, "write_documents", own);
    let t = ed.model.doc_texts().unwrap();
    assert_eq!(t.texts["site"], "Own text at {site.address}.", "what the call writes lies over the pack");
    assert!(t.texts.contains_key("summary"));
}

#[test]
fn the_assistant_makes_a_document_of_a_kind_nobody_foresaw() {
    let mut ed = with_set();
    let e = refused(&mut ed, "write_documents", json!({"title": "Read", "documents": [{"key": "doc:permit"}]}));
    assert!(e["error"].as_str().unwrap().contains("doc:rooms"), "the list of what there is: {e}");
    for key in ["", "  ", "doc:"] {
        let nameless = json!({"title": "X", "documents": [{"key": key, "title": "Permit", "chapters": ["building"]}]});
        let e = refused(&mut ed, "write_documents", nameless);
        assert!(e["error"].as_str().unwrap().contains("needs a key"), "{key:?}: {e}");
    }
    assert!(ed.model.doc_texts().unwrap().documents.is_empty(), "no document without a name");
    let args = json!({
        "title": "Permit",
        "documents": [{"key": "permit", "title": "Permit report", "chapters": ["building", "Fire safety", "rooms"]}],
        "texts": [{"section": "Fire safety", "text": "The building has {building.storeys} storeys."}]
    });
    let r = done(&mut ed, "write_documents", args);
    assert!(r["next"].as_str().unwrap().contains("doc:permit"), "{r}");
    let d = io::document(&ed.model, "doc:permit", ddc_io::sheets::LengthUnits::Metric, &|k| k.to_string()).unwrap();
    let ids: Vec<&str> = d.sections.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["building", "Fire safety", "rooms"]);
    assert!(d.unsourced.is_empty() && !d.sections[1].prose.contains('{'), "{}", d.sections[1].prose);
    assert!(!ed.model.doc_texts().unwrap().seen.is_empty(), "the tool notes what the text was written against");
    edit(&mut ed, json!({"views": ["doc:permit"], "sheet": "A-002", "name": "Permit"}));
    assert!(tables(&ed).iter().any(|t| t.1.starts_with("doc:permit")), "{:?}", tables(&ed));
}

#[test]
fn a_saved_3d_view_is_placed_on_a_sheet_by_its_name() {
    let mut ed = with_set();
    done(&mut ed, "save_view3d", json!({"title": "Save the axonometric", "name": "Axon NE", "target": [5.0, 5.0, 3.0], "yaw": 45.0, "pitch": 30.0, "distance": 40.0, "style": "hidden_line"}));
    let id = ed.model.view3ds().unwrap().into_iter().find(|v| v.1.name == "Axon NE").unwrap().0;
    edit(&mut ed, json!({"views": ["Axon NE"], "sheet": "A-7", "name": "Axonometric", "paper": "fit"}));
    let on = ed.model.placements(ViewRef::View3d(id)).unwrap();
    assert_eq!(on.len(), 1, "{on:?}");
    assert_eq!(ed.model.sheet(on[0].1).unwrap().number, "A-7");
    // an unknown name lists the saved 3D views by key
    let r = refused(&mut ed, "edit_sheets", json!({"title": "x", "views": ["Axon SW"]}));
    assert!(r.to_string().contains("view3d:"), "{r}");
}

#[test]
fn a_site_around_the_building_does_not_grow_a_new_view() {
    let mut ed = Editor::new_in_memory().unwrap();
    build_into(&mut ed.model, 2).unwrap();
    ed.reload().unwrap();
    let level = ed.model.level_list().unwrap()[0].0;
    let ring = [(-300.0, -300.0), (300.0, -300.0), (300.0, 300.0), (-300.0, 300.0)].map(|p| ddc_geom::v2(p.0, p.1));
    ed.model
        .add_solid(&ddc_model::SolidSpec {
            level,
            name: "site".into(),
            void: false,
            material: "Grass".into(),
            ifc: None,
            frame: ddc_model::SolidFrame::default(),
            form: ddc_model::SolidForm::Extrusion { profile: ddc_model::SolidSection::polygon(ring.to_vec()), start: -0.3, end: 0.0 },
        })
        .unwrap();
    ed.reload().unwrap();
    let r = edit(&mut ed, json!({"views": [format!("level:{level}")], "sheet": "A-950"}));
    let id = sheet_of(&ed, "A-950");
    let v = ed.model.viewports(id).unwrap().remove(0).1;
    assert!(v.scale <= 100.0, "1:{} {r}", v.scale);
    let c = v.crop.expect("cut to the building");
    assert!(c[2] - c[0] < 100.0 && c[3] - c[1] < 100.0, "{c:?}");
}
