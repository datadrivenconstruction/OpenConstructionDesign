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

#[path = "hurried_edit_tests.rs"]
mod edit;

struct Rig {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
    size: egui::Vec2,
    out: egui::FullOutput,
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
        let mut r = Rig { a, ctx, t: 1.0, size: egui::vec2(1600.0, 900.0), out: Default::default() };
        r.settle(6);
        r
    }

    fn frame_m(&mut self, events: Vec<Event>, modifiers: Modifiers) {
        self.t += 0.05;
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.t),
            modifiers,
            events,
            ..Default::default()
        };
        // the window does this before every frame
        crate::plan_view::tab_guard(&self.a, &self.ctx, &mut input);
        let a = &mut self.a;
        self.out = self.ctx.run(input, |c| a.ui(c, None));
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

/// The first text `label` of the last frame that starts right of `from_x`.
fn text_rect(shape: &egui::Shape, label: &str, from_x: f32) -> Option<egui::Rect> {
    match shape {
        egui::Shape::Text(t) if t.galley.text() == label && t.pos.x >= from_x => Some(t.visual_bounding_rect()),
        egui::Shape::Vec(v) => v.iter().find_map(|s| text_rect(s, label, from_x)),
        _ => None,
    }
}

/// Selects the first wall and clicks beside "Height" until the field takes the keys.
fn focus_height_field(r: &mut Rig) {
    r.a.ed.selection = r.a.ed.walls.iter().take(1).map(|w| Sel::Wall(w.id)).collect();
    r.settle(8);
    let canvas = r.a.chrome.fold.canvas.expect("canvas");
    let label = r.out.shapes.iter().find_map(|s| text_rect(&s.shape, "Height", canvas.right()));
    let label = label.expect("the properties show the Height row beside the canvas");
    let mut x = label.max.x + 8.0;
    while x < r.size.x - 8.0 {
        let pos = Pos2::new(x, label.center().y);
        r.frame_m(vec![Event::PointerMoved(pos)], Modifiers::NONE);
        r.button(pos, true);
        r.button(pos, false);
        r.settle(1);
        if r.ctx.wants_keyboard_input() {
            return;
        }
        x += 12.0;
    }
    panic!("no editable field beside the Height label");
}

/// Keys that act on the model must stay in a text field while the person types there.
#[test]
fn hurried_shortcuts_typed_into_a_field_leave_the_model_alone() {
    let mut r = Rig::new();
    focus_height_field(&mut r);
    let (undo, selected) = (r.a.ed.undo_len(), r.a.ed.selection.clone());
    let ends = |r: &Rig| r.a.ed.walls.iter().map(|w| (w.id, w.a.x, w.a.y, w.b.x, w.b.y, w.height)).collect::<Vec<_>>();
    let before = ends(&r);
    for k in [Key::Delete, Key::Backspace, Key::ArrowLeft, Key::ArrowUp, Key::Space] {
        r.key(k);
    }
    for k in [Key::A, Key::C, Key::V, Key::Z, Key::Y] {
        r.key_m(k, Modifiers::COMMAND);
    }
    // two-letter tool codes typed as text
    for t in ["w", "a", "m", "v"] {
        r.frame_m(vec![Event::Text(t.into())], Modifiers::NONE);
    }
    assert_eq!(ends(&r), before, "a key typed in the field changed a wall");
    assert_eq!(r.a.ed.undo_len(), undo, "a key typed in the field ran a model step");
    assert_eq!(r.a.ed.selection, selected, "a key typed in the field changed the selection");
    assert_eq!(r.a.active_command(), None, "a key typed in the field started a tool");
    assert!(!r.a.view3d);
}

/// F6 until the drawing has the focus, then a pause: letters right after a chord are not a command.
fn f6_to_canvas(r: &mut Rig) {
    for _ in 0..4 {
        r.key(Key::F6);
        if crate::shell::pane_focus::on_canvas(&r.ctx) {
            return r.settle(40);
        }
    }
    panic!("F6 never came to the drawing");
}

/// After F6 the drawing has the same keys as after a click on it, on the plan and in 3D.
#[test]
fn hurried_keys_after_f6_reach_the_drawing() {
    for view in ["view.plan", "view.3d"] {
        let mut r = Rig::new();
        assert!(r.a.run(view));
        r.settle(4);
        f6_to_canvas(&mut r);
        r.key(Key::W);
        r.key(Key::A);
        assert_eq!(r.a.active_command(), Some("arch.wall"), "{view}: W A");
        r.escape(4);
        assert_eq!(r.a.active_command(), None, "{view}: Esc");

        let n = r.a.ed.walls.len();
        r.a.ed.selection = r.a.ed.walls.iter().take(1).map(|w| Sel::Wall(w.id)).collect();
        r.settle(3);
        f6_to_canvas(&mut r);
        r.key(Key::Delete);
        r.settle(3);
        assert_eq!(r.a.ed.walls.len(), n - 1, "{view}: Delete");
        assert_eq!(r.broken(), Vec::<String>::new(), "{view}");
    }
}

/// F6, W A and two clicks draw a wall; an arrow moves the selected one.
#[test]
fn hurried_wall_and_arrows_after_f6_on_the_plan() {
    let mut r = Rig::new();
    let n = r.a.ed.walls.len();
    f6_to_canvas(&mut r);
    r.key(Key::W);
    r.key(Key::A);
    r.click(WALK[0]);
    r.click(WALK[1]);
    r.escape(4);
    assert_eq!(r.a.ed.walls.len(), n + 1, "no wall drawn");
    let id = r.a.ed.walls[0].id;
    r.a.ed.selection = vec![Sel::Wall(id)];
    r.settle(3);
    f6_to_canvas(&mut r);
    let x = |r: &Rig| r.a.ed.walls.iter().find(|w| w.id == id).map(|w| w.a.x);
    let was = x(&r);
    r.key(Key::ArrowRight);
    r.settle(3);
    assert_ne!(x(&r), was, "the arrow did not move the wall");
    assert!(crate::shell::pane_focus::on_canvas(&r.ctx), "the arrow moved the focus instead");
}

/// Plan and 3D side by side: F6 goes from one to the other, its pane is the active one, and the
/// arrows move the wall on the plan or turn the 3D view, never both.
#[test]
fn hurried_f6_between_the_views_of_a_split_window() {
    use crate::view_panes::Src;
    let mut r = Rig::new();
    let id = r.a.ed.walls[0].id;
    r.a.ed.selection = vec![Sel::Wall(id)];
    assert!(r.a.run("view.panes"));
    r.settle(6);
    let state = |r: &Rig| {
        let x = r.a.ed.walls.iter().find(|w| w.id == id).map(|w| w.a.x);
        (x, r.a.view.camera.yaw)
    };
    f6_to_canvas(&mut r);
    let mut seen = vec![];
    for _ in 0..2 {
        assert!(crate::shell::pane_focus::on_canvas(&r.ctx), "F6 left the drawings too early");
        let plan = matches!(r.a.panes.active_src(), Src::Plan(_));
        seen.push(plan);
        let was = state(&r);
        r.key(Key::ArrowRight);
        r.settle(3);
        let now = state(&r);
        assert_eq!((now.0 != was.0, now.1 != was.1), (plan, !plan), "{was:?} {now:?}");
        r.key(Key::F6);
        r.settle(3);
    }
    assert_eq!(seen, [true, false], "plan first, then 3D");
    assert!(!crate::shell::pane_focus::on_canvas(&r.ctx), "F6 stays on the drawings");
}

/// A screen reader hears where F6 went: the focused node is the drawing, with its name.
#[test]
fn hurried_f6_is_announced_as_the_drawing() {
    for view in ["view.plan", "view.3d"] {
        let mut r = Rig::new();
        r.ctx.enable_accesskit();
        assert!(r.a.run(view));
        r.settle(4);
        f6_to_canvas(&mut r);
        let tree = r.out.platform_output.accesskit_update.take().expect("an accessibility tree");
        let node = tree.nodes.iter().find(|n| n.0 == tree.focus).map(|n| &n.1).expect("the focused node");
        assert_eq!(node.role(), egui::accesskit::Role::Canvas, "{view}");
        assert_eq!(node.label(), Some(r.a.sh.cat.t("ui_tour.canvas.title").as_str()), "{view}");
    }
}

/// The same keys and F6 in a text field stay in the field.
#[test]
fn hurried_f6_and_letters_in_a_field_do_not_reach_the_drawing() {
    let mut r = Rig::new();
    focus_height_field(&mut r);
    let (undo, selected) = (r.a.ed.undo_len(), r.a.ed.selection.clone());
    r.key(Key::F6);
    r.settle(40);
    assert!(r.ctx.wants_keyboard_input(), "F6 took the field's focus");
    for k in [Key::W, Key::A, Key::Delete, Key::ArrowRight] {
        r.key(k);
    }
    assert_eq!(r.a.active_command(), None);
    assert_eq!((r.a.ed.undo_len(), &r.a.ed.selection), (undo, &selected));
}

/// The panel with the focused field goes away: the keys return to the drawing.
#[test]
fn hurried_panel_gone_while_typing_gives_the_keys_back() {
    let mut r = Rig::new();
    focus_height_field(&mut r);
    r.a.ed.selection.clear();
    r.settle(6);
    assert!(!r.ctx.wants_keyboard_input(), "a field that is no longer drawn still holds the keys");
    assert_eq!(r.broken(), Vec::<String>::new());
}

/// Layouts and panels changed while a heavy edit runs on its worker: it still lands, once.
#[test]
fn hurried_panels_closed_while_work_runs() {
    use ddc_model::{BoolOp, Form, MassSpec};
    let mut r = Rig::new();
    r.a.ed.bg = true;
    let cube = |lo: f64, hi: f64| Form::Cuboid { lo: (lo + 40.0, lo, 0.0), hi: (hi + 40.0, hi, hi - lo) };
    let spec = |level: i64, form: Form| MassSpec { level, name: "m".into(), void: false, inplace: false, form };
    let level = r.a.ed.level;
    let a = r.a.ed.model.add_mass(&spec(level, cube(0.0, 2.0))).unwrap();
    let b = r.a.ed.model.add_mass(&spec(level, cube(1.0, 3.5))).unwrap();
    r.a.ed.reload().unwrap();
    let fb = r.a.ed.model.mass(b).unwrap().form;
    let warm = crate::mass_tools::warm_edit(&mut r.a.ed, a, |fa| Form::Bool { op: BoolOp::Union, a: fa, b: Box::new(fb) });
    let rec = crate::tools::Rec::new("undo.mass.combine", move |m| m.combine_masses(a, b, BoolOp::Union).map(|_| 1));
    let undo = r.a.ed.undo_len();
    assert!(crate::mass_tools::commit_heavy(&mut r.a.ed, rec, warm, |_| {}));
    for id in ["ui.layout.set.3", "view.3d", "ui.layout.set.1", "view.plan", "ui.layout.set.2"] {
        r.a.run(id);
        r.settle(1);
    }
    let start = web_time::Instant::now();
    while r.a.ed.heavy.is_some() {
        r.settle(1);
        std::thread::yield_now();
        assert!(start.elapsed().as_secs() < 30, "the job never finished");
    }
    assert_eq!(r.a.ed.undo_len(), undo + 1, "the edit is one undo step");
    assert_eq!(r.broken(), Vec::<String>::new());
}

/// View tabs switched and closed in the middle of a wall.
#[test]
fn hurried_tabs_switched_and_closed_mid_drawing() {
    let mut r = Rig::new();
    let spec = crate::editor::sec::spec_from("S1", v2(-4.0, 0.0), v2(4.0, 0.0), None).unwrap();
    let tab = r.a.ed.add_view(&spec).unwrap();
    let walls = r.a.ed.walls.len();
    assert!(r.a.run("arch.wall"));
    r.click(WALK[0]);
    for _ in 0..3 {
        r.a.open_view(tab);
        r.settle(2);
        assert!(r.a.run("view.3d"));
        r.settle(2);
        assert!(r.a.run("view.plan"));
        r.settle(2);
    }
    r.a.open_view(tab);
    r.settle(2);
    r.a.close_view(tab);
    r.settle(3);
    r.escape(4);
    assert_eq!(r.a.section, None, "the closed tab is still shown");
    assert_eq!(r.a.ed.walls.len(), walls, "one click made a wall");
    assert_eq!(r.broken(), Vec::<String>::new());
}

/// A greyed command says why, in words.
#[test]
fn hurried_greyed_commands_give_a_reason() {
    let mut r = Rig::new();
    let reg = ddc_ui::commands::Registry::builtin();
    let picks: [Vec<Sel>; 2] = [vec![], r.a.ed.walls.iter().map(|w| Sel::Wall(w.id)).collect()];
    let mut bad = vec![];
    for sel in picks {
        r.a.ed.selection = sel;
        r.settle(3);
        for c in reg.all() {
            if let Some(why) = r.a.sh.ribbon.blocked_reason(&reg, &c.id) {
                if !why.trim().contains(' ') {
                    bad.push(format!("{}: {why:?}", c.id));
                }
            }
        }
    }
    bad.sort();
    bad.dedup();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Nothing to do and nobody moving: no stream of frames, whatever was left on screen.
#[test]
fn hurried_idle_after_work_asks_for_no_frames() {
    let mut r = Rig::new();
    let mut bad = vec![];
    let idle = |r: &mut Rig, name: &str, bad: &mut Vec<String>| {
        let mut waits = vec![];
        for _ in 0..40 {
            r.t += 0.45;
            r.settle(1);
            waits.push(r.out.viewport_output[&egui::ViewportId::ROOT].repaint_delay);
        }
        if waits[30..].iter().any(|d| d.as_secs_f64() < 1.0) {
            bad.push(format!("{name}: {:?}", &waits[30..]));
        }
    };
    r.a.ed.selection = r.a.ed.walls.iter().map(|w| Sel::Wall(w.id)).collect();
    idle(&mut r, "walls selected", &mut bad);
    assert!(r.a.run("arch.wall"));
    r.click(WALK[0]);
    idle(&mut r, "a wall half drawn", &mut bad);
    r.escape(4);
    assert!(r.a.run("mod.move"));
    idle(&mut r, "Move waiting for a pick", &mut bad);
    r.escape(4);
    r.frame_m(vec![Event::PointerGone], Modifiers::NONE);
    idle(&mut r, "after Esc, pointer away", &mut bad);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// An app holding 5000 separate walls, all of them selected.
fn crowd() -> Rig {
    let mut r = Rig::new();
    let ed = &mut r.a.ed;
    let (level, wall_type) = (ed.level, ed.current_type().expect("type").id);
    let specs: Vec<ddc_model::WallSpec> = (0..4998)
        .map(|i| {
            let (x, y) = ((i % 100) as f64 * 3.0, 10.0 + (i / 100) as f64 * 3.0);
            ddc_model::WallSpec {
                a: (x, y),
                b: (x + 2.0, y),
                level,
                base_offset: 0.0,
                height: 3.0,
                wall_type,
                offset0: None,
            }
        })
        .collect();
    ed.model.add_walls(&specs).unwrap();
    ed.reload().unwrap();
    assert!(r.a.run("edit.select_all"));
    assert_eq!(r.a.ed.selection.len(), 5000);
    r
}

fn wait_heavy(r: &mut Rig) {
    let start = web_time::Instant::now();
    while r.a.ed.heavy.is_some() {
        r.settle(1);
        std::thread::yield_now();
        assert!(start.elapsed().as_secs() < 60, "the job never finished");
    }
}

#[test]
fn hurried_five_thousand_selected_stay_selected() {
    let mut r = crowd();
    r.settle(3);
    for i in 0..10 {
        let p = Pos2::new(100.0 + 140.0 * i as f32, 80.0 + 75.0 * i as f32);
        r.frame_m(vec![Event::PointerMoved(p)], Modifiers::NONE);
    }
    assert_eq!(r.a.ed.selection.len(), 5000);
    r.escape(2);
    assert!(r.a.ed.selection.is_empty(), "Esc left {} selected", r.a.ed.selection.len());
}

#[test]
fn hurried_five_thousand_deleted_come_back_with_one_undo() {
    let mut r = crowd();
    let undo = r.a.ed.undo_len();
    assert!(r.a.run("mod.delete"));
    wait_heavy(&mut r);
    r.settle(2);
    assert_eq!(r.a.ed.walls.len(), 0, "Delete left walls");
    assert_eq!(r.a.ed.undo_len(), undo + 1, "one undo step");
    assert!(r.a.run("edit.undo"));
    wait_heavy(&mut r);
    r.settle(2);
    assert_eq!(r.a.ed.walls.len(), 5000, "one Undo restores them all");
    assert_eq!(r.broken(), Vec::<String>::new());
}
