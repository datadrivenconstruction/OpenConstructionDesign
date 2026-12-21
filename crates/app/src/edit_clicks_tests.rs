// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a person does with the mouse, category by category in the plan: click the element, drag one
//! of its grips, undo. Whole app frames with real pointer events; the model probes of
//! `elem::matrix` cannot see a grip that is not drawn or a click that picks another element.
use crate::editor::{bodies::BodyKind, structx, Sel};
use crate::geom_props::tests::fixture;
use crate::grips::{self, Kind, Role};
use crate::shell::EditorApp;
use ddc_geom::v2;
use egui::{Event, Modifiers, PointerButton, Pos2};

/// Rows that fail a step today, "category/step": it only shrinks.
const KNOWN_GAPS: &[&str] = &[];

struct Row {
    name: &'static str,
    table: &'static str,
    at: (f64, f64),
    kind: Kind,
    is: fn(&Sel, i64) -> bool,
}

fn rows() -> Vec<Row> {
    vec![
        Row { name: "wall", table: "wall", at: (6.0, 0.0), kind: Kind::Wall, is: |s, id| *s == Sel::Wall(id) },
        Row { name: "opening", table: "opening", at: (2.5, 0.0), kind: Kind::Opening, is: |s, id| *s == Sel::Opening(id) },
        Row { name: "floor", table: "slab", at: (23.0, 3.0), kind: Kind::Slab, is: |s, id| *s == Sel::Slab(id) },
        Row {
            name: "roof",
            table: "roof",
            at: (33.0, 0.0),
            kind: Kind::Roof,
            is: |s, id| *s == Sel::Ext(structx::ROOF_CODE, id),
        },
        Row {
            name: "column",
            table: "col",
            at: (40.0, 0.0),
            kind: Kind::Column,
            is: |s, id| *s == Sel::Body(BodyKind::Column, id),
        },
        Row {
            name: "beam",
            table: "beam",
            at: (47.0, 0.0),
            kind: Kind::Beam,
            is: |s, id| *s == Sel::Body(BodyKind::Beam, id),
        },
        Row { name: "room", table: "room", at: (4.0, 3.0), kind: Kind::Room, is: |s, id| *s == Sel::Room(id) },
    ]
}

struct Rig {
    a: EditorApp,
    ctx: egui::Context,
    t: f64,
}

impl Rig {
    fn new(fx: crate::geom_props::tests::Fx, at: (f64, f64)) -> Rig {
        let mut a = EditorApp::new(fx.ed, None, "test".into());
        a.sh.cat = ddc_ui::i18n::Catalog::new(ddc_ui::Lang::En);
        a.chrome.start.open = false;
        a.ed.set_mode(crate::wall_tool::Mode::Select);
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        let mut r = Rig { a, ctx, t: 1.0 };
        r.a.plan.center = v2(at.0, at.1);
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

/// One line per category: what failed, "category/step".
fn walk() -> (Vec<String>, Vec<String>) {
    let (mut gaps, mut table) = (vec![], vec![]);
    for row in rows() {
        let fx = fixture();
        let id = fx.ids[row.table];
        let mut r = Rig::new(fx, row.at);
        let fail = |step: &str, gaps: &mut Vec<String>| gaps.push(format!("{}/{step}", row.name));
        let p = r.a.plan.screen_of(v2(row.at.0, row.at.1)).expect("the plan was drawn");
        r.click(p);
        let picked = r.a.ed.selection.first().is_some_and(|s| (row.is)(s, id));
        if !picked {
            fail("select", &mut gaps);
            table.push(format!("{}: select -> {:?}", row.name, r.a.ed.selection));
            continue;
        }
        let g = grips::grips(&r.a.ed.model, row.kind, id).ok().and_then(|v| {
            v.iter()
                .find(|g| g.role == Role::Move)
                .or_else(|| v.iter().find(|g| matches!(g.role, Role::End(_) | Role::Vertex(_))))
                .cloned()
        });
        let Some(g) = g else {
            fail("grip", &mut gaps);
            table.push(format!("{}: no grip", row.name));
            continue;
        };
        let (d0, head0) = (r.a.ed.undo_depth(), r.a.ed.model.change_head());
        let at = r.a.plan.screen_of(g.pos).expect("grip on screen");
        r.drag(at, egui::vec2(60.0, 0.0));
        let moved = r.a.ed.undo_depth() == d0 + 1 && r.a.ed.model.change_head() != head0;
        if !moved {
            fail("move", &mut gaps);
            table.push(format!("{}: move depth {} -> {}", row.name, d0, r.a.ed.undo_depth()));
            continue;
        }
        r.a.ed.undo();
        if r.a.ed.undo_depth() != d0 || r.a.ed.model.change_head() != head0 {
            fail("undo", &mut gaps);
        }
        table.push(format!("{}: ok", row.name));
    }
    (gaps, table)
}

/// Every category is picked by a click in the plan, its grip drags it in one undo step, and undo
/// gives it back. A new gap fails; a gap that closes must leave `KNOWN_GAPS`.
#[test]
fn plan_click_grip_drag_undo_for_each_category() {
    let (gaps, table) = walk();
    println!("{}", table.join("\n"));
    let known: Vec<String> = KNOWN_GAPS.iter().map(|s| s.to_string()).collect();
    assert_eq!(gaps, known, "gaps by pointer, category/step:\n{}", table.join("\n"));
}
