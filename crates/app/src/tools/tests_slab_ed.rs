// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Outline Finish / Cancel buttons and the "created" hint of the slab-like tools.

use super::{arm, can_cancel, can_finish, cancel_sketch, finish_sketch, Kind};
use crate::editor::Editor;
use crate::interact::sessions::model_tool::with;
use crate::wall_tool::{Event, Mode};
use ddc_geom::v2;
use ddc_ui::i18n::Lang;

fn count(e: &Editor, table: &str) -> i64 {
    e.model.sql().query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap()
}

fn click(e: &mut Editor, x: f64, y: f64) {
    e.handle(Event::Move(v2(x, y)));
    e.handle(Event::Click(v2(x, y)));
}

fn sketch_tool(kind: Kind) -> Editor {
    let mut e = Editor::new_in_memory().unwrap();
    arm(&mut e, kind, Lang::En);
    let a = e.model_tool_mut().unwrap();
    a.opts.pick = false;
    a.opts.walls = false;
    e
}

fn room(e: &mut Editor) {
    e.set_mode(Mode::Rect);
    e.handle(Event::Move(v2(0.0, 0.0)));
    e.handle(Event::Press(v2(0.0, 0.0)));
    e.handle(Event::Move(v2(6.0, 4.0)));
    e.handle(Event::Release(v2(6.0, 4.0)));
    e.set_mode(Mode::Select);
}

#[test]
fn four_corners_and_finish_make_one_closed_outline_and_one_undo_step() {
    for (kind, table) in [(Kind::Floor, "slab"), (Kind::Ceiling, "ceiling"), (Kind::Roof, "roof")] {
        let mut e = sketch_tool(kind);
        let a = e.model_tool().unwrap();
        assert_eq!(can_finish(a), Err("tool.err.open_loop"), "{kind:?}: nothing to finish yet");
        assert!(!can_cancel(a));
        let before = count(&e, table);
        for (x, y) in [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)] {
            click(&mut e, x, y);
        }
        assert_eq!(e.model_tool().unwrap().pts.len(), 4, "{kind:?}");
        assert_eq!(can_finish(e.model_tool().unwrap()), Ok(()));
        with(&mut e, finish_sketch);
        assert_eq!(count(&e, table), before + 1, "{kind:?}: Finish writes the outline");
        let a = e.model_tool().unwrap();
        assert!(a.pts.is_empty(), "{kind:?}: no point is left hanging");
        assert_eq!(a.step(), "made", "{kind:?}");
        assert!(!a.hint().starts_with("hint."), "{kind:?}: {}", a.hint());
        if kind != Kind::Roof {
            let id: i64 = e.model.sql().query_row(&format!("SELECT MAX(id) FROM {table}"), [], |r| r.get(0)).unwrap();
            let ring = if kind == Kind::Ceiling { e.model.ceiling_rings(id) } else { e.model.slab_rings(id) };
            assert_eq!(ring.unwrap()[0].len(), 4, "{kind:?}: the four corners close the outline");
        }
        e.set_mode(Mode::Select);
        e.undo();
        assert_eq!(count(&e, table), before, "{kind:?}: one undo step takes it back");
    }
}

#[test]
fn cancel_drops_the_whole_outline_and_the_tool_stays() {
    let mut e = sketch_tool(Kind::Floor);
    click(&mut e, 0.0, 0.0);
    click(&mut e, 5.0, 0.0);
    assert!(can_cancel(e.model_tool().unwrap()));
    assert_eq!(can_finish(e.model_tool().unwrap()), Err("tool.err.open_loop"));
    with(&mut e, cancel_sketch);
    let a = e.model_tool().expect("the tool stays armed");
    assert!(a.pts.is_empty() && !can_cancel(a));
    assert_eq!(count(&e, "slab"), 0);
    click(&mut e, 1.0, 1.0);
    assert_eq!(e.model_tool().unwrap().pts.len(), 1, "the next click starts a new outline");
}

#[test]
fn after_a_click_inside_walls_the_hint_says_created_and_no_point_hangs() {
    for kind in [Kind::Floor, Kind::Ceiling] {
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        arm(&mut e, kind, Lang::En);
        e.model_tool_mut().unwrap().opts.pick = true;
        assert_eq!(e.model_tool().unwrap().step(), "pick", "{kind:?}");
        click(&mut e, 3.0, 2.0);
        let a = e.model_tool().unwrap();
        assert!(a.pts.is_empty(), "{kind:?}");
        assert_eq!(a.step(), "made", "{kind:?}");
        let want = if kind == Kind::Floor { "Created: Floor" } else { "Created: Ceiling" };
        assert!(a.hint().starts_with(want), "{kind:?}: {}", a.hint());
        click(&mut e, 20.0, 20.0);
        assert_ne!(e.model_tool().unwrap().step(), "made", "{kind:?}: the next click ends the note");
    }
}

#[test]
fn by_walls_finish_waits_for_a_picked_wall() {
    let mut e = Editor::new_in_memory().unwrap();
    arm(&mut e, Kind::Floor, Lang::En);
    let a = e.model_tool_mut().unwrap();
    a.opts.pick = false;
    a.opts.walls = true;
    assert_eq!(can_finish(e.model_tool().unwrap()), Err("tool.err.no_walls_picked"));
}

/// The button reasons and hints exist in every language, not as English copies.
#[test]
fn slab_editor_keys_are_translated_everywhere() {
    let keys = [
        "tool.sketch.finish_tip",
        "tool.sketch.cancel_tip",
        "tool.sketch.cancel_none",
        "tool.err.no_walls_picked",
        "hint.floor.made",
        "hint.struct_slab.made",
        "hint.ceiling.made",
        "hint.roof.made",
        "hint.ceiling.pick",
        "sketch_hints.sk_finish",
        "sketch_hints.sk_cancel",
        "tool.hint.loop_offer",
    ];
    let en = ddc_ui::i18n::Catalog::new(Lang::En);
    for &l in Lang::listed() {
        let c = ddc_ui::i18n::Catalog::new(l);
        for k in keys {
            let t = c.t(k);
            assert!(t != k && !t.is_empty(), "{l:?} {k}");
            if !l.code().starts_with("en") && !k.starts_with("sketch_hints.") {
                assert_ne!(t, en.t(k), "{l:?} {k}: English copy");
            }
        }
    }
}

/// In a narrow right-to-left tool row Finish and Cancel wrap as one pair: one button fits after
/// the other options, two do not, and both land on the next line together.
#[test]
fn finish_and_cancel_wrap_together_in_a_narrow_right_to_left_row() {
    let mut e = Editor::new_in_memory().unwrap();
    arm(&mut e, Kind::Floor, Lang::Ar);
    let a = e.model_tool().unwrap();
    let ctx = egui::Context::default();
    let mut out = None;
    for _ in 0..2 {
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let layout = egui::Layout::right_to_left(egui::Align::Min).with_main_wrap(true);
                // the widest button alone, measured in its own row
                let w1 = {
                    let r = super::ui::finish_cancel_row(ui, a).2;
                    r[0].width().max(r[1].width())
                };
                let row = ui.allocate_ui_with_layout(egui::vec2(400.0, 200.0), layout, |ui| {
                    // the other options leave room for one button only
                    ui.add_sized([400.0 - w1 - 2.0 * ui.spacing().item_spacing.x - 4.0, 20.0], egui::Label::new("options"));
                    super::ui::finish_cancel_row(ui, a).2
                });
                out = Some((row.inner, row.response.rect));
            });
        });
    }
    let (r, area) = out.unwrap();
    assert!((r[0].center().y - r[1].center().y).abs() < 0.5, "Finish {:?} and Cancel {:?} on one line", r[0], r[1]);
    assert!(r.iter().all(|b| area.contains_rect(*b)), "both inside the row: {r:?} in {area:?}");
}

/// The roof tool's base offset starts at the top of the walls, not at the default wall height.
#[test]
fn the_roof_base_starts_at_the_top_of_the_walls() {
    let mut e = Editor::new_in_memory().unwrap();
    e.height = 2.6;
    room(&mut e);
    e.height = 3.5;
    arm(&mut e, Kind::Roof, Lang::En);
    assert!((e.model_tool().unwrap().opts.base_off - 2.6).abs() < 1e-9, "{}", e.model_tool().unwrap().opts.base_off);
    // no walls: the default wall height
    let mut e = Editor::new_in_memory().unwrap();
    e.height = 3.5;
    arm(&mut e, Kind::Roof, Lang::En);
    assert!((e.model_tool().unwrap().opts.base_off - 3.5).abs() < 1e-9);
}

/// Outline by clicks over a closed wall loop: the hint offers the loop mode by name; elsewhere
/// and once the outline has started it does not.
#[test]
fn over_a_closed_wall_loop_the_hint_offers_the_loop_mode() {
    for kind in [Kind::Floor, Kind::Roof] {
        let mut e = Editor::new_in_memory().unwrap();
        room(&mut e);
        arm(&mut e, kind, Lang::En);
        let a = e.model_tool_mut().unwrap();
        a.opts.pick = false;
        a.opts.walls = false;
        e.handle(Event::Move(v2(3.0, 2.0)));
        let h = e.model_tool().unwrap().hint();
        assert!(h.contains("Inside a wall loop"), "{kind:?}: {h}");
        e.handle(Event::Move(v2(20.0, 20.0)));
        assert!(!e.model_tool().unwrap().hint().contains("Inside a wall loop"), "{kind:?}: away from the loop");
        click(&mut e, 3.0, 2.0);
        e.handle(Event::Move(v2(3.5, 2.0)));
        assert!(!e.model_tool().unwrap().hint().contains("Inside a wall loop"), "{kind:?}: outline started");
    }
}
