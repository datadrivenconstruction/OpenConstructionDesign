// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Model-tool scenarios: model state after scripted input, one undo step.

use super::{arm, Kind};
use crate::editor::Editor;
use crate::wall_tool::{Event, Key, Mode};
use ddc_geom::v2;
use ddc_ui::i18n::Lang;

fn ed() -> Editor {
    Editor::new_in_memory().unwrap()
}

fn count(e: &Editor, table: &str) -> i64 {
    e.model
        .sql()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

fn click(e: &mut Editor, x: f64, y: f64) {
    e.handle(Event::Move(v2(x, y)));
    e.handle(Event::Click(v2(x, y)));
}

fn typed(e: &mut Editor, s: &str) {
    for c in s.chars() {
        e.handle(Event::Char(c));
    }
    e.handle(Event::Key(Key::Enter));
}

fn room(e: &mut Editor) {
    e.set_mode(Mode::Rect);
    e.handle(Event::Move(v2(0.0, 0.0)));
    e.handle(Event::Press(v2(0.0, 0.0)));
    e.handle(Event::Move(v2(6.0, 4.0)));
    e.handle(Event::Release(v2(6.0, 4.0)));
    e.set_mode(Mode::Select);
}

/// Undo reverts the whole write, redo restores it.
fn undo_redo(e: &mut Editor, table: &str, n: i64) {
    assert_eq!(count(e, table), n, "{table} before undo");
    e.set_mode(Mode::Select);
    e.undo();
    assert_eq!(
        count(e, table),
        0,
        "{table}: one undo step removes the gesture"
    );
    e.redo();
    assert_eq!(count(e, table), n, "{table}: redo restores");
}

#[test]
fn column_click_space_rotates_and_undo_is_one_step() {
    let mut e = ed();
    arm(&mut e, Kind::Column, Lang::Ru);
    e.handle(Event::Char(' '));
    click(&mut e, 2.0, 3.0);
    assert_eq!(count(&e, "col"), 1);
    assert_eq!(
        count(&e, "member_type"),
        1,
        "type created in the same record"
    );
    let id: i64 = e
        .model
        .sql()
        .query_row("SELECT id FROM col", [], |r| r.get(0))
        .unwrap();
    let c = e.model.column(id).unwrap();
    assert!((c.at.0 - 2.0).abs() < 1e-9 && (c.at.1 - 3.0).abs() < 1e-9);
    assert!(
        (c.rotation - std::f64::consts::FRAC_PI_2).abs() < 1e-9,
        "Space = 90°"
    );
    assert!(!c.structural);
    undo_redo(&mut e, "col", 1);
    assert_eq!(count(&e, "member_type"), 1);
}

#[test]
fn structural_columns_at_grid_intersections() {
    let mut e = ed();
    arm(&mut e, Kind::Grid, Lang::Ru);
    for (a, b) in [((0.0, -1.0), (0.0, 9.0)), ((6.0, -1.0), (6.0, 9.0))] {
        click(&mut e, a.0, a.1);
        click(&mut e, b.0, b.1);
    }
    for y in [0.0, 4.0, 8.0] {
        click(&mut e, -1.0, y);
        click(&mut e, 7.0, y);
    }
    assert_eq!(count(&e, "grid"), 5);
    arm(&mut e, Kind::StructColumn, Lang::Ru);
    let mut a = crate::interact::sessions::model_tool::take(&mut e).unwrap();
    super::column::at_grids(&mut e, &mut a);
    assert_eq!(count(&e, "col"), 6, "2 × 3 intersections");
    let s: i64 = e
        .model
        .sql()
        .query_row("SELECT COUNT(*) FROM col WHERE structural=1", [], |r| {
            r.get(0)
        })
        .unwrap_or(6);
    assert_eq!(s, 6);
    e.undo();
    assert_eq!(count(&e, "col"), 0, "all columns are one step");
}

#[test]
fn beam_typed_length_and_chain() {
    let mut e = ed();
    arm(&mut e, Kind::Beam, Lang::Ru);
    click(&mut e, 0.0, 0.0);
    e.handle(Event::Move(v2(3.0, 0.0)));
    typed(&mut e, "4500");
    assert_eq!(count(&e, "beam"), 1);
    let id: i64 = e
        .model
        .sql()
        .query_row("SELECT id FROM beam", [], |r| r.get(0))
        .unwrap();
    let b = e.model.beam(id).unwrap();
    assert!(
        (b.b.0 - 4.5).abs() < 1e-9,
        "typed length along the cursor direction"
    );
    assert!(
        (b.a.2 - e.height).abs() < 1e-9,
        "Z offset defaults to wall height"
    );
    // chain: the end became the start
    assert_eq!(e.model_tool().unwrap().pts, vec![v2(4.5, 0.0)]);
    click(&mut e, 4.5, 3.0);
    assert_eq!(count(&e, "beam"), 2);
    // Esc: first press resets the chain and the tool stays; second exits
    e.handle(Event::Key(Key::Escape));
    assert!(e.model_tool().is_some_and(|a| a.pts.is_empty()));
    e.handle(Event::Key(Key::Escape));
    assert!(e.model_tool().is_none());
    assert_eq!(e.wall_mode(), Mode::Select);
    e.undo();
    assert_eq!(count(&e, "beam"), 1, "each segment is its own step");
}

/// A click takes the typed value or says why not; it never drops the text for the cursor.
#[test]
fn a_click_keeps_a_mistyped_length_and_follows_a_typed_angle() {
    let mut e = ed();
    arm(&mut e, Kind::Beam, Lang::En);
    click(&mut e, 0.0, 0.0);
    "3..5".chars().for_each(|c| e.handle(Event::Char(c)));
    e.status = None;
    click(&mut e, 4.0, 0.0);
    assert_eq!((count(&e, "beam"), e.wall_draft().input.as_str()), (0, "3..5"));
    assert!(e.status.is_some(), "the reason is told");
    e.handle(Event::Key(Key::Escape));
    "<90".chars().for_each(|c| e.handle(Event::Char(c)));
    click(&mut e, 0.4, 3.0);
    let end: (f64, f64) = e.model.sql().query_row("SELECT bx, by FROM beam", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert!(end.0.abs() < 1e-9 && end.1 > 2.5, "along the typed direction: {end:?}");
}

#[test]
fn beam_space_flips_direction() {
    let mut e = ed();
    arm(&mut e, Kind::Beam, Lang::Ru);
    click(&mut e, 0.0, 0.0);
    e.handle(Event::Char(' '));
    click(&mut e, 2.0, 0.0);
    let id: i64 = e
        .model
        .sql()
        .query_row("SELECT id FROM beam", [], |r| r.get(0))
        .unwrap();
    let b = e.model.beam(id).unwrap();
    assert!((b.a.0 - 2.0).abs() < 1e-9 && b.b.0.abs() < 1e-9);
}

#[test]
fn roof_sketch_with_edge_slopes() {
    let mut e = ed();
    arm(&mut e, Kind::Roof, Lang::Ru);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 6.0, 0.0);
    e.handle(Event::Char(' ')); // edge 0 — gable
    click(&mut e, 6.0, 4.0);
    click(&mut e, 0.0, 4.0);
    e.handle(Event::Key(Key::Enter));
    assert_eq!(count(&e, "roof"), 1);
    let id: i64 = e
        .model
        .sql()
        .query_row("SELECT id FROM roof", [], |r| r.get(0))
        .unwrap();
    let r = e.model.roof(id).unwrap();
    let ddc_model::RoofKind::Footprint { ring, slopes, .. } = r.kind else {
        panic!("footprint roof")
    };
    assert_eq!(ring.len(), 4);
    assert_eq!(
        slopes.iter().filter(|s| s.is_none()).count(),
        1,
        "one gable edge"
    );
    assert!(slopes.iter().flatten().all(|s| (*s - 30.0).abs() < 1e-9));
    undo_redo(&mut e, "roof", 1);
}

#[test]
fn roof_open_sketch_is_refused() {
    let mut e = ed();
    arm(&mut e, Kind::Roof, Lang::Ru);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 5.0, 0.0);
    e.handle(Event::Key(Key::Enter));
    assert_eq!(count(&e, "roof"), 0);
    assert!(e.status.as_deref().unwrap_or("").contains(&crate::app2_fx::fx("tools_not_closed")));
}

#[test]
fn ceiling_auto_inside_walls_and_sketch() {
    let mut e = ed();
    room(&mut e);
    arm(&mut e, Kind::Ceiling, Lang::Ru);
    click(&mut e, 3.0, 2.0);
    assert_eq!(count(&e, "ceiling"), 1, "click inside the wall loop");
    let id: i64 = e
        .model
        .sql()
        .query_row("SELECT id FROM ceiling", [], |r| r.get(0))
        .unwrap();
    let rings = e.model.ceiling_rings(id).unwrap();
    let area: f64 = {
        let r = &rings[0];
        (0..r.len())
            .map(|i| {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                a.0 * b.1 - a.1 * b.0
            })
            .sum::<f64>()
            .abs()
            / 2.0
    };
    assert!(
        area > 15.0 && area < 24.0,
        "inner faces of the room, got {area}"
    );
    click(&mut e, 20.0, 20.0);
    assert_eq!(count(&e, "ceiling"), 1, "outside any loop: refused");
    e.model_tool_mut().unwrap().opts.pick = false;
    for (x, y) in [(10.0, 0.0), (12.0, 0.0), (12.0, 2.0)] {
        click(&mut e, x, y);
    }
    click(&mut e, 10.0, 0.0); // a click on the first point closes the outline
    assert_eq!(count(&e, "ceiling"), 2);
}

#[test]
fn stair_needs_level_above_and_counts_risers() {
    let mut e = ed();
    arm(&mut e, Kind::Stair, Lang::Ru);
    click(&mut e, 0.0, 0.0);
    assert_eq!(count(&e, "stair"), 0, "no level above");
    e.model.add_level("Floor 2", 3.0).unwrap();
    arm(&mut e, Kind::Stair, Lang::Ru);
    let a = e.model_tool().unwrap();
    assert_eq!(super::stair::count(a, 3.08), (12, 17));
    click(&mut e, 0.0, 0.0);
    click(&mut e, 0.0, 5.0);
    assert_eq!(count(&e, "stair"), 1);
    assert_eq!(count(&e, "railing"), 2, "auto railings, same record");
    e.set_mode(Mode::Select);
    e.undo();
    assert_eq!(count(&e, "stair"), 0);
    assert_eq!(count(&e, "railing"), 0);
}

#[test]
fn stair_tool_opens_the_floor_over_the_stair_in_the_same_undo_step() {
    let mut e = ed();
    let l2 = e.model.add_level("Floor 2", 3.0).unwrap();
    let layers = [ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.2 }];
    let st = e.model.add_slab_type("S200", &layers).unwrap();
    let ring = vec![(-5.0, -1.0), (5.0, -1.0), (5.0, 9.0), (-5.0, 9.0)];
    let spec = ddc_model::SlabSpec { level: l2, slab_type: st, offset: 0.0, outer: ring, holes: vec![] };
    e.model.add_slab(&spec).unwrap();
    arm(&mut e, Kind::Stair, Lang::En);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 0.0, 5.0);
    assert_eq!(count(&e, "stair"), 1);
    assert_eq!(count(&e, "shaft"), 1, "the head would meet the floor: its well is cut");
    let open = e.status.clone().unwrap_or_default();
    assert!(!open.contains("slab:"), "nothing covers the stair: {open}");
    e.set_mode(Mode::Select);
    e.undo();
    assert_eq!(count(&e, "stair"), 0);
    assert_eq!(count(&e, "shaft"), 0, "one undo step takes both");
}

/// As in the model's test: the floor ends 3.0 m along the stair, so the treads from 1.12 to 3.08 m are
/// too low and the highest of them has 2.8 - 33/17 m = 859 mm.
#[test]
fn the_low_place_over_a_stair_is_shown_before_the_click() {
    use crate::interact::Prim;
    let mut e = ed();
    let l2 = e.model.add_level("Floor 2", 3.0).unwrap();
    let layers = [ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.2 }];
    let st = e.model.add_slab_type("S200", &layers).unwrap();
    let outer = vec![(-5.0, -1.0), (5.0, -1.0), (5.0, 3.0), (-5.0, 3.0)];
    e.model.add_slab(&ddc_model::SlabSpec { level: l2, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
    arm(&mut e, Kind::Stair, Lang::En);
    click(&mut e, 0.0, 0.0);
    e.handle(Event::Move(v2(0.0, 5.0)));
    let a = e.model_tool().unwrap();
    let low = super::low_heads(&e, a, a.cur);
    assert_eq!(low.len(), 1);
    let y = |f: fn(f64, f64) -> f64| low[0].ring.iter().map(|p| p.y).reduce(f).unwrap();
    assert!((y(f64::min) - 1.12).abs() < 1e-9 && (y(f64::max) - 3.08).abs() < 1e-9, "{low:?}");
    let t = super::ui::low_head_text(&low[0], a, crate::units::Units::Metric);
    assert!(t.contains("859") && t.starts_with("Headroom"), "{t}");
    let dim = e.preview_prims().0.iter().any(|p| matches!(p, Prim::TempDim { a, b, value, .. }
        if (value - (2.8 - 33.0 / 17.0)).abs() < 1e-9 && (b.z - 2.8).abs() < 1e-9 && a.z < b.z));
    assert!(dim, "3D and sections show the height that is left");
    // the click opens the floor: over the same stair nothing is too low
    click(&mut e, 0.0, 5.0);
    click(&mut e, 0.0, 0.0);
    e.handle(Event::Move(v2(0.0, 5.0)));
    let a = e.model_tool().unwrap();
    assert!(super::low_heads(&e, a, a.cur).is_empty());
}

#[test]
fn railing_path_and_pick_stair() {
    let mut e = ed();
    arm(&mut e, Kind::Railing, Lang::Ru);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 4.0, 0.0);
    click(&mut e, 4.0, 3.0);
    e.handle(Event::Key(Key::Enter));
    assert_eq!(count(&e, "railing"), 1);
    e.model.add_level("Floor 2", 3.0).unwrap();
    arm(&mut e, Kind::Stair, Lang::Ru);
    e.model_tool_mut().unwrap().opts.auto_rail = false;
    click(&mut e, 10.0, 0.0);
    click(&mut e, 10.0, 5.0);
    arm(&mut e, Kind::Railing, Lang::Ru);
    e.model_tool_mut().unwrap().opts.pick = true;
    click(&mut e, 10.0, 1.0);
    assert_eq!(count(&e, "railing"), 3, "both stair edges");
    click(&mut e, 10.0, 1.0);
    assert_eq!(count(&e, "railing"), 3, "no second railing on an edge that has one");
}

/// One frame of the option bar.
fn bar(e: &mut Editor) {
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    let t = crate::ui_kit::from_theme(&ddc_ui::Theme::new(ddc_ui::Mode::Light, ddc_ui::Density::Compact));
    let _ = ctx.run(Default::default(), |c| {
        egui::CentralPanel::default().show(c, |ui| {
            let area = ui.max_rect();
            super::options(ui, area, e, &t)
        });
    });
}

/// A stair 1.2 m wide up along y: its left edge is at x = -0.6, the right one at 0.6.
#[test]
fn a_railing_is_put_on_one_side_when_asked() {
    let sides = |e: &Editor| -> Vec<f64> {
        let ids = e.model.railings(e.level).unwrap();
        // a railing of a stair stores no points of its own: its path comes from the stair
        ids.iter().map(|r| e.model.railing_geom(*r).unwrap().path[0].x.signum()).collect()
    };
    let mut e = stair_ed(Lang::En, 0);
    e.model_tool_mut().unwrap().opts.rail_side = 1;
    bar(&mut e);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 0.0, 5.0);
    assert_eq!(sides(&e), [-1.0], "the wall side stays free");
    arm(&mut e, Kind::Railing, Lang::En);
    let o = &mut e.model_tool_mut().unwrap().opts;
    (o.pick, o.rail_side) = (true, 1);
    bar(&mut e);
    click(&mut e, 0.0, 1.0);
    assert_eq!(count(&e, "railing"), 1, "the left edge has one, the right one was not asked for");
    e.model_tool_mut().unwrap().opts.rail_side = 2;
    click(&mut e, 0.0, 1.0);
    assert_eq!(sides(&e), [-1.0, 1.0]);
}

#[test]
fn the_railing_type_and_the_height_say_the_same() {
    let mut e = ed();
    arm(&mut e, Kind::Railing, Lang::En);
    let name = |e: &Editor| e.model_tool().unwrap().type_name().to_string();
    for (h, want) in [(0.9, "Railing 900"), (1.0, "Railing 1000"), (1.05, "Railing 1050"), (1.1, "Railing 1100")] {
        e.model_tool_mut().unwrap().opts.height = h;
        bar(&mut e);
        assert_eq!(name(&e), want);
        assert_eq!(e.model_tool().unwrap().opts.height, h, "showing the type changes no height");
    }
    assert_eq!(e.model_tool().unwrap().types.len(), 3, "one entry for a typed height");
    // a type with a name of its own keeps its place and its height
    let a = e.model_tool_mut().unwrap();
    a.types.insert(2, "Guard".into());
    (a.opts.ty, a.opts.height) = (2, 1.07);
    bar(&mut e);
    assert_eq!((name(&e).as_str(), e.model_tool().unwrap().opts.height), ("Guard", 1.07));
    // the first of the list picked, then the second: the railing drawn is that high
    let a = e.model_tool_mut().unwrap();
    for (pick, h) in [(0, 0.9), (1, 1.1)] {
        let was = a.opts.ty;
        a.opts.ty = pick;
        super::railing::agree(&mut a.types, &a.project, &mut a.opts, was);
        assert_eq!(a.opts.height, h);
    }
    click(&mut e, 0.0, 0.0);
    click(&mut e, 4.0, 0.0);
    e.handle(Event::Key(Key::Enter));
    let r = e.model.railings(e.level).unwrap()[0];
    assert_eq!(e.model.railing(r).unwrap().height, 1.1);
}

/// The railing tool in a project with the railing type `name`, `height` high.
fn railing_with(name: &str, height: f64) -> (Editor, i64) {
    let mut e = ed();
    let id = e.model.elem_type_add("railing", name).unwrap();
    super::project_types::keep_size(&mut e.model, id, &super::project_types::Size::Railing { height }).unwrap();
    arm(&mut e, Kind::Railing, Lang::En);
    (e, id)
}

/// 3 m in risers of at most 0.15 m are 20, also for the second stair of the type.
#[test]
fn every_stair_of_a_project_type_has_its_steps() {
    let mut e = ed();
    e.model.add_level("L2", 3.0).unwrap();
    let id = e.model.elem_type_add("stair", "S-1").unwrap();
    let size = super::project_types::Size::Stair { width: 1.1, max_riser: 0.15, tread: Some(0.31) };
    super::project_types::keep_size(&mut e.model, id, &size).unwrap();
    arm(&mut e, Kind::Stair, Lang::En);
    e.model_tool_mut().unwrap().take_type("S-1", Some(id));
    for y in [0.0, 10.0] {
        click(&mut e, 0.0, y);
        click(&mut e, 8.0, y);
    }
    let made = e.model.stairs(e.level).unwrap();
    assert_eq!(made.len(), 2, "{:?}", e.status);
    for s in made {
        let l = e.model.stair_layout(s).unwrap();
        assert_eq!(l.risers, 20);
        assert!((l.tread - 0.31).abs() < 1e-9, "{}", l.tread);
    }
}

#[test]
fn a_number_in_the_name_of_a_project_railing_is_not_its_height() {
    let (mut e, id) = railing_with("Guard 2", 1.07);
    e.model_tool_mut().unwrap().take_type("Guard 2", Some(id));
    for h in [1.07, 1.2] {
        // the height of the type, then another one typed for the next railing
        e.model_tool_mut().unwrap().opts.height = h;
        bar(&mut e);
        let a = e.model_tool().unwrap();
        assert_eq!((a.type_name(), a.opts.height, a.pick().id), ("Guard 2", h, Some(id)));
        assert_eq!(a.types, ["Railing 900", "Railing 1100", "Guard 2"]);
    }
}

#[test]
fn a_typed_railing_height_never_picks_a_project_type_by_its_name() {
    let (mut e, _) = railing_with("Guard 1250", 1.0);
    e.model_tool_mut().unwrap().opts.height = 1.25;
    bar(&mut e);
    let a = e.model_tool().unwrap();
    assert_eq!((a.type_name(), a.opts.height, a.pick().id), ("Railing 1250", 1.25, None));
    assert_eq!(a.types, ["Railing 900", "Railing 1100", "Guard 1250", "Railing 1250"]);
    // one of the tool's own names in the project counts only with its real height; the list never
    // names another height than the one in use
    for (height, want, n) in [(1.1, "Railing 1100", 2), (1.0, "Railing (2) 1100", 3)] {
        let (mut e, _) = railing_with("Railing 1100", height);
        e.model_tool_mut().unwrap().opts.height = 1.1;
        for _ in 0..3 {
            bar(&mut e);
        }
        let a = e.model_tool().unwrap();
        assert_eq!((a.type_name(), a.opts.height, a.types.len()), (want, 1.1, n));
    }
}

/// The ribbon's list chooses outside the option bar.
#[test]
fn a_railing_size_chosen_in_the_ribbon_stays_chosen() {
    let mut e = ed();
    arm(&mut e, Kind::Railing, Lang::En);
    for (name, h) in [("Railing 1100", 1.1), ("Railing 900", 0.9)] {
        e.model_tool_mut().unwrap().take_type(name, None);
        bar(&mut e);
        let a = e.model_tool().unwrap();
        assert_eq!((a.type_name(), a.opts.height), (name, h));
    }
}

#[test]
fn railing_pick_a_ramp_and_a_floor_edge_and_they_follow() {
    use ddc_model::{RailingHost, RampSpec, SlabSpec};
    let mut e = ed();
    let (lv, st) = (e.level, {
        let layer = ddc_model::LayerSpec { material: "c".into(), thickness: 0.2 };
        e.model.add_slab_type("floor of the test", &[layer]).unwrap()
    });
    let mut s = RampSpec::new(lv, None, vec![(0.0, 10.0), (8.0, 10.0)]);
    s.top_offset = 0.5;
    e.model.fit_ramp(&mut s).unwrap();
    let ramp = e.model.add_ramp(&s).unwrap();
    let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    let slab = e.model.add_slab(&SlabSpec { level: lv, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
    e.reload().unwrap();
    arm(&mut e, Kind::Railing, Lang::En);
    e.model_tool_mut().unwrap().opts.pick = true;
    click(&mut e, 3.0, 2.0);
    assert_eq!(count(&e, "railing"), 0, "the middle of a floor is no edge");
    click(&mut e, 4.0, 10.1);
    assert_eq!(e.model.railings_on("ramp", ramp).unwrap().len(), 2, "both edges of the ramp");
    click(&mut e, 4.0, 10.1);
    assert_eq!(e.model.railings_on("ramp", ramp).unwrap().len(), 2, "picked again: nothing doubled");
    let first = e.model.railings_on("ramp", ramp).unwrap()[0];
    e.model.delete_railing(first).unwrap();
    e.reload().unwrap();
    click(&mut e, 4.0, 10.1);
    assert_eq!(e.model.railings_on("ramp", ramp).unwrap().len(), 2, "only the missing side comes back");
    click(&mut e, 3.0, 0.1);
    let on = e.model.railings_on("slab", slab).unwrap();
    assert_eq!(on.len(), 1, "the edge clicked");
    let y = |e: &Editor| e.model.railing_path(on[0]).unwrap().iter().map(|p| p.1).fold(f64::MIN, f64::max);
    assert!((y(&e) - 0.05).abs() < 1e-9 && e.model.railing_path(on[0]).unwrap().len() == 2);
    e.set_mode(Mode::Select);
    e.model.set_slab_boundary(slab, &[(0.0, -2.0), (6.0, -2.0), (6.0, 4.0), (0.0, 4.0)], &[]).unwrap();
    assert!((y(&e) + 1.95).abs() < 1e-9);
    assert!(matches!(e.model.railing(on[0]).unwrap().host, RailingHost::Edge(_)));
}

#[test]
fn shaft_sketch_backspace_and_ctrl_z_point() {
    let mut e = ed();
    arm(&mut e, Kind::Shaft, Lang::Ru);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 2.0, 0.0);
    click(&mut e, 9.0, 9.0);
    e.handle(Event::Key(Key::Backspace));
    e.undo(); // Ctrl+Z in a chain — the last point
    assert_eq!(e.model_tool().unwrap().pts.len(), 1);
    click(&mut e, 2.0, 0.0);
    click(&mut e, 2.0, 2.0);
    click(&mut e, 0.0, 2.0);
    e.handle(Event::Key(Key::Enter));
    assert_eq!(count(&e, "shaft"), 1);
    assert_eq!(e.model.shaft_ring(1).unwrap().len(), 4);
    undo_redo(&mut e, "shaft", 1);
}

#[test]
fn grids_autonumber_and_refplane() {
    let mut e = ed();
    arm(&mut e, Kind::Grid, Lang::Ru);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 0.0, 8.0);
    click(&mut e, 5.0, 0.0);
    click(&mut e, 5.0, 8.0);
    let names: Vec<String> = e
        .model
        .grids()
        .unwrap()
        .into_iter()
        .map(|g| g.name)
        .collect();
    assert_eq!(names, vec!["1", "2"]);
    // a horizontal grid line gets a letter (Russian project: Cyrillic capital A)
    click(&mut e, 0.0, -3.0);
    click(&mut e, 8.0, -3.0);
    let last = e.model.grids().unwrap().pop().unwrap().name;
    assert_eq!(last, "\u{410}");
    arm(&mut e, Kind::RefPlane, Lang::Ru);
    click(&mut e, -2.0, 3.0);
    click(&mut e, 8.0, 3.0);
    assert_eq!(e.model.ref_planes().unwrap().len(), 1);
    // snap to the intersection of a grid line and a plane
    arm(&mut e, Kind::Column, Lang::Ru);
    e.tool.radius = 0.3;
    click(&mut e, 5.1, 3.1);
    let c = e.model.column(1).unwrap();
    assert!(
        (c.at.0 - 5.0).abs() < 1e-9 && (c.at.1 - 3.0).abs() < 1e-9,
        "snapped to ✕"
    );
}

#[test]
fn a_reference_plane_never_takes_the_name_of_another() {
    let mut e = ed();
    arm(&mut e, Kind::RefPlane, Lang::En);
    for x in [0.0, 5.0, 10.0] {
        if x == 10.0 {
            let first = e.model.ref_planes().unwrap()[0].0;
            e.model.delete_ref_plane(first).unwrap();
        }
        click(&mut e, x, 0.0);
        click(&mut e, x, 8.0);
    }
    let names: Vec<String> =
        e.model.ref_planes().unwrap().iter().map(|p| e.model.ref_plane(p.0).unwrap().0).collect();
    assert_eq!(names.len(), 2);
    assert_ne!(names[0], names[1]);
}

/// On a curved wall the component stands on the face the point is on, not beside the chord; on a
/// wall drawn by its face it stands on the faces, not inside the wall.
#[test]
fn a_wall_component_stands_on_the_face_of_any_wall() {
    use super::component::{spec_for_def, HostHint};
    use ddc_geom::arc::ArcAxis;
    let def = ddc_model::library_sources()
        .into_iter()
        .find(|s| ddc_geom::component::Family::parse(s).is_ok_and(|f| f.hosting == ddc_geom::component::Hosting::Wall));
    let def = def.expect("a wall-hosted family");
    let fam = ddc_geom::component::Family::parse(def).unwrap().name;
    let mut e = ed();
    let t = e.types[0].thickness();
    let mut s = ddc_model::WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level: e.level, base_offset: 0.0, height: 3.0, wall_type: e.types[0].id, offset0: None };
    let bulge = 0.5;
    e.model.add_arc_wall(&s, bulge).unwrap();
    (s.a, s.b, s.offset0) = ((0.0, 20.0), (6.0, 20.0), Some(0.0));
    e.model.add_wall(&s).unwrap();
    e.reload().unwrap();
    let spec = |q| spec_for_def(&e, e.level, 0.0, q, &fam, HostHint::Auto, Some(def)).unwrap();
    let ax = ArcAxis::new(v2(0.0, 0.0), v2(6.0, 0.0), bulge, ddc_geom::Tol::default()).unwrap();
    let along = ax.length() * 0.3;
    let (p, u) = (ax.point_at(along), ax.tangent_at(along));
    let n = v2(-u.y, u.x);
    for side in [1.0, -1.0] {
        let c = spec(p + n * (side * t * 0.6));
        assert!((c.at.0 - along).abs() < 1e-6, "along the arc: {} for {along}", c.at.0);
        assert!((c.at.1 - side * t / 2.0).abs() < 1e-9, "on the face of side {side}: {}", c.at.1);
    }
    // the wall lies between its axis and `t` to the left of it
    assert!((spec(v2(2.0, 20.0 + t * 1.1)).at.1 - t).abs() < 1e-9);
    assert!(spec(v2(2.0, 20.0 + t * 0.1)).at.1.abs() < 1e-9);
}

#[test]
fn component_from_library() {
    let mut e = ed();
    arm(&mut e, Kind::Component, Lang::Ru);
    let a = e.model_tool().unwrap();
    assert!(!a.types.is_empty(), "library has types");
    let free = a
        .types
        .iter()
        .position(|t| {
            let fam = t.split(" : ").next().unwrap();
            ddc_model::library()
                .unwrap()
                .iter()
                .any(|f| f.name == fam && f.hosting == ddc_geom::component::Hosting::Floor)
        })
        .expect("a free-standing family");
    e.model_tool_mut().unwrap().opts.ty = free;
    click(&mut e, 3.0, 3.0);
    assert_eq!(count(&e, "comp"), 1);
    click(&mut e, 5.0, 3.0);
    assert_eq!(count(&e, "comp"), 2);
    e.set_mode(Mode::Select);
    e.undo();
    assert_eq!(count(&e, "comp"), 1);
    e.undo();
    assert_eq!(count(&e, "comp"), 0);
    assert_eq!(
        count(&e, "comp_family"),
        0,
        "family load undone with first placement"
    );
}

#[test]
fn mep_terminal_connects_and_one_undo_removes_it() {
    let mut e = ed();
    arm(&mut e, Kind::Duct, Lang::Ru);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 8.0, 0.0);
    e.handle(Event::Key(Key::Enter));
    let sys = e.model.mep_systems().unwrap()[0].id;
    e.set_mode(Mode::Select);
    arm(&mut e, Kind::Terminal, Lang::Ru);
    e.model_tool_mut().unwrap().mep.system = Some(sys);
    click(&mut e, 4.0, 3.0);
    assert_eq!(count(&e, "mep_run"), 2);
    assert_eq!(count(&e, "comp"), 1);
    assert_eq!(count(&e, "mep_port"), 1);
    e.set_mode(Mode::Select);
    e.undo();
    assert_eq!(count(&e, "mep_run"), 1);
    assert_eq!(count(&e, "comp"), 0);
    assert_eq!(count(&e, "mep_port"), 0);
}

#[test]
fn mep_runs_duct_pipe_tray_with_fittings() {
    for (k, sys) in [
        (Kind::Duct, "tools_sys_duct"),
        (Kind::Pipe, "tools_sys_pipe"),
        (Kind::Tray, "tools_sys_tray"),
    ] {
        let mut e = ed();
        arm(&mut e, k, Lang::Ru);
        click(&mut e, 0.0, 0.0);
        click(&mut e, 5.0, 0.0);
        click(&mut e, 5.0, 4.0);
        e.handle(Event::Key(Key::Enter));
        assert_eq!(count(&e, "mep_run"), 1, "{k:?}");
        let s = e.model.mep_systems().unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].name, crate::app2_fx::fx(sys));
        let net = e.model.mep_network(None).unwrap();
        assert!(net.fittings.len() >= 1, "{k:?}: elbow at the bend");
        let run = e.model.mep_run(e.model.mep_runs(None).unwrap()[0]).unwrap();
        assert!((run.points[0].2 - e.model_tool().unwrap().opts.z).abs() < 1e-9);
        e.set_mode(Mode::Select);
        e.undo();
        assert_eq!(count(&e, "mep_run"), 0);
        assert!(
            e.model.mep_systems().unwrap().is_empty(),
            "system created in the same record"
        );
    }
}

fn draw_line(e: &mut Editor) {
    draw_line_at(e, 0.0);
}

fn draw_line_at(e: &mut Editor, y: f64) {
    click(e, 0.0, y);
    click(e, 6.0, y);
    e.handle(Event::Key(Key::Enter));
}

#[test]
fn mep_run_goes_into_the_picked_custom_system() {
    let mut e = ed();
    let sys = e
        .model
        .add_mep_system("Custom exhaust", ddc_model::SystemKind::ExhaustAir)
        .unwrap();
    let wrong = e
        .model
        .add_mep_system("Water", ddc_model::SystemKind::ColdWater)
        .unwrap();
    arm(&mut e, Kind::Duct, Lang::En);
    e.model_tool_mut().unwrap().mep.system = Some(sys);
    draw_line(&mut e);
    let run = e.model.mep_run(e.model.mep_runs(None).unwrap()[0]).unwrap();
    assert_eq!(run.system, sys);
    assert_eq!(e.model.mep_systems().unwrap().len(), 2, "no extra system");
    // a system of another domain is ignored: the default one is created instead
    e.set_mode(Mode::Select);
    arm(&mut e, Kind::Duct, Lang::En);
    e.model_tool_mut().unwrap().mep.system = Some(wrong);
    // away from the first run: a line that starts on a run's end joins it
    draw_line_at(&mut e, 10.0);
    let runs = e.model.mep_runs(None).unwrap();
    assert_eq!(runs.len(), 2);
    assert_ne!(e.model.mep_run(runs[1]).unwrap().system, wrong);
    e.set_mode(Mode::Select);
    e.undo();
    assert_eq!(count(&e, "mep_run"), 1);
}

#[test]
fn mep_round_duct_and_pipe_material_are_drawn() {
    let mut e = ed();
    arm(&mut e, Kind::Duct, Lang::En);
    {
        let o = &mut e.model_tool_mut().unwrap().opts;
        o.duct_round = true;
        o.width = 0.315;
    }
    draw_line(&mut e);
    let r = e.model.mep_run(e.model.mep_runs(None).unwrap()[0]).unwrap();
    assert_eq!(r.section.shape, ddc_model::MepShape::Round { d: 0.315 });
    e.set_mode(Mode::Select);
    arm(&mut e, Kind::Pipe, Lang::En);
    {
        let o = &mut e.model_tool_mut().unwrap().opts;
        o.pipe_mat = 1;
        o.dn = 25;
    }
    draw_line(&mut e);
    let runs = e.model.mep_runs(None).unwrap();
    let p = e.model.mep_run(runs[1]).unwrap();
    assert_eq!(p.material, Some(ddc_model::PipeMaterial::Copper));
    assert_eq!(p.dn, Some(25));
}

#[test]
fn temp_dim_click_value_moves_point() {
    let mut e = ed();
    arm(&mut e, Kind::Grid, Lang::Ru);
    click(&mut e, 0.0, -5.0);
    click(&mut e, 0.0, 5.0);
    arm(&mut e, Kind::Column, Lang::Ru);
    e.handle(Event::Move(v2(1.3, 2.0)));
    let a = e.model_tool().unwrap();
    assert!(
        (a.dims[0].value - 1.3).abs() < 1e-9,
        "distance to the grid axis"
    );
    e.model_tool_mut().unwrap().edit = Some(0);
    typed(&mut e, "2500");
    let c = e.model.column(1).unwrap();
    assert!((c.at.0 - 2.5).abs() < 1e-9 && (c.at.1 - 2.0).abs() < 1e-9);
}

#[test]
fn commands_registered_and_arm() {
    for k in Kind::ALL {
        assert!(!k.commands().is_empty());
        let mut e = ed();
        arm(&mut e, k, Lang::En);
        assert_eq!(e.model_tool().unwrap().kind, k);
        assert!(
            !e.model_tool().unwrap().hint().starts_with("hint."),
            "{k:?}"
        );
        e.set_mode(Mode::Rect);
        assert!(e.model_tool().is_none(), "switching tools disarms");
    }
}

/// Every key the model tool sources ask for exists in ru and en (no raw keys).
#[test]
fn lane_a_keys_resolve_ru_en() {
    let srcs = [
        include_str!("mod_arch.rs"),
        include_str!("ui.rs"),
        include_str!("column.rs"),
        include_str!("ceiling.rs"),
        include_str!("railing.rs"),
        include_str!("component.rs"),
        include_str!("refplane.rs"),
        include_str!("stair.rs"),
    ];
    let mut keys: Vec<String> = vec![];
    for s in srcs {
        for pat in ["t(\"", "tf(\""] {
            for part in s.split(pat).skip(1) {
                let k = part.split('"').next().unwrap();
                // `split(" : ")` also ends at t(" — the keys contain a dot
                if k.contains('.') && !k.contains(' ') {
                    keys.push(k.to_string());
                }
            }
        }
    }
    for k in Kind::ALL {
        keys.push(format!("tool.{}", k.key()));
    }
    for k in ["opt.just.center", "opt.just.left", "opt.just.right"] {
        keys.push(k.into());
    }
    for lang in [Lang::Ru, Lang::En] {
        let c = ddc_ui::i18n::Catalog::new(lang);
        for k in &keys {
            assert!(c.table(lang).contains_key(k), "{lang:?}: missing {k}");
        }
    }
}

fn stair_ed(lang: Lang, shape: u8) -> Editor {
    let mut e = ed();
    e.model.add_level("L2", 3.0).unwrap();
    arm(&mut e, Kind::Stair, lang);
    e.model_tool_mut().unwrap().opts.stair_shape = shape;
    e
}

fn stair_shape(e: &Editor) -> ddc_geom::stair::Shape {
    let id: i64 = e
        .model
        .sql()
        .query_row("SELECT id FROM stair", [], |r| r.get(0))
        .unwrap();
    e.model.stair(id).unwrap().shape
}

#[test]
fn stair_tool_l_shape_three_clicks() {
    let mut e = stair_ed(Lang::En, 1);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 0.0, 2.0);
    assert_eq!(e.model_tool().unwrap().pts.len(), 2);
    assert_eq!(count(&e, "stair"), 0);
    click(&mut e, -3.0, 2.0);
    assert_eq!(count(&e, "stair"), 1);
    assert!(matches!(
        stair_shape(&e),
        ddc_geom::stair::Shape::L { left: true, first: Some(_) }
    ));
    assert_eq!(count(&e, "railing"), 2);
    // Esc steps back one click
    arm(&mut e, Kind::Stair, Lang::En);
    e.model_tool_mut().unwrap().opts.stair_shape = 1;
    click(&mut e, 10.0, 0.0);
    click(&mut e, 10.0, 2.0);
    e.handle(Event::Key(Key::Escape));
    assert_eq!(e.model_tool().unwrap().pts.len(), 1);
}

#[test]
fn stair_tool_u_shape_gap() {
    let mut e = stair_ed(Lang::En, 2);
    e.model_tool_mut().unwrap().opts.gap = 0.3;
    click(&mut e, 0.0, 0.0);
    click(&mut e, 0.0, 2.0);
    click(&mut e, 3.0, 2.0);
    assert_eq!(count(&e, "stair"), 1);
    match stair_shape(&e) {
        ddc_geom::stair::Shape::U { left, gap, .. } => {
            assert!(!left);
            assert!((gap - 0.3).abs() < 1e-9);
        }
        s => panic!("not U: {s:?}"),
    }
}

#[test]
fn stair_tool_straight_unchanged() {
    let mut e = stair_ed(Lang::En, 0);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 0.0, 5.0);
    assert_eq!(count(&e, "stair"), 1);
    assert_eq!(stair_shape(&e), ddc_geom::stair::Shape::Straight);
}

/// 3.0 m: 16 risers are 0.1875 m, 2R + 0.28 = 0.655 m is too much, so the tread is 0.255 m;
/// 18 risers are 0.1667 m and keep the tread of 0.28 m.
#[test]
fn the_riser_count_is_chosen_before_the_stair_is_drawn() {
    for (n, tread) in [(16, 0.255), (18, 0.28)] {
        let mut e = stair_ed(Lang::En, 0);
        let a = e.model_tool_mut().unwrap();
        assert_eq!(super::stair::count(a, 0.0).1, 17);
        let (lo, hi) = super::stair::riser_counts(3.0, 17);
        assert!(lo == 13 && hi == 30, "{lo} {hi}");
        super::stair::set_risers(&mut a.opts, 3.0, n, 0.28);
        assert_eq!(super::stair::count(a, 0.0).1, n);
        bar(&mut e);
        click(&mut e, 0.0, 0.0);
        click(&mut e, 0.0, 5.0);
        let id = e.model.stairs(e.level).unwrap()[0];
        let q = e.model.stair_quantities(id).unwrap();
        assert_eq!(q.risers, n);
        assert!((q.tread - tread).abs() < 1e-9 && (q.riser - 3.0 / n as f64).abs() < 1e-9, "{q:?}");
    }
}

/// 13 risers over 3 m are 231 mm high and leave 630 - 2 x 230.8 = 168 mm of tread.
#[test]
fn a_riser_count_is_for_one_stair_and_a_narrow_tread_is_said() {
    let text = |e: &Editor| super::stair::steps_text(e.model_tool().unwrap(), 3.0, crate::units::Units::Metric);
    for shape in [0, 2] {
        let mut e = stair_ed(Lang::En, shape);
        assert!(text(&e).0.contains("176") && text(&e).0.ends_with("280") && !text(&e).1, "{:?}", text(&e));
        super::stair::set_risers(&mut e.model_tool_mut().unwrap().opts, 3.0, 13, 0.28);
        let (t, narrow) = text(&e);
        assert!(narrow && t.contains("231") && t.ends_with("168 < 280"), "{t}");
        bar(&mut e);
        for x in [0.0, 10.0] {
            click(&mut e, x, 0.0);
            click(&mut e, x, if shape == 0 { 5.0 } else { 1.0 });
            if shape == 2 {
                click(&mut e, x + 3.0, 1.0);
            }
        }
        let ids = e.model.stairs(e.level).unwrap();
        let n: Vec<usize> = ids.iter().map(|i| e.model.stair_quantities(*i).unwrap().risers).collect();
        assert_eq!(n, [13, 17], "shape {shape}: the second stair is as usual");
        assert!(!text(&e).1);
    }
}

/// 3 m at 50 % along y: higher than 0.8 m from y = 1.6; the floor ends at y = 3, where the ramp is
/// 1.5 m high and 1.3 m are left under 2.8 m.
#[test]
fn the_low_place_over_a_ramp_is_shown_before_the_click() {
    let mut e = ed();
    let l2 = e.model.add_level("Floor 2", 3.0).unwrap();
    let layers = [ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.2 }];
    let st = e.model.add_slab_type("S200", &layers).unwrap();
    let outer = vec![(-5.0, -1.0), (5.0, -1.0), (5.0, 3.0), (-5.0, 3.0)];
    e.model.add_slab(&ddc_model::SlabSpec { level: l2, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
    arm(&mut e, Kind::Ramp, Lang::En);
    let o = &mut e.model_tool_mut().unwrap().opts;
    (o.slope, o.max_run, o.to_top) = (50.0, 20.0, true);
    click(&mut e, 0.0, 0.0);
    e.handle(Event::Move(v2(0.0, 6.0)));
    let a = e.model_tool().unwrap();
    let low = super::low_heads(&e, a, a.cur);
    assert_eq!(low.len(), 1);
    let y = |f: fn(f64, f64) -> f64| low[0].ring.iter().map(|p| p.y).reduce(f).unwrap();
    assert!((y(f64::min) - 1.6).abs() < 1e-5 && (y(f64::max) - 3.0).abs() < 1e-5, "{low:?}");
    let t = super::ui::low_head_text(&low[0], a, crate::units::Units::Metric);
    assert!(t.contains("1300") && t.starts_with("Headroom"), "{t}");
}

/// Each view asks at each repaint: the answer is found once for a draft and a state of the model.
#[test]
fn the_low_places_are_found_again_only_for_another_draft_or_model() {
    let mut e = ed();
    let l2 = e.model.add_level("Floor 2", 3.0).unwrap();
    let layers = [ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.2 }];
    let ty = e.model.add_slab_type("S200", &layers).unwrap();
    let outer = vec![(-9.0, -9.0), (9.0, -9.0), (9.0, 9.0), (-9.0, 9.0)];
    let slab = e.model.add_slab(&ddc_model::SlabSpec { level: l2, slab_type: ty, offset: 0.0, outer, holes: vec![] }).unwrap();
    arm(&mut e, Kind::Stair, Lang::En);
    click(&mut e, 0.0, 0.0);
    e.handle(Event::Move(v2(0.0, 5.0)));
    let low = |e: &Editor| {
        let a = e.model_tool().unwrap();
        super::low_heads(e, a, a.cur)
    };
    let was = low(&e);
    assert_eq!(was.len(), 1);
    assert!(std::sync::Arc::ptr_eq(&was, &low(&e)), "the same draft over the same model");
    e.handle(Event::Move(v2(5.0, 0.0)));
    let turned = low(&e);
    assert!(turned[0].ring.iter().all(|p| p.x > 0.5), "along x now: {turned:?}");
    e.model.delete_slab(slab).unwrap();
    assert!(low(&e).is_empty(), "the floor is gone");
}

/// 3.0 m in 17 risers with treads of 0.28 m: 16 treads, 4.48 m from the first click.
#[test]
fn space_turns_a_straight_stair_round_in_its_place() {
    for (spaces, at, angle) in [(0, 0.0, 90.0_f64), (1, 4.48, -90.0), (2, 0.0, 90.0)] {
        let mut e = stair_ed(Lang::En, 0);
        click(&mut e, 0.0, 0.0);
        e.handle(Event::Move(v2(0.0, 5.0)));
        (0..spaces).for_each(|_| e.handle(Event::Char(' ')));
        click(&mut e, 0.0, 5.0);
        let id = e.model.stairs(e.level).unwrap()[0];
        let s = e.model.stair(id).unwrap();
        assert!(s.origin.0.abs() < 1e-9 && (s.origin.1 - at).abs() < 1e-9, "{spaces}: {:?}", s.origin);
        assert!((s.angle - angle.to_radians()).abs() < 1e-9, "{spaces}: {}", s.angle);
    }
}

#[test]
fn stair_tool_l_too_short_flight_refused() {
    let mut e = stair_ed(Lang::En, 1);
    click(&mut e, 0.0, 0.0);
    // 0.25 m: past the 0.15 m snap radius of the first point (0.1 m snapped onto it), one riser
    click(&mut e, 0.0, 0.25);
    assert_eq!(e.model_tool().unwrap().pts.len(), 1, "corner not accepted");
    let st = e.status.as_deref().unwrap_or("");
    assert!(st.contains("at least 2 risers"), "{st}");
    assert_eq!(count(&e, "stair"), 0);
}

#[test]
fn stair_tool_l_one_undo_removes_stair_and_railings() {
    let mut e = stair_ed(Lang::En, 1);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 0.0, 2.0);
    click(&mut e, 3.0, 2.0);
    assert_eq!(count(&e, "stair"), 1);
    assert!(count(&e, "railing") > 0);
    e.set_mode(Mode::Select);
    e.undo();
    assert_eq!(count(&e, "stair"), 0);
    assert_eq!(count(&e, "railing"), 0);
}

#[test]
fn stair_hints_exist_in_both_langs_and_mention_point_removal() {
    for k in ["hint.stair.first", "hint.stair.end", "hint.stair.corner", "hint.stair.side"] {
        let en = crate::tr_in(Lang::En, k, &[]);
        let ru = crate::tr_in(Lang::Ru, k, &[]);
        assert_ne!(en, k, "{k} missing in en");
        assert_ne!(ru, k, "{k} missing in ru");
        assert_ne!(en, ru, "{k} not translated");
        assert!(!en.contains("— cancel") || en.contains("no points"), "{k}: {en}");
    }
}

#[test]
fn grid_typed_length_is_exact() {
    let mut e = ed();
    arm(&mut e, Kind::Grid, Lang::En);
    click(&mut e, 0.0, 0.0);
    e.handle(Event::Move(v2(0.0, 2.0)));
    typed(&mut e, "3000");
    let g = e.model.grids().unwrap().pop().expect("grid added");
    let (a, b) = (g.spec.a, g.spec.b);
    let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    assert!((len - 3.0).abs() < 1e-9, "grid length {len}");
}

#[test]
fn slab_and_floor_typed_length_set_the_corner() {
    for kind in [Kind::Floor, Kind::StructSlab] {
        let mut e = ed();
        arm(&mut e, kind, Lang::En);
        click(&mut e, 0.0, 0.0);
        e.handle(Event::Move(v2(1.0, 0.0)));
        typed(&mut e, "3000");
        let a = e.model_tool().unwrap();
        assert_eq!(a.pts.len(), 2, "{kind:?}");
        assert!((a.pts[1] - v2(3.0, 0.0)).len() < 1e-9, "{kind:?} {:?}", a.pts);
    }
}

#[test]
fn a_plan_run_takes_the_size_of_the_run_it_starts_on_for_that_run_only() {
    let mut e = ed();
    arm(&mut e, Kind::Duct, Lang::En);
    (e.model_tool_mut().unwrap().opts.width, e.model_tool_mut().unwrap().opts.depth) = (0.8, 0.35);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 12.0, 0.0);
    e.handle(Event::Key(Key::Enter));
    let main = e.model.mep_runs(None).unwrap()[0];
    e.model_tool_mut().unwrap().opts.width = 0.3;
    for (chosen, x, y) in [(None, 3.0, 4.0), (Some(0.5), 8.0, -4.0)] {
        click(&mut e, x, 0.0);
        let a = e.model_tool_mut().unwrap();
        assert_eq!((a.opts.width, a.opts.depth), (0.8, 0.35), "the bar shows the size taken");
        assert!(a.mep.lends(), "a taken size is not remembered");
        if let Some(w) = chosen {
            a.opts.width = w;
        }
        click(&mut e, x, y);
        e.handle(Event::Key(Key::Enter));
        let id = e.model.mep_runs(None).unwrap().into_iter().max().unwrap();
        assert_ne!(id, main, "{:?}", e.status);
        let w = e.model.mep_run(id).unwrap().section.shape.wh().0;
        assert!((w - chosen.unwrap_or(0.8)).abs() < 1e-9, "written {w}");
        let a = e.model_tool().unwrap();
        assert!((a.opts.width - chosen.unwrap_or(0.3)).abs() < 1e-9, "the next run starts with {}", a.opts.width);
        assert!(!a.mep.lends());
        e.model_tool_mut().unwrap().opts.width = 0.3;
    }
    // the start taken back gives the own size back
    click(&mut e, 10.0, 0.0);
    assert_eq!(e.model_tool().unwrap().opts.width, 0.8);
    e.handle(Event::Key(Key::Backspace));
    assert_eq!(e.model_tool().unwrap().opts.width, 0.3);
}

fn run_points(e: &Editor, id: i64) -> Vec<(f64, f64, f64)> {
    let z = e.elevation;
    let r = |v: f64| (v * 1e6).round() / 1e6;
    e.model.mep_run(id).unwrap().points.iter().map(|p| (r(p.0), r(p.1), r(p.2 - z))).collect()
}

#[test]
fn an_elevation_set_between_two_points_of_a_plan_run_is_a_riser() {
    let mut e = ed();
    arm(&mut e, Kind::Duct, Lang::En);
    e.model_tool_mut().unwrap().opts.z = 2.5;
    click(&mut e, 0.0, 0.0);
    click(&mut e, 5.0, 0.0);
    e.model_tool_mut().unwrap().opts.z = 4.0;
    e.handle(Event::Move(v2(5.0, 6.0)));
    let z = e.elevation;
    let drawn = e.preview_prims().0.into_iter().find_map(|p| match p {
        crate::interact::Prim::Polyline { pts, .. } => Some(pts.iter().map(|p| p.z - z).collect::<Vec<_>>()),
        _ => None,
    });
    assert_eq!(drawn, Some(vec![2.5, 2.5, 4.0, 4.0]), "the draft shows the riser");
    click(&mut e, 5.0, 6.0);
    e.handle(Event::Key(Key::Enter));
    let runs = e.model.mep_runs(None).unwrap();
    assert_eq!(runs.len(), 1, "one run: {:?}", e.status);
    let want = vec![(0.0, 0.0, 2.5), (5.0, 0.0, 2.5), (5.0, 0.0, 4.0), (5.0, 6.0, 4.0)];
    assert_eq!(run_points(&e, runs[0]), want);
    assert_eq!(e.model.mep_network(None).unwrap().fittings.len(), 2, "an elbow at each end of the riser");
    e.set_mode(Mode::Select);
    e.undo();
    assert!(e.model.mep_runs(None).unwrap().is_empty(), "one undo step");
}

#[test]
fn a_plan_run_leaves_its_start_run_with_a_riser_and_ends_with_one() {
    let mut e = ed();
    arm(&mut e, Kind::Pipe, Lang::En);
    e.model_tool_mut().unwrap().opts.z = 1.0;
    draw_line(&mut e);
    e.model_tool_mut().unwrap().opts.z = 3.0;
    // the end of the first run lends its 1 m, then the pipe rises to 2.5 m
    click(&mut e, 6.0, 0.0);
    let a = e.model_tool_mut().unwrap();
    assert!((a.opts.z - 1.0).abs() < 1e-9, "the bar shows the elevation taken");
    a.opts.z = 2.5;
    click(&mut e, 6.0, 4.0);
    e.model_tool_mut().unwrap().opts.z = 0.5;
    e.handle(Event::Key(Key::Enter));
    let id = e.model.mep_runs(None).unwrap().into_iter().max().unwrap();
    let want = vec![(6.0, 0.0, 1.0), (6.0, 0.0, 2.5), (6.0, 4.0, 2.5), (6.0, 4.0, 0.5)];
    assert_eq!(run_points(&e, id), want, "{:?}", e.status);
    // an elevation only lent is given back
    e.model_tool_mut().unwrap().opts.z = 3.0;
    click(&mut e, 0.0, 0.0);
    assert!((e.model_tool().unwrap().opts.z - 1.0).abs() < 1e-9);
    e.handle(Event::Key(Key::Backspace));
    assert!((e.model_tool().unwrap().opts.z - 3.0).abs() < 1e-9);
    // a riser alone: one point and another elevation
    click(&mut e, 12.0, 0.0);
    e.model_tool_mut().unwrap().opts.z = 5.0;
    e.handle(Event::Key(Key::Enter));
    let id = e.model.mep_runs(None).unwrap().into_iter().max().unwrap();
    assert_eq!(run_points(&e, id), vec![(12.0, 0.0, 3.0), (12.0, 0.0, 5.0)], "{:?}", e.status);
}

#[test]
fn a_beam_takes_the_elevation_set_before_each_of_its_ends() {
    let mut e = ed();
    arm(&mut e, Kind::Beam, Lang::En);
    let a = e.model_tool_mut().unwrap();
    (a.opts.z, a.opts.chain) = (3.0, true);
    click(&mut e, 0.0, 0.0);
    e.model_tool_mut().unwrap().opts.z = 4.5;
    e.handle(Event::Move(v2(4.0, 0.0)));
    assert_eq!(super::structx::heights(e.model_tool().unwrap()), Some((3.0, 4.5)), "the draft");
    click(&mut e, 4.0, 0.0);
    // the chain goes on at the height it reached
    click(&mut e, 8.0, 0.0);
    let ends = |e: &Editor| {
        let mut st = e.model.sql().prepare("SELECT ax, az, bx, bz FROM beam ORDER BY id").unwrap();
        let rows = st.query_map([], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?])).unwrap();
        rows.map(|r| r.unwrap()).collect::<Vec<[f64; 4]>>()
    };
    assert_eq!(ends(&e), [[0.0, 3.0, 4.0, 4.5], [4.0, 4.5, 8.0, 4.5]], "{:?}", e.status);
    // turned round, each point keeps its height
    e.set_mode(Mode::Select);
    arm(&mut e, Kind::Beam, Lang::En);
    e.model_tool_mut().unwrap().opts.z = 3.0;
    click(&mut e, 0.0, 5.0);
    let a = e.model_tool_mut().unwrap();
    (a.opts.z, a.flip) = (4.5, true);
    click(&mut e, 4.0, 5.0);
    assert_eq!(ends(&e)[2], [4.0, 4.5, 0.0, 3.0]);
}

/// The status line says before the second click what the changed elevation builds, and one press
/// lifts the whole beam instead.
#[test]
fn a_beam_says_its_slope_before_the_second_click_and_can_be_lifted_whole() {
    let mut e = ed();
    arm(&mut e, Kind::Beam, Lang::En);
    let a = e.model_tool_mut().unwrap();
    (a.opts.z, a.opts.chain) = (3.0, false);
    click(&mut e, 0.0, 0.0);
    e.handle(Event::Move(v2(4.0, 0.0)));
    assert_eq!(super::rise::text(&e), None, "level");
    assert!(!super::rise::can_lift(e.model_tool().unwrap()));
    e.model_tool_mut().unwrap().opts.z = 4.0;
    let cur = v2(4.0, 0.0);
    assert_eq!(super::rise::of(e.model_tool().unwrap(), cur), Some(super::rise::Rise::Slope(3.0, 4.0, 25.0)));
    let len = |z| crate::units::format_length(z, e.tool.units);
    assert_eq!(super::rise::text(&e), Some(format!("from {} to {}, slope {} %", len(3.0), len(4.0), crate::units::fmt_num_lang(25.0, 1, Lang::En))));
    let a = e.model_tool_mut().unwrap();
    assert!(super::rise::can_lift(a));
    super::rise::lift(a);
    assert_eq!(super::structx::heights(a), Some((4.0, 4.0)));
    assert_eq!(super::rise::text(&e), None);
    click(&mut e, 4.0, 0.0);
    // the next beam starts level at the elevation the bar shows
    click(&mut e, 0.0, 5.0);
    e.handle(Event::Move(v2(4.0, 5.0)));
    assert_eq!(super::structx::heights(e.model_tool().unwrap()), Some((4.0, 4.0)));
    let z: (f64, f64) = e.model.sql().query_row("SELECT az, bz FROM beam", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(z, (4.0, 4.0), "{:?}", e.status);
}

#[test]
fn a_run_says_its_riser_before_the_next_click_and_can_be_lifted_whole() {
    use super::rise::{can_lift, lift, of, Rise};
    let mut e = ed();
    arm(&mut e, Kind::Duct, Lang::En);
    let a = e.model_tool_mut().unwrap();
    (a.opts.z, a.opts.slope) = (2.5, 0.0);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 5.0, 0.0);
    let cur = v2(5.0, 6.0);
    e.handle(Event::Move(cur));
    assert_eq!(of(e.model_tool().unwrap(), cur), None);
    e.model_tool_mut().unwrap().opts.z = 4.0;
    assert_eq!(of(e.model_tool().unwrap(), cur), Some(Rise::Riser(2.5, 4.0)));
    assert!(super::rise::text(&e).unwrap().starts_with("riser from "));
    let a = e.model_tool_mut().unwrap();
    assert!(can_lift(a));
    lift(a);
    assert!(!can_lift(a) && of(a, cur).is_none());
    click(&mut e, 5.0, 6.0);
    e.handle(Event::Key(Key::Enter));
    let runs = e.model.mep_runs(None).unwrap();
    assert_eq!(run_points(&e, runs[0]), vec![(0.0, 0.0, 4.0), (5.0, 0.0, 4.0), (5.0, 6.0, 4.0)], "{:?}", e.status);
    // a fall set in the bar: 2 % over 5 m
    e.model_tool_mut().unwrap().opts.slope = 2.0;
    click(&mut e, 0.0, 20.0);
    let Some(Rise::Slope(from, to, pct)) = of(e.model_tool().unwrap(), v2(5.0, 20.0)) else { panic!("a fall") };
    assert!((from - 4.0).abs() < 1e-9 && (to - 3.9).abs() < 1e-9 && pct == 2.0, "{from} {to} {pct}");
}

/// A run that starts on another keeps that joint when it is lifted: the riser stands at it.
#[test]
fn a_lifted_run_stays_on_the_run_it_starts_from() {
    let mut e = ed();
    arm(&mut e, Kind::Pipe, Lang::En);
    let a = e.model_tool_mut().unwrap();
    (a.opts.z, a.opts.slope) = (1.0, 0.0);
    draw_line(&mut e);
    click(&mut e, 6.0, 0.0);
    click(&mut e, 6.0, 4.0);
    let a = e.model_tool_mut().unwrap();
    a.opts.z = 2.5;
    super::rise::lift(a);
    click(&mut e, 10.0, 4.0);
    e.handle(Event::Key(Key::Enter));
    let id = e.model.mep_runs(None).unwrap().into_iter().max().unwrap();
    let want = vec![(6.0, 0.0, 1.0), (6.0, 0.0, 2.5), (6.0, 4.0, 2.5), (10.0, 4.0, 2.5)];
    assert_eq!(run_points(&e, id), want, "{:?}", e.status);
}

/// Ctrl+Z in a chain of beams takes back the last beam only; the chain goes on from its start.
#[test]
fn ctrl_z_in_a_chain_takes_back_the_last_beam_or_line() {
    for (kind, table) in [(Kind::Beam, "beam"), (Kind::RoomSep, "room_sep")] {
        let mut e = ed();
        arm(&mut e, kind, Lang::En);
        for (x, y) in [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0)] {
            click(&mut e, x, y);
        }
        assert_eq!(count(&e, table), 2);
        e.undo();
        assert_eq!((count(&e, table), e.model_tool().unwrap().pts.clone()), (1, vec![v2(4.0, 0.0)]), "{kind:?}");
        click(&mut e, 8.0, 0.0);
        assert_eq!(count(&e, table), 2, "{kind:?}: the chain goes on");
        e.undo();
        e.undo();
        assert_eq!((count(&e, table), e.model_tool().unwrap().pts.clone()), (0, vec![v2(0.0, 0.0)]), "{kind:?}");
        e.undo();
        assert!(e.model_tool().is_some_and(|a| a.pts.is_empty()), "{kind:?}: then the first point");
    }
}

/// An armed tool builds on the level that is open at the click; the outline drawn so far stays.
#[test]
fn an_armed_tool_follows_the_open_level_with_its_points() {
    let mut e = ed();
    let ground = e.level;
    let up = e.model.add_level("Up", 3.0).unwrap();
    e.reload().unwrap();
    arm(&mut e, Kind::Floor, Lang::En);
    e.model_tool_mut().unwrap().opts.pick = false;
    for (x, y) in [(0.0, 0.0), (5.0, 0.0), (5.0, 4.0)] {
        click(&mut e, x, y);
    }
    e.set_level(up);
    assert_eq!(e.model_tool().unwrap().pts.len(), 3);
    click(&mut e, 0.0, 4.0);
    e.handle(Event::Char('c'));
    let level = |e: &Editor, t: &str| e.model.sql().query_row(&format!("SELECT level FROM {t}"), [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(count(&e, "slab"), 1, "C closes the outline: {:?}", e.status);
    assert_eq!(level(&e, "slab"), up);
    arm(&mut e, Kind::Beam, Lang::En);
    e.set_level(ground);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 4.0, 0.0);
    assert_eq!(level(&e, "beam"), ground);
}
