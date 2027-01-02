// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The zoom keys in the whole window with real events: plan, 3D, section and sheet; held keys;
//! signs typed into a length or a field stay typing; the Enter that ends a tool starts none.
use super::EditorApp;
use crate::editor::Editor;
use crate::nav_keys::{BUTTON_NOTCHES, IN_CMD, OUT_CMD};
use crate::nav_scheme::{pro::WHEEL_STEP, set, set_touchpad, Scheme};
use crate::wall_tool::Mode;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect};

struct Win {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
    mods: Modifiers,
}

/// Over the middle of the view area, clear of the panels.
const OVER: Pos2 = Pos2::new(620.0, 430.0);
const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };

impl Win {
    fn new() -> Self {
        set(Scheme::Pro);
        set_touchpad(false);
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 2.0), (4.0, 2.0))]);
        ed.set_mode(Mode::Select);
        let mut a = EditorApp::new(ed, None, "test".into());
        a.sh.cat = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En);
        a.chrome.start.open = false;
        a.chrome.onboard.quiet = true;
        let mut w = Win { a, ctx: egui::Context::default(), t: 0.0, mods: Modifiers::NONE };
        w.frame(vec![Event::PointerMoved(OVER)]);
        w.idle();
        w
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.t += 0.1;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 800.0))),
            time: Some(self.t),
            modifiers: self.mods,
            events,
            ..Default::default()
        };
        let a = &mut self.a;
        let _ = self.ctx.run(input, |c| a.ui(c, None));
    }

    fn idle(&mut self) {
        for _ in 0..6 {
            self.frame(vec![]);
        }
    }

    fn press(&mut self, key: Key, physical: Key, sign: &str, modifiers: Modifiers) {
        self.mods = modifiers;
        let mut ev = vec![Event::Key { key, physical_key: Some(physical), pressed: true, repeat: false, modifiers }];
        if !modifiers.command {
            ev.push(Event::Text(sign.into()));
        }
        self.frame(ev);
    }

    fn release(&mut self, key: Key, physical: Key) {
        self.mods = Modifiers::NONE;
        self.frame(vec![Event::Key { key, physical_key: Some(physical), pressed: false, repeat: false, modifiers: Modifiers::NONE }]);
    }

    fn tap(&mut self, key: Key, sign: &str, m: Modifiers) {
        self.press(key, key, sign, m);
        self.release(key, key);
    }

    /// The point of the plan under `p`.
    fn under(&self, p: Pos2) -> (f64, f64) {
        let o = self.a.plan.screen_of(ddc_geom::v2(0.0, 0.0)).expect("the plan is on screen");
        (f64::from(p.x - o.x) / self.a.plan.scale, f64::from(o.y - p.y) / self.a.plan.scale)
    }

    fn click(&mut self, p: Pos2) {
        self.frame(vec![Event::PointerMoved(p)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
        }
        self.frame(vec![]);
    }
}

#[test]
fn space_and_f_turn_the_selected_doors() {
    let mut w = Win::new();
    let wall = w.a.ed.walls[0].id;
    let spec = ddc_model::OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
    let door = w.a.ed.model.add_opening(wall, &spec).unwrap();
    w.a.ed.reload().unwrap();
    w.a.ed.selection = vec![crate::editor::Sel::Opening(door)];
    let swing = |w: &Win| w.a.ed.model.opening_swing(door).unwrap();
    w.frame(vec![]);
    w.tap(Key::Space, " ", Modifiers::NONE);
    w.idle();
    assert!(swing(&w).side && !swing(&w).hinge && !w.a.sh.palette.open);
    w.tap(Key::F, "f", Modifiers::NONE);
    w.idle();
    w.idle();
    assert!(swing(&w).hinge, "F alone turns the hand once no second letter came");
    w.a.ed.undo();
    assert!(swing(&w).side && !swing(&w).hinge, "one step each");
    // nothing selected: Space is the palette again
    w.a.ed.selection.clear();
    w.tap(Key::Space, " ", Modifiers::NONE);
    w.idle();
    assert!(w.a.sh.palette.open);
}

fn step(n: f64) -> f64 {
    f64::from(WHEEL_STEP).powf(n)
}

fn close(a: f64, b: f64) -> bool {
    (a / b - 1.0).abs() < 1e-3
}

#[test]
fn plus_and_minus_zoom_the_plan_by_one_notch_about_the_pointer() {
    for (key, sign, m, n) in [
        (Key::Plus, "+", Modifiers::NONE, 1.0),
        (Key::Plus, "+", Modifiers::SHIFT, 1.0),
        (Key::Equals, "=", Modifiers::NONE, 1.0),
        (Key::Minus, "-", Modifiers::NONE, -1.0),
    ] {
        for s in Scheme::ALL {
            let mut w = Win::new();
            set(s);
            let (k0, at) = (w.a.plan.scale, w.under(OVER));
            w.tap(key, sign, m);
            assert!(close(w.a.plan.scale, k0 * step(n)), "{s:?} {key:?} {m:?}: {k0} to {}", w.a.plan.scale);
            let now = w.under(OVER);
            assert!((now.0 - at.0).hypot(now.1 - at.1) < 2e-3, "{s:?} {key:?}: the point left the pointer");
            w.idle();
            assert!(close(w.a.plan.scale, k0 * step(n)), "{s:?} {key:?}: the zoom went on");
        }
    }
    set(Scheme::Pro);
}

#[test]
fn without_the_pointer_over_the_plan_the_middle_of_it_stays() {
    let mut w = Win::new();
    w.frame(vec![Event::PointerMoved(Pos2::new(4.0, 797.0))]);
    let (k0, c0) = (w.a.plan.scale, w.a.plan.center);
    w.tap(Key::Plus, "+", Modifiers::NONE);
    assert!(close(w.a.plan.scale, k0 * step(1.0)));
    assert!((w.a.plan.center - c0).len() < 1e-6);
}

#[test]
fn a_held_key_zooms_on_and_stops_with_its_release() {
    let mut w = Win::new();
    let k0 = w.a.plan.scale;
    w.press(Key::Plus, Key::Equals, "+", Modifiers::SHIFT);
    w.frame(vec![]);
    assert!(close(w.a.plan.scale, k0 * step(1.0)), "a short press is one step");
    // the system repeats the key: no steps of its own
    let again = Event::Key { key: Key::Plus, physical_key: Some(Key::Equals), pressed: true, repeat: true, modifiers: Modifiers::SHIFT };
    w.frame(vec![again.clone()]);
    assert!(close(w.a.plan.scale, k0 * step(1.0)), "a repeat before the hold time is no step");
    // the next frame ends on the hold time itself, where rounding decides
    w.frame(vec![again.clone()]);
    let mut last = w.a.plan.scale;
    for _ in 0..8 {
        w.frame(vec![again.clone()]);
        let now = w.a.plan.scale;
        assert!(now > last && now < last * step(2.0), "{last} to {now}");
        last = now;
    }
    // Shift is let go first: the same key now reads "="
    w.release(Key::Equals, Key::Equals);
    let k1 = w.a.plan.scale;
    w.idle();
    assert_eq!(w.a.plan.scale, k1, "the key is up");
    w.press(Key::Plus, Key::Equals, "+", Modifiers::SHIFT);
    w.release(Key::Plus, Key::Equals);
    assert!(close(w.a.plan.scale, k1 * step(1.0)), "the next press counts");
}

#[test]
fn a_held_key_stops_when_the_window_loses_the_keyboard() {
    let mut w = Win::new();
    w.press(Key::Minus, Key::Minus, "-", Modifiers::NONE);
    w.frame(vec![Event::WindowFocused(false)]);
    let k = w.a.plan.scale;
    w.idle();
    assert_eq!(w.a.plan.scale, k);
}

/// "-" in a length being drawn is a sign of it; Alt with the same key zooms and types nothing.
#[test]
fn signs_typed_into_a_length_do_not_zoom() {
    let mut w = Win::new();
    w.a.run("arch.wall");
    w.idle();
    w.click(OVER);
    w.frame(vec![Event::PointerMoved(OVER + egui::vec2(60.0, 0.0))]);
    w.frame(vec![Event::Text("3".into())]);
    let k0 = w.a.plan.scale;
    let typed = |w: &Win| w.a.ed.wall_draft().input.clone();
    assert_eq!(typed(&w), "3", "the length is being typed");
    for (key, sign) in [(Key::Minus, "-"), (Key::Plus, "+"), (Key::Equals, "=")] {
        w.tap(key, sign, Modifiers::NONE);
        w.idle();
        assert_eq!(w.a.plan.scale, k0, "{sign} zoomed while a length was typed");
    }
    let before = typed(&w);
    w.tap(Key::Plus, "+", Modifiers::ALT);
    assert!(close(w.a.plan.scale, k0 * step(1.0)), "Alt with the key zooms while drawing");
    assert_eq!(typed(&w), before, "and types nothing");
    assert!(w.a.ed.is_busy(), "the wall goes on");
}

/// One key pressed, its text and the release, all in one frame.
fn stroke(key: Key, sign: &str) -> Vec<Event> {
    let k = |pressed| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::NONE };
    vec![k(true), Event::Text(sign.into()), k(false)]
}

const SIGNS: [(Key, &str); 3] = [(Key::Minus, "-"), (Key::Plus, "+"), (Key::Equals, "=")];

#[test]
fn a_sign_in_the_frame_of_a_command_is_for_its_tool() {
    for (key, sign) in SIGNS {
        for split in [false, true] {
            let mut w = Win::new();
            let k0 = w.a.plan.scale;
            let mut ev = stroke(Key::W, "w");
            if split {
                w.frame(std::mem::take(&mut ev));
            }
            ev.extend(stroke(Key::A, "a"));
            ev.extend(stroke(key, sign));
            w.frame(ev);
            w.idle();
            assert_eq!(w.a.ed.wall_draft().input, sign, "split {split}");
            assert!(close(w.a.plan.scale, k0), "{sign} split {split}: the view zoomed");
        }
    }
}

#[test]
fn a_sign_after_half_a_command_does_not_zoom_and_later_does() {
    for (key, sign) in SIGNS {
        let mut w = Win::new();
        let k0 = w.a.plan.scale;
        w.frame(stroke(Key::W, "w"));
        w.tap(key, sign, Modifiers::NONE);
        assert!(close(w.a.plan.scale, k0), "{sign}: W waits for its second letter");
        (0..12).for_each(|_| w.frame(vec![]));
        w.tap(key, sign, Modifiers::NONE);
        assert!(!close(w.a.plan.scale, k0), "{sign}: the wait is over");
    }
}

#[test]
fn a_sign_before_a_letter_still_zooms() {
    for (key, sign) in SIGNS {
        let mut w = Win::new();
        let k0 = w.a.plan.scale;
        let mut ev = stroke(key, sign);
        ev.extend(stroke(Key::W, "w"));
        w.frame(ev);
        let n = if sign == "-" { -1.0 } else { 1.0 };
        assert!(close(w.a.plan.scale, k0 * step(n)), "{sign}");
    }
}

#[test]
fn a_field_the_palette_and_the_interface_zoom_keep_their_keys() {
    let mut w = Win::new();
    let k0 = w.a.plan.scale;
    w.ctx.memory_mut(|m| m.request_focus(egui::Id::new("some field")));
    w.press(Key::Minus, Key::Minus, "-", Modifiers::NONE);
    assert_eq!(w.a.plan.scale, k0, "a field has the keyboard");
    w.release(Key::Minus, Key::Minus);
    w.idle();
    w.a.sh.palette.open = true;
    w.idle();
    w.tap(Key::Minus, "-", Modifiers::NONE);
    assert_eq!(w.a.plan.scale, k0, "the palette is open");
    w.a.sh.palette.open = false;
    w.idle();
    for key in [Key::Plus, Key::Equals, Key::Minus] {
        w.tap(key, "", CTRL);
        w.idle();
        assert!(close(w.a.plan.scale, k0), "Ctrl with {key:?} is the interface zoom");
    }
}

#[test]
fn the_commands_zoom_about_the_middle_of_the_view() {
    let mut w = Win::new();
    let (k0, c0) = (w.a.plan.scale, w.a.plan.center);
    for (id, n) in [(IN_CMD, 1.0), (OUT_CMD, 0.0)] {
        assert!(w.a.run(id));
        w.frame(vec![]);
        w.frame(vec![]);
        assert!(close(w.a.plan.scale, k0 * step(n * f64::from(BUTTON_NOTCHES))), "{id}: {}", w.a.plan.scale);
        assert!((w.a.plan.center - c0).len() < 1e-6, "{id}: the middle moved");
    }
}

#[test]
fn a_new_key_of_the_command_zooms_and_the_old_ones_no_more() {
    let mut w = Win::new();
    w.a.quick.keys.set_chord(IN_CMD, Some("Ctrl+Alt+I"));
    w.a.quick.bind = ddc_ui::keymap::Bindings::build(&w.a.sh.reg, &w.a.quick.keys);
    w.a.quick.built = true;
    let k0 = w.a.plan.scale;
    w.tap(Key::Plus, "+", Modifiers::NONE);
    assert_eq!(w.a.plan.scale, k0);
    w.tap(Key::I, "", Modifiers { alt: true, ..CTRL });
    assert!(close(w.a.plan.scale, k0 * step(1.0)));
}

#[test]
fn the_keys_zoom_the_3d_view_and_not_while_a_tool_types_there() {
    let mut w = Win::new();
    w.a.view3d = true;
    w.idle();
    w.idle();
    let d0 = f64::from(w.a.view.camera.distance);
    w.tap(Key::Plus, "+", Modifiers::NONE);
    assert!(close(f64::from(w.a.view.camera.distance), d0 / step(1.0)));
    w.tap(Key::Minus, "-", Modifiers::NONE);
    assert!(close(f64::from(w.a.view.camera.distance), d0));
    w.a.run("arch.wall");
    w.idle();
    let d1 = w.a.view.camera.distance;
    w.tap(Key::Minus, "-", Modifiers::NONE);
    w.idle();
    assert_eq!(w.a.view.camera.distance, d1, "the wall tool reads lengths");
    w.tap(Key::Minus, "-", Modifiers::ALT);
    assert!(close(f64::from(w.a.view.camera.distance), f64::from(d1) * step(1.0)));
}

fn open_section(w: &mut Win) {
    open_cut(w, ddc_model::ViewKind::Section);
}

fn open_cut(w: &mut Win, kind: ddc_model::ViewKind) {
    let spec = ddc_model::SectionSpec {
        kind,
        name: "S".into(),
        a: (-2.0, 1.0),
        b: (6.0, 1.0),
        depth: 6.0,
        far_clip: true,
        steps: vec![],
    };
    let id = w.a.ed.model.add_view_def(&spec).unwrap();
    w.a.ed.reload().unwrap();
    w.a.section = Some(id);
    w.idle();
    w.idle();
}

/// With the split screen "Level" works in the section pane, not in a window of its own.
#[test]
fn the_level_tool_works_in_the_section_pane() {
    let mut w = Win::new();
    open_section(&mut w);
    let id = w.a.section.unwrap();
    w.a.panes.on = true;
    w.a.open_view(id);
    w.a.section = None;
    w.idle();
    w.idle();
    assert_eq!(w.a.panes.active_view(), Some(id));
    assert!(w.a.run("arch.level"));
    assert!(w.a.level_edit.is_none(), "a window instead of the tool");
    assert_eq!(w.a.active_command(), Some("arch.level"));
    let slot = w.a.panes.active;
    let body = w.a.panes.drawn.iter().find(|d| d.0 == slot).unwrap().1;
    w.frame(vec![Event::PointerMoved(body.center())]);
    for (k, s) in [(Key::Num7, "7"), (Key::M, "m")] {
        w.tap(k, s, Modifiers::NONE);
    }
    w.frame(vec![Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    w.release(Key::Enter, Key::Enter);
    assert!(w.a.ed.levels().iter().any(|l| (l.2 - 7.0).abs() < 1e-9), "{:?}", w.a.ed.status);
    // a sign is no zoom, a space no palette, and Enter repeats no command
    for (s, z) in [("-1500", -1.5), ("3000+300", 3.3), ("6 mm+6300", 6.306)] {
        let n = w.a.ed.levels().len();
        for c in s.chars() {
            let key = match c {
                ' ' => Key::Space,
                '+' => Key::Plus,
                '-' => Key::Minus,
                c => Key::from_name(&c.to_uppercase().to_string()).unwrap(),
            };
            w.tap(key, &c.to_string(), Modifiers::NONE);
        }
        assert_eq!(w.a.panes.sviews()[slot].level_text, s);
        assert!(!w.a.sh.palette.open, "{s}");
        w.frame(vec![Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        w.release(Key::Enter, Key::Enter);
        assert!(w.a.ed.levels().iter().any(|l| (l.2 - z).abs() < 1e-9), "{s}: {:?}", w.a.ed.status);
        assert_eq!((w.a.ed.levels().len(), w.a.active_command()), (n + 1, Some("arch.level")), "{s}");
        assert!(w.a.level_edit.is_none(), "{s}");
    }
    // the plan pane has no such tool: the command is over there
    w.a.panes.focus(crate::view_panes::Src::Plan(w.a.ed.level));
    w.a.sync_level_tool();
    assert_eq!(w.a.active_command(), None);
}

/// The elevation of a new level typed key by key in the whole window: spaces, units and sums reach
/// it, no palette and no command opens; a click places the level at the typed elevation too.
#[test]
fn a_level_elevation_is_typed_in_a_section() {
    let mut w = Win::new();
    open_section(&mut w);
    w.a.run("arch.level");
    w.frame(vec![Event::PointerMoved(OVER)]);
    let put = |w: &mut Win, s: &str| {
        for c in s.chars() {
            let key = match c {
                ' ' => Key::Space,
                '+' => Key::Plus,
                c => Key::from_name(&c.to_uppercase().to_string()).unwrap(),
            };
            w.tap(key, &c.to_string(), Modifiers::NONE);
        }
        assert_eq!(w.a.sview.level_text, s);
        assert!(!w.a.sh.palette.open && w.a.sview.level_tool, "{s}");
    };
    let has = |w: &Win, z: f64| w.a.ed.levels().iter().any(|l| (l.2 - z).abs() < 1e-9);
    let enter = |w: &mut Win| {
        w.frame(vec![Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        w.release(Key::Enter, Key::Enter);
    };
    for (s, z) in [("3137", 3.137), ("6 mm+6300", 6.306)] {
        put(&mut w, s);
        enter(&mut w);
        assert!(has(&w, z), "{s}: {:?}", w.a.ed.status);
    }
    let n = w.a.ed.levels().len();
    put(&mut w, "7x");
    enter(&mut w);
    assert_eq!((w.a.ed.levels().len(), w.a.sview.level_text.as_str()), (n, "7x"));
    w.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    w.release(Key::Escape, Key::Escape);
    assert!(w.a.sview.level_tool && w.a.sview.level_text.is_empty(), "the first Esc takes the text");
    put(&mut w, "9m");
    enter(&mut w);
    assert!(has(&w, 9.0), "{:?}", w.a.ed.status);
    put(&mut w, "11111");
    w.click(OVER);
    assert!(has(&w, 11.111), "{:?}", w.a.ed.status);
    assert_eq!(w.a.ed.levels().len(), n + 2, "one level for the click");
}

#[test]
fn the_keys_zoom_a_section_and_a_sheet() {
    let mut w = Win::new();
    open_section(&mut w);
    let k0 = w.a.sview.scale;
    assert!(k0 > 0.0, "the section is drawn");
    w.tap(Key::Plus, "+", Modifiers::NONE);
    assert!(close(w.a.sview.scale, k0 * step(1.0)), "section: {k0} to {}", w.a.sview.scale);

    w.a.section = None;
    let sheet = w.a.ed.model.add_sheet(&ddc_model::SheetDef::new("A-101", "a")).unwrap();
    crate::sheet_view::open(sheet);
    w.idle();
    let k0 = f64::from(crate::sheet_view::zoom_now().expect("the sheet is drawn"));
    w.tap(Key::Minus, "-", Modifiers::NONE);
    let k1 = f64::from(crate::sheet_view::zoom_now().unwrap());
    assert!(close(k1, k0 / step(1.0)), "sheet: {k0} to {k1}");
    w.a.run("view.zoom_fit");
    w.idle();
    assert!(close(f64::from(crate::sheet_view::zoom_now().unwrap()), k0), "fit shows the whole sheet");
    crate::sheet_view::deactivate();
}

#[test]
fn a_walk_key_let_go_while_a_field_has_focus_does_not_stay_held() {
    let mut w = Win::new();
    let key = |k: Key, pressed| Event::Key { key: k, physical_key: Some(k), pressed, repeat: false, modifiers: Modifiers::NONE };
    let _ = w.ctx.run(egui::RawInput { events: vec![key(Key::W, true)], ..Default::default() }, |c| {
        assert!(crate::nav_keys::placed_down(c).contains(&Key::W));
    });
    // nothing walks now: only the frame call sees the release
    let (a, mut text) = (&mut w.a, String::new());
    let _ = w.ctx.run(egui::RawInput { events: vec![key(Key::W, false)], ..Default::default() }, |c| {
        egui::CentralPanel::default().show(c, |ui| ui.text_edit_singleline(&mut text).request_focus());
        crate::nav_keys::frame(a, c);
    });
    let _ = w.ctx.run(egui::RawInput { events: vec![key(Key::A, true)], ..Default::default() }, |c| {
        assert!(!crate::nav_keys::placed_down(c).contains(&Key::W), "W is still held");
    });
}

/// Corners and text typed so far stay when the armed button brings the plan back.
#[test]
fn the_button_of_an_armed_tool_keeps_what_is_drawn() {
    use crate::wall_tool::Event as Plan;
    for id in ["arch.wall", "arch.floor"] {
        let mut w = Win::new();
        open_section(&mut w);
        let section = w.a.section.take();
        w.idle();
        assert!(w.a.run(id), "{id}");
        w.idle();
        for e in [Plan::Move(ddc_geom::v2(1.0, 5.0)), Plan::Click(ddc_geom::v2(1.0, 5.0)), Plan::Char('3'), Plan::Char('5')] {
            w.a.ed.handle(e);
        }
        let drawn = w.a.ed.chain();
        assert_eq!(drawn.len(), 1, "{id}");
        assert_eq!(w.a.ed.typed_text().map(|t| t.0), Some("35"), "{id}");
        w.a.section = section;
        w.idle();
        assert!(w.a.run(id), "{id}");
        assert_eq!((w.a.active_command(), w.a.section), (Some(id), None), "{id}: the plan is in front");
        assert_eq!(w.a.ed.chain(), drawn, "{id}");
        assert_eq!(w.a.ed.typed_text().map(|t| t.0), Some("35"), "{id}");
    }
}

/// A tool of the plan with a section opened over it: a click there says where the tool draws and
/// selects nothing; its button pressed again brings the plan.
#[test]
fn a_drawing_tool_says_that_it_does_not_draw_in_a_section() {
    for id in ["arch.wall", "arch.floor", "arch.grid"] {
        let mut w = Win::new();
        open_section(&mut w);
        let section = w.a.section.take();
        w.idle();
        assert!(w.a.run(id), "{id}");
        w.idle();
        w.a.section = section;
        w.idle();
        let walls = w.a.ed.walls.len();
        w.click(OVER);
        let plan = crate::tr("view_cmds.goto.kind.plan", &[]);
        let said = w.a.ed.status.clone().unwrap_or_default();
        assert!(said.contains(&crate::tr(&format!("cmd.{id}"), &[])) && said.contains(&plan), "{id}: {said}");
        assert!(w.a.ed.selection.is_empty() && w.a.ed.walls.len() == walls, "{id}");
        assert_eq!((w.a.active_command(), w.a.section), (Some(id), section), "{id}: the tool stays armed");
        assert!(w.a.run(id), "{id}");
        w.idle();
        assert_eq!((w.a.active_command(), w.a.section), (Some(id), None), "{id}: the plan is in front");
    }
}

fn enter(w: &mut Win) {
    w.frame(vec![Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    w.release(Key::Enter, Key::Enter);
    w.idle();
}

/// The wall tool was used last and is put away.
fn wall_was_last(w: &mut Win) {
    assert!(w.a.run("arch.wall"));
    w.a.ed.set_mode(Mode::Select);
    w.idle();
    assert_eq!(w.a.active_command(), None);
}

/// Move of the first wall by a typed 1234 mm: this Enter only moves, the next one repeats Move.
fn move_by_enter(w: &mut Win, at: &str) {
    let id = w.a.ed.walls[0].id;
    let place = |w: &Win| {
        let s = crate::edit3d::grips::wall_spec(&w.a.ed.model, id).unwrap();
        (s.a, s.base_offset)
    };
    w.a.ed.selection = vec![crate::editor::Sel::Wall(id)];
    w.idle();
    assert!(w.a.run("mod.move"), "{at}");
    w.idle();
    assert_eq!(w.a.active_command(), Some("mod.move"), "{at}");
    for (k, s) in [(Key::Num1, "1"), (Key::Num2, "2"), (Key::Num3, "3"), (Key::Num4, "4")] {
        w.tap(k, s, Modifiers::NONE);
    }
    let (from, steps) = (place(w), w.a.ed.undo_len());
    enter(w);
    let to = place(w);
    let by = (to.0 .0 - from.0 .0).hypot(to.0 .1 - from.0 .1).hypot(to.1 - from.1);
    assert!((by - 1.234).abs() < 1e-6, "{at}: moved by {by}, {:?}", w.a.ed.status);
    assert_eq!(w.a.ed.undo_len(), steps + 1, "{at}");
    assert_eq!(w.a.active_command(), None, "{at}: the Enter that ends Move starts it again");
    enter(w);
    assert_eq!(w.a.active_command(), Some("mod.move"), "{at}: a separate Enter repeats");
    assert_eq!((place(w), w.a.ed.undo_len()), (to, steps + 1), "{at}");
}

#[test]
fn enter_that_ends_a_move_in_the_plan_does_not_start_it_again() {
    move_by_enter(&mut Win::new(), "plan");
}

#[test]
fn enter_that_ends_a_move_in_a_section_does_not_start_it_again() {
    let mut w = Win::new();
    open_section(&mut w);
    move_by_enter(&mut w, "section");
}

#[test]
fn enter_that_ends_a_move_in_an_elevation_does_not_start_it_again() {
    let mut w = Win::new();
    open_cut(&mut w, ddc_model::ViewKind::Elevation);
    move_by_enter(&mut w, "elevation");
}

#[test]
fn enter_that_ends_a_move_in_3d_does_not_start_it_again() {
    let mut w = Win::new();
    w.a.view3d = true;
    w.idle();
    w.idle();
    move_by_enter(&mut w, "3D");
}

/// A cloud drawn in the plan and in 3D ends with Enter, and only the next Enter is a command.
#[test]
fn enter_that_places_a_markup_starts_no_command() {
    use ddc_model::{AnnoView, MarkupKind, MarkupSpace};
    for in_3d in [false, true] {
        let mut w = Win::new();
        wall_was_last(&mut w);
        w.a.view3d = in_3d;
        w.idle();
        let space = if in_3d { Some(MarkupSpace::Model) } else { crate::markup_tool::space_of(AnnoView::Plan(w.a.ed.level)) };
        let space = space.expect("the view takes markups");
        crate::markup_tool::arm(&mut w.a.ed, MarkupKind::Cloud, "", None);
        for p in [[0.5, 0.5, 0.0], [2.0, 0.5, 0.0], [2.0, 1.5, 0.0]] {
            crate::markup_tool::step(&mut w.a.ed, space, Some(p), false);
        }
        w.idle();
        assert!(crate::markup_tool::armed(), "3D {in_3d}");
        enter(&mut w);
        assert!(!crate::markup_tool::armed(), "3D {in_3d}: {:?}", w.a.ed.status);
        assert_eq!(w.a.active_command(), None, "3D {in_3d}");
        enter(&mut w);
        assert!(w.a.active_command().is_some(), "3D {in_3d}: a separate Enter repeats");
    }
}

/// On a sheet the Enter of a markup is its own, whether it places the shape or is refused.
#[test]
fn enter_that_places_a_markup_on_a_sheet_starts_no_command() {
    let mut w = Win::new();
    wall_was_last(&mut w);
    let sheet = w.a.ed.model.add_sheet(&ddc_model::SheetDef::new("A-101", "a")).unwrap();
    crate::sheet_view::open(sheet);
    w.idle();
    assert!(crate::sheet_view::redline::arm(&mut w.a.ed, false, ddc_model::MarkupKind::Cloud, "", None));
    w.idle();
    enter(&mut w);
    assert!(crate::sheet_view::drawing(), "a cloud without points goes on");
    assert_eq!((w.a.active_command(), crate::sheet_view::active()), (None, Some(sheet)));
    for (x, y) in [(-60.0, -40.0), (60.0, -40.0), (60.0, 40.0)] {
        w.click(OVER + egui::vec2(x, y));
    }
    assert!(crate::sheet_view::drawing());
    enter(&mut w);
    assert!(!crate::sheet_view::drawing(), "{:?}", w.a.ed.status);
    assert_eq!((w.a.active_command(), crate::sheet_view::active()), (None, Some(sheet)));
    enter(&mut w);
    assert_eq!(w.a.active_command(), Some("arch.wall"), "a separate Enter repeats");
    crate::sheet_view::deactivate();
}

/// Enter picks up the marked grip and drops it: neither press is a command.
#[test]
fn enter_on_a_marked_grip_starts_no_command() {
    let mut w = Win::new();
    wall_was_last(&mut w);
    w.a.ed.selection = vec![crate::editor::Sel::Wall(w.a.ed.walls[0].id)];
    w.idle();
    w.a.ed.handle(crate::wall_tool::Event::Key(crate::wall_tool::Key::Tab));
    assert!(w.a.ed.grip.hl.is_some());
    enter(&mut w);
    assert!(w.a.ed.grip.active.is_some(), "the grip is picked up");
    assert_eq!(w.a.active_command(), None);
    enter(&mut w);
    assert!(w.a.ed.grip.active.is_none(), "the grip is dropped");
    assert_eq!(w.a.active_command(), None);
}

/// A cloud begun in the plan waits while 3D is in front: Enter there is the command key again and
/// a click picks; back in the plan it goes on with its points.
#[test]
fn a_markup_of_the_plan_waits_while_3d_is_open() {
    use ddc_model::{AnnoView, MarkupKind, MarkupQuery};
    let mut w = Win::new();
    wall_was_last(&mut w);
    let space = crate::markup_tool::space_of(AnnoView::Plan(w.a.ed.level)).unwrap();
    crate::markup_tool::arm(&mut w.a.ed, MarkupKind::Cloud, "", None);
    for p in [[0.5, 0.5, 0.0], [2.0, 0.5, 0.0], [2.0, 1.5, 0.0]] {
        crate::markup_tool::step(&mut w.a.ed, space, Some(p), false);
    }
    w.idle();
    assert!(crate::markup_tool::live());
    w.a.view3d = true;
    w.idle();
    assert!(crate::markup_tool::armed() && !crate::markup_tool::live(), "3D cannot draw it");
    w.click(OVER);
    enter(&mut w);
    let kept = |w: &Win| w.a.ed.model.markup_find(&MarkupQuery::default()).unwrap().len();
    assert_eq!(kept(&w), 0, "nothing is placed from 3D");
    assert_eq!(w.a.active_command(), Some("arch.wall"), "Enter repeats the last command");
    assert!(!crate::markup_tool::armed(), "the tool started now has the views");

    crate::markup_tool::arm(&mut w.a.ed, MarkupKind::Cloud, "", None);
    w.a.ed.set_mode(Mode::Select);
    w.a.view3d = false;
    w.idle();
    for p in [[0.5, 0.5, 0.0], [2.0, 0.5, 0.0], [2.0, 1.5, 0.0]] {
        crate::markup_tool::step(&mut w.a.ed, space, Some(p), false);
    }
    w.a.view3d = true;
    w.idle();
    w.a.view3d = false;
    w.idle();
    assert!(crate::markup_tool::live(), "it goes on in its plan");
    enter(&mut w);
    assert!(!crate::markup_tool::armed(), "{:?}", w.a.ed.status);
    assert_eq!(kept(&w), 1);
}

/// Space held is the key of a pan, however often it repeats; let go without a button it turns
/// the drawn wall over once.
#[test]
fn a_tap_of_space_turns_the_drawn_wall_over_once() {
    let mut w = Win::new();
    assert!(w.a.run("arch.wall"));
    w.idle();
    w.press(Key::Space, Key::Space, " ", Modifiers::NONE);
    w.frame(vec![Event::Text(" ".into())]);
    assert!(!w.a.ed.tool.flip, "still held");
    w.release(Key::Space, Key::Space);
    w.idle();
    assert!(w.a.ed.tool.flip && w.a.ed.wall_draft().input.is_empty());
    w.press(Key::Space, Key::Space, " ", Modifiers::NONE);
    for pressed in [true, false] {
        w.frame(vec![Event::PointerButton { pos: OVER, button: PointerButton::Middle, pressed, modifiers: Modifiers::NONE }]);
    }
    w.release(Key::Space, Key::Space);
    w.idle();
    assert!(w.a.ed.tool.flip, "that was a pan");
}

/// With walls drawn Space turns the next one over; the chain goes on and nothing is built yet.
/// In a curtain wall, which has no sides to turn, it still finishes the chain.
#[test]
fn space_in_a_chain_of_walls_does_not_end_it() {
    for (command, curtain) in [("arch.wall", false), ("arch.curtain_wall", true)] {
        let mut w = Win::new();
        assert!(w.a.run(command));
        w.idle();
        w.click(OVER);
        w.click(OVER + egui::vec2(150.0, 0.0));
        assert_eq!(w.a.ed.wall_draft().points.len(), 2, "{command}");
        let steps = w.a.ed.undo_depth();
        w.press(Key::Space, Key::Space, " ", Modifiers::NONE);
        w.release(Key::Space, Key::Space);
        w.idle();
        let kept = (w.a.ed.wall_draft().points.len() == 2, w.a.ed.undo_depth() == steps);
        assert_eq!(kept, (!curtain, !curtain), "{command}: {:?}", w.a.ed.status);
        assert!(curtain || w.a.ed.tool.flip, "{command}");
    }
}

/// "Previous view" in every kind of view: grey until the view was left, back to the same place,
/// grey again. The back button of the mouse does the same over a plan, a section and a sheet.
#[test]
fn previous_view_goes_back_in_every_view() {
    fn rest(w: &mut Win) {
        w.idle();
        w.idle();
    }
    let grey = |w: &Win| w.a.sh.ribbon.blocked.contains_key(crate::view_back::CMD);
    fn check(w: &mut Win, what: &str, zoom: fn(&Win) -> f64, grey: &dyn Fn(&Win) -> bool) {
        for mouse in [false, true] {
            rest(w);
            assert!(grey(w), "{what}: nothing to go back to yet");
            let k0 = zoom(w);
            w.tap(Key::Plus, "+", Modifiers::NONE);
            rest(w);
            assert!(!close(zoom(w), k0), "{what}: the key zooms");
            assert!(!grey(w), "{what}: there is a view before");
            if mouse {
                for pressed in [true, false] {
                    w.frame(vec![Event::PointerButton { pos: OVER, button: egui::PointerButton::Extra1, pressed, modifiers: Modifiers::NONE }]);
                }
            } else {
                assert!(w.a.run(crate::view_back::CMD));
            }
            rest(w);
            assert!(close(zoom(w), k0), "{what}, mouse {mouse}: {k0} is {}", zoom(w));
        }
        assert!(grey(w), "{what}: back at the first view");
    }
    let mut w = Win::new();
    check(&mut w, "plan", |w| w.a.plan.scale, &grey);

    open_section(&mut w);
    check(&mut w, "section", |w| w.a.sview.scale, &grey);

    w.a.section = None;
    let sheet = w.a.ed.model.add_sheet(&ddc_model::SheetDef::new("A-101", "a")).unwrap();
    crate::sheet_view::open(sheet);
    check(&mut w, "sheet", |_| crate::sheet_view::zoom_now().map_or(0.0, f64::from), &grey);
    crate::sheet_view::deactivate();

    w.a.view3d = true;
    for _ in 0..5 {
        rest(&mut w);
    }
    check(&mut w, "3D", |w| f64::from(w.a.view.camera.distance), &grey);

    // every view keeps its own trail: what was done in 3D is not undone in the plan
    w.tap(Key::Plus, "+", Modifiers::NONE);
    rest(&mut w);
    assert!(!grey(&w));
    w.a.view3d = false;
    rest(&mut w);
    assert!(grey(&w), "the plan was not moved");
    let k = w.a.plan.scale;
    w.a.run(crate::view_back::CMD);
    rest(&mut w);
    assert!(close(w.a.plan.scale, k));
}

/// Space held with a left drag between its press and its release.
fn pan_by_space(w: &mut Win) {
    w.press(Key::Space, Key::Space, " ", Modifiers::NONE);
    w.frame(vec![Event::Text(" ".into())]);
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    w.frame(vec![button(OVER, true)]);
    for k in 1..=4 {
        w.frame(vec![Event::PointerMoved(OVER + egui::vec2(10.0 * k as f32, 0.0))]);
    }
    w.frame(vec![button(OVER + egui::vec2(40.0, 0.0), false)]);
    w.release(Key::Space, Key::Space);
    w.idle();
}

/// Three corners of a floor, its chain still open.
fn floor_begun(w: &mut Win) {
    assert!(w.a.run("arch.floor"));
    w.idle();
    for (x, y) in [(0.0, 0.0), (150.0, 0.0), (150.0, -120.0)] {
        w.click(OVER + egui::vec2(x, y));
    }
    assert_eq!(w.a.ed.chain().len(), 3);
}

#[test]
fn a_pan_by_space_leaves_the_armed_tool_alone() {
    let mut w = Win::new();
    floor_begun(&mut w);
    let centre = w.a.plan.center;
    pan_by_space(&mut w);
    assert!((w.a.plan.center - centre).len() > 0.01, "the plan was panned");
    assert_eq!((w.a.ed.chain().len(), w.a.ed.slabs.len()), (3, 0), "the pan ended the outline");
    w.tap(Key::Space, " ", Modifiers::NONE);
    w.idle();
    assert_eq!((w.a.ed.chain().len(), w.a.ed.slabs.len()), (0, 1), "a tap ends it");

    let mut w = Win::new();
    assert!(w.a.run("arch.door"));
    w.idle();
    let side = w.a.ed.otool.flip.side;
    pan_by_space(&mut w);
    assert_eq!(w.a.ed.otool.flip.side, side, "the pan turned the door");
    w.tap(Key::Space, " ", Modifiers::NONE);
    w.idle();
    assert_eq!(w.a.ed.otool.flip.side, !side);

    let mut w = Win::new();
    w.a.ed.selection = vec![crate::editor::Sel::Wall(w.a.ed.walls[0].id)];
    assert!(w.a.run("mod.rotate"));
    // the tool takes the cursor when the pointer moves, and it rests at OVER since the start
    w.frame(vec![Event::PointerMoved(OVER + egui::vec2(0.0, 2.0))]);
    w.idle();
    let pts = |w: &Win| crate::interact::sessions::modify::tool(&w.a.ed).expect("Rotate runs").pts.clone();
    let centre = pts(&w);
    pan_by_space(&mut w);
    assert_eq!(pts(&w), centre, "the pan moved the centre of the turn");
    w.tap(Key::Space, " ", Modifiers::NONE);
    w.idle();
    assert_ne!(pts(&w), centre, "a tap puts it under the cursor");
}

/// A space inside a typed value is text at once; only a bare one waits for its release.
#[test]
fn a_space_in_a_typed_value_of_an_armed_tool_is_text() {
    let mut w = Win::new();
    floor_begun(&mut w);
    w.frame(vec![Event::Text("3".into())]);
    w.tap(Key::Space, " ", Modifiers::NONE);
    w.frame(vec![Event::Text("000".into())]);
    w.idle();
    assert_eq!(w.a.ed.value_text(), Some("3 000"));
    assert_eq!(w.a.ed.chain().len(), 3);
}

#[test]
fn the_right_click_that_ends_a_chain_on_the_plan_opens_no_menu() {
    let mut w = Win::new();
    floor_begun(&mut w);
    let at = OVER + egui::vec2(60.0, -50.0);
    let right = |w: &mut Win| {
        w.frame(vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            w.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE }]);
        }
        w.a.quick.menu.is_some()
    };
    assert!(!right(&mut w), "one click, two effects");
    assert!(w.a.ed.chain().is_empty(), "the chain is over");
    w.idle();
    assert!(right(&mut w), "with no chain the right button is the menu");
}

/// Delete under an armed tool deletes nothing, as in 3D; with the tool put away it does.
#[test]
fn delete_waits_while_a_tool_is_armed() {
    for command in ["arch.floor", "arch.door"] {
        let mut w = Win::new();
        let wall = crate::editor::Sel::Wall(w.a.ed.walls[0].id);
        assert!(w.a.run(command));
        w.idle();
        w.a.ed.selection = vec![wall];
        w.tap(Key::Delete, "", Modifiers::NONE);
        w.idle();
        assert_eq!(w.a.ed.walls.len(), 2, "{command}");
        for _ in 0..2 {
            w.tap(Key::Escape, "", Modifiers::NONE);
        }
        assert!(!w.a.ed.is_busy(), "{command}");
        w.a.ed.selection = vec![wall];
        w.idle();
        w.tap(Key::Delete, "", Modifiers::NONE);
        w.idle();
        assert_eq!(w.a.ed.walls.len(), 1, "{command}: put away");
    }
}
