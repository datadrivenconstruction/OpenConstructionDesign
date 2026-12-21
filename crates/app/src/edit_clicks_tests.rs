// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a person does with the mouse, category by category in the plan: click the element, drag one
//! of its grips, undo. Whole app frames with real pointer events; the model probes of
//! `elem::matrix` cannot see a grip that is not drawn or a click that picks another element.
use crate::edit3d::scene3d::{compose_with, Cache};
use crate::editor::{bodies::BodyKind, structx, Sel};
use crate::geom_props::tests::{fixture, Fx};
use crate::grips::{self, Kind, Role};
use crate::scene_ids::{EXT_SOLID};
use crate::shell::EditorApp;
use ddc_geom::{v2, V2};
use egui::{Event, Modifiers, PointerButton, Pos2};

/// Rows that fail a step today, "category/step". Each name is reported to the coordinator with its
/// reason; it never holds a gap that can be fixed.
const KNOWN_GAPS: &[&str] = &[];

struct Row {
    name: &'static str,
    table: &'static str,
    /// Click point in the plan; None: taken from the element's own grips.
    at: Option<(f64, f64)>,
    kind: Kind,
    is: fn(&Sel, i64) -> bool,
    /// Point in 3D that lies inside the element's body; None: not probed in 3D.
    z3: Option<(f64, f64, f64)>,
}

fn ext(s: &Sel, kind: &str) -> bool {
    matches!(s, Sel::Ext(c, _) if structx::kind_of(*c) == Some(kind))
}

fn rows() -> Vec<Row> {
    let r = |name, table, at, kind, is: fn(&Sel, i64) -> bool, z3| Row { name, table, at, kind, is, z3 };
    vec![
        r("wall", "wall", Some((6.0, 0.0)), Kind::Wall, |s, id| *s == Sel::Wall(id), Some((6.0, 0.0, 1.5))),
        r("opening", "opening", Some((2.5, 0.0)), Kind::Opening, |s, id| *s == Sel::Opening(id), Some((2.5, 0.0, 1.4))),
        r("floor", "slab", Some((23.0, 3.0)), Kind::Slab, |s, id| *s == Sel::Slab(id), Some((23.0, 3.0, -0.1))),
        r("roof", "roof", Some((33.0, 0.0)), Kind::Roof, |s, id| *s == Sel::Ext(structx::ROOF_CODE, id), None),
        r("column", "col", Some((40.0, 0.0)), Kind::Column, |s, id| *s == Sel::Body(BodyKind::Column, id), Some((40.0, 0.0, 1.5))),
        r("beam", "beam", Some((47.0, 0.0)), Kind::Beam, |s, id| *s == Sel::Body(BodyKind::Beam, id), Some((47.0, 0.0, 2.75))),
        r("room", "room", Some((4.0, 3.0)), Kind::Room, |s, id| *s == Sel::Room(id), None),
        r("ceiling", "ceiling", Some((23.0, 13.0)), Kind::Ceiling, |s, id| *s == Sel::Body(BodyKind::Ceiling, id), Some((23.0, 13.0, 2.75))),
        r("room separator", "room_sep", None, Kind::RoomSep, |s, _| ext(s, "room_sep"), None),
        r("grid", "grid", None, Kind::Grid, |s, _| ext(s, "grid"), None),
        r("stair", "stair", None, Kind::Stair, |s, _| ext(s, "stair"), None),
        r("component", "comp", None, Kind::Comp, |s, id| *s == Sel::Comp(id), None),
        r("solid", "solid", None, Kind::Solid, |s, id| *s == Sel::Ext(EXT_SOLID, id), Some((202.0, 2.0, 1.5))),
        r("imported", "mesh", None, Kind::Mesh, |s, id| *s == Sel::Body(BodyKind::Mesh, id), Some((100.5, 0.5, 1.0))),
        r("shaft", "shaft", None, Kind::Shaft, |s, _| ext(s, "shaft"), None),
    ]
}

/// Where the element can be clicked in the plan: its move grip, else the middle of its first edge.
fn point_of(fx: &Fx, row: &Row) -> Option<V2> {
    if let Some(a) = row.at {
        return Some(v2(a.0, a.1));
    }
    let g = grips::grips(&fx.ed.model, row.kind, fx.ids[row.table]).ok()?;
    if let Some(m) = g.iter().find(|g| g.role == Role::Move) {
        return Some(m.pos);
    }
    let ends: Vec<V2> = g.iter().filter(|g| matches!(g.role, Role::End(_) | Role::Vertex(_))).map(|g| g.pos).collect();
    match ends.as_slice() {
        [a, b, ..] => Some((*a + *b) * 0.5),
        _ => g.first().map(|g| g.pos),
    }
}

struct Rig {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
}

impl Rig {
    fn new(fx: Fx, at: V2) -> Rig {
        let mut a = EditorApp::new(fx.ed, None, "test".into());
        a.sh.cat = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En);
        a.chrome.start.open = false;
        a.ed.set_mode(crate::wall_tool::Mode::Select);
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut r = Rig { a, ctx, t: 1.0 };
        r.a.plan.center = at;
        r.a.plan.scale = 40.0;
        for _ in 0..6 {
            r.frame(vec![]);
        }
        r
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.t += 0.05;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            time: Some(self.t),
            events,
            ..Default::default()
        };
        let a = &mut self.a;
        let _ = self.ctx.run(input, |c| a.ui(c, None));
    }

    fn btn(p: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
    }

    fn click(&mut self, p: Pos2) {
        self.frame(vec![Event::PointerMoved(p)]);
        self.frame(vec![Self::btn(p, true)]);
        self.frame(vec![Self::btn(p, false)]);
        for _ in 0..3 {
            self.frame(vec![]);
        }
    }

    fn drag(&mut self, from: Pos2, by: egui::Vec2) {
        self.frame(vec![Event::PointerMoved(from)]);
        self.frame(vec![Self::btn(from, true)]);
        for k in 1..=3 {
            self.frame(vec![Event::PointerMoved(from + by * (k as f32 / 3.0))]);
        }
        self.frame(vec![Self::btn(from + by, false)]);
        for _ in 0..3 {
            self.frame(vec![]);
        }
    }
}

fn id_of(s: &Sel) -> Option<i64> {
    Some(match s {
        Sel::Wall(i) | Sel::Opening(i) | Sel::Slab(i) | Sel::Room(i) | Sel::Comp(i) | Sel::Curtain(i) => *i,
        Sel::Ext(_, i) | Sel::Body(_, i) => *i,
        _ => return None,
    })
}

/// The grip a person drags: the move grip, else an end or a vertex.
fn grip_of(m: &ddc_model::Model, kind: Kind, id: i64) -> Option<grips::Grip> {
    let v = grips::grips(m, kind, id).ok()?;
    v.iter()
        .find(|g| g.role == Role::Move)
        .or_else(|| v.iter().find(|g| matches!(g.role, Role::End(_) | Role::Vertex(_))))
        .cloned()
}

/// Plan: click, drag a grip, undo. Failures as "category/step", and a line per category.
fn walk() -> (Vec<String>, Vec<String>) {
    let (mut gaps, mut table) = (vec![], vec![]);
    for row in rows() {
        let fx = fixture();
        let id = fx.ids[row.table];
        let Some(at) = point_of(&fx, &row) else {
            gaps.push(format!("{}/grip", row.name));
            table.push(format!("{}: no point to click", row.name));
            continue;
        };
        let mut r = Rig::new(fx, at);
        let p = r.a.plan.screen_of(at).expect("the plan was drawn");
        r.click(p);
        if !r.a.ed.selection.first().is_some_and(|s| (row.is)(s, id)) {
            gaps.push(format!("{}/select", row.name));
            table.push(format!("{}: plan select -> {:?}", row.name, r.a.ed.selection));
            continue;
        }
        let Some(g) = grip_of(&r.a.ed.model, row.kind, id) else {
            gaps.push(format!("{}/grip", row.name));
            table.push(format!("{}: no grip", row.name));
            continue;
        };
        let (d0, head0) = (r.a.ed.undo_depth(), r.a.ed.model.change_head());
        let from = r.a.plan.screen_of(g.pos).expect("grip on screen");
        r.drag(from, egui::vec2(60.0, 0.0));
        if r.a.ed.undo_depth() != d0 + 1 || r.a.ed.model.change_head() == head0 {
            gaps.push(format!("{}/move", row.name));
            table.push(format!("{}: move depth {} -> {}", row.name, d0, r.a.ed.undo_depth()));
            continue;
        }
        r.a.ed.undo();
        if r.a.ed.undo_depth() != d0 || r.a.ed.model.change_head() != head0 {
            gaps.push(format!("{}/undo", row.name));
            table.push(format!("{}: undo left depth {}", row.name, r.a.ed.undo_depth()));
            continue;
        }
        table.push(format!("{}: ok", row.name));
    }
    (gaps, table)
}

/// A real 3D view over the composed scene: the camera looks at a point of the body.
struct Rig3 {
    ctx: egui::Context,
    view: crate::viewport::Viewport,
    scene: ddc_render::Scene,
    ed: crate::editor::Editor,
    t: f64,
}

impl Rig3 {
    fn new(fx: Fx, at: (f64, f64, f64)) -> Rig3 {
        let mut ed = fx.ed;
        ed.set_mode(crate::wall_tool::Mode::Select);
        let scene = compose_with(&mut ed, &mut Cache::default()).0;
        let mut view = crate::viewport::Viewport::new();
        view.camera.target = ddc_render::glam::Vec3::new(at.0 as f32, at.1 as f32, at.2 as f32);
        view.camera.distance = 12.0;
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut r = Rig3 { ctx, view, scene, ed, t: 1.0 };
        for _ in 0..4 {
            r.frame(vec![]);
        }
        r
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.t += 0.05;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            time: Some(self.t),
            events,
            ..Default::default()
        };
        let (view, scene, ed) = (&mut self.view, &self.scene, &mut self.ed);
        let _ = self.ctx.run(input, |c| {
            egui::CentralPanel::default().show(c, |ui| crate::edit3d::show(ui, view, scene, ed));
        });
    }

    fn click_centre(&mut self) {
        let p = self.view.e3.rect.expect("a frame was drawn").center();
        self.frame(vec![Event::PointerMoved(p)]);
        self.frame(vec![Rig::btn(p, true)]);
        self.frame(vec![Rig::btn(p, false)]);
        for _ in 0..3 {
            self.frame(vec![]);
        }
    }
}

/// 3D: the click at the middle of the body picks the element.
fn walk3() -> (Vec<String>, Vec<String>) {
    let (mut gaps, mut table) = (vec![], vec![]);
    for row in rows() {
        let Some(z) = row.z3 else {
            table.push(format!("{}: 3D not probed", row.name));
            continue;
        };
        let fx = fixture();
        let id = fx.ids[row.table];
        let mut r = Rig3::new(fx, z);
        r.click_centre();
        if r.ed.selection.first().is_some_and(|s| (row.is)(s, id)) {
            table.push(format!("{}: 3D ok", row.name));
        } else {
            gaps.push(format!("{}/select3d", row.name));
            table.push(format!("{}: 3D select -> {:?}", row.name, r.ed.selection));
        }
    }
    (gaps, table)
}

/// Every category is picked by a click in the plan, its grip drags it in one undo step, and undo
/// gives it back. A new gap fails; a gap that closes must leave `KNOWN_GAPS`.
#[test]
fn plan_click_grip_drag_undo_for_each_category() {
    let (gaps, table) = walk();
    println!("{}", table.join("\n"));
    let known: Vec<String> = KNOWN_GAPS.iter().filter(|g| !g.ends_with("select3d")).map(|s| s.to_string()).collect();
    assert_eq!(gaps, known, "gaps by pointer in the plan, category/step:\n{}", table.join("\n"));
}

/// The same bodies are picked in the 3D view.
#[test]
fn a_3d_click_picks_each_category() {
    let (gaps, table) = walk3();
    println!("{}", table.join("\n"));
    let known: Vec<String> = KNOWN_GAPS.iter().filter(|g| g.ends_with("select3d")).map(|s| s.to_string()).collect();
    assert_eq!(gaps, known, "gaps by pointer in 3D, category/step:\n{}", table.join("\n"));
}
