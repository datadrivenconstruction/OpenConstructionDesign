// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A hurried person on the whole window: a command left with Esc at every step, the view or level
//! changed mid-drawing, undo and Delete during a command, double clicks, a tiny and a huge window.
//! Demands: no panic, no element half made, Esc ends the tool, every step says what to do.
use crate::editor::Sel;
use crate::shell::EditorApp;
use ddc_geom::{v2, V2};
use ddc_ui::i18n::Lang;
use egui::{Event, Key, Modifiers, PointerButton, Pos2};

struct Rig {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
    size: egui::Vec2,
}

/// Clicks on the plan, in model metres from the view centre.
const WALK: [(f64, f64); 4] = [(-1.5, -1.0), (1.5, -1.0), (1.5, 1.0), (-1.5, 1.0)];

impl Rig {
    fn new() -> Rig {
        crate::layout_contract::own_folder();
        // a tool that saves a file must not open the OS dialog: every picker of this thread cancels
        crate::file_pick::script_picks(vec![]);
        let mut a = crate::layout_contract::app_in(Lang::En);
        a.chrome.start.open = false;
        crate::modify_tools::tests::walls(&mut a.ed, &[((-3.0, -2.0), (3.0, -2.0)), ((3.0, -2.0), (3.0, 2.0))]);
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut r = Rig { a, ctx, t: 1.0, size: egui::vec2(1600.0, 900.0) };
        r.settle(6);
        r
    }

    fn frame_m(&mut self, events: Vec<Event>, modifiers: Modifiers) {
        self.t += 0.05;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.t),
            modifiers,
            events,
            ..Default::default()
        };
        let a = &mut self.a;
        let _ = self.ctx.run(input, |c| a.ui(c, None));
    }

    fn settle(&mut self, n: usize) {
        for _ in 0..n {
            self.frame_m(vec![], Modifiers::NONE);
        }
    }

    fn key_m(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            let ev = Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers };
            self.frame_m(vec![ev], modifiers);
        }
        self.settle(1);
    }

    fn key(&mut self, key: Key) {
        self.key_m(key, Modifiers::NONE);
    }

    fn escape(&mut self, n: usize) {
        for _ in 0..n {
            self.key(Key::Escape);
        }
    }

    fn at(&self, p: (f64, f64)) -> Option<Pos2> {
        self.a.plan.screen_of(self.a.plan.center + v2(p.0, p.1))
    }

    fn button(&mut self, pos: Pos2, pressed: bool) {
        let ev = Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.frame_m(vec![ev], Modifiers::NONE);
    }

    fn click(&mut self, p: (f64, f64)) {
        let Some(pos) = self.at(p) else { return };
        self.frame_m(vec![Event::PointerMoved(pos)], Modifiers::NONE);
        self.button(pos, true);
        self.button(pos, false);
        self.settle(1);
    }

    fn double_click(&mut self, p: (f64, f64)) {
        let Some(pos) = self.at(p) else { return };
        self.frame_m(vec![Event::PointerMoved(pos)], Modifiers::NONE);
        for pressed in [true, false, true, false] {
            self.button(pos, pressed);
        }
        self.settle(1);
    }

    /// What a half-made edit would leave behind.
    fn broken(&mut self) -> Vec<String> {
        let mut out = vec![];
        for w in &self.a.ed.walls {
            if (w.b - w.a).len() < 1e-6 || !is_finite(w.a) || !is_finite(w.b) {
                out.push(format!("wall {} from {:?} to {:?}", w.id, w.a, w.b));
            }
        }
        let count = |sql: &str| -> i64 { self.a.ed.model.sql().query_row(sql, [], |r| r.get(0)).unwrap() };
        let orphans = count("SELECT COUNT(*) FROM opening WHERE wall NOT IN (SELECT id FROM wall)");
        if orphans != 0 {
            out.push(format!("{orphans} openings without a wall"));
        }
        for s in &self.a.ed.selection {
            if let Sel::Wall(id) = s {
                if !self.a.ed.walls.iter().any(|w| w.id == *id) {
                    out.push(format!("selected wall {id} does not exist on this level"));
                }
            }
        }
        out
    }
}

fn is_finite(p: V2) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

fn tools(prefix: &str) -> Vec<String> {
    let reg = ddc_ui::commands::Registry::builtin();
    reg.all().iter().filter(|c| c.alias.is_none() && c.id.starts_with(prefix)).map(|c| c.id.clone()).collect()
}

/// Every second tool of one ribbon family (the halves run side by side): started, then left with
/// Esc after each number of clicks.
fn esc_at_every_step(prefix: &str, half: usize) {
    let mut bad = vec![];
    let mut r = Rig::new();
    for id in tools(prefix).into_iter().skip(half).step_by(2) {
        for clicks in 0..=WALK.len() {
            if !r.a.run(&id) {
                break;
            }
            let armed = r.a.active_command().is_some() || r.a.ed.tool_armed() || r.a.ed.opening_mode;
            if !armed {
                r.escape(2);
                break;
            }
            r.settle(1);
            for p in WALK.iter().take(clicks) {
                r.click(*p);
            }
            // roof edge and solid tools say their step in their own bar
            let own_bar = crate::roof_edge_tools::armed_command(&r.a.ed).is_some()
                || crate::solid_tools::armed_command(&r.a.ed).is_some();
            if r.a.active_command().is_some() && !own_bar && r.a.step_hint_text().is_none() {
                bad.push(format!("{id} after {clicks} clicks: no hint ({:?})", r.a.step_hint()));
            }
            r.escape(6);
            let mut faults = r.broken();
            if let Some(c) = r.a.active_command() {
                faults.push(format!("six Esc left {c} running"));
            }
            if r.a.ed.opening_mode {
                faults.push("six Esc left the opening tool armed".into());
            }
            if !faults.is_empty() {
                bad.push(format!("{id} after {clicks} clicks: {}", faults.join("; ")));
                r = Rig::new();
            }
        }
    }
    crate::file_pick::clear_script();
    assert!(bad.is_empty(), "{} faults:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn hurried_esc_arch_1() {
    esc_at_every_step("arch.", 0);
}

#[test]
fn hurried_esc_arch_2() {
    esc_at_every_step("arch.", 1);
}

#[test]
fn hurried_esc_str_1() {
    esc_at_every_step("str.", 0);
}

#[test]
fn hurried_esc_str_2() {
    esc_at_every_step("str.", 1);
}

#[test]
fn hurried_esc_mod_1() {
    esc_at_every_step("mod.", 0);
}

#[test]
fn hurried_esc_mod_2() {
    esc_at_every_step("mod.", 1);
}

#[test]
fn hurried_esc_ann_1() {
    esc_at_every_step("ann.", 0);
}

#[test]
fn hurried_esc_ann_2() {
    esc_at_every_step("ann.", 1);
}

#[test]
fn hurried_esc_mep_1() {
    esc_at_every_step("mep.", 0);
}

#[test]
fn hurried_esc_mep_2() {
    esc_at_every_step("mep.", 1);
}

/// A wall begun and abandoned by every other move a person makes instead of finishing it.
#[test]
fn hurried_switches_mid_drawing() {
    let mut r = Rig::new();
    let first = r.a.ed.level;
    let up = r.a.ed.model.add_level("Upper", 3.0).unwrap();
    r.a.ed.reload().unwrap();
    let walls = r.a.ed.walls.len();

    // 3D and back in the middle of a wall
    assert!(r.a.run("arch.wall"));
    r.click(WALK[0]);
    assert!(r.a.run("view.3d"));
    r.settle(3);
    assert!(r.a.run("view.plan"));
    r.settle(3);
    r.escape(4);
    assert_eq!(r.broken(), Vec::<String>::new(), "after the 3D switch");
    assert_eq!(r.a.ed.walls.len(), walls, "one click made a wall");

    // another level in the middle of a wall: the chain must not jump to it
    assert!(r.a.run("arch.wall"));
    r.click(WALK[0]);
    r.a.ed.set_level(up);
    r.settle(3);
    r.click(WALK[1]);
    r.escape(4);
    assert_eq!(r.a.ed.walls.len(), 0, "the point of the first level started a wall on the second");
    r.a.ed.set_level(first);
    r.settle(3);
    assert_eq!(r.a.ed.walls.len(), walls);
    assert_eq!(r.broken(), Vec::<String>::new(), "after the level switch");
}

/// Undo, redo and Delete while a command waits for its next click.
#[test]
fn hurried_undo_and_delete_during_a_command() {
    let mut bad = vec![];
    for id in ["arch.wall", "mod.move", "mod.copy", "mod.rotate", "mod.mirror", "mod.array", "mod.offset", "mod.split"] {
        for clicks in 0..3 {
            let mut r = Rig::new();
            r.a.ed.selection = r.a.ed.walls.iter().map(|w| Sel::Wall(w.id)).collect();
            if !r.a.run(id) {
                continue;
            }
            for p in WALK.iter().take(clicks) {
                r.click(*p);
            }
            for _ in 0..4 {
                r.key_m(Key::Z, Modifiers::COMMAND);
            }
            r.click(WALK[2]);
            r.key(Key::Delete);
            r.click(WALK[3]);
            r.key_m(Key::Y, Modifiers::COMMAND);
            r.escape(6);
            let mut faults = r.broken();
            if let Some(c) = r.a.active_command() {
                faults.push(format!("six Esc left {c} running"));
            }
            if !faults.is_empty() {
                bad.push(format!("{id} after {clicks} clicks: {}", faults.join("; ")));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Double clicks where one click was meant.
#[test]
fn hurried_double_clicks_leave_no_zero_wall() {
    for id in ["arch.wall", "mod.move", "mod.copy", "mod.rotate", "mod.mirror"] {
        let mut r = Rig::new();
        r.a.ed.selection = r.a.ed.walls.iter().take(1).map(|w| Sel::Wall(w.id)).collect();
        if !r.a.run(id) {
            continue;
        }
        r.double_click(WALK[0]);
        r.double_click(WALK[0]);
        r.double_click(WALK[2]);
        r.escape(6);
        assert_eq!(r.broken(), Vec::<String>::new(), "{id}");
    }
}

/// A window shrunk to a stamp and one as large as a video wall, the pointer everywhere.
fn pointer_everywhere(w: f32, h: f32) {
    let mut r = Rig::new();
    r.size = egui::vec2(w, h);
    r.a.ed.selection = r.a.ed.walls.iter().map(|x| Sel::Wall(x.id)).collect();
    r.settle(4);
    for round in ["", "arch.wall", "mod.move", "ann.dim", "view.3d"] {
        if !round.is_empty() {
            r.a.run(round);
        }
        for i in 0..=8 {
            for j in 0..=6 {
                let p = Pos2::new(w * i as f32 / 8.0, h * j as f32 / 6.0);
                r.frame_m(vec![Event::PointerMoved(p)], Modifiers::NONE);
            }
        }
        r.frame_m(vec![Event::PointerGone], Modifiers::NONE);
        r.escape(3);
    }
    assert_eq!(r.broken(), Vec::<String>::new(), "{w}x{h}");
}

#[test]
fn hurried_tiny_window() {
    pointer_everywhere(320.0, 200.0);
    pointer_everywhere(120.0, 90.0);
}

#[test]
fn hurried_huge_window() {
    pointer_everywhere(7680.0, 4320.0);
}

/// Nothing drawn and nothing selected: the editing commands answer, nothing crashes.
#[test]
fn hurried_empty_project_without_selection() {
    let mut r = Rig::new();
    r.a.ed.selection = r.a.ed.walls.iter().map(|x| Sel::Wall(x.id)).collect();
    // the pointer rests on the plan, where Delete is heard
    let mid = r.at((0.0, 0.0)).expect("the plan was drawn");
    r.frame_m(vec![Event::PointerMoved(mid)], Modifiers::NONE);
    r.key(Key::Delete);
    assert!(r.a.ed.walls.is_empty(), "Delete left walls: {}", r.a.ed.walls.len());
    for id in tools("mod.") {
        r.a.run(&id);
        r.settle(1);
        r.click(WALK[0]);
        r.key(Key::Enter);
        r.key(Key::Delete);
        r.escape(4);
        assert_eq!(r.broken(), Vec::<String>::new(), "{id}");
        assert_eq!(r.a.active_command(), None, "{id}");
    }
    crate::file_pick::clear_script();
}
