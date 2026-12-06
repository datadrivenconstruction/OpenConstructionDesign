// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The dimension tool driven through the plan view with real pointer events.

use crate::editor::{Editor, Sel};
use crate::plan_view::PlanView;
use crate::modify_tools::dims::{Attach, DimMode};
use ddc_geom::{v2, V2};
use egui::{Event, PointerButton, Pos2};

struct Rig {
    ctx: egui::Context,
    plan: PlanView,
    ed: Editor,
    n: usize,
}

impl Rig {
    fn new(scale: f64) -> Self {
        let mut ed = Editor::new_in_memory().unwrap();
        crate::modify_tools::tests::walls(
            &mut ed,
            &[((0.0, 0.0), (12.0, 0.0)), ((12.0, 0.0), (12.0, 8.0)), ((12.0, 8.0), (0.0, 8.0))],
        );
        let mut plan = PlanView::default();
        plan.center = v2(6.0, 4.0);
        plan.scale = scale;
        let mut r = Rig { ctx: crate::layout_contract::font_ctx(), plan, ed, n: 0 };
        r.frame(vec![]);
        r
    }

    fn frame(&mut self, events: Vec<Event>) {
        let screen = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(self.n as f64 * 0.05),
            events,
            ..Default::default()
        };
        self.n += 1;
        let (plan, ed) = (&mut self.plan, &mut self.ed);
        let _ = self.ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| plan.show(ui, ed, &crate::ui_kit::light()));
            let (pc, po, pd) = ctx.input(|i| (i.pointer.primary_clicked(), i.pointer.press_origin(), i.pointer.is_decidedly_dragging()));
            let lay = po.and_then(|p| ctx.layer_id_at(p));
            eprintln!("DBG frame clicked={pc} origin={po:?} dragging={pd} layer={lay:?} status={:?} refs={:?}", ed.status, plan.b.dim.as_ref().map(|d| d.refs.len()));
        });
    }

    fn screen(&self, p: V2) -> Pos2 {
        let c = self.plan.b.rect.expect("the plan was drawn").center();
        let (s, o) = (self.plan.scale, self.plan.center);
        Pos2::new(c.x + ((p.x - o.x) * s) as f32, c.y - ((p.y - o.y) * s) as f32)
    }

    fn click(&mut self, p: V2) {
        let q = self.screen(p);
        eprintln!("DBG click {q:?} locked={} rect={:?}", super::canvas_locked(&self.ctx), self.plan.b.rect);
        let btn = |pressed| Event::PointerButton { pos: q, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        self.frame(vec![Event::PointerMoved(q)]);
        self.frame(vec![btn(true)]);
        self.frame(vec![btn(false)]);
        self.frame(vec![]);
    }
}

/// At a small scale a click of the dimension tool takes a reference and leaves the selection as it was.
#[test]
fn a_dimension_click_takes_a_reference_and_keeps_the_selection() {
    let mut r = Rig::new(12.0);
    let (bottom, right) = (r.ed.walls[0].id, r.ed.walls[1].id);
    r.plan.b.start_dim(DimMode::Linear, &mut r.ed);
    r.ed.selection = vec![Sel::Wall(bottom)];
    r.click(v2(12.0, 7.6));
    assert_eq!(r.ed.selection, vec![Sel::Wall(bottom)], "the click did not reselect");
    let d = r.plan.b.dim.as_ref().expect("the tool is still on");
    eprintln!("DBG r={} cursor={:?} scale={} center={:?} rect={:?} scr={:?}", d.r, d.cursor, r.plan.scale, r.plan.center, r.plan.b.rect, r.screen(v2(12.0, 7.6)));
    assert_eq!(d.refs.len(), 1);
    assert!(matches!(d.refs[0].0, ddc_model::DimRef::WallEnd { wall, end: 1, .. } if wall == right));
    // the hover highlight uses the radius the click used, not a fixed few centimetres
    assert!((d.r - 8.0 / r.plan.scale).abs() < 1e-9 && d.r > 0.15, "{}", d.r);
    let hl = d.pick(&r.ed, v2(12.0, 7.6), d.r).expect("a highlighted reference");
    assert_eq!(hl.0, d.refs[0].0);
}

/// Tab steps through near face, axis and far face of the wall under the cursor.
#[test]
fn tab_cycles_near_face_axis_far_face() {
    let r = Rig::new(40.0);
    let mut d = crate::modify_tools::dims::DimTool::new(DimMode::Linear);
    let p = v2(11.95, 7.0); // inside the right wall, left of its axis
    let face = |d: &crate::modify_tools::dims::DimTool| match d.pick_ref(&r.ed, p, 0.3).unwrap().0 {
        ddc_model::DimRef::WallEnd { face, .. } => Some(face),
        _ => None,
    };
    let near = face(&d);
    assert!(near.is_some());
    d.tab();
    assert_eq!(d.attach, Attach::Axis);
    assert_eq!(face(&d), None);
    d.tab();
    let far = face(&d);
    assert!(far.is_some() && far != near, "{near:?} {far:?}");
    d.tab();
    assert_eq!(face(&d), near);
}
