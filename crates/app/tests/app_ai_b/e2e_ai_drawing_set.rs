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
    drop(s);
    // files asked of a set already up to date: no card, the person is asked for them
    let mut with_files = call();
    if let ddc_ai::fake::Script::Tool { args, .. } = &mut with_files {
        args["outputs"] = json!(["pdf", "ifc"]);
        args["ifc_schema"] = json!("IFC2X3");
    }
    let (mut s, p) = run(&mut ed, vec![with_files]);
    let results = tool_results(&p);
    assert!(results.iter().all(|r| !r.1), "{results:?}");
    let asked = s.drain_events().into_iter().find_map(|e| match e {
        ddc_app::ai::UiEvent::FilesAsked(o) => Some(o),
        _ => None,
    });
    let asked = asked.expect("the person is asked for the files");
    assert!(asked.pdf && asked.ifc && asked.schema_name() == "IFC2X3", "{asked:?}");
    assert!(s.plan().is_none_or(|p| p.items.is_empty()), "no card");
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
