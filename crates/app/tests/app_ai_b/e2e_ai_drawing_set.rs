// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_drawing_set`: the set is planned on the scratch copy, reaches the live model only on
//! Apply, counts every element in its schedules, and a second run updates the same sheets.

use crate::e2e_ai_common;

use ddc_app::editor::Editor;
use ddc_app::sheet_view::schedule_table;
use ddc_io::sheets::dset_fixture::build_into;
use ddc_model::ViewRef;
use e2e_ai_common::*;
use serde_json::json;

fn set_ids(ed: &Editor) -> Vec<i64> {
    let mut v: Vec<i64> = ed
        .model
        .drawing_set_sheets()
        .unwrap()
        .into_iter()
        .map(|s| s.0)
        .collect();
    v.sort_unstable();
    v
}

#[test]
fn drawing_set_is_previewed_applied_and_regenerated_in_place() {
    let mut ed = Editor::new_in_memory().unwrap();
    let made = build_into(&mut ed.model, 2).unwrap();
    ed.reload().unwrap();
    let call = || {
        tool(
            "create_drawing_set",
            json!({"title": "Drawings", "language": "en"}),
        )
    };
    let (mut s, p) = run(&mut ed, vec![call()]);
    let results = tool_results(&p);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    assert!(
        ed.model.sheets().unwrap().is_empty(),
        "nothing before Apply"
    );
    apply_and_check(&mut s, &mut ed);
    let first = set_ids(&ed);
    // cover, two plans, sections, elevations
    assert!(first.len() >= 5, "{} sheets", first.len());
    let tags = ed.model.tags(made.levels[0]).unwrap().len();
    assert!(tags >= 6 + 7 + 10, "{tags} tags");
    for (k, n) in [
        ("rooms", made.rooms),
        ("doors", made.doors),
        ("windows", made.windows),
    ] {
        assert_eq!(schedule_table(&ed, k).unwrap().rows.len(), n, "{k}");
    }
    let live = live_hash(&ed.model);
    let (s, p) = run(&mut ed, vec![call()]);
    let results = tool_results(&p);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    let again: serde_json::Value = serde_json::from_str(&results[0].0).unwrap();
    assert_eq!(again["unchanged"], true, "{again}");
    assert_eq!(again["changes"], json!({"created": 0, "changed": 0, "deleted": 0}), "{again}");
    assert!(again["item"].is_null(), "{again}");
    assert!(s.plan().is_none_or(|p| p.items.is_empty()), "no card");
    assert_eq!(live_hash(&ed.model), live, "nothing written");
    assert_eq!(set_ids(&ed), first, "the same sheets, updated");
    assert_eq!(
        ed.model.tags(made.levels[0]).unwrap().len(),
        tags,
        "no second tags"
    );
}

/// A person's edit of a sheet, a viewport or a view of the set makes the same call a real change.
#[test]
fn a_set_edited_by_hand_is_not_unchanged() {
    type Edit = fn(&mut Editor, i64);
    let edits: [(&str, Edit); 3] = [
        ("sheet", |ed, sheet| {
            let mut d = ed.model.sheet(sheet).unwrap();
            d.name.push_str(" by hand");
            ed.model.update_sheet(sheet, &d).unwrap();
        }),
        ("viewport", |ed, _| {
            let (id, mut d) = ed
                .model
                .drawing_set_sheets()
                .unwrap()
                .into_iter()
                .find_map(|s| ed.model.viewports(s.0).unwrap().into_iter().next())
                .expect("a viewport");
            d.center.0 += 5.0;
            ed.model.update_viewport(id, &d).unwrap();
        }),
        ("view", |ed, _| {
            // a view the set itself placed, not one the project came with
            let id = ed
                .model
                .drawing_set_sheets()
                .unwrap()
                .into_iter()
                .flat_map(|s| ed.model.viewports(s.0).unwrap())
                .find_map(|(_, v)| match v.view {
                    ViewRef::View(id) => Some(id),
                    _ => None,
                })
                .expect("a placed view");
            let mut d = ed.model.view_defs().unwrap().into_iter().find(|v| v.0 == id).unwrap().1;
            d.name.push_str(" by hand");
            ed.model.update_view_def(id, &d).unwrap();
        }),
    ];
    for (what, edit) in edits {
        let mut ed = Editor::new_in_memory().unwrap();
        build_into(&mut ed.model, 2).unwrap();
        ed.reload().unwrap();
        let call = || {
            tool(
                "create_drawing_set",
                json!({"title": "Drawings", "language": "en"}),
            )
        };
        let (mut s, _) = run(&mut ed, vec![call()]);
        apply_and_check(&mut s, &mut ed);
        drop(s);
        let sheet = set_ids(&ed)[0];
        edit(&mut ed, sheet);
        ed.reload().unwrap();
        let (mut s, p) = run(&mut ed, vec![call()]);
        let results = tool_results(&p);
        assert!(results.iter().all(|r| !r.1), "{what}: {results:?}");
        let again: serde_json::Value = serde_json::from_str(&results[0].0).unwrap();
        assert!(again["unchanged"].is_null(), "{what}: {again}");
        assert_eq!(plan_of(&s).items.len(), 1, "{what}: a card");
        apply_and_check(&mut s, &mut ed);
    }
}

/// An own pen set made by the assistant and one saved in the pen set window, then picked in the
/// drawing set window, end the same: the same stored set and the same sheets drawing with it.
#[test]
fn a_pen_set_by_the_assistant_equals_the_one_made_in_the_window() {
    use ddc_app::sheet_view::{build_drawing_set, save_pen_set, DsetDialog, PenEditor};
    use ddc_io::sheets::{pen_set_from_json, pen_sets};
    use ddc_model::PENS_FIELD;
    let row = |max: Option<f64>, cut: f64| {
        let mut r = json!({"cut": cut, "outline": 0.5, "thin": 0.18, "hatch": 0.13, "dim": 0.18,
            "tag": 3.5, "dim_text": 2.5, "grid_text": 3.5});
        if let Some(m) = max {
            r["max"] = json!(m);
        }
        r
    };
    let rows = json!([row(Some(100.0), 1.4), row(None, 1.0)]);
    let fresh = || {
        let mut ed = Editor::new_in_memory().unwrap();
        build_into(&mut ed.model, 2).unwrap();
        ed.reload().unwrap();
        ed
    };
    let mut ai = fresh();
    let set = json!({"name": "Heavy", "base": "iso", "rows": rows});
    let call = tool("create_drawing_set", json!({"title": "Drawings", "language": "en", "pen_set": set}));
    let (mut s, p) = run(&mut ai, vec![call]);
    let results = tool_results(&p);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    let reply: serde_json::Value = serde_json::from_str(&results[0].0).unwrap();
    assert_eq!(reply["pens"], "Heavy", "{reply}");
    assert!(pen_sets(&ai.model).unwrap().is_empty(), "nothing before Apply");
    apply_and_check(&mut s, &mut ai);

    let mut ui = fresh();
    let mut e = PenEditor::fresh(&ui.model, "iso", false);
    e.set = pen_set_from_json(&json!({"format": "ocd.pen_set", "version": 1, "name": "Heavy", "base": "iso", "rows": rows}))
        .unwrap();
    assert!(e.issues(&ui.model).is_empty());
    assert_eq!(save_pen_set(&mut ui, &e, false).unwrap(), "Heavy");
    let mut d = DsetDialog::for_project(&ui.model);
    d.set_pens("Heavy");
    build_drawing_set(&mut ui, d.options(), false).unwrap();

    assert_eq!(pen_sets(&ai.model).unwrap(), pen_sets(&ui.model).unwrap());
    let pens = |ed: &Editor| -> Vec<(String, String)> {
        let mut v: Vec<_> = ed
            .model
            .drawing_set_sheets()
            .unwrap()
            .into_iter()
            .map(|(id, _)| {
                let s = ed.model.sheet(id).unwrap();
                (s.number, s.fields.get(PENS_FIELD).cloned().unwrap_or_default())
            })
            .collect();
        v.sort();
        v
    };
    let (a, u) = (pens(&ai), pens(&ui));
    assert!(!a.is_empty() && a.iter().all(|(_, n)| n == "Heavy"), "{a:?}");
    assert_eq!(a, u);
    // the window opens on the set the sheets draw with
    assert_eq!(DsetDialog::for_project(&ai.model).options().pens, "Heavy");
}

/// A bad table from the assistant is refused in words before anything is planned.
#[test]
fn a_bad_pen_set_from_the_assistant_is_refused_in_words() {
    let mut ed = Editor::new_in_memory().unwrap();
    build_into(&mut ed.model, 1).unwrap();
    ed.reload().unwrap();
    let bad = json!({"name": "iso", "base": "iso", "rows": [{"max": 100, "cut": 9, "outline": 0.5, "thin": 0.18,
        "hatch": 0.13, "dim": 0.18, "tag": 3.5, "dim_text": 2.5, "grid_text": 3.5}]});
    let call = tool("create_drawing_set", json!({"title": "Drawings", "language": "en", "pen_set": bad}));
    let (s, p) = run(&mut ed, vec![call]);
    let results = tool_results(&p);
    assert!(results[0].1, "refused: {results:?}");
    let e = &results[0].0;
    for part in ["pen_set:", "'iso' is a built-in profile", "row 1, cut: 9 mm; allowed 0.05..5 mm", "last row, max: 1:100"] {
        assert!(e.contains(part), "{part} in {e}");
    }
    assert!(s.plan().is_none_or(|p| p.items.is_empty()), "no card");
    let nope = tool("create_drawing_set", json!({"title": "Drawings", "language": "en", "pens": "Nope"}));
    let (_, p) = run(&mut ed, vec![nope]);
    let r = tool_results(&p);
    assert!(r[0].1 && r[0].0.contains("pens: 'Nope' is not a pen set of this project"), "{r:?}");
}

/// "A drawing set for a permit" on a model drawn without axes, marks of doors and windows: one
/// call numbers and tags them, adds the axes, and after Apply every plan carries them.
#[test]
fn a_model_without_axes_gets_them_with_the_permit_set_in_one_call() {
    let mut ed = Editor::new_in_memory().unwrap();
    let made = ddc_io::sheets::dset_fixture::build_unmarked_into(&mut ed.model, 2).unwrap();
    for g in ed.model.grids().unwrap() {
        ed.model.delete_grid(g.id).unwrap();
    }
    ed.reload().unwrap();
    assert!(ed.model.grids().unwrap().is_empty());
    let (mut s, p) = run(&mut ed, vec![tool("create_drawing_set", json!({"title": "Permit set", "language": "en"}))]);
    let results = tool_results(&p);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    let reply: serde_json::Value = serde_json::from_str(&results[0].0).unwrap();
    assert_eq!(reply["axes_added"], 7, "{reply}");
    assert!(ed.model.grids().unwrap().is_empty(), "nothing before Apply");
    apply_and_check(&mut s, &mut ed);
    let names: Vec<String> = ed.model.grids().unwrap().into_iter().map(|g| g.name).collect();
    assert_eq!(names.len(), 7, "{names:?}");
    for &lv in &made.levels[..2] {
        let tags = ed.model.tags(lv).unwrap();
        let n = |c: ddc_model::TagCat| tags.iter().filter(|t| t.cat == c).count();
        assert_eq!(n(ddc_model::TagCat::Room), made.rooms / 2);
        assert_eq!(n(ddc_model::TagCat::Door), made.doors / 2);
        assert_eq!(n(ddc_model::TagCat::Window), made.windows / 2);
        assert!(tags.iter().all(|t| !t.text.mark.trim().is_empty()), "a tag without a mark");
    }
    // a second call changes nothing: the axes are there
    let (_s, p) = run(&mut ed, vec![tool("create_drawing_set", json!({"title": "Permit set", "language": "en"}))]);
    let again: serde_json::Value = serde_json::from_str(&tool_results(&p)[0].0).unwrap();
    assert_eq!(again["unchanged"], true, "{again}");
    assert!(again["axes_added"].is_null(), "{again}");
}

/// The stage and the disciplines choose the sheets; the answer says what the set added to the
/// model itself and what the model has nothing for, and a later call without a stage keeps it.
#[test]
fn a_construction_set_tells_what_it_added_and_what_it_could_not_make() {
    use ddc_io::sheets::{dset_samples::{sample_into, Sample}, scope_of, Stage};
    let mut ed = Editor::new_in_memory().unwrap();
    sample_into(&mut ed.model, Sample::House).unwrap();
    ed.reload().unwrap();
    let args = json!({"title": "Drawings", "language": "en", "stage": "construction", "issue": {"mark": "A", "description": "First issue"}});
    let (mut s, p) = run(&mut ed, vec![tool("create_drawing_set", args)]);
    let r = tool_results(&p);
    assert!(!r[0].1, "{r:?}");
    let v: serde_json::Value = serde_json::from_str(&r[0].0).unwrap();
    assert_eq!(v["rooms_numbered"], 8, "{v}");
    assert!(v["axes_added"].as_u64().unwrap_or(0) >= 4, "{v}");
    let left = v["not_made"].as_array().unwrap_or_else(|| panic!("{v}"));
    assert!(left.iter().any(|x| x.as_str().unwrap().contains("ceiling")), "{v}");
    apply_and_check(&mut s, &mut ed);
    drop(s);
    let sheet = set_ids(&ed)[0];
    assert_eq!(ed.model.sheet_revision_rows(sheet).unwrap().last().map(|r| r.mark.clone()), Some("A".into()));
    let n = set_ids(&ed).len();
    let (_, p) = run(&mut ed, vec![tool("create_drawing_set", json!({"title": "Drawings", "language": "en"}))]);
    let r = tool_results(&p);
    let v: serde_json::Value = serde_json::from_str(&r[0].0).unwrap();
    assert_eq!(v["unchanged"], true, "the stage of the project is kept: {v}");
    assert_eq!(set_ids(&ed).len(), n);
    assert_eq!(scope_of(&ed.model).unwrap().expect("a scope").0, Stage::Construction);
}
