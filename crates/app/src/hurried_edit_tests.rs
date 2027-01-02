// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Editing on the plan as a person does it: clicks, drags and typed numbers on the whole window.
//! Demands: the window, tag and dimension of a wall follow it, one undo takes a change back,
//! Esc leaves the model as it was.
use super::Rig;
use crate::editor::Sel;
use ddc_geom::{v2, V2};
use ddc_model::{AnnoShape, AnnoView, DimKind, DimRef, DimSpec, OpeningSpec, TagHost};
use egui::{Event, Key, Modifiers};

#[path = "hurried_edges_tests.rs"]
mod edges;

impl Rig {
    fn px(&self, x: f64, y: f64) -> egui::Pos2 {
        self.a.plan.screen_of(v2(x, y)).expect("the plan was drawn")
    }

    fn tap(&mut self, x: f64, y: f64) {
        let p = self.px(x, y);
        self.frame_m(vec![Event::PointerMoved(p)], Modifiers::NONE);
        self.button(p, true);
        self.button(p, false);
        self.settle(1);
    }

    fn point(&mut self, x: f64, y: f64) {
        let p = self.px(x, y);
        self.frame_m(vec![Event::PointerMoved(p)], Modifiers::NONE);
        self.settle(1);
    }

    /// Press at `from` and move to `to`, the button still down.
    fn hold(&mut self, from: (f64, f64), to: (f64, f64)) {
        let (a, b) = (self.px(from.0, from.1), self.px(to.0, to.1));
        self.frame_m(vec![Event::PointerMoved(a)], Modifiers::NONE);
        self.button(a, true);
        for k in 1..=6 {
            let p = a + (b - a) * (k as f32 / 6.0);
            self.frame_m(vec![Event::PointerMoved(p)], Modifiers::NONE);
        }
    }

    fn let_go(&mut self, x: f64, y: f64) {
        let p = self.px(x, y);
        self.button(p, false);
        self.settle(2);
    }

    fn write(&mut self, text: &str) {
        for c in text.chars() {
            self.frame_m(vec![Event::Text(c.to_string())], Modifiers::NONE);
        }
    }

    fn select(&mut self, ids: &[i64]) {
        self.a.ed.selection = ids.iter().map(|id| Sel::Wall(*id)).collect();
        self.settle(2);
    }

    fn ends(&self, id: i64) -> (V2, V2) {
        let w = self.a.ed.walls.iter().find(|w| w.id == id).expect("the wall is on this level");
        (w.a, w.b)
    }

    /// All texts drawn in the last frame.
    fn words(&self) -> Vec<String> {
        fn walk(s: &egui::Shape, out: &mut Vec<String>) {
            match s {
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        self.out.shapes.iter().for_each(|c| walk(&c.shape, &mut out));
        out
    }

    /// Middle of an opening on the plan.
    fn middle(&self, id: i64) -> V2 {
        let o = self.a.ed.opening(id).expect("the opening is on this level");
        let w = self.a.ed.walls.iter().find(|w| w.id == o.wall).expect("its wall");
        beside(w.a, w.b, o.along + o.width / 2.0, 0.0)
    }
}

/// The point `s` along a straight wall and `o` to its left.
fn beside(a: V2, b: V2, s: f64, o: f64) -> V2 {
    let d = (b - a) * (1.0 / (b - a).len());
    a + d * s + v2(-d.y, d.x) * o
}

fn near(a: V2, b: V2) -> bool {
    (a - b).len() < 0.02
}

/// The two walls of the rig (y = -2 and x = 3) and a window from x = 0 to x = 1 in the first.
fn scene() -> (Rig, i64, i64, i64) {
    let mut r = Rig::new();
    let (low, right) = (r.a.ed.walls[0].id, r.a.ed.walls[1].id);
    let spec = OpeningSpec { along: 3.0, width: 1.0, sill: 0.9, height: 1.2, kind: "window".into() };
    let win = r.a.ed.model.add_opening(low, &spec).unwrap();
    r.a.ed.reload().unwrap();
    // the whole drawing clear of the bars along the edges
    r.a.plan.fit(&r.a.ed);
    r.settle(3);
    (r, low, right, win)
}

#[test]
fn a_typed_distance_and_a_click_move_and_copy_by_that_distance() {
    for (cmd, walls) in [("mod.move", 2), ("mod.copy", 3)] {
        let (mut r, low, _, win) = scene();
        r.select(&[low]);
        assert!(r.a.run(cmd));
        r.tap(-1.0, 0.0);
        r.write("500");
        // the click says only where to
        r.tap(-1.0, 1.0);
        assert_eq!(r.a.ed.walls.len(), walls, "{cmd}");
        let hit = r.a.ed.walls.iter().any(|w| near(w.a, v2(-3.0, -1.5)));
        assert!(hit, "{cmd}: {:?}", r.a.ed.walls.iter().map(|w| (w.a, w.b)).collect::<Vec<_>>());
        if cmd == "mod.move" {
            assert!(near(r.middle(win), v2(0.5, -1.5)), "the window went to {:?}", r.middle(win));
        }
        r.escape(4);
        r.key_m(Key::Z, Modifiers::COMMAND);
        assert_eq!(r.a.ed.walls.len(), 2, "{cmd}");
        assert!(near(r.ends(low).0, v2(-3.0, -2.0)), "{cmd}: one undo");
    }
}

#[test]
fn move_without_a_selection_takes_only_what_the_filter_lets_through() {
    let (mut r, low, _, win) = scene();
    r.a.ed.selection.clear();
    r.a.ed.pick_filter.off.insert("wall");
    assert!(r.a.run("mod.move"));
    r.tap(-2.0, -2.0);
    assert!(!r.a.ed.selection.contains(&Sel::Wall(low)), "the filter leaves walls out");
    r.tap(0.5, -2.0);
    assert_eq!(r.a.ed.selection, vec![Sel::Opening(win)]);
}

#[test]
fn move_without_a_selection_takes_a_drawn_line_that_lies_over_a_wall() {
    let (mut r, _, _, _) = scene();
    let shape = AnnoShape::Line { pts: vec![(-2.0, -2.5), (-2.0, -1.5)], closed: false };
    let line = r.a.ed.model.add_anno(AnnoView::Plan(r.a.ed.level), &shape, None, None).unwrap();
    r.a.ed.reload().unwrap();
    r.a.ed.selection.clear();
    r.settle(2);
    assert!(r.a.run("mod.move"));
    r.tap(-2.0, -2.0);
    assert_eq!(r.a.ed.selection, vec![Sel::Anno(line)]);
}

/// One test for every use of the clipboard: it is one for the process.
#[test]
fn a_paste_lands_on_ends_at_typed_values_on_levels_and_in_another_project() {
    let (mut r, low, _, _) = scene();
    let copy = |r: &mut Rig| {
        r.escape(3);
        r.select(&[low]);
        assert!(r.a.run("edit.copy"));
        assert!(r.a.run("edit.paste"));
        r.settle(1);
    };
    let last = |r: &Rig| r.a.ed.walls.iter().max_by_key(|w| w.id).map(|w| (w.a, w.b)).unwrap();

    // the right end of the ghost is 4 cm off the end of the other wall at (3, 2)
    copy(&mut r);
    r.tap(0.03, 2.03);
    assert_eq!(r.a.ed.walls.len(), 3);
    let (a, b) = last(&r);
    assert!((a - v2(-3.0, 2.0)).len() < 1e-9 && (b - v2(3.0, 2.0)).len() < 1e-9, "{a:?} {b:?}");
    assert_eq!(r.a.ed.openings.len(), 2, "the window is copied with its wall");
    r.key_m(Key::Z, Modifiers::COMMAND);
    assert_eq!(r.a.ed.walls.len(), 2, "one undo");

    // a typed distance, with Enter and with a click
    for by_click in [false, true] {
        copy(&mut r);
        r.point(0.0, 0.0);
        r.write("1500");
        if by_click {
            r.tap(0.0, 0.0);
        } else {
            r.key(Key::Enter);
        }
        assert_eq!(r.a.ed.walls.len(), 3, "by click {by_click}");
        assert!(near(last(&r).0, v2(-3.0, -0.5)), "by click {by_click}: {:?}", last(&r));
        r.key_m(Key::Z, Modifiers::COMMAND);
    }

    // Esc with a number typed leaves everything
    copy(&mut r);
    let undo = r.a.ed.undo_len();
    r.point(0.0, 0.0);
    r.write("700");
    r.escape(3);
    assert_eq!((r.a.ed.walls.len(), r.a.ed.undo_len()), (2, undo));

    // the number typed for a paste is gone with it: the next command gets its first click
    copy(&mut r);
    r.write("700");
    r.escape(1);
    let (low_type, other) = (r.a.ed.walls[0].wall_type, r.a.ed.types.iter().map(|t| t.id).max().unwrap());
    let right = r.a.ed.walls.iter().find(|w| w.id != low).unwrap().id;
    assert_ne!(low_type, other, "the project has several wall types");
    r.a.ed.model.set_wall_type(low, other).unwrap();
    r.a.ed.reload().unwrap();
    r.select(&[low]);
    assert!(r.a.run("mod.match"));
    r.tap(3.0, 0.0);
    r.escape(3);
    assert_eq!(r.a.ed.walls.iter().find(|w| w.id == right).unwrap().wall_type, other, "the first click was lost");

    // the level above, in the same place
    copy(&mut r);
    r.escape(1);
    let first = r.a.ed.level;
    let up = r.a.ed.model.add_level("Upper", 3.0).unwrap();
    r.a.ed.reload().unwrap();
    r.a.ed.set_level(up);
    r.settle(2);
    assert!(r.a.run("edit.paste_aligned"));
    r.settle(1);
    assert_eq!((r.a.ed.walls.len(), r.a.ed.openings.len()), (1, 1));
    assert!(near(r.ends(r.a.ed.walls[0].id).0, v2(-3.0, -2.0)));
    r.a.ed.set_level(first);
    assert_eq!(r.a.ed.walls.len(), 2, "the first level keeps its walls");

    // two floors copied keep their floors, whichever is in view
    let above = r.a.ed.model.sql().query_row("SELECT id FROM wall WHERE level=?1", [up], |q| q.get::<_, i64>(0)).unwrap();
    let count = |r: &Rig, level: i64| {
        r.a.ed.model.sql().query_row("SELECT count(*) FROM wall WHERE level=?1", [level], |q| q.get::<_, i64>(0)).unwrap()
    };
    let both = r.a.ed.model.clip_copy(&[("wall", low), ("wall", above)]).unwrap();
    assert!(!r.a.ed.model.clip_goes_to(&both, up).unwrap() && !r.a.ed.model.clip_goes_to(&both, first).unwrap());

    // cut below, pasted above, where the copy put there first now stands aside
    r.a.ed.model.move_elements(&[ddc_model::Target::Wall(above)], (0.0, 40.0)).unwrap();
    r.a.ed.reload().unwrap();
    r.select(&[low]);
    assert!(r.a.run("edit.cut"));
    r.a.ed.set_level(up);
    r.settle(1);
    assert!(r.a.run("edit.paste_aligned"));
    assert_eq!((count(&r, first), count(&r, up)), (1, 2));
    r.a.ed.set_level(first);
    r.key_m(Key::Z, Modifiers::COMMAND);
    r.key_m(Key::Z, Modifiers::COMMAND);
    assert_eq!((count(&r, first), count(&r, up)), (2, 1), "two undos");

    // another project
    copy(&mut r);
    let mut other = Rig::new();
    let clip = r.a.ed.model.clip_copy(&[("wall", low)]).unwrap();
    let top = other.a.ed.model.add_level("Upper", 3.0).unwrap();
    assert!(!other.a.ed.model.clip_goes_to(&clip, top).unwrap(), "same level rows, another project");
    let n = other.a.ed.walls.len();
    assert!(other.a.run("edit.paste"));
    other.point(0.0, 0.0);
    other.tap(0.0, 0.0);
    assert_eq!((other.a.ed.walls.len(), other.a.ed.openings.len()), (n + 1, 1));
    assert_eq!(other.broken(), Vec::<String>::new());
}

#[test]
fn an_array_by_a_typed_number_and_two_clicks_copies_the_window_too() {
    let (mut r, low, _, _) = scene();
    r.select(&[low]);
    assert!(r.a.run("mod.array"));
    r.write("4");
    r.tap(-1.0, 0.0);
    r.tap(-1.0, 0.5);
    assert_eq!((r.a.ed.walls.len(), r.a.ed.openings.len()), (5, 4));
    r.escape(4);
    r.key_m(Key::Z, Modifiers::COMMAND);
    assert_eq!((r.a.ed.walls.len(), r.a.ed.openings.len()), (2, 1), "one undo");
}

#[test]
fn a_mirrored_door_keeps_its_place_and_its_hinges_in_the_mirror() {
    let (mut r, low, _, win) = scene();
    let spec = OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
    let door = r.a.ed.model.add_opening(low, &spec).unwrap();
    r.a.ed.reload().unwrap();
    // where the hinges are and to which side the leaf opens
    let leaf = |r: &Rig, id: i64| {
        let o = *r.a.ed.openings.iter().find(|o| o.id == id).unwrap();
        let w = r.a.ed.walls.iter().find(|w| w.id == o.wall).unwrap();
        let at = o.along + if o.flip.hinge { o.width } else { 0.0 };
        (beside(w.a, w.b, at, 0.0), beside(w.a, w.b, at, if o.flip.side { -1.0 } else { 1.0 }))
    };
    let (hinge, side) = leaf(&r, door);
    r.select(&[low]);
    assert!(r.a.run("mod.mirror_draw"));
    r.tap(-2.0, 0.0);
    r.tap(2.0, 0.0);
    assert_eq!((r.a.ed.walls.len(), r.a.ed.openings.len()), (3, 4));
    let new: Vec<i64> = r.a.ed.openings.iter().map(|o| o.id).filter(|id| *id != door && *id != win).collect();
    let flip = |p: V2| v2(p.x, -p.y);
    let found = new.iter().any(|id| {
        let (h, s) = leaf(&r, *id);
        near(h, flip(hinge)) && near(s, flip(side))
    });
    assert!(found, "door {:?}, copies {:?}", (hinge, side), new.iter().map(|id| leaf(&r, *id)).collect::<Vec<_>>());
    assert!(new.iter().any(|id| near(r.middle(*id), v2(0.5, 2.0))), "the window is not opposite its original");
}

#[test]
fn a_dragged_end_leaves_the_window_where_it_is_and_esc_takes_the_drag_back() {
    let (mut r, low, _, win) = scene();
    r.tap(-2.0, -2.0);
    assert_eq!(r.a.ed.selection, vec![Sel::Wall(low)]);
    let (undo, before, mid) = (r.a.ed.undo_len(), r.ends(low), r.middle(win));

    r.hold((-3.0, -2.0), (-2.0, -2.0));
    r.key(Key::Escape);
    r.let_go(-2.0, -2.0);
    assert_eq!((r.ends(low), r.a.ed.undo_len()), (before, undo), "Esc during the drag");

    r.select(&[low]);
    r.hold((-3.0, -2.0), (-2.0, -2.0));
    r.let_go(-2.0, -2.0);
    assert!(near(r.ends(low).0, v2(-2.0, -2.0)), "{:?}", r.ends(low));
    assert!((r.middle(win) - mid).len() < 1e-6, "the window went from {mid:?} to {:?}", r.middle(win));
    assert_eq!(r.a.ed.undo_len(), undo + 1);
    r.key_m(Key::Z, Modifiers::COMMAND);
    assert_eq!(r.ends(low), before);
}

/// Neither end of a wall goes past its door: a sentence names the door, nothing is changed and
/// no undo step is left. Up to the edge of the door the drag works.
#[test]
fn a_wall_end_dragged_past_a_door_is_refused_in_words() {
    let (mut r, low, _, win) = scene();
    r.a.ed.model.delete_opening(win).unwrap();
    let spec = OpeningSpec { along: 2.0, width: 1.0, sill: 0.0, height: 2.1, kind: "door".into() };
    let door = r.a.ed.model.add_opening(low, &spec).unwrap();
    r.a.ed.reload().unwrap();
    r.settle(2);
    let (undo, axis, mid) = (r.a.ed.undo_len(), r.ends(low), r.middle(door));
    let said = crate::tr("ai.check.opening_outside", &[("0", crate::tr("dlg.dw.kind.door", &[]).as_str())]);
    assert!(said.contains("door"), "{said}");

    // the door stands from x = -1 to x = 0; the start is let go inside it, then beyond it
    for x in [-0.5, 1.5] {
        r.a.ed.status = None;
        r.select(&[low]);
        r.hold((-3.0, -2.0), (x, -2.0));
        let p = r.px(x, -2.0);
        r.button(p, false);
        let shown = |r: &Rig| r.a.ed.status.as_deref() == Some(said.as_str()) || r.words().iter().any(|w| w.contains(&said));
        let mut seen = shown(&r);
        for _ in 0..3 {
            r.settle(1);
            seen |= shown(&r);
        }
        assert!(seen, "to {x}: {:?}", r.a.ed.status);
        assert_eq!((r.ends(low), r.middle(door), r.a.ed.undo_len()), (axis, mid, undo), "to {x}");
    }

    r.select(&[low]);
    r.hold((-3.0, -2.0), (-1.0, -2.0));
    r.let_go(-1.0, -2.0);
    assert!(near(r.ends(low).0, v2(-1.0, -2.0)), "up to the edge: {:?} {:?}", r.ends(low), r.a.ed.status);
    assert!((r.middle(door) - mid).len() < 1e-6 && r.a.ed.undo_len() == undo + 1);
    r.key_m(Key::Z, Modifiers::COMMAND);
    assert_eq!((r.ends(low), r.middle(door)), (axis, mid));
}

/// A number typed while an end is dragged counts when the button is let go, as with Enter.
#[test]
fn a_length_typed_during_a_drag_counts_when_the_button_is_released() {
    let (mut r, low, _, _) = scene();
    r.select(&[low]);
    r.hold((-3.0, -2.0), (-2.5, -2.0));
    r.write("5000");
    r.let_go(-2.5, -2.0);
    let (a, b) = r.ends(low);
    assert!(((b - a).len() - 5.0).abs() < 1e-6, "length {}", (b - a).len());

    // a number that cannot be read changes nothing
    let undo = r.a.ed.undo_len();
    r.hold((a.x, a.y), (a.x + 0.5, a.y));
    r.write("5..0");
    r.let_go(a.x + 0.5, a.y);
    r.point(0.0, 0.0);
    assert_eq!((r.ends(low), r.a.ed.undo_len()), ((a, b), undo));
}

/// The first wall with a tag on its window and a dimension along it.
fn annotated() -> (Rig, i64, i64) {
    let (mut r, low, _, win) = scene();
    let level = r.a.ed.level;
    r.a.ed.model.tag_element(level, TagHost::Opening(win), false).unwrap();
    let dim = DimSpec {
        level,
        kind: DimKind::Linear,
        refs: vec![DimRef::AxisEnd { wall: low, end: 0 }, DimRef::AxisEnd { wall: low, end: 1 }],
        dir: (0.0, 0.0),
        side: -1.0,
        offset: 0.6,
        tier: -1,
        auto: false,
    };
    r.a.ed.model.add_dim(&dim).unwrap();
    r.a.ed.reload().unwrap();
    r.settle(2);
    (r, low, win)
}

fn notes(r: &Rig) -> (Vec<(f64, f64)>, Vec<String>) {
    let (m, l) = (&r.a.ed.model, r.a.ed.level);
    let tags = m.tags(l).unwrap().iter().map(|t| t.anchor).collect();
    let dims = m.dims(l).unwrap().iter().map(|d| format!("{} {:?}", d.orphan, d.geom)).collect();
    (tags, dims)
}

#[test]
fn a_tag_and_a_dimension_follow_a_moved_wall_and_come_back() {
    let (mut r, low, win) = annotated();
    let before = notes(&r);
    r.select(&[low]);
    assert!(r.a.run("mod.move"));
    r.tap(-1.0, 0.0);
    r.write("500");
    r.tap(-1.0, 1.0);
    r.escape(3);
    let after = notes(&r);
    let at = v2(after.0[0].0, after.0[0].1);
    assert!(near(at, r.middle(win)) && near(at, v2(0.5, -1.5)), "the tag points at {at:?}");
    assert!(after.1[0] != before.1[0] && after.1[0].starts_with("false"), "{:?}", after.1);
    r.key_m(Key::Z, Modifiers::COMMAND);
    assert_eq!(notes(&r), before);
    r.key_m(Key::Y, Modifiers::COMMAND);
    assert_eq!(notes(&r), after);
}

#[test]
fn a_deleted_wall_takes_its_window_and_tag_and_one_undo_brings_all_back() {
    let (mut r, low, _) = annotated();
    let before = notes(&r);
    r.tap(-2.0, -2.0);
    assert_eq!(r.a.ed.selection, vec![Sel::Wall(low)]);
    r.key(Key::Delete);
    r.settle(2);
    assert_eq!((r.a.ed.walls.len(), r.a.ed.openings.len()), (1, 0));
    let left = notes(&r);
    assert!(left.0.is_empty(), "the tag goes with its window: {:?}", left.0);
    // a dimension that lost its wall stays with its last figure, marked as such
    assert!(left.1.len() == 1 && left.1[0].starts_with("true"), "{:?}", left.1);
    r.key_m(Key::Z, Modifiers::COMMAND);
    assert_eq!((r.a.ed.walls.len(), r.a.ed.openings.len()), (2, 1));
    assert_eq!(notes(&r), before);
}

#[test]
fn a_pinned_wall_stays_under_every_tool_and_key() {
    let (mut r, low, _, _) = scene();
    r.select(&[low]);
    assert!(r.a.run("mod.pin"));
    let (before, undo) = (r.ends(low), r.a.ed.undo_len());
    r.point(0.0, 0.0);
    r.key(Key::ArrowUp);
    r.key(Key::Delete);
    r.escape(1);
    for cmd in ["mod.move", "mod.rotate", "mod.mirror_draw"] {
        r.select(&[low]);
        if r.a.run(cmd) {
            r.tap(-1.0, 0.0);
            r.tap(1.0, 0.5);
            r.tap(0.0, 1.0);
        }
        r.escape(5);
        assert_eq!(r.ends(low), before, "{cmd}");
    }
    r.select(&[low]);
    r.hold((-3.0, -2.0), (-2.0, -1.0));
    r.let_go(-2.0, -1.0);
    assert_eq!(r.ends(low), before, "the end was dragged");
    // the mirrored copy is the only step that may have been written
    assert!(r.a.ed.undo_len() <= undo + 1);
}

#[test]
fn a_group_moves_as_one_and_a_second_place_gets_its_window() {
    let (mut r, low, right, win) = scene();
    r.select(&[low, right]);
    let items = [("wall", low), ("wall", right)];
    let (group, _) = r.a.ed.model.group_create("Corner", &items).unwrap();
    r.a.ed.reload().unwrap();
    r.settle(2);
    let level = r.a.ed.level;
    r.a.ed.model.group_place(group, level, 0.0, 8.0).unwrap();
    r.a.ed.reload().unwrap();
    assert_eq!((r.a.ed.walls.len(), r.a.ed.openings.len()), (4, 2));

    // one member picked, the whole group taken
    r.a.ed.selection.clear();
    r.tap(-2.0, -2.0);
    assert!(r.a.run("mod.group_select"));
    let all = [low, right].iter().all(|id| r.a.ed.selection.contains(&Sel::Wall(*id)));
    assert!(all, "{:?}", r.a.ed.selection);
    assert!(r.a.run("mod.move"));
    r.tap(-1.0, 0.0);
    r.write("500");
    r.tap(-1.0, 1.0);
    r.escape(4);
    assert!(near(r.ends(low).0, v2(-3.0, -1.5)), "{:?}", r.ends(low));
    assert!(near(r.ends(right).1, v2(3.0, 2.5)), "{:?}", r.ends(right));
    assert!(near(r.middle(win), v2(0.5, -1.5)), "the window went to {:?}", r.middle(win));
    r.key_m(Key::Z, Modifiers::COMMAND);
    assert!(near(r.ends(low).0, v2(-3.0, -2.0)) && near(r.ends(right).1, v2(3.0, 2.0)), "one undo");
}

#[test]
fn a_typed_distance_beside_a_window_slides_it() {
    let (mut r, _, _, win) = scene();
    r.a.ed.selection = vec![Sel::Opening(win)];
    r.settle(2);
    let undo = r.a.ed.undo_len();
    let gaps = crate::sel_dims::for_opening_selection(&r.a.ed);
    let left = gaps.iter().min_by(|a, b| a.mid().x.total_cmp(&b.mid().x)).expect("distances of the window").mid();
    let before = r.middle(win);
    r.tap(left.x, left.y);
    assert_eq!(r.a.ed.selection, vec![Sel::Opening(win)], "the click on the figure is no click on the plan");
    r.write("1000");
    r.key(Key::Enter);
    assert_eq!(r.a.ed.undo_len(), undo + 1);
    assert!(r.middle(win).x < before.x - 1.0, "{before:?} {:?}", r.middle(win));
    r.key_m(Key::Z, Modifiers::COMMAND);
    assert!(near(r.middle(win), before), "one undo");
}

/// Extend by its button: the edge, then the wall; a wall that runs along the edge is refused and
/// the tool goes on; one undo.
#[test]
fn extend_by_two_clicks() {
    let (mut r, _, _, _) = scene();
    let segs = [((-3.0, 0.0), (0.0, 0.0)), ((2.0, 1.0), (2.0, 1.8)), ((-3.0, 1.5), (-3.0, 0.8))];
    crate::modify_tools::tests::walls(&mut r.a.ed, &segs);
    let last: Vec<i64> = r.a.ed.walls.iter().rev().take(3).map(|w| w.id).collect();
    let (along, edge, flat) = (last[0], last[1], last[2]);
    r.a.ed.selection.clear();
    r.settle(2);
    let (was, undo) = ([flat, edge, along].map(|w| r.ends(w)), r.a.ed.undo_len());
    assert!(r.a.run("mod.extend"));
    r.tap(2.0, 1.5);
    r.a.ed.status = None;
    r.tap(-3.0, 1.2);
    assert_eq!(([flat, edge, along].map(|w| r.ends(w)), r.a.ed.undo_len()), (was, undo));
    assert!(r.a.ed.status.is_some(), "the refusal is said");
    r.tap(-2.0, 0.0);
    assert!(near(r.ends(flat).1, v2(2.0, 0.0)), "{:?} {:?}", r.ends(flat), r.a.ed.status);
    assert_eq!((r.ends(edge), r.a.ed.undo_len()), (was[1], undo + 1), "the edge stays");
    r.escape(4);
    r.key_m(Key::Z, Modifiers::COMMAND);
    assert_eq!([flat, edge, along].map(|w| r.ends(w)), was, "one undo");
}

#[test]
fn trim_and_align_by_two_clicks() {
    let (mut r, _, right, _) = scene();
    crate::modify_tools::tests::walls(&mut r.a.ed, &[((-3.0, 0.0), (0.0, 0.0)), ((2.0, 1.0), (2.0, 1.8))]);
    let last: Vec<i64> = r.a.ed.walls.iter().rev().take(2).map(|w| w.id).collect();
    let (up, flat) = (last[0], last[1]);
    r.a.ed.selection.clear();
    r.settle(2);
    let old = (r.ends(flat), r.ends(up));
    assert!(r.a.run("mod.trim"));
    r.tap(-2.0, 0.0);
    r.tap(2.0, 1.5);
    r.escape(4);
    assert!(near(r.ends(flat).1, v2(2.0, 0.0)) && near(r.ends(up).0, v2(2.0, 0.0)), "{:?} {:?}", r.ends(flat), r.ends(up));
    r.key_m(Key::Z, Modifiers::COMMAND);
    assert_eq!((r.ends(flat), r.ends(up)), old, "one undo");

    r.a.ed.selection.clear();
    assert!(r.a.run("mod.align"));
    r.tap(2.0, 1.5);
    r.tap(3.0, 0.5);
    r.escape(4);
    let (a, b) = r.ends(right);
    assert!((a.x - 2.0).abs() < 1e-9 && (b.x - 2.0).abs() < 1e-9, "{a:?} {b:?}");
    r.key_m(Key::Z, Modifiers::COMMAND);
    assert!(near(r.ends(right).0, v2(3.0, -2.0)), "one undo");
}
