// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `place_viewport` and `dimension_view` on an applied drawing set: a view moved, rescaled or
//! centred inside the sheet's drawing area, refused past the frame or over the title block with
//! the centres it may take; height and width chains of an elevation that print on its sheet.

use crate::e2e_ai_common;

use ddc_app::editor::Editor;
use ddc_app::sheet_view::schedule_table;
use ddc_io::sheets::dset_fixture::build_into;
use ddc_io::sheets::{self as io, Mark, PlacedKind, SheetArea};
use ddc_model::{AnnoShape, AnnoView, ViewRef};
use e2e_ai_common::*;
use serde_json::{json, Value as J};

struct Set {
    ed: Editor,
    sheet: i64,
    number: String,
    vp: i64,
    view: i64,
}

/// The fixture's drawing set, applied, and the first section or elevation placed on a sheet.
fn with_set() -> Set {
    let mut ed = Editor::new_in_memory().unwrap();
    build_into(&mut ed.model, 2).unwrap();
    ed.reload().unwrap();
    let (mut s, p) = run(&mut ed, vec![tool("create_drawing_set", json!({"title": "Drawings", "language": "en"}))]);
    let r = tool_results(&p);
    assert!(!r[0].1, "{r:?}");
    let next = parsed(&r[0].0)["next"].as_str().unwrap_or_default().to_string();
    for w in ["render_sheet", "place_viewport", "dimension_view"] {
        assert!(next.contains(w), "the set's answer names {w}: {next}");
    }
    apply_and_check(&mut s, &mut ed);
    drop(s);
    let (sheet, vp, view) = ed
        .model
        .drawing_set_sheets()
        .unwrap()
        .into_iter()
        .find_map(|(id, _)| {
            ed.model.viewports(id).unwrap().into_iter().find_map(|(vp, v)| match v.view {
                ViewRef::View(view) => Some((id, vp, view)),
                ViewRef::Plan { .. } | ViewRef::View3d(_) => None,
            })
        })
        .expect("a section or elevation on a sheet");
    let number = ed.model.sheet(sheet).unwrap().number;
    Set { ed, sheet, number, vp, view }
}

fn one(ed: &mut Editor, name: &str, args: J) -> (J, bool, ddc_app::ai::UiSession) {
    let (s, p) = run(ed, vec![tool(name, args)]);
    let r = tool_results(&p);
    (parsed(&r[0].0), r[0].1, s)
}

/// The sheet as it prints, its words left as keys.
fn composed(ed: &Editor, sheet: i64) -> io::Composed {
    let sched = |k: &str| schedule_table(ed, k);
    let text = |k: &str| k.to_string();
    let ctx = io::Ctx { units: io::LengthUnits::Metric, schedules: &sched, index: None, paper: None, text: &text, refs: None };
    io::compose_sheet(&ed.model, sheet, &ctx).unwrap()
}

/// The texts viewport `vp` draws on its sheet.
fn texts_of(ed: &Editor, sheet: i64, vp: i64) -> Vec<String> {
    let c = composed(ed, sheet);
    let k = c.placed.iter().position(|p| p.kind == PlacedKind::Viewport(vp)).expect("drawn");
    c.drawing
        .marks
        .iter()
        .filter(|(v, _)| *v == Some(k))
        .filter_map(|(_, m)| match m {
            Mark::Text { s, .. } => Some(s.clone()),
            _ => None,
        })
        .collect()
}

fn holds(a: &SheetArea, b: [f64; 4]) -> bool {
    let f = a.frame;
    let inside = b[0] >= f[0] - 1e-6 && b[1] >= f[1] - 1e-6 && b[2] <= f[2] + 1e-6 && b[3] <= f[3] + 1e-6;
    inside && !(b[2] > a.stamp[0] + 1e-6 && b[1] < a.stamp[3] - 1e-6)
}

#[test]
fn a_view_is_centred_and_rescaled_inside_the_drawing_area_on_apply() {
    let Set { mut ed, sheet, number, vp, view } = with_set();
    let old = ed.model.viewport(vp).unwrap();
    let scale = (old.scale * 2.0).round() as i64;
    let args = json!({"title": "Centre the elevation", "sheet": number, "view": format!("view:{view}"), "at": "center", "scale": scale});
    let (r, err, mut s) = one(&mut ed, "place_viewport", args);
    assert!(!err, "{r}");
    assert_eq!(ed.model.viewport(vp).unwrap(), old, "nothing before Apply");
    let area = SheetArea::of(&ed.model, sheet).unwrap();
    let bx: Vec<f64> = r["box"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
    assert!(holds(&area, [bx[0], bx[1], bx[2], bx[3]]), "{r} in {area:?}");
    assert!(r["next"].as_str().unwrap().contains("render_sheet"), "{r}");
    apply_and_check(&mut s, &mut ed);
    let now = ed.model.viewport(vp).unwrap();
    let c = (r["center"][0].as_f64().unwrap(), r["center"][1].as_f64().unwrap());
    assert!((now.center.0 - c.0).abs() < 0.06 && (now.center.1 - c.1).abs() < 0.06, "{now:?} vs {r}");
    assert_eq!(now.scale, scale as f64);
    // drawn where it was put: the sheet did not have to push it back into its area
    let placed = composed(&ed, sheet).placed.into_iter().find(|p| p.kind == PlacedKind::Viewport(vp)).unwrap();
    let mid = (placed.rect[0] + placed.rect[2] / 2.0, placed.rect[1] + placed.rect[3] / 2.0);
    assert!((mid.0 - now.center.0).abs() < 0.01 && (mid.1 - now.center.1).abs() < 0.01, "{mid:?} vs {now:?}");
    // the same place again changes nothing
    let again = json!({"title": "Again", "sheet": number, "view": format!("view:{view}"), "at": [now.center.0, now.center.1]});
    let (r, err, _) = one(&mut ed, "place_viewport", again);
    assert!(err && r["code"] == "no_effect", "{r}");
}

#[test]
fn a_place_past_the_frame_or_on_the_title_block_is_refused_with_the_centres_it_may_take() {
    let Set { mut ed, sheet, number, vp, view } = with_set();
    let old = ed.model.viewport(vp).unwrap();
    let area = SheetArea::of(&ed.model, sheet).unwrap();
    let stamp = ((area.stamp[0] + area.stamp[2]) / 2.0, (area.stamp[1] + area.stamp[3]) / 2.0);
    let at = |p: (f64, f64)| json!({"title": "Move", "sheet": number, "view": format!("view:{view}"), "at": [p.0, p.1]});
    for (what, args) in [("the corner", at((2.0, 2.0))), ("the title block", at(stamp))] {
        let (r, err, s) = one(&mut ed, "place_viewport", args);
        assert!(err && r["code"] == "invalid_args", "{what}: {r}");
        let e = r["error"].as_str().unwrap();
        for part in ["args.at:", "its centre may stand at x ", " and y ", "to keep off the title block"] {
            assert!(e.contains(part), "{what}: {part} in {e}");
        }
        assert!(s.plan().is_none_or(|p| p.items.is_empty()), "{what}: no card");
    }
    let (r, err, _) = one(&mut ed, "place_viewport", json!({"title": "Huge", "sheet": number, "view": format!("view:{view}"), "scale": 1}));
    assert!(err && r["code"] == "invalid_args", "{r}");
    let e = r["error"].as_str().unwrap();
    assert!(e.contains("args.scale:") && e.contains("too large") && e.contains("fits"), "{e}");
    let (r, err, _) = one(&mut ed, "place_viewport", json!({"title": "Lost", "sheet": number, "view": "view:999999", "at": "center"}));
    assert!(err && r["code"] == "not_found" && r["error"].as_str().unwrap().contains("its views: "), "{r}");
    let (r, err, _) = one(&mut ed, "place_viewport", json!({"title": "Nowhere", "sheet": "Z-999", "view": "view:1", "at": "center"}));
    assert!(err && r["code"] == "not_found", "{r}");
    assert_eq!(ed.model.viewport(vp).unwrap(), old, "the viewport stays");
}

#[test]
fn height_and_width_chains_of_an_elevation_print_on_its_sheet() {
    let Set { mut ed, sheet, vp, view, .. } = with_set();
    let count = |ed: &Editor, s: &str| texts_of(ed, sheet, vp).iter().filter(|t| t.as_str() == s).count();
    // the grids stand 6 m apart (two or three spans across), the storeys 3.3 m
    let grids_before = count(&ed, "6000");
    let (r, err, mut s) = one(&mut ed, "dimension_view", json!({"title": "Heights and widths", "view": format!("view:{view}")}));
    assert!(!err, "{r}");
    assert!(ed.model.annos(AnnoView::Section(view)).unwrap().is_empty(), "nothing before Apply");
    let chains = r["chains"].as_array().unwrap();
    assert_eq!(chains.len(), 2, "{r}");
    assert!(r["next"].as_str().unwrap().contains("render_sheet"), "{r}");
    apply_and_check(&mut s, &mut ed);
    drop(s);
    let shapes: Vec<AnnoShape> = ed.model.annos(AnnoView::Section(view)).unwrap().into_iter().map(|a| a.shape).collect();
    let up = shapes.iter().filter(|x| x.dims_vertical() == Some(true)).count();
    let across = shapes.iter().filter(|x| x.dims_vertical() == Some(false)).count();
    assert!(up >= 1 && across >= 1, "{shapes:?}");
    assert!(count(&ed, "6000") >= grids_before + 2, "grid spans printed: {:?}", texts_of(&ed, sheet, vp));
    assert!(count(&ed, "3300") >= 1, "storey heights printed: {:?}", texts_of(&ed, sheet, vp));
    // a rerun changes nothing; a plan is not a section
    let (r, err, _) = one(&mut ed, "dimension_view", json!({"title": "Again", "view": format!("view:{view}")}));
    assert!(err && r["code"] == "no_effect", "{r}");
    let level = ed.model.level_list().unwrap()[0].0;
    let (r, err, _) = one(&mut ed, "dimension_view", json!({"title": "Plan", "view": format!("level:{level}")}));
    assert!(err && r["code"] == "invalid_args" && r["error"].as_str().unwrap().contains("section or elevation"), "{r}");
}

/// The self-check names what is wrong on the sheets and the tool that repairs it; the repair it
/// names empties the finding.
#[test]
fn check_drawings_finds_a_lost_tag_and_names_the_tool_that_puts_it_back() {
    let Set { mut ed, number, .. } = with_set();
    let (clean, err, _) = one(&mut ed, "check_drawings", json!({}));
    assert!(!err, "{clean}");
    assert!(clean["rooms_checked"].as_u64().unwrap() > 0 && clean["openings_checked"].as_u64().unwrap() > 0, "{clean}");
    let has = |r: &J, code: &str| r["list"].as_array().unwrap().iter().any(|f| f["code"] == code);
    assert!(!has(&clean, "opening_tag"), "{clean}");
    let level = ed.model.level_list().unwrap()[0].0;
    let tag = ed.model.tags(level).unwrap().into_iter().find(|t| t.cat == ddc_model::TagCat::Door).expect("a door tag").id;
    ed.model.delete_tag(tag).unwrap();
    ed.reload().unwrap();
    let (r, err, _) = one(&mut ed, "check_drawings", json!({}));
    assert!(!err, "{r}");
    let f = r["list"].as_array().unwrap().iter().find(|f| f["code"] == "opening_tag").unwrap_or_else(|| panic!("{r}")).clone();
    assert_eq!(f["fix"], "annotate_plans", "{f}");
    let (_, err, mut s) = one(&mut ed, "annotate_plans", json!({"title": "Tags"}));
    assert!(!err);
    apply_and_check(&mut s, &mut ed);
    drop(s);
    let (r, _, _) = one(&mut ed, "check_drawings", json!({}));
    assert!(!has(&r, "opening_tag"), "{r}");
    // one sheet by its number; an unknown one is refused
    let (r, err, _) = one(&mut ed, "check_drawings", json!({"sheet": number}));
    assert!(!err && r["sheets"] == 1, "{r}");
    let (_, err, _) = one(&mut ed, "check_drawings", json!({"sheet": "Z-999"}));
    assert!(err);
}

/// Every fix a finding names is a tool the assistant has.
#[test]
fn the_fixes_of_the_findings_are_tools() {
    for (code, fix) in io::FINDINGS {
        assert!(ddc_ai::catalog::find(fix).is_some(), "{code}: {fix}");
    }
}
