// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The roof editor: form, openings for stair exits and walls up to the roof are one element API
//! list (`form`, `openings`, `walls`), so the bar, the roof commands and the assistant write the
//! same steps and land on the same roof; each change is one undo step.

use crate::e2e_ai_common::*;
use ddc_app::click_edit as ce;
use ddc_app::editor::structx::ROOF_CODE;
use ddc_app::editor::{Editor, Sel};
use ddc_app::elem::api;
use ddc_app::shell::EditorApp;
use ddc_model::{LayerSpec, OpeningHost, RoofKind, RoofSpec};
use serde_json::json;

const EXIT: &str = "[[[6,1.5],[8,1.5],[8,2.5],[6,2.5]]]";

/// `walls()` closed to a 10 x 6 m ring, under a 35 degree hip roof at 3 m; the roof id. Walls
/// the roof took by its rule are let go, so the edits below start from free tops.
fn house() -> (Editor, i64) {
    let mut ed = walls();
    let level = ed.level;
    add_wall(&mut ed, level, (10.0, 6.0), (0.0, 6.0));
    add_wall(&mut ed, level, (0.0, 6.0), (0.0, 0.0));
    let m = &mut ed.model;
    let st = m.add_slab_type("Roof 200", &[LayerSpec { material: "Wood".into(), thickness: 0.2 }]).unwrap();
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![Some(35.0); 4], mansard: None };
    let id = m.add_roof(&RoofSpec { level, slab_type: st, offset: 3.0, overhang: 0.5, fascia: 0.0, kind }).unwrap();
    let walls: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
    for w in walls {
        if ed.model.wall_top_roof(w).unwrap().is_some() {
            ed.model.detach_wall_top(w).unwrap();
        }
    }
    ed.reload().unwrap();
    (ed, id)
}

fn form(ed: &Editor, id: i64) -> String {
    api::own_value(&ed.model, "roof", id, "form").and_then(|r| r.value).unwrap_or_default()
}

/// What the edits decide: edge slopes, opening outlines (as the API reads them) and the walls.
fn state(ed: &Editor, id: i64) -> (Vec<Option<f64>>, String, String) {
    let slopes = match ed.model.roof(id).unwrap().kind {
        RoofKind::Footprint { slopes, .. } => slopes,
        k => panic!("outline roof, not {k:?}"),
    };
    let read = |n: &str| api::own_value(&ed.model, "roof", id, n).and_then(|r| r.value).unwrap();
    (slopes, read("openings"), read("walls"))
}

#[test]
fn the_bar_and_the_assistant_edit_a_roof_the_same_way_in_one_step() {
    let (mut ed, id) = house();
    let start = state(&ed, id);
    assert_eq!(start.1, "[]");
    assert_eq!(start.2, "[]");
    let base = ed.undo_len();

    // by hand: the form pick, an opening for the stair exit and the walls up to it, one step
    ed.selection = vec![Sel::Ext(ROOF_CODE, id)];
    let items = ce::items(&ed.selection);
    assert_eq!(form(&ed, id), "hip");
    let mut steps = ce::set_steps(&ed.model, &items, "form", "gable");
    steps.extend(ce::set_steps(&ed.model, &items, "openings", EXIT));
    steps.extend(ce::set_steps(&ed.model, &items, "walls", "under"));
    assert_eq!(steps.len(), 3);
    ce::run(&mut ed, steps).unwrap();
    assert_eq!(ed.undo_len(), base + 1, "one undo step");
    let by_hand = state(&ed, id);
    assert_eq!(by_hand.0, [Some(35.0), None, Some(35.0), None], "gable at the roof's own slope");
    assert_eq!(ed.model.host_openings(OpeningHost::Roof(id)).unwrap().len(), 1);
    let walls: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
    assert_eq!(walls.len(), 4);
    assert!(walls.iter().all(|&w| ed.model.wall_top_roof(w).unwrap() == Some(id)));
    assert_eq!(form(&ed, id), "gable");
    ed.undo();
    assert_eq!(state(&ed, id), start, "one undo gives the roof back");

    // the assistant: the same three values through elem_set, applied as one step
    let set = |name: &str, value: &str| {
        tool("elem_set", json!({"title": "Roof", "ref": format!("roof:{id}"), "name": name, "value": value}))
    };
    let (mut s, provider) = run(&mut ed, vec![set("form", "gable"), set("openings", EXIT), set("walls", "under")]);
    for (text, err) in tool_results(&provider) {
        assert!(!err, "elem_set: {text}");
    }
    apply_and_check(&mut s, &mut ed);
    assert_eq!(state(&ed, id), by_hand, "the assistant lands on the roof the bar made");
}

#[test]
fn the_roof_commands_write_through_the_same_list_and_undo_in_one_step() {
    let (ed, id) = house();
    let mut app = EditorApp::new(ed, None, "test".into());
    // nothing selected: refused in words, nothing written
    let n = app.ed.undo_len();
    app.run("ctx.roof.attach_walls");
    assert_eq!(app.ed.undo_len(), n);
    assert!(app.ed.status.is_some(), "a refusal says what to do");

    app.ed.selection = vec![Sel::Ext(ROOF_CODE, id)];
    for c in ["ctx.roof.sketch", "ctx.roof.attach_walls"] {
        assert!(app.sh.reg.get(c).is_some_and(|x| x.context.iter().any(|k| k == "roof")), "{c}");
    }
    assert!(app.run("ctx.roof.attach_walls"));
    assert_eq!(app.ed.undo_len(), n + 1);
    let walls: Vec<i64> = app.ed.walls.iter().map(|w| w.id).collect();
    assert!(walls.iter().all(|&w| app.ed.model.wall_top_roof(w).unwrap() == Some(id)));

    // a preset keeps the roof's own 35 degrees, and a second press changes nothing
    assert!(app.run("arch.roof_gable"));
    assert_eq!(app.ed.undo_len(), n + 2);
    assert_eq!(state(&app.ed, id).0, [Some(35.0), None, Some(35.0), None]);
    app.run("arch.roof_gable");
    assert_eq!(app.ed.undo_len(), n + 2);

    // the footprint opens on the roof as it is now, each edge with its slope
    assert!(app.run("ctx.roof.sketch"));
    let sk = app.ed.sketch.as_ref().expect("footprint sketch");
    assert_eq!(sk.sketch.curves.len(), 4);
    assert_eq!(sk.defines, [true, false, true, false]);

    app.ed.sketch = None;
    app.ed.undo();
    app.ed.undo();
    assert_eq!(state(&app.ed, id).0, [Some(35.0); 4]);
    assert!(walls.iter().all(|&w| app.ed.model.wall_top_roof(w).unwrap().is_none()));
}
