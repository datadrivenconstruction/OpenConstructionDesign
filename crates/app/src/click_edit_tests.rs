// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Click and change: one element and a group of every kind, mixed values, types, a roof's edges,
//! previews, one undo step per change, a thousand walls in one step, and the bar by keyboard.

use super::*;
use crate::geom_props::tests::fixture;
use ddc_model::{RoofKind, WallSpec};

fn num(v: &str) -> f64 {
    ddc_model::num_text::parse_stored(v).unwrap_or_else(|| panic!("not a number: {v}"))
}

fn value(m: &Model, t: &str, id: i64, name: &str) -> String {
    api::own_value(m, t, id, name).and_then(|r| r.value).unwrap_or_else(|| panic!("{t}:{id} has no {name}"))
}

fn same(a: &str, b: &str) -> bool {
    match (ddc_model::num_text::parse_stored(a), ddc_model::num_text::parse_stored(b)) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-6,
        _ => a == b,
    }
}

/// (kind, value name, new value as the bar writes it): one per kind the bar edits.
const CASES: &[(&str, &str, &str)] = &[
    ("roof", "slope", "35"),
    ("roof", "overhang", "0.5"),
    ("roof", "offset", "0.2"),
    ("wall", "height", "3.5"),
    ("wall", "base_offset", "0.1"),
    ("opening", "width", "1.2"),
    ("opening", "sill", "0.9"),
    ("slab", "offset", "0.1"),
    ("stair", "width", "1.3"),
    ("mep_run", "insulation", "0.05"),
    ("room", "height", "3"),
    ("room", "name", "Kitchen"),
    ("col", "rotation", "15"),
    ("beam", "z_start", "3"),
    ("ceiling", "height", "2.6"),
    ("curtain_wall", "height", "3.5"),
    ("railing", "height", "1.1"),
];

#[test]
fn every_kind_shows_its_key_values_and_one_change_is_one_undo_step() {
    let mut fx = fixture();
    for &(t, name, v) in CASES {
        let id = fx.ids[t];
        let items = vec![(by_table(t).unwrap().table, id)];
        let fs = fields(&fx.ed.model, &items);
        let f = fs.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("{t}: no field {name} in {fs:?}"));
        let before = f.value.clone().unwrap_or_else(|| panic!("{t}.{name}: one element shows one value"));
        assert!(!same(&before, v), "{t}.{name}: the case must change the value");
        let steps = set_steps(&fx.ed.model, &items, name, v);
        assert_eq!(steps.len(), 1, "{t}.{name}");
        assert!(matches!(steps[0], ToolStep::ElemSet { .. }), "the assistant's own step");
        let undo = fx.ed.undo_len();
        assert_eq!(run(&mut fx.ed, steps).unwrap_or_else(|e| panic!("{t}.{name}={v}: {e}")), 1);
        assert_eq!(fx.ed.undo_len(), undo + 1, "{t}.{name}: one undo step");
        assert!(same(&value(&fx.ed.model, t, id, name), v), "{t}.{name} not written");
        fx.ed.undo();
        assert!(same(&value(&fx.ed.model, t, id, name), &before), "{t}.{name}: undo restores it");
    }
}

fn walls(ed: &Editor) -> Vec<i64> {
    let mut st = ed.model.sql().prepare("SELECT id FROM wall ORDER BY id").unwrap();
    st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
}

#[test]
fn a_group_shows_a_dash_for_mixed_values_and_one_value_writes_all_in_one_step() {
    let mut fx = fixture();
    let w = walls(&fx.ed);
    api::set(&mut fx.ed.model, "wall", w[1], "height", "4", &TypeScope::Auto).unwrap();
    fx.ed.reload().unwrap();
    let items: Vec<(&'static str, i64)> = w.iter().map(|&id| ("wall", id)).collect();
    let fs = fields(&fx.ed.model, &items);
    let h = fs.iter().find(|f| f.name == "height").unwrap();
    assert_eq!(h.value, None, "different heights read as mixed");
    let undo = fx.ed.undo_len();
    let steps = set_steps(&fx.ed.model, &items, "height", "3.25");
    assert_eq!(steps.len(), w.len());
    run(&mut fx.ed, steps).unwrap();
    assert_eq!(fx.ed.undo_len(), undo + 1);
    for &id in &w {
        assert!(same(&value(&fx.ed.model, "wall", id, "height"), "3.25"));
    }
    assert_eq!(fields(&fx.ed.model, &items).iter().find(|f| f.name == "height").unwrap().value.as_deref().map(num), Some(3.25));
    fx.ed.undo();
    assert!(same(&value(&fx.ed.model, "wall", w[1], "height"), "4"));
    assert!(same(&value(&fx.ed.model, "wall", w[0], "height"), "3"));
}

#[test]
fn only_elements_holding_another_value_get_a_step() {
    let mut fx = fixture();
    let w = walls(&fx.ed);
    api::set(&mut fx.ed.model, "wall", w[0], "height", "4", &TypeScope::Auto).unwrap();
    let items: Vec<(&'static str, i64)> = w.iter().map(|&id| ("wall", id)).collect();
    assert_eq!(set_steps(&fx.ed.model, &items, "height", "4").len(), w.len() - 1);
}

#[test]
fn a_selection_of_several_kinds_shows_what_they_share_and_narrows_by_kind() {
    let mut fx = fixture();
    let (wall, room, roof) = (fx.ids["wall"], fx.ids["room"], fx.ids["roof"]);
    let w1 = walls(&fx.ed)[1];
    let items = vec![("wall", wall), ("room", room), ("wall", w1)];
    assert_eq!(kinds(&items), vec![("wall", 2), ("room", 1)]);
    let fs = fields(&fx.ed.model, &items);
    let names: Vec<&str> = fs.iter().map(|f| f.name).collect();
    assert_eq!(names, ["height", "level"], "what walls and a room share, the level picker last");
    assert_eq!(fs[0].value, None, "3 m walls and a 2.75 m room");
    assert!(fs[1].value.is_some(), "all on one level");
    assert!(types(&fx.ed.model, &items).is_none(), "no one type pick over two kinds");
    let steps = set_steps(&fx.ed.model, &items, "height", "3.2");
    run(&mut fx.ed, steps).unwrap();
    assert!(same(&value(&fx.ed.model, "room", room, "height"), "3.2"));
    assert!(same(&value(&fx.ed.model, "wall", w1, "height"), "3.2"));
    fx.ed.selection = vec![Sel::Wall(wall), Sel::Ext(crate::editor::structx::ROOF_CODE, roof)];
    assert_eq!(items_of(&fx.ed), vec![("wall", wall), ("roof", roof)], "a roof reads as a roof");
    keep_kind(&mut fx.ed, "roof");
    assert_eq!(items_of(&fx.ed), vec![("roof", roof)]);
}

fn items_of(ed: &Editor) -> Vec<(&'static str, i64)> {
    items(&ed.selection)
}

#[test]
fn a_type_swap_of_a_group_is_one_step_and_a_dash_while_types_differ() {
    let mut fx = fixture();
    let w = walls(&fx.ed);
    let items: Vec<(&'static str, i64)> = w.iter().map(|&id| ("wall", id)).collect();
    let t = types(&fx.ed.model, &items).expect("walls have types");
    let alt = t.options.iter().find(|o| o.1 == "W e1 alt").expect("the fixture's second type").0;
    assert!(t.current.is_some_and(|c| c != alt));
    let steps = type_steps(&fx.ed.model, &items[..1], alt);
    run(&mut fx.ed, steps).unwrap();
    assert_eq!(types(&fx.ed.model, &items).unwrap().current, None, "two types: a dash");
    let undo = fx.ed.undo_len();
    let steps = type_steps(&fx.ed.model, &items, alt);
    assert_eq!(steps.len(), w.len() - 1, "the one already of that type is left alone");
    run(&mut fx.ed, steps).unwrap();
    assert_eq!(fx.ed.undo_len(), undo + 1);
    assert_eq!(types(&fx.ed.model, &items).unwrap().current, Some(alt));
}

fn slopes(m: &Model, id: i64) -> Vec<Option<f64>> {
    match m.roof(id).unwrap().kind {
        RoofKind::Footprint { slopes, .. } => slopes,
        _ => panic!("footprint roof"),
    }
}

#[test]
fn a_roof_takes_a_slope_per_edge_and_a_gable_by_an_empty_edge() {
    let mut fx = fixture();
    let id = fx.ids["roof"];
    let items = vec![("roof", id)];
    assert_eq!(roof_edges(&fx.ed.model, &items), Some(vec![Some(30.0), None, Some(30.0), None]));
    let new = vec![Some(40.0), None, Some(30.0), Some(25.0)];
    let undo = fx.ed.undo_len();
    run(&mut fx.ed, vec![edges_step(id, &new)]).unwrap();
    assert_eq!(fx.ed.undo_len(), undo + 1);
    assert_eq!(slopes(&fx.ed.model, id), new);
    // edges that differ: no single slope
    assert_eq!(fields(&fx.ed.model, &items).iter().find(|f| f.name == "slope").unwrap().value, None);
    let steps = set_steps(&fx.ed.model, &items, "slope", "33");
    run(&mut fx.ed, steps).unwrap();
    let s = slopes(&fx.ed.model, id);
    assert_eq!(s[1], None, "a gable stays a gable");
    assert!(s.iter().flatten().all(|d| (d - 33.0).abs() < 1e-9));
    fx.ed.undo();
    fx.ed.undo();
    assert_eq!(slopes(&fx.ed.model, id), vec![Some(30.0), None, Some(30.0), None]);
}

#[test]
fn a_roof_moves_copies_and_turns_through_the_assistants_modify_step() {
    let mut fx = fixture();
    let id = fx.ids["roof"];
    let ring = |m: &Model| match m.roof(id).unwrap().kind {
        RoofKind::Footprint { ring, .. } => ring,
        _ => panic!("footprint roof"),
    };
    let r0 = ring(&fx.ed.model);
    let undo = fx.ed.undo_len();
    run(&mut fx.ed, vec![act_step(&[("roof", id)], ModifyAct::Move { by: (1.0, 2.0, 0.0) }).unwrap()]).unwrap();
    assert_eq!(fx.ed.undo_len(), undo + 1);
    let r1 = ring(&fx.ed.model);
    assert!((r1[0].0 - r0[0].0 - 1.0).abs() < 1e-9 && (r1[0].1 - r0[0].1 - 2.0).abs() < 1e-9);
    let n = fx.ed.model.sql().query_row("SELECT count(*) FROM roof", [], |r| r.get::<_, i64>(0)).unwrap();
    run(&mut fx.ed, vec![act_step(&[("roof", id)], ModifyAct::Copy { by: vec![(10.0, 0.0, 0.0)] }).unwrap()]).unwrap();
    let n2 = fx.ed.model.sql().query_row("SELECT count(*) FROM roof", [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(n2, n + 1);
    fx.ed.undo();
    fx.ed.undo();
    assert_eq!(ring(&fx.ed.model), r0);
}

#[test]
fn doors_and_windows_flip_as_one_step() {
    let mut fx = fixture();
    let id = fx.ids["opening"];
    let items = vec![("opening", id)];
    let hinge = |m: &Model| m.opening_swing(id).unwrap().hinge;
    let before = hinge(&fx.ed.model);
    let undo = fx.ed.undo_len();
    run(&mut fx.ed, vec![flip_step(&items, true).unwrap()]).unwrap();
    assert_eq!(fx.ed.undo_len(), undo + 1);
    assert_ne!(hinge(&fx.ed.model), before);
    fx.ed.undo();
    assert_eq!(hinge(&fx.ed.model), before);
    assert!(flip_step(&[("wall", fx.ids["wall"])], true).is_none(), "a wall has no swing");
}

#[test]
fn a_preview_is_replaced_while_typing_and_leaves_one_step_or_none() {
    let mut fx = fixture();
    let id = fx.ids["wall"];
    let items = vec![("wall", id)];
    let undo = fx.ed.undo_len();
    let mut live = None;
    for v in ["3.1", "3.2", "3.4"] {
        let steps = set_steps(&fx.ed.model, &items, "height", v);
        preview(&mut fx.ed, &mut live, "height", steps).unwrap();
        assert_eq!(fx.ed.undo_len(), undo + 1, "one preview at a time");
        assert!(same(&value(&fx.ed.model, "wall", id, "height"), v));
    }
    // Esc
    drop_live(&mut fx.ed, &mut live);
    assert_eq!(fx.ed.undo_len(), undo);
    assert!(same(&value(&fx.ed.model, "wall", id, "height"), "3"));
    assert_eq!(fx.ed.redo_len(), 0, "a dropped preview is not offered as redo");
    // Enter keeps it: the step is the change
    let steps = set_steps(&fx.ed.model, &items, "height", "3.6");
    preview(&mut fx.ed, &mut live, "height", steps).unwrap();
    live = None;
    assert_eq!(fx.ed.undo_len(), undo + 1);
    drop_live(&mut fx.ed, &mut live);
    assert!(same(&value(&fx.ed.model, "wall", id, "height"), "3.6"));
}

#[test]
fn a_refused_value_writes_nothing() {
    let mut fx = fixture();
    let id = fx.ids["roof"];
    let undo = fx.ed.undo_len();
    let steps = set_steps(&fx.ed.model, &[("roof", id)], "slope", "95");
    assert!(run(&mut fx.ed, steps).is_err());
    assert_eq!(fx.ed.undo_len(), undo);
    assert_eq!(slopes(&fx.ed.model, id), vec![Some(30.0), None, Some(30.0), None]);
}

#[test]
fn typed_text_reads_in_project_units() {
    use crate::units::Units;
    assert_eq!(to_si("length", "3500", Units::Metric).unwrap(), "3.5");
    assert_eq!(to_si("angle", "35\u{b0}", Units::Metric).unwrap(), "35");
    assert_eq!(to_si("int", "50", Units::Metric).unwrap(), "50");
    assert_eq!(to_si("text", " Kitchen ", Units::Metric).unwrap(), "Kitchen");
    assert!(to_si("length", "abc", Units::Metric).is_err());
    assert!(to_si("length", "  ", Units::Metric).is_err());
    assert_eq!(to_si("length", &shown("length", "3.5", Units::Metric), Units::Metric).unwrap(), "3.5", "a shown length reads back");
}

/// A thousand walls take one height in one model op and one undo step, inside a time budget.
#[test]
fn a_thousand_selected_walls_change_as_one_step_within_budget() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (level, wt) = (ed.level, ed.types[0].id);
    let specs: Vec<WallSpec> = (0..1000)
        .map(|i| {
            let y = f64::from(i);
            WallSpec { a: (0.0, y), b: (5.0, y), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None }
        })
        .collect();
    for s in &specs {
        ed.model.add_wall(s).unwrap();
    }
    ed.reload().unwrap();
    ed.selection = walls(&ed).into_iter().map(Sel::Wall).collect();
    let t0 = std::time::Instant::now();
    let items = items(&ed.selection);
    let fs = fields(&ed.model, &items);
    let read = t0.elapsed();
    assert_eq!(items.len(), 1000);
    assert!(fs.iter().any(|f| f.name == "height" && f.value.as_deref().map(num) == Some(3.0)));
    let undo = ed.undo_len();
    let t1 = std::time::Instant::now();
    let steps = set_steps(&ed.model, &items, "height", "3.3");
    let n = run(&mut ed, steps).unwrap();
    let write = t1.elapsed();
    eprintln!("click_edit 1000 walls: read {read:?}, write {write:?}");
    assert_eq!(n, 1000);
    assert_eq!(ed.undo_len(), undo + 1, "one undo step for the thousand");
    let high: i64 = ed.model.sql().query_row("SELECT count(*) FROM wall WHERE abs(height-3.3)<1e-9", [], |r| r.get(0)).unwrap();
    assert_eq!(high, 1000);
    // debug build on a shared runner: generous, still far from a stall
    assert!(read.as_secs_f64() < 10.0, "reading the bar took {read:?}");
    assert!(write.as_secs_f64() < 30.0, "writing took {write:?}");
    ed.undo();
    let back: i64 = ed.model.sql().query_row("SELECT count(*) FROM wall WHERE abs(height-3.0)<1e-9", [], |r| r.get(0)).unwrap();
    assert_eq!(back, 1000, "one undo brings all back");
}

/// The bar by keyboard in the default (ribbon) interface: focus the height, type, Enter.
#[cfg(feature = "gui")]
#[test]
fn the_bar_takes_a_typed_height_with_enter_and_esc_takes_a_preview_back() {
    use crate::shell::ui_mode::click_bar::field_id;
    use crate::shell::EditorApp;
    let mut fx = fixture();
    let id = fx.ids["wall"];
    fx.ed.set_mode(crate::wall_tool::Mode::Select);
    fx.ed.selection = vec![Sel::Wall(id)];
    let mut app = EditorApp::new(fx.ed, None, "test".into());
    // the full bar is a choice now; the slim one is the default
    app.prefs.ctx_bar = "full".into();
    app.prefs.start_screen = false;
    app.prefs.onboarded = true;
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    let mut t = 1.0;
    let mut step = |app: &mut EditorApp, ev: Vec<egui::Event>| {
        t += 0.1;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1366.0, 768.0))),
            time: Some(t),
            events: ev,
            ..Default::default()
        };
        let _ = ctx.run(input, |c| app.ui(c, None));
    };
    let key = |k: egui::Key| {
        vec![
            egui::Event::Key { key: k, physical_key: Some(k), pressed: true, repeat: false, modifiers: egui::Modifiers::NONE },
            egui::Event::Key { key: k, physical_key: Some(k), pressed: false, repeat: false, modifiers: egui::Modifiers::NONE },
        ]
    };
    for _ in 0..4 {
        step(&mut app, vec![]);
    }
    assert!(!app.chrome.rail.click.items().is_empty(), "the bar reads the selection in the ribbon mode");
    let focus = |app: &mut EditorApp, step: &mut dyn FnMut(&mut EditorApp, Vec<egui::Event>)| {
        ctx.memory_mut(|m| m.request_focus(field_id("height")));
        step(app, vec![]);
        // the caret may sit anywhere in the old text: clear both sides of it
        for _ in 0..8 {
            step(app, key(egui::Key::Backspace));
            step(app, key(egui::Key::Delete));
        }
    };
    let undo = app.ed.undo_len();
    focus(&mut app, &mut step);
    step(&mut app, vec![egui::Event::Text("3700".into())]);
    step(&mut app, vec![]);
    let h = value(&app.ed.model, "wall", id, "height");
    assert!(same(&h, "3.7"), "the preview shows while typing: {h}");
    step(&mut app, key(egui::Key::Escape));
    step(&mut app, vec![]);
    assert!(same(&value(&app.ed.model, "wall", id, "height"), "3"), "Esc takes the preview back");
    assert_eq!(app.ed.undo_len(), undo);
    focus(&mut app, &mut step);
    step(&mut app, vec![egui::Event::Text("3600".into())]);
    step(&mut app, key(egui::Key::Enter));
    step(&mut app, vec![]);
    let h = value(&app.ed.model, "wall", id, "height");
    assert!(same(&h, "3.6"), "Enter keeps it: {h}, selection {:?}", app.ed.selection);
    assert_eq!(app.ed.undo_len(), undo + 1, "one undo step for the change");
    app.ed.undo();
    assert!(same(&value(&app.ed.model, "wall", id, "height"), "3"));
}

/// Kinds whose bar offers the level picker; an opening follows its wall, a railing its path.
const LEVELLED: &[&str] = &["roof", "wall", "slab", "stair", "mep_run", "room", "col", "beam", "ceiling", "curtain_wall"];

#[test]
fn every_kind_with_a_level_offers_the_level_picker_and_a_move_is_one_undo_step() {
    let mut fx = fixture();
    let to = fx.ed.model.add_level("Click below", -3.0).unwrap();
    for &t in LEVELLED {
        let id = fx.ids[t];
        let items = vec![(by_table(t).unwrap().table, id)];
        let fs = fields(&fx.ed.model, &items);
        let f = fs.iter().find(|f| f.name == "level").unwrap_or_else(|| panic!("{t}: no level picker in {fs:?}"));
        assert_eq!(f.kind, "level", "{t}");
        let before = f.value.clone().unwrap_or_else(|| panic!("{t}: one element is on one level"));
        assert!(fs.iter().filter(|f| f.kind != "level").count() <= FIELDS_MAX, "{t}");
        let steps = set_steps(&fx.ed.model, &items, "level", "Click below");
        let undo = fx.ed.undo_len();
        assert_eq!(run(&mut fx.ed, steps).unwrap_or_else(|e| panic!("{t} to the level below: {e}")), 1);
        assert_eq!(fx.ed.undo_len(), undo + 1, "{t}: one undo step");
        assert_eq!(value(&fx.ed.model, t, id, "level"), "Click below", "{t} not moved");
        fx.ed.undo();
        assert_eq!(value(&fx.ed.model, t, id, "level"), before, "{t}: undo puts it back");
    }
    // a group on two levels shows a dash; one pick moves both in one step
    let ws = walls(&fx.ed);
    let items: Vec<(&'static str, i64)> = ws[..2].iter().map(|&w| ("wall", w)).collect();
    let steps = set_steps(&fx.ed.model, &items[..1], "level", &to.to_string());
    run(&mut fx.ed, steps).unwrap();
    let lv = |fx: &crate::geom_props::tests::Fx| fields(&fx.ed.model, &items).into_iter().find(|f| f.name == "level").unwrap().value;
    assert_eq!(lv(&fx), None, "walls on two levels");
    let undo = fx.ed.undo_len();
    let steps = set_steps(&fx.ed.model, &items, "level", "Click below");
    assert_eq!(steps.len(), 1, "only the wall still on the other level gets a step");
    run(&mut fx.ed, steps).unwrap();
    assert_eq!(fx.ed.undo_len(), undo + 1);
    assert_eq!(lv(&fx).as_deref(), Some("Click below"));
}

fn roof_ring(m: &Model, id: i64) -> (Vec<(f64, f64)>, Vec<Option<f64>>) {
    match m.roof(id).unwrap().kind {
        RoofKind::Footprint { ring, slopes, .. } => (ring, slopes),
        k => panic!("not a footprint roof: {k:?}"),
    }
}

/// Drags grip `role` of the selected roof by `by` with the pointer: press, move, release.
fn drag_roof(ed: &mut Editor, id: i64, role: crate::grips::Role, by: (f64, f64)) {
    let g = crate::grips::visible(ed)
        .into_iter()
        .find(|g| g.kind == crate::grips::Kind::Roof && g.id == id && g.role == role)
        .unwrap_or_else(|| panic!("the selected roof shows no {role:?} grip"));
    let to = ddc_geom::v2(g.pos.x + by.0, g.pos.y + by.1);
    use crate::wall_tool::Event;
    assert!(crate::grips::handle(ed, Event::Press(g.pos)), "{role:?}: the press takes the grip");
    crate::grips::handle(ed, Event::Move(to));
    crate::grips::handle(ed, Event::Release(to));
}

#[test]
fn a_selected_roof_takes_a_dragged_corner_or_edge_as_one_undo_step_and_keeps_its_slopes() {
    use crate::grips::Role;
    let mut ed = Editor::new_in_memory().unwrap();
    demo(&mut ed, "roof").unwrap();
    let id = items_of(&ed).iter().find(|i| i.0 == "roof").map(|i| i.1).expect("the demo selects its roof");
    ed.tool.no_snap = true;
    let (ring0, slopes0) = roof_ring(&ed.model, id);
    // a corner
    let undo = ed.undo_len();
    drag_roof(&mut ed, id, Role::Vertex(0), (-1.0, -0.5));
    assert_eq!(ed.undo_len(), undo + 1, "one undo step per drag");
    let (ring, slopes) = roof_ring(&ed.model, id);
    assert!((ring[0].0 - (ring0[0].0 - 1.0)).abs() < 1e-6 && (ring[0].1 - (ring0[0].1 - 0.5)).abs() < 1e-6, "{ring:?}");
    assert_eq!(ring[1..], ring0[1..], "the other corners stay");
    assert_eq!(slopes, slopes0, "slopes and gables per edge stay");
    // an edge moves along its normal: both its corners
    drag_roof(&mut ed, id, Role::Edge(1), (1.5, 0.0));
    assert_eq!(ed.undo_len(), undo + 2);
    let (ring2, slopes2) = roof_ring(&ed.model, id);
    assert_eq!(ring2.len(), ring0.len());
    for k in [1usize, 2] {
        assert!((ring2[k].0 - ring[k].0).abs() > 0.5, "edge 1 moved corner {k}: {ring2:?}");
    }
    assert_eq!(ring2[3], ring[3]);
    assert_eq!(slopes2, slopes0);
    ed.undo();
    assert_eq!(roof_ring(&ed.model, id).0, ring, "undo takes the edge back");
    ed.undo();
    assert_eq!(roof_ring(&ed.model, id).0, ring0, "undo takes the corner back");
}

#[test]
fn a_wall_selection_lists_its_top_and_joins_and_a_pick_writes_like_a_typed_value() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (level, wt) = (ed.level, ed.types[0].id);
    let spec = |a, b| WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
    let w = ed.model.add_wall(&spec((0.0, 0.0), (6.0, 0.0))).unwrap();
    let w2 = ed.model.add_wall(&spec((0.0, 4.0), (6.0, 4.0))).unwrap();
    let up = ed.model.add_level("Upper", 3.2).unwrap();
    ed.reload().unwrap();
    let name = ed.model.sql().query_row("SELECT name FROM level WHERE id=?1", [up], |r| r.get::<_, String>(0)).unwrap();
    let items = vec![("wall", w), ("wall", w2)];
    let ps = picks(&ed.model, &items);
    let names: Vec<&str> = ps.iter().map(|p| p.name).collect();
    assert_eq!(names, ["top", "join_a", "join_b"]);
    let top = &ps[0];
    assert_eq!(top.current.map(|i| top.options[i].0.as_str()), Some("none"));
    let to = format!("level {name}");
    assert!(top.options.iter().any(|o| o.0 == to), "{:?}", top.options);
    assert_eq!(ps[2].options.iter().map(|o| o.0.as_str()).collect::<Vec<_>>(), JOINS);
    // the option a pick writes is the very value the assistant writes, one undo step for both walls
    let n = ed.undo_len();
    let steps = set_steps(&ed.model, &items, "top", &to);
    run(&mut ed, steps).unwrap();
    assert_eq!(ed.undo_len(), n + 1);
    assert_eq!((value(&ed.model, "wall", w, "top"), value(&ed.model, "wall", w2, "top")), (to.clone(), to.clone()));
    let top = &picks_of(&ed, &items)[0];
    assert_eq!(top.current.map(|i| top.options[i].0.clone()), Some(to));
    // walls that differ show no option
    let steps = set_steps(&ed.model, &[("wall", w)], "join_b", "none");
    run(&mut ed, steps).unwrap();
    assert_eq!(picks_of(&ed, &items)[2].current, None);
    ed.undo();
    assert_eq!(picks_of(&ed, &items)[2].current.map(|i| JOINS[i]), Some("butt"));
    // other kinds have none
    assert!(picks(&ed.model, &[("wall", w), ("room", 1)]).is_empty());
}

fn picks_of(ed: &Editor, items: &[(&'static str, i64)]) -> Vec<Pick> {
    picks(&ed.model, items)
}

/// The default bar is one slim row without value fields; the values are typed in the docked
/// properties, which show the clicked wall at once, and the bar offers a button when they are folded.
#[cfg(feature = "gui")]
#[test]
fn the_default_bar_is_slim_and_the_values_are_typed_in_the_docked_properties() {
    use crate::shell::ui_mode::click_bar::field_id;
    use crate::shell::EditorApp;
    let mut fx = fixture();
    let id = fx.ids["wall"];
    fx.ed.set_mode(crate::wall_tool::Mode::Select);
    fx.ed.selection = vec![Sel::Wall(id)];
    let mut app = EditorApp::new(fx.ed, None, "test".into());
    app.prefs.start_screen = false;
    app.prefs.onboarded = true;
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    let frames = |app: &mut EditorApp, n: u32| {
        for i in 0..n {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1366.0, 768.0))),
                time: Some(1.0 + f64::from(i) * 0.1),
                ..Default::default()
            };
            let _ = ctx.run(input, |c| app.ui(c, None));
        }
    };
    app.prefs.props_open = true;
    frames(&mut app, 8);
    let bar = ctx.memory(|m| m.area_rect(egui::Id::new(crate::click_edit::BAR_AREA))).expect("the bar is drawn");
    assert!(bar.height() <= 64.0, "one slim row: {bar:?}");
    ctx.memory_mut(|m| m.request_focus(field_id("height")));
    frames(&mut app, 2);
    assert!(!ctx.memory(|m| m.has_focus(field_id("height"))), "the slim bar has no height field");
    assert!(app.props_expanded(), "the docked properties show the clicked wall");
    // the properties commit through the same call
    crate::elem::api::set(&mut app.ed.model, "wall", id, "height", "3.7", &ddc_model::TypeScope::Auto).unwrap();
    assert!(same(&value(&app.ed.model, "wall", id, "height"), "3.7"));
    // folded: a visible button, no forced opening
    app.prefs.props_open = false;
    frames(&mut app, 4);
    assert!(!app.props_expanded(), "a click does not force the panel open");
}

/// Where a text of `want` is drawn in the last frame, right of `min_x`.
#[cfg(feature = "gui")]
fn text_rect(out: &egui::FullOutput, want: &str, min_x: f32) -> Option<egui::Rect> {
    out.shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Text(t) if t.galley.text().trim() == want => {
            let r = egui::Rect::from_min_size(t.pos, t.galley.size());
            (r.min.x > min_x).then_some(r)
        }
        _ => None,
    })
}

/// A real typed height in the docked properties: the row is found by its label in the drawn
/// frame, the field beside it by a click, then text and Enter go in as key events.
#[cfg(feature = "gui")]
#[test]
fn a_height_typed_in_the_docked_properties_is_kept_with_one_undo_step() {
    use crate::shell::EditorApp;
    let mut fx = fixture();
    let id = fx.ids["wall"];
    fx.ed.set_mode(crate::wall_tool::Mode::Select);
    fx.ed.selection = vec![Sel::Wall(id)];
    let mut app = EditorApp::new(fx.ed, None, "test".into());
    app.prefs.start_screen = false;
    app.prefs.onboarded = true;
    app.prefs.props_open = true;
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    let mut t = 1.0;
    let mut step = |app: &mut EditorApp, ev: Vec<egui::Event>| {
        t += 0.1;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1080.0))),
            time: Some(t),
            events: ev,
            ..Default::default()
        };
        ctx.run(input, |c| app.ui(c, None))
    };
    let mut out = step(&mut app, vec![]);
    for _ in 0..8 {
        out = step(&mut app, vec![]);
    }
    let canvas = app.chrome.fold.canvas.expect("canvas");
    let label = text_rect(&out, "Height", canvas.right()).expect("the properties show the Height row beside the canvas");
    let undo = app.ed.undo_len();
    let click = |at: egui::Pos2| {
        let b = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        vec![egui::Event::PointerMoved(at), b(true), b(false)]
    };
    let mut x = label.max.x + 8.0;
    let right = 1912.0;
    let mut hit = false;
    while x < right && !hit {
        step(&mut app, click(egui::pos2(x, label.center().y)));
        step(&mut app, vec![]);
        hit = ctx.memory(|m| m.focused()).is_some() && ctx.wants_keyboard_input();
        x += 12.0;
    }
    assert!(hit, "a click beside the label reaches an editable field");
    let key = |k: egui::Key, m: egui::Modifiers| {
        vec![
            egui::Event::Key { key: k, physical_key: Some(k), pressed: true, repeat: false, modifiers: m },
            egui::Event::Key { key: k, physical_key: Some(k), pressed: false, repeat: false, modifiers: m },
        ]
    };
    step(&mut app, key(egui::Key::A, egui::Modifiers::COMMAND));
    step(&mut app, vec![egui::Event::Text("3700".into())]);
    step(&mut app, key(egui::Key::Enter, egui::Modifiers::NONE));
    step(&mut app, vec![]);
    let h = value(&app.ed.model, "wall", id, "height");
    assert!(same(&h, "3.7"), "typed in the properties: {h}");
    assert_eq!(app.ed.undo_len(), undo + 1, "one undo step");
}

/// A typed length keeps the start, moves the end along the element and takes the joined wall
/// with it, as one undo step.
#[test]
fn a_typed_length_moves_the_end_of_a_straight_wall_beam_or_railing() {
    use ddc_model::{RailingHost, RailingSpec};
    let close = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
    let mut fx = fixture();
    let path = RailingHost::Path(vec![(1.0, 20.0, 0.0), (3.0, 20.0, 0.5)]);
    let rail = fx.ed.model.add_railing(&RailingSpec::new(fx.ed.level, path)).unwrap();
    fx.ed.reload().unwrap();
    let beam = fx.ids["beam"];
    let held = |m: &Model, t: &str, id: i64| fields(m, &[(by_table(t).unwrap().table, id)]).into_iter().find(|f| f.name == LENGTH);
    for (t, id) in [("beam", beam), ("railing", rail)] {
        let ends = |m: &Model| match t {
            "beam" => {
                let b = m.beam(id).unwrap();
                ((b.a.0, b.a.1), (b.b.0, b.b.1))
            }
            _ => {
                let p = m.railing_path(id).unwrap();
                ((p[0].0, p[0].1), (p[1].0, p[1].1))
            }
        };
        let (a, b) = ends(&fx.ed.model);
        let was = (b.0 - a.0).hypot(b.1 - a.1);
        assert!((num(&held(&fx.ed.model, t, id).unwrap().value.unwrap()) - was).abs() < 1e-6, "{t}");
        let items = [(by_table(t).unwrap().table, id)];
        let steps = set_steps(&fx.ed.model, &items, LENGTH, "7.5");
        let undo = fx.ed.undo_len();
        run(&mut fx.ed, steps).unwrap();
        assert_eq!(fx.ed.undo_len(), undo + 1, "{t}: one undo step");
        let k = 7.5 / was;
        let (na, nb) = ends(&fx.ed.model);
        assert!(close(na, a) && close(nb, (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k)), "{t}: {na:?} {nb:?}");
        fx.ed.undo();
        assert!(close(ends(&fx.ed.model).1, b), "{t}: undo");
    }
    // a house: the front wall made longer takes the corner of the side wall with it
    let mut ed = Editor::new_in_memory().unwrap();
    demo(&mut ed, "walls").unwrap();
    let w = walls(&ed);
    let spec = |ed: &Editor, id: i64| crate::edit3d::grips::wall_spec(&ed.model, id).unwrap();
    let items = [("wall", w[0])];
    let steps = set_steps(&ed.model, &items, LENGTH, "12");
    let undo = ed.undo_len();
    run(&mut ed, steps).unwrap();
    assert_eq!(ed.undo_len(), undo + 1, "one undo step");
    assert!(close(spec(&ed, w[0]).a, (0.0, 0.0)) && close(spec(&ed, w[0]).b, (12.0, 0.0)), "{:?}", spec(&ed, w[0]).b);
    assert!(close(spec(&ed, w[1]).a, (12.0, 0.0)), "the joined wall did not follow: {:?}", spec(&ed, w[1]).a);
    ed.undo();
    assert!(close(spec(&ed, w[0]).b, (10.0, 0.0)) && close(spec(&ed, w[1]).a, (10.0, 0.0)));
    // two walls have no one length, and a negative one is no write
    assert!(fields(&ed.model, &[("wall", w[0]), ("wall", w[1])]).iter().all(|f| f.name != LENGTH));
    assert!(set_steps(&ed.model, &items, LENGTH, "-3").is_empty());
}
