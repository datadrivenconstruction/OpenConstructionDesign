// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A left drag on the body of a selected element in plan, with real pointer events.
use super::PlanView;
use crate::editor::{Editor, Sel};
use crate::interact::sessions::modify;
use crate::nav_scheme::{self, Scheme};
use egui::{Event, Key, Modifiers, PointerButton, Pos2};

const SIZE: (f32, f32) = (1200.0, 800.0);

struct Rig {
    ctx: egui::Context,
    pv: PlanView,
    ed: Editor,
    mods: Modifiers,
    /// The texts the last frame painted.
    seen: Vec<String>,
}

impl Rig {
    /// Two walls 4 m long at y = 0 and y = 2, the first `selected` of them selected.
    fn new(scheme: Scheme, selected: usize) -> Rig {
        nav_scheme::set(scheme);
        let mut ed = Editor::new_as_app().unwrap();
        crate::modify_tools::tests::walls(
            &mut ed,
            &[((0.0, 2.0), (4.0, 2.0)), ((0.0, 0.0), (4.0, 0.0))],
        );
        ed.selection = ed
            .walls
            .iter()
            .take(selected)
            .map(|w| Sel::Wall(w.id))
            .collect();
        let mut pv = PlanView::default();
        pv.fit_in(&ed, egui::vec2(SIZE.0, SIZE.1));
        let mut r = Rig {
            ctx: ddc_ui::theme::headless_ctx(),
            pv,
            ed,
            mods: Modifiers::NONE,
            seen: vec![],
        };
        for _ in 0..3 {
            r.frame(vec![]);
        }
        r
    }

    fn frame(&mut self, events: Vec<Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(SIZE.0, SIZE.1),
            )),
            modifiers: self.mods,
            events,
            ..Default::default()
        };
        let t = crate::ui_kit::light();
        let (pv, ed) = (&mut self.pv, &mut self.ed);
        let out = self.ctx.run(raw, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| pv.show(ui, ed, &t));
        });
        self.seen.clear();
        for c in &out.shapes {
            texts(&c.shape, &mut self.seen);
        }
    }

    fn at(&self, x: f64, y: f64) -> Pos2 {
        let rect = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(SIZE.0, SIZE.1));
        let p = self.pv.screen_at(rect, ddc_geom::v2(x, y));
        assert!(rect.contains(p), "({x}, {y}) is outside the window: {p:?}");
        p
    }

    fn button(&mut self, pos: Pos2, pressed: bool) {
        let modifiers = self.mods;
        self.frame(vec![Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        }]);
    }

    fn move_to(&mut self, p: Pos2) {
        self.frame(vec![Event::PointerMoved(p)]);
    }

    /// Press at `a` and move to `b` in steps, the button still down.
    fn hold(&mut self, a: Pos2, b: Pos2) {
        self.move_to(a);
        self.button(a, true);
        for k in 1..=6 {
            self.move_to(a + (b - a) * (k as f32 / 6.0));
        }
    }

    fn release(&mut self, b: Pos2) {
        self.button(b, false);
        self.frame(vec![]);
    }

    fn drag(&mut self, a: (f64, f64), b: (f64, f64)) {
        let (a, b) = (self.at(a.0, a.1), self.at(b.0, b.1));
        self.hold(a, b);
        self.release(b);
    }

    fn key(&mut self, key: Key) {
        let modifiers = self.mods;
        self.frame(vec![Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }]);
        self.frame(vec![Event::Key {
            key,
            physical_key: Some(key),
            pressed: false,
            repeat: false,
            modifiers,
        }]);
    }

    /// Wall start points, the wall at y = 2 first.
    fn starts(&self) -> Vec<(f64, f64)> {
        self.ed.walls.iter().map(|w| (w.a.x, w.a.y)).collect()
    }
}

fn texts(s: &egui::Shape, out: &mut Vec<String>) {
    match s {
        egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
        egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
        _ => {}
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.12
}

#[test]
fn a_body_drag_moves_the_whole_selection_as_one_undo_step_in_every_scheme() {
    for scheme in [Scheme::Pro, Scheme::Classic, Scheme::Game] {
        let mut r = Rig::new(scheme, 2);
        let before = r.starts();
        r.drag((1.0, 2.0), (1.0, 1.3));
        let after = r.starts();
        for (a, b) in after.iter().zip(&before) {
            assert!(
                near(a.0, b.0) && near(a.1, b.1 - 0.7),
                "{scheme:?}: {before:?} -> {after:?}"
            );
        }
        assert!(!modify::running(&r.ed), "{scheme:?}: the move stays armed");
        assert_eq!(r.ed.selection.len(), 2, "{scheme:?}");
        r.ed.undo();
        assert_eq!(
            r.starts(),
            before,
            "{scheme:?}: one undo restores both walls"
        );
    }
    nav_scheme::set(Scheme::Pro);
}

#[test]
fn under_the_threshold_nothing_moves_and_passing_it_does_not_jump() {
    let mut r = Rig::new(Scheme::Pro, 2);
    let (before, rev) = (r.starts(), r.ed.revision);
    let a = r.at(1.0, 2.0);
    r.hold(a, a + egui::vec2(0.0, 5.0));
    assert!(!modify::running(&r.ed), "5 px started a move");
    r.release(a + egui::vec2(0.0, 5.0));
    assert_eq!((r.starts(), r.ed.revision), (before.clone(), rev));

    r.move_to(a);
    r.button(a, true);
    r.move_to(a + egui::vec2(0.0, 7.0));
    let t = modify::tool(&r.ed).expect("7 px starts the move");
    let px = (t.cursor - t.pts[0]).len() * r.pv.scale;
    assert!(
        (px - 7.0).abs() <= 0.5,
        "the hand moved 7 px, the outline {px} px"
    );
    // back to the start: nothing is written
    r.move_to(a + egui::vec2(0.0, 2.0));
    r.release(a + egui::vec2(0.0, 2.0));
    assert_eq!((r.starts(), r.ed.revision), (before, rev));
    assert!(!modify::running(&r.ed));
}

/// A press beside a corner takes it as the snap reference without pulling it under the cursor.
#[test]
fn a_press_beside_a_corner_moves_by_the_hand_not_by_the_gap() {
    let mut r = Rig::new(Scheme::Pro, 1);
    let corner = crate::selection::outlines(&r.ed, r.ed.selection[0])
        .into_iter()
        .flatten()
        .min_by(|a, b| (a.x + a.y).total_cmp(&(b.x + b.y)))
        .expect("an outline");
    let before = r.starts();
    let a = r.at(corner.x, corner.y) + egui::vec2(7.0, 0.0);
    let b = a + egui::vec2(0.0, 7.0);
    r.move_to(a);
    r.button(a, true);
    r.move_to(b);
    r.release(b);
    let after = r.starts();
    let (dx, dy) = (
        (after[0].0 - before[0].0) * r.pv.scale,
        (after[0].1 - before[0].1) * r.pv.scale,
    );
    assert!(
        dx.abs() <= 0.5 && (dy + 7.0).abs() <= 0.5,
        "moved ({dx}, {dy}) px"
    );
}

#[test]
fn esc_cancels_the_drag_without_an_undo_step() {
    let mut r = Rig::new(Scheme::Pro, 2);
    let (before, rev) = (r.starts(), r.ed.revision);
    let (a, b) = (r.at(1.0, 2.0), r.at(1.0, 1.3));
    r.hold(a, b);
    assert!(modify::running(&r.ed), "no move under way");
    r.key(Key::Escape);
    r.frame(vec![]);
    r.release(b);
    assert_eq!((r.starts(), r.ed.revision), (before, rev));
    assert!(!modify::running(&r.ed) && r.ed.selection.len() == 2);
}

fn touch(id: u64, phase: egui::TouchPhase, pos: Pos2) -> Event {
    Event::Touch {
        device_id: egui::TouchDeviceId(0),
        id: egui::TouchId(id),
        phase,
        pos,
        force: None,
    }
}

/// The window loses focus or the system takes the finger: no release comes, and the next click
/// elsewhere must not drop the element there.
#[test]
fn a_press_the_system_takes_away_moves_nothing() {
    let cancel = touch(1, egui::TouchPhase::Cancel, Pos2::ZERO);
    for lost in [Event::WindowFocused(false), cancel] {
        let mut r = Rig::new(Scheme::Pro, 1);
        let (was, undo) = (r.starts(), r.ed.undo_depth());
        let (a, b, c) = (r.at(1.0, 2.0), r.at(1.0, 1.0), r.at(3.0, 0.6));
        r.hold(a, b);
        assert!(modify::tool(&r.ed).is_some(), "the move runs");
        r.frame(vec![lost.clone()]);
        assert!(modify::tool(&r.ed).is_none(), "{lost:?}: the move still runs");
        r.move_to(c);
        r.release(c);
        r.button(c, true);
        r.release(c);
        assert_eq!(r.starts(), was, "{lost:?}");
        assert_eq!(r.ed.undo_depth(), undo, "{lost:?}");
    }
}

/// A second finger is a pinch, not a move.
#[test]
fn a_second_finger_ends_the_drag_without_a_move() {
    let mut r = Rig::new(Scheme::Pro, 1);
    let was = r.starts();
    let (a, b) = (r.at(1.0, 2.0), r.at(1.0, 1.0));
    r.hold(a, b);
    assert!(modify::tool(&r.ed).is_some(), "the move runs");
    let start = egui::TouchPhase::Start;
    r.frame(vec![touch(1, start, b), touch(2, start, a)]);
    r.frame(vec![]);
    assert!(modify::tool(&r.ed).is_none(), "the move still runs");
    r.release(b);
    assert_eq!(r.starts(), was);
}

#[test]
fn a_typed_distance_commits_once() {
    let mut r = Rig::new(Scheme::Pro, 2);
    let before = r.starts();
    let (a, b) = (r.at(1.0, 2.0), r.at(1.0, 1.3));
    r.hold(a, b);
    r.frame(vec![Event::Text("500".into())]);
    r.key(Key::Enter);
    r.release(b);
    for (a, b) in r.starts().iter().zip(&before) {
        assert!(
            (a.1 - (b.1 - 0.5)).abs() < 1e-3,
            "{before:?} -> {:?}",
            r.starts()
        );
    }
    r.ed.undo();
    assert_eq!(r.starts(), before);
}

#[test]
fn one_pinned_element_refuses_the_whole_move_by_name() {
    let mut r = Rig::new(Scheme::Pro, 2);
    let id = r.ed.walls[1].id;
    r.ed.model.pin(&[("wall", id)]).unwrap();
    let (before, rev) = (r.starts(), r.ed.revision);
    r.drag((1.0, 2.0), (1.0, 1.3));
    assert_eq!(
        (r.starts(), r.ed.revision),
        (before, rev),
        "half of the selection moved"
    );
    let said = r.ed.status.clone().unwrap_or_default();
    assert!(
        said.contains(&format!("#{id}")),
        "the refusal does not name the element: {said}"
    );
}

#[test]
fn ctrl_drag_and_a_drag_on_an_unselected_element_move_nothing() {
    let mut r = Rig::new(Scheme::Pro, 2);
    let before = r.starts();
    r.mods = Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::NONE
    };
    r.drag((1.0, 2.0), (1.0, 1.3));
    assert_eq!(
        (r.starts(), r.ed.selection.len()),
        (before.clone(), 2),
        "Ctrl+drag changed"
    );
    let mut r = Rig::new(Scheme::Pro, 1);
    r.drag((1.0, 0.0), (1.0, 0.6));
    assert_eq!(r.starts(), before, "an unselected wall moved");
}

#[test]
fn shift_locks_a_drag_straight_and_releases_the_ortho_switch() {
    // how far the wall strayed sideways under a hand 6 px off the straight line
    let off = |ortho: bool, shift: bool, aside: f32| {
        let mut r = Rig::new(Scheme::Pro, 2);
        let x = r.starts()[0].0;
        let a = r.at(1.0, 2.0);
        let b = r.at(1.0, 1.0) + egui::vec2(aside, 0.0);
        r.ed.tool.grid_on = false;
        r.ed.tool.ortho = ortho;
        r.move_to(a);
        r.button(a, true);
        r.mods = Modifiers {
            shift,
            ..Modifiers::NONE
        };
        for k in 1..=6 {
            r.move_to(a + (b - a) * (k as f32 / 6.0));
        }
        r.release(b);
        r.starts()[0].0 - x
    };
    assert!(off(false, false, 6.0).abs() < 1e-6, "the aid did not hold");
    assert!(off(false, true, 90.0).abs() < 1e-6, "Shift did not lock");
    assert!(off(false, false, 90.0) > 0.01, "unlocked, the wall goes aside");
    assert!(off(true, true, 90.0) > 0.01, "Shift did not release the switch");
}

#[test]
fn a_press_and_drag_slides_an_unselected_window_along_its_wall() {
    let mut r = Rig::new(Scheme::Pro, 0);
    let wall = r.ed.walls[1].id;
    let spec = ddc_model::OpeningSpec {
        along: 1.0,
        width: 1.0,
        sill: 0.9,
        height: 1.2,
        kind: "window".into(),
    };
    let id = r.ed.model.add_opening(wall, &spec).unwrap();
    r.ed.reload().unwrap();
    let (walls, u0) = (r.starts(), r.ed.undo_depth());
    r.drag((1.5, 0.0), (2.5, 0.0));
    let along = r.ed.opening(id).unwrap().along;
    assert!(near(along, 2.0), "the window did not slide: {along}");
    assert_eq!(r.ed.opening(id).unwrap().width, 1.0, "resized, not moved");
    assert_eq!(r.starts(), walls, "the wall went with it");
    assert_eq!(r.ed.selection, vec![Sel::Opening(id)]);
    assert_eq!(r.ed.undo_depth(), u0 + 1, "one undo step per drag");
}

/// Two walls of `Rig` closed to a 4 x 2 room.
fn closed_room(r: &mut Rig) -> i64 {
    crate::modify_tools::tests::walls(
        &mut r.ed,
        &[((0.0, 0.0), (0.0, 2.0)), ((4.0, 0.0), (4.0, 2.0))],
    );
    let spec = ddc_model::RoomSpec {
        level: r.ed.level,
        name: "Study".into(),
        number: "7".into(),
        point: (2.0, 1.0),
        height: 3.0,
    };
    let id = r.ed.model.add_room(&spec).unwrap();
    r.ed.reload().unwrap();
    for _ in 0..3 {
        r.frame(vec![]);
    }
    id
}

#[test]
fn a_room_label_drags_to_a_place_that_is_kept() {
    let mut r = Rig::new(Scheme::Pro, 0);
    let id = closed_room(&mut r);
    let a = crate::plan_view::room_label_rect(&r.ctx, id)
        .expect("the room label")
        .center();
    let (walls, u0) = (r.starts(), r.ed.undo_depth());
    r.hold(a, a + egui::vec2(80.0, 0.0));
    r.release(a + egui::vec2(80.0, 0.0));
    let tag = r.ed.tags.first().expect("the label became a tag");
    assert_eq!(tag.spec.host, ddc_model::TagHost::Room(id));
    assert!(tag.spec.offset.0 > 0.1, "{:?}", tag.spec.offset);
    assert_eq!(r.starts(), walls);
    assert_eq!(r.ed.undo_depth(), u0 + 1, "one undo step");
}

#[test]
fn a_room_no_walls_close_says_so_on_plan_and_in_the_schedule() {
    let mut r = Rig::new(Scheme::Pro, 0);
    let id = closed_room(&mut r);
    let why = crate::tr("room.not_enclosed", &[]);
    assert!(!r.seen.contains(&why));
    let wall = r.ed.walls.last().unwrap().id;
    r.ed.selection = vec![Sel::Wall(wall)];
    r.key(Key::Delete);
    r.frame(vec![]);
    assert!(r.seen.contains(&why), "plan of room {id}: {:?}", r.seen);
    let table = crate::schedule::build(&r.ed, crate::schedule::Cat::Rooms);
    let cell = &table.rows[0].vals[4];
    assert!(
        matches!(cell, crate::schedule::Val::T(s) if !s.is_empty()),
        "the schedule shows a figure"
    );
}

#[test]
fn snap_marks_appear_only_while_something_is_drawn() {
    let mut r = Rig::new(Scheme::Pro, 0);
    for (armed, shown) in [(false, false), (true, true)] {
        if armed {
            r.ed.set_mode(crate::wall_tool::Mode::Polyline);
        }
        let p = r.at(4.0, 0.0);
        r.move_to(p + egui::vec2(12.0, 0.0));
        r.move_to(p + egui::vec2(2.0, 1.0));
        // the name of a snap shows once the cursor has rested
        for _ in 0..60 {
            r.frame(vec![]);
        }
        let Some(sn) = r.ed.tool.snap() else {
            assert!(!shown, "the end of the wall is under the cursor");
            continue;
        };
        let label = crate::plan_view::snap_text(sn, &r.ed.tool.snaps, r.ed.tool.snap_idx);
        assert_eq!(
            r.seen.iter().any(|t| t.contains(&label)),
            shown,
            "armed {armed}: {label:?} in {:?}",
            r.seen
        );
    }
}
