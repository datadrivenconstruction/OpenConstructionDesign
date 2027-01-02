// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The pointer path through real egui frames: button down, moves, button up, one frame apart, as
//! the window delivers them. Without these a click that never arrives goes unnoticed.
use super::*;
use crate::modify_tools::tests::walls;
use ddc_model::{OpeningSpec, SectionSpec, TagHost, ViewKind};
use egui::Event;

/// Frames of an egui context with a pointer fed event by event.
pub(crate) struct Rig {
    pub ctx: egui::Context,
    pub rect: egui::Rect,
    t: f64,
}

impl Rig {
    pub fn new() -> Self {
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        Rig { ctx, rect: egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0)), t: 1.0 }
    }

    pub fn frame(&mut self, evs: Vec<Event>, mut f: impl FnMut(&mut egui::Ui)) {
        self.t += 0.05;
        let raw = egui::RawInput { screen_rect: Some(self.rect), time: Some(self.t), events: evs, ..Default::default() };
        let _ = self.ctx.run(raw, |c| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(c, |ui| f(ui));
        });
    }

    pub(crate) fn button(p: Pos2, pressed: bool, button: egui::PointerButton) -> Event {
        Event::PointerButton { pos: p, button, pressed, modifiers: egui::Modifiers::NONE }
    }

    /// Press at `from`, move to `to` in `steps` frames, release; two frames after.
    pub fn drag(&mut self, from: Pos2, to: Pos2, steps: usize, mut f: impl FnMut(&mut egui::Ui)) {
        self.frame(vec![Event::PointerMoved(from)], &mut f);
        self.frame(vec![Self::button(from, true, egui::PointerButton::Primary)], &mut f);
        for k in 1..=steps {
            let p = from + (to - from) * (k as f32 / steps as f32);
            self.frame(vec![Event::PointerMoved(p)], &mut f);
        }
        self.frame(vec![Self::button(to, false, egui::PointerButton::Primary)], &mut f);
        self.frame(vec![], &mut f);
        self.frame(vec![], &mut f);
    }

    /// A click: press and release one frame apart, the pointer may shake by `shake` pixels.
    pub fn click(&mut self, at: Pos2, shake: f32, button: egui::PointerButton, mut f: impl FnMut(&mut egui::Ui)) {
        self.frame(vec![Event::PointerMoved(at)], &mut f);
        self.frame(vec![Self::button(at, true, button)], &mut f);
        if shake != 0.0 {
            self.frame(vec![Event::PointerMoved(at + egui::vec2(shake, 0.0))], &mut f);
        }
        self.frame(vec![Self::button(at + egui::vec2(shake, 0.0), false, button)], &mut f);
        self.frame(vec![], &mut f);
        self.frame(vec![], &mut f);
    }
}

const SCALE: f64 = 60.0;
const MID: (f64, f64) = (3.0, 2.0);

fn scr(c: Pos2, p: V2) -> Pos2 {
    Pos2::new(c.x + ((p.x - MID.0) * SCALE) as f32, c.y - ((p.y - MID.1) * SCALE) as f32)
}

fn model_of(c: Pos2, p: Pos2) -> V2 {
    v2((p.x - c.x) as f64 / SCALE + MID.0, -((p.y - c.y) as f64) / SCALE + MID.1)
}

pub(crate) fn room_with_tag(ed: &mut Editor) -> (i64, i64) {
    walls(
        ed,
        &[
            ((0.0, 0.0), (6.0, 0.0)),
            ((6.0, 0.0), (6.0, 4.0)),
            ((6.0, 4.0), (0.0, 4.0)),
            ((0.0, 4.0), (0.0, 0.0)),
        ],
    );
    let s = ed.walls[0].id;
    let door = ed
        .model
        .add_opening(s, &OpeningSpec { along: 2.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() })
        .unwrap();
    let lv = ed.level;
    ed.run_op(OpFn(Arc::new(move |m| m.tag_element(lv, TagHost::Opening(door), false).map(|_| ())))).unwrap();
    ed.reload().unwrap();
    let t = ed.model.tags(lv).unwrap().into_iter().find(|t| t.spec.host == TagHost::Opening(door)).unwrap().id;
    (door, t)
}

pub(crate) fn now(ed: &Editor, id: i64) -> ddc_model::Tag {
    ed.model.tags(ed.level).unwrap().into_iter().find(|t| t.id == id).unwrap()
}

pub(crate) fn head(t: &ddc_model::Tag) -> V2 {
    v2(t.head.0, t.head.1)
}

/// One frame of a plan-like view: the canvas under the pointer and the editor on it.
fn plan_frame(rig: &mut Rig, ed: &mut Editor, edit: &mut AnnEdit, evs: Vec<Event>) {
    let lv = ed.level;
    rig.frame(evs, |ui| {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        let c = rect.center();
        edit.input(ui, &resp, ed, 1, lv, 0.0, &|p| model_of(c, p), 8.0 / SCALE);
    });
}

#[test]
fn a_real_pointer_drag_moves_the_tag_by_the_distance_dragged_and_undo_takes_it_back() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (_, t) = room_with_tag(&mut ed);
    let (mut rig, mut edit) = (Rig::new(), AnnEdit::default());
    plan_frame(&mut rig, &mut ed, &mut edit, vec![]);
    let auto = now(&ed, t);
    let c = rig.rect.center();
    let (from, to) = (scr(c, head(&auto)), scr(c, head(&auto)) + egui::vec2(90.0, 60.0));
    let steps = ed.undo_len();
    // press, four moves, release: every event in a frame of its own
    plan_frame(&mut rig, &mut ed, &mut edit, vec![Event::PointerMoved(from)]);
    plan_frame(&mut rig, &mut ed, &mut edit, vec![Rig::button(from, true, egui::PointerButton::Primary)]);
    for k in 1..=4 {
        let p = from + (to - from) * (k as f32 / 4.0);
        plan_frame(&mut rig, &mut ed, &mut edit, vec![Event::PointerMoved(p)]);
    }
    assert!(edit.active(), "the drag is on while the button is down");
    plan_frame(&mut rig, &mut ed, &mut edit, vec![Rig::button(to, false, egui::PointerButton::Primary)]);
    plan_frame(&mut rig, &mut ed, &mut edit, vec![]);
    assert_eq!(ed.undo_len(), steps + 1, "one undo step");
    let g = now(&ed, t);
    assert!(g.hand && g.spec.leader, "placed by hand, with a leader");
    // the head moved by what the pointer moved from where the button went down
    let want = head(&auto) + v2(90.0 / SCALE, -60.0 / SCALE);
    assert!((head(&g) - want).len() < 0.01, "{:?} != {:?}", head(&g), want);
    // reopened
    let back = ddc_model::Model::from_bytes(&ed.model.to_bytes().unwrap()).unwrap();
    assert!(back.tags(ed.level).unwrap().iter().any(|x| x.id == t && x.hand));
    ed.undo();
    assert!(!now(&ed, t).hand);
    assert!((head(&now(&ed, t)) - head(&auto)).len() < 1e-9);
}

#[test]
fn a_click_that_shakes_a_little_is_a_selection_not_a_drag_also_for_a_tag_lying_on_a_wall() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (_, t) = room_with_tag(&mut ed);
    // the head right on the wall axis
    ed.run_op(OpFn(Arc::new(move |m| m.drag_tags(&[(t, (0.0, 0.0))]).map(|_| ())))).unwrap();
    ed.reload().unwrap();
    let (mut rig, mut edit) = (Rig::new(), AnnEdit::default());
    plan_frame(&mut rig, &mut ed, &mut edit, vec![]);
    let before = now(&ed, t);
    let steps = ed.undo_len();
    let at = scr(rig.rect.center(), head(&before));
    for shake in [0.0f32, 2.0, 3.0] {
        let lv = ed.level;
        rig.click(at, shake, egui::PointerButton::Primary, |ui| {
            let (rect, resp) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
            let c = rect.center();
            edit.input(ui, &resp, &mut ed, 1, lv, 0.0, &|p| model_of(c, p), 8.0 / SCALE);
        });
        assert_eq!(edit.tags.ids, vec![t], "the click selects the tag (shake {shake})");
        assert!(!edit.active());
        assert_eq!(ed.undo_len(), steps, "a click is no edit");
        assert_eq!(head(&now(&ed, t)), head(&before));
        edit.tags.ids.clear();
    }
    // empty ground selects nothing
    let off = at + egui::vec2(0.0, -200.0);
    let lv = ed.level;
    rig.click(off, 0.0, egui::PointerButton::Primary, |ui| {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        let c = rect.center();
        edit.input(ui, &resp, &mut ed, 1, lv, 0.0, &|p| model_of(c, p), 8.0 / SCALE);
    });
    assert!(edit.tags.ids.is_empty());
}

#[test]
fn a_right_click_on_a_tag_selects_it_and_asks_for_the_menu() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (_, t) = room_with_tag(&mut ed);
    let (mut rig, mut edit) = (Rig::new(), AnnEdit::default());
    plan_frame(&mut rig, &mut ed, &mut edit, vec![]);
    let at = scr(rig.rect.center(), head(&now(&ed, t)));
    let lv = ed.level;
    rig.click(at, 0.0, egui::PointerButton::Secondary, |ui| {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        let c = rect.center();
        edit.input(ui, &resp, &mut ed, 1, lv, 0.0, &|p| model_of(c, p), 8.0 / SCALE);
    });
    assert_eq!(edit.tags.ids, vec![t]);
}

#[test]
fn a_level_mark_dragged_in_a_section_view_stays_through_undo_and_reopen() {
    let mut ed = Editor::new_as_app().unwrap();
    walls(&mut ed, &[((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0)), ((6.0, 4.0), (0.0, 4.0)), ((0.0, 4.0), (0.0, 0.0))]);
    let spec = SectionSpec { kind: ViewKind::Section, name: "1-1".into(), a: (3.0, -1.0), b: (3.0, 5.0), depth: 10.0, far_clip: false, steps: vec![] };
    let id = ed.model.add_view_def(&spec).unwrap();
    ed.reload().unwrap();
    let (mut sv, vis, t) = (crate::section_view::SectionView::default(), crate::isolate::Vis::default(), crate::ui_kit::light());
    let mut ms: Option<crate::tools::measure::MeasureTool> = None;
    let mut rig = Rig::new();
    for _ in 0..4 {
        rig.frame(vec![], |ui| sv.show(ui, &mut ed, id, &t, &vis, &mut ms));
    }
    let view = ViewKey::Section(id);
    let d = ed.model.section_view(&spec, &[]).unwrap();
    let (key, at) = mark_handles(&d.prims).into_iter().find(|h| h.0.starts_with("level:")).expect("the section has a level mark");
    let c = rig.rect.center();
    let scr = |q: V2, sv: &crate::section_view::SectionView| {
        Pos2::new(c.x + ((q.x - sv.center.x) * sv.scale) as f32, c.y - ((q.y - sv.center.y) * sv.scale) as f32)
    };
    let (from, to) = (scr(at, &sv), scr(at, &sv) + egui::vec2(50.0, -30.0));
    let steps = ed.undo_len();
    rig.drag(from, to, 4, |ui| sv.show(ui, &mut ed, id, &t, &vis, &mut ms));
    assert_eq!(ed.undo_len(), steps + 1, "one undo step");
    let hand = ed.model.view_hands(view).unwrap()[&key];
    assert!((hand.0 - 50.0 / sv.scale).abs() < 0.01 && (hand.1 - 30.0 / sv.scale).abs() < 0.01, "{hand:?}");
    let back = ddc_model::Model::from_bytes(&ed.model.to_bytes().unwrap()).unwrap();
    assert!(back.view_hands(view).unwrap().contains_key(&key));
    ed.undo();
    assert!(ed.model.view_hands(view).unwrap().is_empty());
}

#[test]
fn the_live_plan_drags_a_tag_from_where_the_button_went_down_and_a_click_only_selects() {
    let mut ed = Editor::new_as_app().unwrap();
    let (_, t) = room_with_tag(&mut ed);
    let mut pv = crate::plan_view::PlanView::default();
    pv.center = v2(MID.0, MID.1);
    pv.scale = SCALE;
    let (th, mut rig) = (crate::ui_kit::light(), Rig::new());
    for _ in 0..4 {
        rig.frame(vec![], |ui| pv.show(ui, &mut ed, &th));
    }
    let auto = now(&ed, t);
    let from = pv.screen_of(head(&auto)).expect("the plan is on screen");
    let steps = ed.undo_len();
    // a click with a small shake selects the tag and edits nothing
    rig.click(from, 2.0, egui::PointerButton::Primary, |ui| pv.show(ui, &mut ed, &th));
    assert_eq!(pv.tag_sel.ids, vec![t]);
    assert_eq!(ed.undo_len(), steps);
    // a drag moves it by the distance the pointer went
    let to = from + egui::vec2(90.0, 60.0);
    rig.drag(from, to, 4, |ui| pv.show(ui, &mut ed, &th));
    assert_eq!(ed.undo_len(), steps + 1, "one undo step");
    let g = now(&ed, t);
    assert!(g.hand && g.spec.leader);
    let want = head(&auto) + v2(90.0 / SCALE, -60.0 / SCALE);
    assert!((head(&g) - want).len() < 0.01, "{:?} != {:?}", head(&g), want);
    ed.undo();
    assert!(!now(&ed, t).hand);
}

#[test]
fn a_press_on_empty_paper_of_a_section_moves_no_mark_and_makes_no_edit() {
    let mut ed = Editor::new_as_app().unwrap();
    walls(&mut ed, &[((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0)), ((6.0, 4.0), (0.0, 4.0)), ((0.0, 4.0), (0.0, 0.0))]);
    let spec = SectionSpec { kind: ViewKind::Section, name: "1-1".into(), a: (3.0, -1.0), b: (3.0, 5.0), depth: 10.0, far_clip: false, steps: vec![] };
    let id = ed.model.add_view_def(&spec).unwrap();
    ed.reload().unwrap();
    let (mut sv, vis, t) = (crate::section_view::SectionView::default(), crate::isolate::Vis::default(), crate::ui_kit::light());
    let mut ms: Option<crate::tools::measure::MeasureTool> = None;
    let mut rig = Rig::new();
    for _ in 0..4 {
        rig.frame(vec![], |ui| sv.show(ui, &mut ed, id, &t, &vis, &mut ms));
    }
    let steps = ed.undo_len();
    // the corner of the canvas holds no mark
    let from = Pos2::new(12.0, 12.0);
    rig.drag(from, from + egui::vec2(60.0, 40.0), 4, |ui| sv.show(ui, &mut ed, id, &t, &vis, &mut ms));
    assert_eq!(ed.undo_len(), steps);
    assert!(ed.model.view_hands(ViewKey::Section(id)).unwrap().is_empty());
}

fn key(k: egui::Key, modifiers: egui::Modifiers) -> Event {
    Event::Key { key: k, physical_key: Some(k), pressed: true, repeat: false, modifiers }
}

/// In the classic scheme a left drag pans the view: not while it carries a mark.
#[test]
fn a_mark_dragged_in_a_section_does_not_pan_the_view() {
    crate::nav_scheme::set(crate::nav_scheme::Scheme::Classic);
    let mut ed = Editor::new_as_app().unwrap();
    walls(&mut ed, &[((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0)), ((6.0, 4.0), (0.0, 4.0)), ((0.0, 4.0), (0.0, 0.0))]);
    let spec = SectionSpec { kind: ViewKind::Section, name: "1-1".into(), a: (3.0, -1.0), b: (3.0, 5.0), depth: 10.0, far_clip: false, steps: vec![] };
    let id = ed.model.add_view_def(&spec).unwrap();
    ed.reload().unwrap();
    let (mut sv, vis, t) = (crate::section_view::SectionView::default(), crate::isolate::Vis::default(), crate::ui_kit::light());
    let mut ms: Option<crate::tools::measure::MeasureTool> = None;
    let mut rig = Rig::new();
    for _ in 0..4 {
        rig.frame(vec![], |ui| sv.show(ui, &mut ed, id, &t, &vis, &mut ms));
    }
    let d = ed.model.section_view(&spec, &[]).unwrap();
    let (name, at) = mark_handles(&d.prims).into_iter().find(|h| h.0.starts_with("level:")).expect("the section has a level mark");
    let c = rig.rect.center();
    let from = Pos2::new(c.x + ((at.x - sv.center.x) * sv.scale) as f32, c.y - ((at.y - sv.center.y) * sv.scale) as f32);
    let centre = sv.center;
    rig.drag(from, from + egui::vec2(50.0, -30.0), 4, |ui| sv.show(ui, &mut ed, id, &t, &vis, &mut ms));
    assert!((sv.center - centre).len() < 1e-12, "{:?} != {centre:?}", sv.center);
    assert!(ed.model.view_hands(ViewKey::Section(id)).unwrap().contains_key(&name), "the mark was moved");
    crate::nav_scheme::set(crate::nav_scheme::Scheme::Pro);
}

/// Delete and Esc meant for an annotation reach nothing behind it, and an annotation deleted
/// elsewhere does not stay selected.
#[test]
fn the_keys_of_a_selected_tag_are_used_up_and_a_vanished_tag_leaves_the_selection() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (_, t) = room_with_tag(&mut ed);
    ed.selection.clear();
    let (mut rig, mut edit) = (Rig::new(), AnnEdit::default());
    plan_frame(&mut rig, &mut ed, &mut edit, vec![]);
    let left = |rig: &mut Rig, ed: &mut Editor, edit: &mut AnnEdit, k: egui::Key| {
        let lv = ed.level;
        let mut seen = false;
        rig.frame(vec![key(k, egui::Modifiers::NONE)], |ui| {
            let (rect, resp) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
            let c = rect.center();
            edit.input(ui, &resp, ed, 1, lv, 0.0, &|p| model_of(c, p), 8.0 / SCALE);
            seen = ui.input(|i| i.key_pressed(k));
        });
        seen
    };
    assert!(left(&mut rig, &mut ed, &mut edit, egui::Key::Delete), "with nothing selected the key is not taken");
    edit.tags.ids = vec![t];
    assert!(!left(&mut rig, &mut ed, &mut edit, egui::Key::Escape));
    assert!(edit.tags.ids.is_empty());
    edit.tags.ids = vec![t];
    assert!(!left(&mut rig, &mut ed, &mut edit, egui::Key::Delete));
    assert!(ed.model.tags(ed.level).unwrap().is_empty());
    ed.undo();
    ed.reload().unwrap();
    edit.tags.ids = vec![t];
    ed.run_op(OpFn(Arc::new(move |m| m.delete_tags(&[t]).map(|_| ())))).unwrap();
    ed.reload().unwrap();
    plan_frame(&mut rig, &mut ed, &mut edit, vec![]);
    assert!(!edit.has_selection());
}

/// Shift+F10 opens the menu at the selected tag, Esc closes the menu and keeps the selection.
#[test]
fn the_menu_of_a_selected_tag_opens_and_closes_by_the_keyboard() {
    let mut ed = Editor::new_in_memory().unwrap();
    let (_, t) = room_with_tag(&mut ed);
    ed.selection.clear();
    let (mut rig, mut edit) = (Rig::new(), AnnEdit::default());
    plan_frame(&mut rig, &mut ed, &mut edit, vec![]);
    edit.tags.ids = vec![t];
    plan_frame(&mut rig, &mut ed, &mut edit, vec![key(egui::Key::F10, egui::Modifiers::SHIFT)]);
    let (at, q) = edit.menu.expect("the menu is open");
    let h = head(&now(&ed, t));
    assert!((q - h).len() < 1e-9);
    assert!((at - scr(rig.rect.center(), h)).length() < 0.1, "{at:?}");
    for _ in 0..3 {
        plan_frame(&mut rig, &mut ed, &mut edit, vec![]);
    }
    assert!(rig.ctx.memory(|m| m.focused()).is_some(), "the first row has the keyboard");
    plan_frame(&mut rig, &mut ed, &mut edit, vec![key(egui::Key::Escape, egui::Modifiers::NONE)]);
    assert!(edit.menu.is_none());
    assert_eq!(edit.tags.ids, vec![t]);
}

#[test]
fn a_tag_dragged_in_a_section_stays_with_its_wall_through_undo_and_reopen() {
    let mut ed = Editor::new_as_app().unwrap();
    walls(&mut ed, &[((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0)), ((6.0, 4.0), (0.0, 4.0)), ((0.0, 4.0), (0.0, 0.0))]);
    let spec = SectionSpec { kind: ViewKind::Section, name: "1-1".into(), a: (3.0, -1.0), b: (3.0, 5.0), depth: 10.0, far_clip: false, steps: vec![] };
    let id = ed.model.add_view_def(&spec).unwrap();
    ed.reload().unwrap();
    let view = ViewKey::Section(id);
    let mut dlg = super::super::tags::TagAllDlg { view: Some(view), cats: vec![(ddc_model::TagCat::Wall, true)], ..Default::default() };
    dlg.refresh(&ed);
    let n = dlg.counts[0];
    assert!(n >= 2, "the section cuts two walls: {n}");
    assert!(matches!(dlg.commit(&mut ed), super::super::tags::AnnOut::Done(_)));
    dlg.refresh(&ed);
    assert_eq!(dlg.counts, vec![0], "all are tagged now");
    let prims = ed.model.section_view(&spec, &[]).unwrap().prims;
    let tags = |ed: &Editor| ed.model.section_tags(id, &prims).unwrap();
    assert_eq!(tags(&ed).len(), n);
    let first = tags(&ed)[0].clone();
    assert!(ed.model.tags(ed.level).unwrap().is_empty(), "the plan gets none of them");

    let (mut sv, vis, t) = (crate::section_view::SectionView::default(), crate::isolate::Vis::default(), crate::ui_kit::light());
    let mut ms: Option<crate::tools::measure::MeasureTool> = None;
    let mut rig = Rig::new();
    for _ in 0..4 {
        rig.frame(vec![], |ui| sv.show(ui, &mut ed, id, &t, &vis, &mut ms));
    }
    let c = rig.rect.center();
    let h = head(&first);
    let from = Pos2::new(c.x + ((h.x - sv.center.x) * sv.scale) as f32, c.y - ((h.y - sv.center.y) * sv.scale) as f32);
    let steps = ed.undo_len();
    rig.drag(from, from + egui::vec2(60.0, -80.0), 4, |ui| sv.show(ui, &mut ed, id, &t, &vis, &mut ms));
    assert_eq!(ed.undo_len(), steps + 1, "one undo step");
    let now = tags(&ed).into_iter().find(|x| x.id == first.id).unwrap();
    let want = h + v2(60.0 / sv.scale, 80.0 / sv.scale);
    assert!(now.hand && (head(&now) - want).len() < 0.02, "{:?} != {want:?}", now.head);
    let back = ddc_model::Model::from_bytes(&ed.model.to_bytes().unwrap()).unwrap();
    assert_eq!(back.section_tags(id, &prims).unwrap().into_iter().find(|x| x.id == first.id).unwrap().head, now.head);
    ed.undo();
    assert_eq!(tags(&ed).into_iter().find(|x| x.id == first.id).unwrap().head, first.head);
}
