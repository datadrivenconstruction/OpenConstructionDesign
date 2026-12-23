// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Space in the whole window with real events: a tap opens the palette, Space held with a left
//! drag pans the plan, changes nothing in the model and opens nothing.
use super::EditorApp;
use crate::editor::Editor;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect};

struct Win {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
}

impl Win {
    fn new() -> Self {
        crate::nav_scheme::set(crate::nav_scheme::Scheme::Pro);
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 2.0), (4.0, 2.0))]);
        let mut a = EditorApp::new(ed, None, "test".into());
        a.sh.cat = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En);
        a.chrome.start.open = false;
        a.chrome.onboard.quiet = true;
        let mut w = Win { a, ctx: egui::Context::default(), t: 0.0 };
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

    fn space(&mut self, pressed: bool) {
        self.frame(vec![Event::Key {
            key: Key::Space,
            physical_key: Some(Key::Space),
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
    }
}

/// A lock of the context taken inside another one stops a debug build with "Deadlock?".
#[test]
fn idle_frames_with_the_pointer_over_the_window_never_hang() {
    for scheme in crate::nav_scheme::Scheme::ALL {
        let mut w = Win::new();
        crate::nav_scheme::set(scheme);
        // ribbon, browser, canvas, properties, status bar
        for at in [(400.0, 60.0), (80.0, 400.0), (640.0, 400.0), (1200.0, 400.0), (640.0, 790.0)] {
            w.frame(vec![Event::PointerMoved(Pos2::new(at.0, at.1))]);
            for _ in 0..3 {
                w.frame(vec![]);
            }
        }
        w.frame(vec![Event::PointerMoved(Pos2::new(640.0, 400.0))]);
        w.space(true);
        w.space(false);
        w.frame(vec![]);
        assert!(w.a.sh.palette.open, "{}: a Space tap did not open the palette", scheme.key());
    }
    crate::nav_scheme::set(crate::nav_scheme::Scheme::Pro);
}

#[test]
fn a_space_tap_opens_the_palette() {
    let mut w = Win::new();
    w.frame(vec![Event::PointerMoved(Pos2::new(640.0, 400.0))]);
    w.space(true);
    w.space(false);
    w.frame(vec![]);
    assert!(w.a.sh.palette.open, "a Space tap with the pointer in the window did not open the palette");
}

#[test]
fn space_with_a_left_drag_pans_and_neither_edits_nor_opens_the_palette() {
    let mut w = Win::new();
    let (a, b) = (Pos2::new(640.0, 400.0), Pos2::new(700.0, 430.0));
    let before = (w.a.plan.center, w.a.ed.pushes);
    let btn = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    w.frame(vec![Event::PointerMoved(a)]);
    w.space(true);
    w.frame(vec![btn(a, true)]);
    for k in 1..=6 {
        w.frame(vec![Event::PointerMoved(a + (b - a) * (k as f32 / 6.0))]);
    }
    w.frame(vec![btn(b, false)]);
    w.space(false);
    w.frame(vec![]);
    assert!((w.a.plan.center - before.0).len() > 0.01, "Space + left drag did not pan the plan");
    assert_eq!(w.a.ed.pushes, before.1, "the drag changed the model");
    assert!(!w.a.sh.palette.open, "the end of a Space drag opened the palette");
}
