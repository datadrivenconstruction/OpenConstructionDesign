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
}

impl Rig {
    /// Two walls 4 m long at y = 0 and y = 2, the first `selected` of them selected.
    fn new(scheme: Scheme, selected: usize) -> Rig {
        nav_scheme::set(scheme);
        let mut ed = Editor::new_in_memory().unwrap();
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
        let _ = self.ctx.run(raw, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| pv.show(ui, ed, &t));
        });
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
        let (a, b, c) = (r.at(2.0, 2.0), r.at(2.0, 3.0), r.at(3.0, 3.6));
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
    let (a, b) = (r.at(2.0, 2.0), r.at(2.0, 3.0));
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
    r.frame(vec![Event::Text("0.5".into())]);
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
fn shift_frees_the_direction_aids_as_with_the_middle_grip() {
    let off = |shift: bool| {
        let mut r = Rig::new(Scheme::Pro, 2);
        let x = r.starts()[0].0;
        let a = r.at(1.0, 2.0);
        let b = r.at(1.0, 1.0) + egui::vec2(6.0, 0.0);
        r.ed.tool.grid_on = false;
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
    let (held, free) = (off(false), off(true));
    assert!(
        held.abs() < 1e-6,
        "the aid did not hold the direction: {held}"
    );
    assert!(free > 0.01, "Shift did not free it: {free}");
}

#[test]
fn a_snap_marker_shows_only_where_the_point_is_snapped() {
    let mut r = Rig::new(Scheme::Pro, 1);
    r.ed.tool.grid_on = false;
    let a = r.at(1.0, 2.0);
    // the other wall's end binds, its line beside the hand does not
    let (end, line) = (r.at(0.0, 0.0), r.at(1.03, 0.012));
    r.hold(a, line);
    let t = modify::tool(&r.ed).expect("the move runs");
    assert!(
        t.snap().is_none_or(|s| (s.p - t.cursor).len() < 1e-9),
        "marker {:?}, point {:?}",
        t.snap(),
        t.cursor
    );
    r.move_to(end);
    let t = modify::tool(&r.ed).expect("the move runs");
    let s = t.snap().expect("no marker on the end it snapped to");
    assert!(
        (s.p - t.cursor).len() < 1e-9,
        "marker {:?}, point {:?}",
        s.p,
        t.cursor
    );
}

/// The middle grip keeps priority over the body under it.
#[test]
fn a_grip_takes_the_press_first() {
    let mut r = Rig::new(Scheme::Pro, 1);
    let a = r.at(2.0, 2.0);
    let b = r.at(2.0, 1.3);
    r.hold(a, b);
    assert!(
        r.ed.grip.active.is_some() && !modify::running(&r.ed),
        "the grip lost the press"
    );
    r.release(b);
    assert!(near(r.starts()[0].1, 1.3), "{:?}", r.starts());
}
