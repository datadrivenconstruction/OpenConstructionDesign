// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The 3D view's own draw tools on the level plane, driven through frames of the app.

use super::plane::WorkPlane;
use super::*;
use crate::interact::ViewAdapter;
use ddc_geom::v3;
use egui::{Event, Key, Pos2};

struct Rig {
    a: EditorApp,
    ctx: egui::Context,
    level: i64,
    /// Texts and line colours painted by the last frame.
    texts: Vec<String>,
    lines: Vec<egui::Color32>,
    /// Colours of the filled volumes painted by the last frame.
    fills: Vec<egui::Color32>,
    /// Keys held during the frames.
    mods: egui::Modifiers,
}

fn filled(s: &egui::Shape, fills: &mut Vec<egui::Color32>) {
    match s {
        egui::Shape::Mesh(m) => fills.extend(m.vertices.first().map(|v| v.color)),
        egui::Shape::Vec(v) => v.iter().for_each(|s| filled(s, fills)),
        _ => {}
    }
}

fn painted(s: &egui::Shape, texts: &mut Vec<String>, lines: &mut Vec<egui::Color32>) {
    match s {
        egui::Shape::Text(t) => texts.push(t.galley.text().to_string()),
        egui::Shape::LineSegment { stroke, .. } => lines.push(stroke.color),
        egui::Shape::Vec(v) => v.iter().for_each(|s| painted(s, texts, lines)),
        _ => {}
    }
}

impl Rig {
    /// An empty project whose active level is the upper one, seen steeply from above.
    fn new(command: &str) -> Rig {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.reload().unwrap();
        ed.set_mode(crate::wall_tool::Mode::Select);
        let level = ed.model.add_level("Up", 3.0).unwrap();
        ed.reload().unwrap();
        ed.set_level(level);
        let mut a = EditorApp::new(ed, None, "test".into());
        a.view3d = true;
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut r = Rig { a, ctx, level, texts: vec![], lines: vec![], fills: vec![], mods: egui::Modifiers::NONE };
        r.settle();
        let c = &mut r.a.view.camera;
        c.target = Vec3::new(2.0, 2.0, 1.0);
        c.distance = 22.0;
        c.pitch = 1.25;
        r.settle();
        assert!(command.is_empty() || r.a.run(command), "{command}");
        r.settle();
        r
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            self.frame(vec![]);
        }
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.run_frame(events, false);
    }

    /// `window`: with the app's own shortcuts, which come after the 3D view's input.
    fn run_frame(&mut self, events: Vec<Event>, window: bool) {
        let t = crate::ui_kit::light();
        self.a.prepare_3d(None, &t);
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            events,
            modifiers: self.mods,
            ..Default::default()
        };
        // what the window does before egui reads the frame
        crate::plan_view::tab_guard(&self.a, &self.ctx, &mut input);
        let a = &mut self.a;
        let out = self.ctx.run(input, |c| {
            pre_input(a, c);
            if window {
                a.shortcuts(c);
            }
            egui::CentralPanel::default().show(c, |ui| show(ui, &mut a.view, &a.scene, &mut a.ed));
        });
        (self.texts, self.lines) = Default::default();
        out.shapes.iter().for_each(|s| painted(&s.shape, &mut self.texts, &mut self.lines));
        self.fills.clear();
        out.shapes.iter().for_each(|s| filled(&s.shape, &mut self.fills));
    }

    /// Where plan point (x, y), `up` above the active level, is on the screen.
    fn screen(&self, x: f64, y: f64, up: f64) -> Pos2 {
        let rect = self.a.view.e3.rect.expect("a frame was drawn");
        let wp = WorkPlane::level(self.a.ed.level, 0.0);
        let ad = adapter(&self.a.view.camera, rect, self.a.ed.elevation, &wp);
        Pos2::from(ad.project(v3(x, y, self.a.ed.elevation + up)).expect("in front of the camera"))
    }

    fn hover(&mut self, x: f64, y: f64, up: f64) {
        let at = self.screen(x, y, up);
        self.frame(vec![Event::PointerMoved(at)]);
        self.settle();
    }

    /// The user's work plane `up` above the active level.
    fn raise(&mut self, up: f32) {
        let elev = self.a.ed.scene_elevation();
        let e = &mut self.a.view.e3;
        (e.plane, e.plane_user, e.plane_elev) = (WorkPlane::level(self.a.ed.level, up), true, elev);
        self.settle();
    }

    /// A click on the active level at plan point (x, y).
    fn click(&mut self, x: f64, y: f64) {
        self.click_up(x, y, 0.0);
    }

    fn click_up(&mut self, x: f64, y: f64, up: f64) {
        let at = self.screen(x, y, up);
        self.frame(vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        // past the double-click time: each click is its own point
        for _ in 0..30 {
            self.frame(vec![]);
        }
    }

    /// A left drag over the view between two plan points, `up` above the active level.
    fn drag(&mut self, from: (f64, f64), to: (f64, f64), up: f64) {
        let (a, b) = (self.screen(from.0, from.1, up), self.screen(to.0, to.1, up));
        let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        self.frame(vec![Event::PointerMoved(a)]);
        self.frame(vec![button(a, true)]);
        for k in 1..=4 {
            self.frame(vec![Event::PointerMoved(a + (b - a) * (k as f32 / 4.0))]);
        }
        self.frame(vec![button(b, false)]);
        for _ in 0..30 {
            self.frame(vec![]);
        }
    }

    fn key(&mut self, key: Key) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: egui::Modifiers::NONE }]);
        }
        self.settle();
    }

    /// Esc until the 3D tool is put away.
    fn leave(&mut self) {
        for _ in 0..3 {
            if self.a.view.e3.tool != Tool::Select {
                self.key(Key::Escape);
            }
        }
        assert_eq!(self.a.view.e3.tool, Tool::Select, "Esc ends the tool: {:?}", self.a.ed.status);
    }

    /// (level, the numbers) of every row, in id order.
    fn rows(&self, sql: &str) -> Vec<Vec<f64>> {
        let mut st = self.a.ed.model.sql().prepare(sql).unwrap();
        let n = st.column_count();
        let rows = st.query_map([], |r| (0..n).map(|i| r.get::<_, f64>(i)).collect::<Result<Vec<_>, _>>()).unwrap();
        rows.map(Result::unwrap).collect()
    }

    fn on_level(&self, row: &[f64], want: &[f64]) {
        assert_eq!(row[0] as i64, self.level, "level of {row:?}");
        assert!(row.len() == want.len() + 1 && row[1..].iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-2), "{row:?} for {want:?}");
    }
}

const WALLS: &str = "SELECT level, ax, ay, bx, by FROM wall ORDER BY id";
const COLS: &str = "SELECT level, x, y FROM col ORDER BY id";

/// One wall drawn by two clicks and Esc on the upper level.
fn draws_a_wall(r: &mut Rig) {
    r.click(0.0, 0.0);
    r.click(4.0, 0.0);
    r.key(Key::Escape);
    let w = r.rows(WALLS);
    assert_eq!(w.len(), 1, "{:?}", r.a.ed.status);
    r.on_level(&w[0], &[0.0, 0.0, 4.0, 0.0]);
}

#[test]
fn the_ribbon_wall_button_draws_in_3d() {
    draws_a_wall(&mut Rig::new("arch.wall"));
}

#[test]
fn wa_typed_in_3d_draws_a_wall() {
    let mut r = Rig::new("");
    for key in [Key::W, Key::A] {
        r.run_frame(vec![Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }], true);
    }
    r.settle();
    assert_eq!(r.a.ed.wall_mode(), crate::wall_tool::Mode::Polyline, "WA arms the wall");
    draws_a_wall(&mut r);
}

#[test]
fn walls_are_drawn_in_3d_as_one_step_per_chain() {
    let mut r = Rig::new("e3d.wall");
    let undo = r.a.ed.undo_len();
    r.click(0.0, 0.0);
    r.click(4.0, 0.0);
    r.click(4.0, 3.0);
    r.key(Key::Escape);
    let w = r.rows(WALLS);
    assert_eq!(w.len(), 2, "{:?}", r.a.ed.status);
    r.on_level(&w[0], &[0.0, 0.0, 4.0, 0.0]);
    r.on_level(&w[1], &[4.0, 0.0, 4.0, 3.0]);
    assert_eq!(r.a.ed.undo_len(), undo + 1, "one undo step");
    assert_eq!(r.a.view.e3.tool, Tool::Create(create::Kind::Wall), "armed for the next chain");

    // over to the plan with the tool armed: a chain there, then back and one more here
    r.a.view3d = false;
    for p in [ddc_geom::v2(0.0, 5.0), ddc_geom::v2(4.0, 5.0)] {
        r.a.ed.handle(crate::wall_tool::Event::Click(p));
    }
    r.a.ed.handle(crate::wall_tool::Event::Key(crate::wall_tool::Key::Escape));
    r.a.view3d = true;
    r.settle();
    r.click(0.0, 3.0);
    r.click(0.0, 4.0);
    r.key(Key::Escape);
    assert_eq!(r.rows(WALLS).len(), 4, "{:?}", r.a.ed.status);
    r.leave();
    for _ in 0..3 {
        r.a.ed.undo();
    }
    assert!(r.rows(WALLS).is_empty());
}

#[test]
fn a_draw_tool_put_away_elsewhere_is_put_away_in_3d() {
    let mut r = Rig::new("e3d.wall");
    r.a.ed.handle(crate::wall_tool::Event::Key(crate::wall_tool::Key::Escape));
    r.a.ed.handle(crate::wall_tool::Event::Key(crate::wall_tool::Key::Escape));
    r.settle();
    assert_eq!(r.a.view.e3.tool, Tool::Select);
}

#[test]
fn a_column_is_placed_in_3d_and_the_tool_stays() {
    let mut r = Rig::new("e3d.column");
    let undo = r.a.ed.undo_len();
    r.click(1.0, 1.0);
    let c = r.rows(COLS);
    assert_eq!(c.len(), 1, "{:?}", r.a.ed.status);
    r.on_level(&c[0], &[1.0, 1.0]);
    assert_eq!(r.a.ed.undo_len(), undo + 1, "one undo step");
    r.click(3.0, 2.0);
    assert_eq!(r.rows(COLS).len(), 2, "the tool stays armed");
    r.leave();
    r.a.ed.undo();
    r.a.ed.undo();
    assert!(r.rows(COLS).is_empty());
}

#[test]
fn a_beam_is_drawn_in_3d() {
    let mut r = Rig::new("e3d.beam");
    let undo = r.a.ed.undo_len();
    r.click(0.0, 1.0);
    r.click(4.0, 1.0);
    let b = r.rows("SELECT level, ax, ay, bx, by FROM beam ORDER BY id");
    assert_eq!(b.len(), 1, "{:?}", r.a.ed.status);
    r.on_level(&b[0], &[0.0, 1.0, 4.0, 1.0]);
    assert_eq!(r.a.ed.undo_len(), undo + 1, "one undo step");
    assert_eq!(r.a.view.e3.tool, Tool::Create(create::Kind::Beam), "armed for the next one");
    r.leave();
    r.a.ed.undo();
    assert!(r.rows("SELECT level FROM beam").is_empty());
}

/// Floor and roof: four corners and Enter.
fn outline(command: &str, table: &str, corners: &str) {
    let mut r = Rig::new(command);
    let undo = r.a.ed.undo_len();
    for (x, y) in [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)] {
        r.click(x, y);
    }
    r.key(Key::Enter);
    let made = r.rows(&format!("SELECT level FROM {table}"));
    assert_eq!(made.len(), 1, "{:?}", r.a.ed.status);
    r.on_level(&made[0], &[]);
    let v = r.rows(corners);
    let span = |i: usize| (v.iter().map(|p| p[i]).fold(f64::MAX, f64::min), v.iter().map(|p| p[i]).fold(f64::MIN, f64::max));
    let ((x0, x1), (y0, y1)) = (span(0), span(1));
    assert!([x0, x1 - 4.0, y0, y1 - 3.0].iter().all(|d| d.abs() < 1e-2), "{v:?}");
    assert_eq!(r.a.ed.undo_len(), undo + 1, "one undo step");
    r.leave();
    r.a.ed.undo();
    assert!(r.rows(&format!("SELECT level FROM {table}")).is_empty());
}

#[test]
fn a_floor_is_drawn_in_3d() {
    outline("e3d.floor", "slab", "SELECT x, y FROM slab_vertex WHERE ring = 0");
}

#[test]
fn a_roof_is_drawn_in_3d() {
    outline("e3d.roof", "roof", "SELECT x, y FROM roof_vertex");
}

/// A wall whose start is being dragged along X in the 3D view.
fn dragged_wall() -> Rig {
    let mut r = Rig::new("e3d.wall");
    r.click(0.0, 0.0);
    r.click(4.0, 0.0);
    r.key(Key::Escape);
    r.leave();
    let (w, top) = (r.a.ed.walls[0].id, r.a.ed.elevation + r.a.ed.walls[0].height);
    let mut e = std::mem::take(&mut r.a.view.e3);
    e.set_sel(&mut r.a.ed, vec![Target::new(Cat::Wall, w)]);
    r.a.view.e3 = e;
    r.settle();
    let rect = r.a.view.e3.rect.expect("a frame was drawn");
    let wp = WorkPlane::level(r.a.ed.level, 0.0);
    let ad = adapter(&r.a.view.camera, rect, r.a.ed.elevation, &wp);
    let screen = |x: f64| {
        Pos2::from(ad.project(v3(x, 0.0, top)).expect("in front of the camera"))
    };
    let (from, to) = (screen(1.0), screen(1.7));
    r.frame(vec![Event::PointerMoved(from)]);
    r.frame(vec![Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }]);
    for k in 1..=4 {
        r.frame(vec![Event::PointerMoved(from + (to - from) * (k as f32 / 4.0))]);
    }
    r
}

#[test]
fn a_typed_minus_distance_moves_the_other_way() {
    let mut r = dragged_wall();
    r.frame(vec![Event::Text("-2000".into())]);
    r.key(Key::Enter);
    let s = &r.a.ed.walls[0];
    assert!((s.a.x.min(s.b.x) + 2.0).abs() < 1e-4, "{:?} {:?}", (s.a, s.b), r.a.ed.status);
}

/// `-200cm` over a drag is a value: C and M are its unit, not the command of that name.
#[test]
fn the_unit_of_a_typed_distance_starts_no_command() {
    for one_frame in [false, true] {
        let mut r = dragged_wall();
        let mut events = vec![vec![Event::Text("-200".into())]];
        for (key, t) in [(Key::C, "c"), (Key::M, "m")] {
            let press = Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
            events.push(vec![press, Event::Text(t.into())]);
        }
        if one_frame {
            events = vec![events.concat()];
        }
        for e in events {
            r.run_frame(e, true);
        }
        assert_eq!(r.a.view.e3.typing.as_deref(), Some("-200cm"), "one frame: {one_frame}");
        r.key(Key::Enter);
        let s = &r.a.ed.walls[0];
        assert!((s.a.x.min(s.b.x) + 2.0).abs() < 1e-4, "{:?} {:?}", (s.a, s.b), r.a.ed.status);
    }
}

/// A plan tool used in 3D reads `300cm` typed one key at a time as 3 m, and starts no command.
#[test]
fn a_plan_tool_in_3d_reads_the_unit() {
    let mut r = Rig::new("arch.wall");
    r.click(0.0, 0.0);
    type_300cm(&mut r, 4.0, 0.0);
    assert_eq!(r.a.ed.typed_text(), Some(("300cm", false)));
    r.key(Key::Enter);
    r.key(Key::Escape);
    let w = r.rows(WALLS);
    assert_eq!(w.len(), 1, "{:?}", r.a.ed.status);
    r.on_level(&w[0], &[0.0, 0.0, 3.0, 0.0]);
}

/// The pointer goes to plan point (x, y), then `300cm` is typed one key a frame.
fn type_300cm(r: &mut Rig, x: f64, y: f64) {
    let rect = r.a.view.e3.rect.expect("a frame was drawn");
    let wp = WorkPlane::level(r.a.ed.level, 0.0);
    let ad = adapter(&r.a.view.camera, rect, r.a.ed.elevation, &wp);
    let at = Pos2::from(ad.project(v3(x, y, r.a.ed.elevation)).expect("in front of the camera"));
    r.frame(vec![Event::PointerMoved(at)]);
    r.frame(vec![Event::Text("300".into())]);
    for (key, t) in [(Key::C, "c"), (Key::M, "m")] {
        let press = Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        r.run_frame(vec![press, Event::Text(t.into())], true);
    }
}

/// Move in 3D reads the unit too: `300cm` is 3 m.
#[test]
fn a_move_in_3d_reads_the_unit() {
    let mut r = Rig::new("e3d.wall");
    r.click(0.0, 0.0);
    r.click(4.0, 0.0);
    r.key(Key::Escape);
    r.leave();
    let mut e = std::mem::take(&mut r.a.view.e3);
    let wall = r.a.ed.walls[0].id;
    e.set_sel(&mut r.a.ed, vec![Target::new(Cat::Wall, wall)]);
    r.a.view.e3 = e;
    r.settle();
    r.a.ed.selection = vec![crate::editor::Sel::Wall(r.a.ed.walls[0].id)];
    assert!(r.a.run("mod.move"));
    r.settle();
    r.click(0.0, 0.0);
    type_300cm(&mut r, 0.0, 2.0);
    r.key(Key::Enter);
    let w = r.rows(WALLS);
    assert_eq!(w.len(), 1, "{:?}", r.a.ed.status);
    r.on_level(&w[0], &[0.0, 3.0, 4.0, 3.0]);
}

/// Esc with the button still down lets the edge of the stair go: the pointer and the release after it
/// change nothing. The same drag without Esc widens the stair.
#[test]
fn esc_in_3d_lets_a_dragged_stair_go() {
    for esc in [false, true] {
        let mut r = Rig::new("");
        let top = r.a.ed.model.add_level("Top", 6.0).unwrap();
        let id = r.a.ed.model.add_stair(&ddc_model::StairSpec::straight(r.level, top, (0.0, 0.0), 0.0)).unwrap();
        r.a.ed.reload().unwrap();
        let t = Target::new(Cat::Stair, id);
        let mut e = std::mem::take(&mut r.a.view.e3);
        e.set_sel(&mut r.a.ed, vec![t]);
        e.gizmo = false;
        r.a.view.e3 = e;
        r.settle();
        let is_edge = |g: &super::grips::Grip3| matches!(&g.role, super::grips::Role3::Plan(p) if p.role == crate::grips::Role::Width);
        let gs = super::grips::grips_of(&r.a.ed.model, r.a.ed.scene_origin(), t);
        let up = f64::from(gs.iter().find(|g| is_edge(g)).expect("the width handle").pos.z);
        let at = crate::grips::grips(&r.a.ed.model, crate::grips::Kind::Stair, id).unwrap();
        let at = at.iter().find(|g| g.role == crate::grips::Role::Width).unwrap().pos;
        let undo = r.a.ed.undo_len();
        let (a, b) = (r.screen(at.x, at.y, up), r.screen(at.x, at.y - 1.0, up));
        let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        r.frame(vec![Event::PointerMoved(a)]);
        r.frame(vec![button(a, true)]);
        for k in 1..=4 {
            r.frame(vec![Event::PointerMoved(a + (b - a) * (k as f32 / 4.0))]);
        }
        assert!(matches!(r.a.view.e3.drag, Some(Drag3::Grip { .. })), "the edge is held");
        if esc {
            r.key(Key::Escape);
            assert!(r.a.view.e3.drag.is_none() && r.a.view.e3.typing.is_none());
            r.frame(vec![Event::PointerMoved(b + egui::vec2(5.0, 5.0))]);
        }
        r.frame(vec![button(b, false)]);
        r.settle();
        let w = r.a.ed.model.stair(id).unwrap().width;
        if esc {
            assert!((w - 1.2).abs() < 1e-9 && r.a.ed.undo_len() == undo, "{w}");
            assert_eq!(r.a.view.e3.sel, vec![t], "still picked");
        } else {
            assert!(w > 1.5 && r.a.ed.undo_len() == undo + 1, "{w}: {:?}", r.a.ed.status);
        }
    }
}

/// The grips, the size and the gizmo of the selected wall do not take the points of a running Move.
#[test]
fn a_move_in_3d_takes_its_points_on_the_handles_of_the_selection() {
    for (gizmo, x, half) in [(false, 0.0, 0.0), (false, 4.0, 0.0), (true, 2.0, 0.5)] {
        let mut r = Rig::new("e3d.wall");
        r.click(0.0, 0.0);
        r.click(4.0, 0.0);
        r.key(Key::Escape);
        r.leave();
        r.a.view.e3.gizmo = gizmo;
        r.a.ed.selection = vec![crate::editor::Sel::Wall(r.a.ed.walls[0].id)];
        r.settle();
        assert!(r.a.run("mod.move"));
        r.settle();
        let up = r.a.ed.walls[0].height * half;
        r.click_up(x, 0.0, up);
        assert_eq!(super::plan_route::points(&r.a.ed), 1, "gizmo {gizmo}, x {x}: {:?}", r.a.ed.status);
        assert!(r.a.view.e3.drag.is_none());
    }
}

/// While Move, Copy, Rotate... collects its selection in 3D or waits for its first point, a drag on
/// a selected element moves nothing by hand; a click and a frame pick for the running tool.
#[test]
fn a_drag_under_a_modify_tool_in_3d_moves_nothing_by_hand() {
    use crate::interact::sessions::modify;
    use crate::modify_tools::Op;
    for op in [Op::Move, Op::Copy, Op::Rotate, Op::Mirror, Op::Array, Op::Scale] {
        for collecting in [false, true] {
            let mut r = Rig::new("e3d.wall");
            r.click(0.0, 0.0);
            r.click(4.0, 0.0);
            r.key(Key::Escape);
            r.leave();
            let wall = crate::editor::Sel::Wall(r.a.ed.walls[0].id);
            let up = r.a.ed.walls[0].height * 0.5;
            let (rows, undo) = (r.rows(WALLS), r.a.ed.undo_len());
            r.a.ed.selection = if collecting { vec![] } else { vec![wall] };
            r.settle();
            assert!(modify::start(&mut r.a.ed, op), "{op:?}: {:?}", r.a.ed.status);
            r.settle();
            let targets = |r: &Rig| modify::tool(&r.a.ed).map(|t| (t.selecting, t.targets.clone()));
            if collecting {
                r.click_up(2.0, 0.0, up);
                assert_eq!(targets(&r), Some((true, vec![wall])), "{op:?}: a click picks");
            }
            r.drag((2.0, 0.0), (3.0, 2.0), up);
            assert_eq!(r.rows(WALLS), rows, "{op:?}, collecting {collecting}");
            assert_eq!(r.a.ed.undo_len(), undo, "{op:?}, collecting {collecting}");
            assert!(modify::running(&r.a.ed), "{op:?}, collecting {collecting}: the tool goes on");
            if collecting {
                modify::tool_mut(&mut r.a.ed).unwrap().targets.clear();
                r.a.ed.selection.clear();
                r.settle();
                r.drag((-2.4, -0.7), (7.3, 1.5), 0.0);
                assert_eq!(targets(&r), Some((true, vec![wall])), "{op:?}: a frame picks");
            }
        }
    }
}

#[test]
fn elements_on_a_raised_plane_are_those_of_the_plan_tools() {
    let mut r = Rig::new("");
    let top = r.a.ed.model.add_level("Top", 6.0).unwrap();
    r.a.ed.reload().unwrap();
    r.a.ed.wall_line = crate::editor::WallLine::Left;
    r.settle();
    // on the level (the plan tools), then on a plane 0.5 above it
    for (up, y) in [(0.0, 0.0), (0.5, 1.5)] {
        if up > 0.0 {
            r.raise(up as f32);
        }
        for (command, pts) in [("e3d.column", vec![(5.0, y)]), ("e3d.wall", vec![(0.0, y), (3.0, y)]), ("e3d.beam", vec![(0.0, y - 3.0), (3.0, y - 3.0)])] {
            assert!(r.a.run(command), "{command}");
            r.settle();
            for (x, y) in pts {
                r.click_up(x, y, up);
            }
            r.leave();
        }
    }
    let ids = |r: &Rig, table: &str| r.rows(&format!("SELECT id FROM {table} ORDER BY id")).iter().map(|v| v[0] as i64).collect::<Vec<_>>();
    let (cols, walls, beams) = (ids(&r, "col"), ids(&r, "wall"), ids(&r, "beam"));
    assert_eq!((cols.len(), walls.len(), beams.len()), (2, 2, 2), "{:?}", r.a.ed.status);
    let m = &r.a.ed.model;
    let (a, b) = (m.column(cols[0]).unwrap(), m.column(cols[1]).unwrap());
    assert_eq!((b.top_level, b.top_offset), (Some(top), 0.0), "attached to the level above, as in plan");
    assert_eq!((b.level, b.member_type, b.structural, b.top_level), (a.level, a.member_type, a.structural, a.top_level));
    assert!((b.base_offset - a.base_offset - 0.5).abs() < 1e-6, "{a:?} {b:?}");
    let (a, b) = (super::grips::wall_spec(m, walls[0]).unwrap(), super::grips::wall_spec(m, walls[1]).unwrap());
    assert!(a.offset0.is_some());
    assert_eq!((b.level, b.wall_type, b.height, b.offset0), (a.level, a.wall_type, a.height, a.offset0), "the location line");
    let (a, b) = (m.beam(beams[0]).unwrap(), m.beam(beams[1]).unwrap());
    assert_eq!((b.level, b.member_type, b.yjust, b.zjust), (a.level, a.member_type, a.yjust, a.zjust), "the beam's top face");
    assert_eq!((b.join_start, b.join_end), (a.join_start, a.join_end));
    assert!((b.a.2 - 0.5).abs() < 1e-6 && (b.b.2 - 0.5).abs() < 1e-6, "{b:?}");
}

#[test]
fn the_view_says_the_level_or_plane_before_the_click() {
    let mut r = Rig::new("e3d.wall");
    let cat = crate::lang_catalog(crate::flag_lang(r.a.view.e3.ru));
    let on_level = cat.tf("cmd_buttons.wpw.now.on_level", &[("level", "Up")]);
    r.hover(1.0, 1.0, 0.0);
    assert!(r.texts.contains(&on_level), "the plan wall tool: {:?}", r.texts);
    r.leave();
    r.raise(0.5);
    assert!(r.a.run("e3d.wall"));
    r.hover(1.0, 1.0, 0.5);
    let raised = super::wp_win::describe(&r.a.view.e3, &r.a.ed, cat);
    assert_ne!(raised, on_level);
    assert!(r.texts.contains(&raised), "a raised plane: {:?}", r.texts);
    r.leave();
    // a plan tool armed on the idle view: the level, and not the hint of the Select tool
    r.a.view.e3.plane_user = false;
    assert!(crate::interact::script::arm(&mut r.a.ed, "DR"));
    r.settle();
    r.hover(1.0, 1.0, 0.0);
    assert!(r.texts.contains(&on_level), "a routed tool: {:?}", r.texts);
    assert!(!r.texts.contains(&tr(r.a.view.e3.ru, "e3d.hint.select")), "{:?}", r.texts);
}

#[test]
fn a_column_over_a_raised_plane_is_previewed_before_the_click() {
    let mut r = Rig::new("");
    r.raise(0.5);
    assert!(r.a.run("e3d.column"));
    r.settle();
    let preview = crate::overlay::pal(r.a.view.dark).preview;
    r.hover(1.0, 1.0, 0.5);
    assert!(r.lines.iter().filter(|c| **c == preview).count() >= 9, "foot, top and an edge");
}

#[test]
fn the_column_preview_follows_a_change_while_the_tool_is_armed() {
    let mut r = Rig::new("");
    r.raise(0.5);
    assert!(r.a.run("e3d.column"));
    r.settle();
    let height = |r: &Rig| r.a.view.e3.create.as_ref().and_then(|c| c.post).expect("previewed").2;
    r.hover(1.0, 1.0, 0.5);
    let before = height(&r);
    r.a.ed.height += 1.0;
    r.hover(1.2, 1.0, 0.5);
    assert!((height(&r) - before - 1.0).abs() < 1e-4, "{before} -> {}", height(&r));
}

#[path = "tests_btn_draw.rs"]
mod btn;

/// On a plane 0.5 above the level: Space turns the next wall over, Ctrl+Z takes back the last
/// wall only and the chain goes on from where it began.
#[test]
fn a_raised_wall_turns_over_and_ctrl_z_takes_back_one_wall() {
    let mut r = Rig::new("");
    r.raise(0.5);
    assert!(r.a.run("e3d.wall"));
    r.settle();
    r.click_up(0.0, 0.0, 0.5);
    r.click_up(3.0, 0.0, 0.5);
    let space = |pressed| Event::Key { key: Key::Space, physical_key: Some(Key::Space), pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    r.frame(vec![space(true), Event::Text(" ".into())]);
    r.frame(vec![Event::Text(" ".into())]);
    r.frame(vec![space(false)]);
    r.click_up(3.0, 2.0, 0.5);
    let w = r.rows(WALLS);
    assert_eq!(w.len(), 2, "{:?}", r.a.ed.status);
    r.on_level(&w[0], &[0.0, 0.0, 3.0, 0.0]);
    r.on_level(&w[1], &[3.0, 2.0, 3.0, 0.0]);
    let ctrl = egui::Modifiers { ctrl: true, command: true, ..egui::Modifiers::NONE };
    r.mods = ctrl;
    r.run_frame(vec![Event::Key { key: Key::Z, physical_key: Some(Key::Z), pressed: true, repeat: false, modifiers: ctrl }], true);
    r.mods = egui::Modifiers::NONE;
    r.settle();
    assert_eq!(r.rows(WALLS).len(), 1);
    r.click_up(5.0, 0.0, 0.5);
    let w = r.rows(WALLS);
    assert_eq!(w.len(), 2, "the chain goes on");
    r.on_level(&w[1], &[5.0, 0.0, 3.0, 0.0]);
    r.leave();
    assert!(r.a.run("e3d.wall") && !r.a.ed.tool.flip, "started again, a wall is not turned");
}

/// Space held for a pan is not a key of the tool armed in 3D; let go without a drag it is.
#[test]
fn a_pan_by_space_in_3d_leaves_the_armed_tool_alone() {
    let space = |pressed| Event::Key { key: Key::Space, physical_key: Some(Key::Space), pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    let slabs = "SELECT id FROM slab";
    let mut r = Rig::new("arch.floor");
    for (x, y) in [(0.0, 0.0), (3.0, 0.0), (3.0, 2.0)] {
        r.click(x, y);
    }
    assert_eq!(r.a.ed.chain().len(), 3);
    r.frame(vec![space(true), Event::Text(" ".into())]);
    r.frame(vec![Event::Text(" ".into())]);
    r.drag((1.0, 1.0), (1.5, 1.0), 0.0);
    r.frame(vec![space(false)]);
    r.settle();
    assert_eq!((r.a.ed.chain().len(), r.rows(slabs).len()), (3, 0), "the pan ended the outline");
    r.frame(vec![space(true), Event::Text(" ".into())]);
    r.frame(vec![space(false)]);
    r.settle();
    assert_eq!((r.a.ed.chain().len(), r.rows(slabs).len()), (0, 1), "a tap ends it: {:?}", r.a.ed.status);
}

/// A, T and C reach the wall drawn on the level in 3D as they do in plan: a wall, an arc of it
/// and a straight side home.
#[test]
fn the_letters_of_the_wall_tool_work_in_3d() {
    let mut r = Rig::new("arch.wall");
    r.click(0.0, 0.0);
    r.click(3.0, 0.0);
    r.frame(vec![Event::Text("a".into())]);
    r.settle();
    assert!(r.a.ed.tool.arc, "A turns to arcs");
    r.click(3.0, 2.0);
    r.frame(vec![Event::Text("c".into())]);
    r.settle();
    assert_eq!(r.rows(WALLS).len(), 3, "C closes: {:?}", r.a.ed.status);
}
