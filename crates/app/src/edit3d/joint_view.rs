// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The joints of the one selected part: the shown position and its handle over the 3D view,
//! and the sliders in Properties.

use ddc_render::glam::Vec3;
use ddc_render::Scene;
use egui::{Pos2, Rect, Stroke};

use crate::dim_look::paint_shape;
use crate::editor::{Editor, OpFn, Sel};
use crate::joint_preview::{position_text, JointPreview, Meet, Source};
use crate::viewport::Viewport;

/// The one selected component, if exactly one thing is selected.
fn single(ed: &Editor) -> Option<i64> {
    match ed.selection.as_slice() {
        [Sel::Comp(id)] => Some(*id),
        _ => None,
    }
}

fn source(ed: &Editor, id: i64) -> Option<Source> {
    let m = ed.model.comp_motion(id).ok()??;
    Some(Source { motion: m.motion, drawn: m.drawn, saved: m.saved })
}

/// The model's change key: any edit or undo ends a preview.
fn key_of(ed: &Editor, id: i64) -> String {
    format!("{id} {:?}", ed.cache_key())
}

fn follow(ed: &mut Editor, id: i64) {
    let key = key_of(ed, id);
    let mut jp = std::mem::take(&mut ed.joint_view);
    jp.follow(&key, || source(ed, id));
    ed.joint_view = jp;
}

/// The "Movement" rows of Properties.
pub fn props(ui: &mut egui::Ui, ed: &mut Editor) {
    let Some(&Sel::Comp(first)) = ed.selection.first() else {
        ed.joint_view.clear();
        return;
    };
    if single(ed).is_none() {
        ed.joint_view.clear();
        // a reason instead of a slider, only where there would be one
        let (key, model) = (key_of(ed, first), &ed.model);
        let jointed = ed.joint_view.jointed(&key, || model.comp_has_joints(first));
        if jointed && crate::ui_kit::heading(ui, &crate::tr("fe.joint.title", &[])) {
            ui.label(crate::tr("fe.joint.one", &[]));
        }
        return;
    }
    follow(ed, first);
    if ed.joint_view.free().is_empty() || !crate::ui_kit::heading(ui, &crate::tr("fe.joint.title", &[])) {
        return;
    }
    let units = ed.tool.units;
    // nothing but a 3D view shows the movement
    let seen = ed.joint_view.in_3d(ui.ctx().cumulative_pass_nr());
    #[cfg(test)]
    {
        ed.joint_view.greyed = !seen;
    }
    if !seen {
        if ed.joint_view.changed() {
            ed.joint_view.reset();
        }
        ed.joint_view.stop();
        ui.label(crate::tr("fe.joint.plan", &[]));
    }
    let why = || crate::tr("fe.joint.plan", &[]);
    if crate::off_why::gate_text(ui, seen, why, |ui| ed.joint_view.rows(ui, units, true)).inner {
        let positions = ed.joint_view.unsaved();
        match ed.run_op(OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| m.comp_set_joints(first, &positions)))) {
            Ok(()) => ed.revision += 1,
            Err(e) => ed.status = Some(e.to_string()),
        }
    }
}

/// While a part is shown moved, its saved shape leaves the scene.
pub fn hide_into(ed: &Editor, vis: &mut crate::isolate::Vis) {
    // a preview that an edit has outrun is about to be dropped: hiding for it would lose the part
    if let Some(id) = single(ed).filter(|&id| ed.joint_view.changed() && ed.joint_view.is_for(&key_of(ed, id))) {
        vis.hidden.insert(Sel::Comp(id));
    }
}

/// What the last path check says about the part as it is shown, saved position or preview.
fn meet_of(ed: &Editor, id: i64, jp: &JointPreview) -> Meet {
    let contacts = if jp.off_rest() { ed.model.swing_contacts(id).ok().flatten() } else { None };
    jp.meeting(contacts.as_ref())
}

/// The preview over the 3D view. `z0`, the elevation of the scene origin, is the editor's.
/// `pick`: the view's tool selects, so the handle may take the pointer.
pub fn show(ui: &mut egui::Ui, view: &Viewport, scene: &Scene, ed: &mut Editor, rect: Rect, pick: bool) {
    let pass = ui.ctx().cumulative_pass_nr();
    ed.joint_view.settle(pass);
    if ed.joint_view.mark_3d(pass) {
        ui.ctx().request_repaint();
    }
    let Some(id) = single(ed) else {
        ed.joint_view.clear();
        return;
    };
    let shown = ed.joint_view.changed();
    follow(ed, id);
    if shown && !ed.joint_view.changed() {
        // the scene was composed without the part
        ui.ctx().request_repaint();
    }
    if ed.joint_view.free().is_empty() {
        return;
    }
    let Ok(q) = ed.model.component_quantities(id) else { return };
    let (Some(frame), z0) = (view.ray_at(rect.center()), ed.elevation) else { return };
    let dir: Vec3 = frame.dir;
    let project = |p: ddc_geom::V3| {
        let w = q.placement.apply((p.x, p.y, p.z));
        let s = Vec3::new(w.0 as f32, w.1 as f32, (w.2 - z0) as f32);
        view.screen_of(s).map(|at| (at, s.dot(dir)))
    };
    let mut jp = std::mem::take(&mut ed.joint_view);
    let th = ddc_ui::theme::of(ui.ctx());
    let painter = ui.painter_at(rect);
    let meet = meet_of(ed, id, &jp);
    let mut notes = vec![];
    if let Some((b, edges)) = jp.posed() {
        let face = if matches!(meet, Meet::At(_)) { th.c("error") } else { th.c("accent") };
        paint_shape(&painter, b, edges, &project, face, th.c("text.primary"));
        // it is painted over the scene, so what is in front of it does not hide it
        notes.push((crate::tr("fe.joint.preview", &[]), th.c("text.primary")));
    }
    match (&meet, jp.held_kind()) {
        (Meet::At(met), Some(kind)) => {
            for (key, at) in met {
                let what = format!("{} #{}", crate::tr(&crate::shell::clash_win::el_key(&key.0), &[]), key.1);
                notes.push((crate::tr("fe.joint.meets", &[("what", &what), ("value", &position_text(kind, *at, ed.tool.units))]), th.c("error")));
                if let Some(r) = screen_bounds(view, scene, ed, key) {
                    painter.rect_stroke(r, 2.0, Stroke::new(2.0, th.c("error")), egui::StrokeKind::Outside);
                }
            }
        }
        (Meet::Unchecked, _) => notes.push((crate::tr("fe.joint.unchecked", &[]), th.c("text.primary"))),
        _ => {}
    }
    let font = egui::FontId::proportional(ddc_ui::theme::type_size::CAPTION);
    let mut at = rect.left_top() + egui::vec2(12.0, 28.0);
    for (text, colour) in notes {
        let galley = painter.layout(text, font.clone(), colour, (rect.width() - 24.0).max(120.0));
        let r = Rect::from_min_size(at, galley.size());
        painter.rect_filled(r.expand(3.0), 3.0, th.c("canvas.paper"));
        painter.galley(at, galley, colour);
        at.y = r.bottom() + 8.0;
    }
    jp.look_from((!view.camera.ortho).then(|| view.camera.eye().dot(dir)));
    jp.handle_if(pick, ui, ui.id().with("joint_view"), rect, &project, ed.tool.units);
    jp.esc(ui);
    ed.joint_view = jp;
}

/// The box of an element on screen.
fn screen_bounds(view: &Viewport, scene: &Scene, ed: &Editor, key: &ddc_model::ElKey) -> Option<Rect> {
    let sel = crate::clip_tools::sel_of(&key.0, key.1)?;
    let b = scene.bounds_of(ed.element_range(sel)?)?;
    let mut out = Rect::NOTHING;
    for i in 0..8 {
        let pick = |bit: u8, lo: f32, hi: f32| if i & bit == 0 { lo } else { hi };
        let p: Pos2 = view.screen_of(Vec3::new(pick(1, b.min.x, b.max.x), pick(2, b.min.y, b.max.y), pick(4, b.min.z, b.max.z)))?;
        out.extend_with(p);
    }
    Some(out)
}

const DOOR: &str = "ddcf 4\nfamily Swing door\ncategory door\nhost wall\nextrude Leaf rect(0, 0, 900mm, 40mm) z(10mm, 2100mm)\nextrude Cut void rect(0, -200mm, 900mm, 200mm) z(0, 2100mm)\njoint Swing hinge moves(Leaf) at(0, 0, 0) dir(z) range(0deg, 90deg)\ntype \"Standard\"\n";
const PANEL: &str = "ddcf 4\nfamily Sliding panel\nextrude Panel rect(0, 0, 900mm, 40mm) z(0, 2000mm)\nextrude Track rect(0, 0, 1600mm, 40mm) z(2000mm, 2050mm)\njoint Pull slide moves(Panel) dir(x) range(0, 700mm)\ntype \"Standard\"\n";

/// `ui-shot` step `joint-demo`: `family door|slide` opens a demo family in 3D, `model door|slide`
/// places it (with a post in the door's way) and selects it, `hold family|model SHARE` shows it
/// that far along its travel.
pub fn demo(app: &mut crate::shell::EditorApp, arg: &str) -> Result<(), String> {
    use ddc_model::{CompHost, CompSpec, LayerSpec, WallSpec};
    let e = |x: ddc_model::Error| x.to_string();
    let def = |what: &str| if what == "slide" { PANEL } else { DOOR };
    let w: Vec<&str> = arg.split_whitespace().collect();
    match w.as_slice() {
        ["family", what] => crate::family_editor::open_3d(def(what)),
        ["model", what] => {
            let level = app.ed.level;
            let m = &mut app.ed.model;
            let family = m.load_family(def(what)).map_err(e)?;
            let ctype = m.comp_types(family).map_err(e)?.first().map(|t| t.0).ok_or("no type")?;
            let mut spec = CompSpec::at(level, ctype, 1.0, 0.1);
            if *what != "slide" {
                let wt = m.add_wall_type("W200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).map_err(e)?;
                let wall = m
                    .add_wall(&WallSpec { a: (0.0, 0.0), b: (4.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
                    .map_err(e)?;
                spec.host = CompHost::Wall(wall);
            }
            let id = m.add_component(&spec).map_err(e)?;
            app.ed.revision += 1;
            app.ed.selection = vec![Sel::Comp(id)];
            Ok(())
        }
        ["hold", whose, share] => {
            let share = share.parse().map_err(|_| "not a number")?;
            match *whose {
                "family" => crate::family_editor::hold_joint_3d(share),
                _ => app.ed.joint_view.hold(share),
            }
        }
        _ => Err("joint-demo family|model door|slide | hold family|model SHARE".into()),
    }
}

#[cfg(test)]
#[path = "joint_view_tests.rs"]
mod tests;
