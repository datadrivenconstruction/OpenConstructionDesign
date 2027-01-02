// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A tag in the whole window with real events: Space + left drag that starts on it pans the plan
//! and leaves the tag where it was; one right click on it opens one menu, not two.
use super::EditorApp;
use crate::editor::Editor;
use crate::modify_tools::ann_edit::tests::{head, now, room_with_tag};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect};

struct Win {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
    tag: i64,
}

impl Win {
    fn new() -> Self {
        crate::nav_scheme::set(crate::nav_scheme::Scheme::Pro);
        let mut ed = Editor::new_in_memory().unwrap();
        let (_, tag) = room_with_tag(&mut ed);
        let mut a = EditorApp::new(ed, None, "test".into());
        a.sh.cat = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En);
        a.chrome.start.open = false;
        a.chrome.onboard.quiet = true;
        a.plan.center = ddc_geom::v2(3.0, 2.0);
        a.plan.scale = 80.0;
        let mut w = Win { a, ctx: egui::Context::default(), t: 0.0, tag };
        for _ in 0..6 {
            w.frame(vec![]);
        }
        w
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.t += 0.1;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 800.0))),
            time: Some(self.t),
            events,
            ..Default::default()
        };
        let a = &mut self.a;
        let _ = self.ctx.run(input, |c| a.ui(c, None));
    }

    fn key(&mut self, k: Key, pressed: bool) {
        self.frame(vec![Event::Key { key: k, physical_key: Some(k), pressed, repeat: false, modifiers: Modifiers::NONE }]);
    }

    fn on_tag(&self) -> Pos2 {
        let t = now(&self.a.ed, self.tag);
        self.a.plan.screen_of(head(&t)).expect("the plan is on screen")
    }
}

fn btn(pos: Pos2, b: PointerButton, pressed: bool) -> Event {
    Event::PointerButton { pos, button: b, pressed, modifiers: Modifiers::NONE }
}

#[test]
fn space_with_a_left_drag_that_starts_on_a_tag_pans_and_leaves_the_tag() {
    let mut w = Win::new();
    let a = w.on_tag();
    let b = a + egui::vec2(70.0, 40.0);
    let (centre, steps, tag) = (w.a.plan.center, w.a.ed.undo_len(), now(&w.a.ed, w.tag));
    w.frame(vec![Event::PointerMoved(a)]);
    w.key(Key::Space, true);
    w.frame(vec![btn(a, PointerButton::Primary, true)]);
    for k in 1..=6 {
        w.frame(vec![Event::PointerMoved(a + (b - a) * (k as f32 / 6.0))]);
    }
    w.frame(vec![btn(b, PointerButton::Primary, false)]);
    w.key(Key::Space, false);
    w.frame(vec![]);
    assert!((w.a.plan.center - centre).len() > 0.01, "Space + left drag on a tag did not pan the plan");
    let after = now(&w.a.ed, w.tag);
    assert_eq!((after.head, after.hand), (tag.head, tag.hand), "the tag moved with the pan");
    assert_eq!(w.a.ed.undo_len(), steps, "the pan made an edit");
}

#[test]
fn one_right_click_on_a_tag_opens_exactly_one_menu() {
    let mut w = Win::new();
    let at = w.on_tag();
    w.frame(vec![Event::PointerMoved(at)]);
    w.frame(vec![btn(at, PointerButton::Secondary, true)]);
    w.frame(vec![btn(at, PointerButton::Secondary, false)]);
    w.frame(vec![]);
    w.frame(vec![]);
    assert!(w.a.plan.ann_menu_open(), "the annotation menu did not open");
    assert!(w.a.quick.menu.is_none(), "the general menu opened beside the annotation menu");
}

/// The menu of a selected tag without a mouse: Shift+F10 opens it, Down and Enter run its second row.
#[test]
fn the_menu_of_a_tag_works_from_the_keyboard() {
    let mut w = Win::new();
    let tag = w.tag;
    w.a.ed.run_op(crate::editor::OpFn(std::sync::Arc::new(move |m| m.drag_tags(&[(tag, (1.0, 1.0))]).map(|_| ())))).unwrap();
    w.a.ed.reload().unwrap();
    assert!(now(&w.a.ed, tag).hand);
    w.a.ed.selection.clear();
    w.a.plan.tag_sel.ids = vec![tag];
    w.frame(vec![]);
    let key = |key, pressed, modifiers| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers };
    w.frame(vec![key(Key::F10, true, Modifiers::SHIFT)]);
    w.frame(vec![key(Key::F10, false, Modifiers::SHIFT)]);
    assert!(w.a.plan.ann_menu_open(), "Shift+F10 opened no menu");
    for _ in 0..3 {
        w.frame(vec![]);
    }
    for k in [Key::ArrowDown, Key::Enter] {
        w.key(k, true);
        w.key(k, false);
    }
    assert!(!w.a.plan.ann_menu_open());
    assert!(!now(&w.a.ed, tag).hand, "the row after the tag types puts the tag back to its automatic place");
    assert_eq!(w.a.plan.tag_sel.ids, vec![tag]);
}

/// With the door tool armed the right button is not the tag's.
#[test]
fn a_right_click_with_the_door_tool_opens_no_menu_of_a_tag() {
    let mut w = Win::new();
    assert!(w.a.run("arch.door"));
    let at = w.on_tag();
    w.frame(vec![Event::PointerMoved(at)]);
    w.frame(vec![btn(at, PointerButton::Secondary, true)]);
    w.frame(vec![btn(at, PointerButton::Secondary, false)]);
    w.frame(vec![]);
    assert!(w.a.ed.opening_mode, "the tool stays");
    assert!(!w.a.plan.ann_menu_open());
}
