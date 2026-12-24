// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The family in 3D with its dimension arrows: orbit by dragging empty space.

use ddc_geom::component::adjust::{self, Proposal};
use ddc_geom::component::{Built, Kind, Value};
use ddc_geom::V3;
use ddc_ui::widgets::Button;
use ddc_ui::{Catalog, Theme};
use egui::{Pos2, Rect, Sense};

use super::Session;
use crate::dim_drag::DimDrag;
use crate::dim_look::{edges, paint_outline, paint_shape};
use crate::joint_preview::{JointPreview, Source};
use crate::units::{format_length, unit_label, Units};

#[derive(Default)]
pub struct State {
    pub open: bool,
    /// Turn from the standard isometric view and tilt above it, radians.
    yaw: f32,
    pitch: f32,
    pub dims: DimDrag,
    /// Joints moved for a look; the family text does not change.
    pub joints: JointPreview,
    /// The parameters offered for a family without any arrow, and the text they were made from.
    offer: Option<(String, Vec<Proposal>)>,
}

/// Why there is no arrow, and the offer to make the plain sizes named parameters.
fn offer(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &mut Session, units: Units) {
    if !s.view3d.dims.no_arrows() {
        return;
    }
    if s.view3d.offer.as_ref().is_some_and(|o| o.0 != s.doc.text()) {
        s.view3d.offer = None;
    }
    let mut take = false;
    let mut back = false;
    match &s.view3d.offer {
        None => {
            ui.horizontal_wrapped(|ui| {
                ui.label(cat.t("fe.adjust.why"));
                if Button::secondary(&cat.t("fe.adjust.make")).show(ui, th).clicked() {
                    s.view3d.offer = Some((s.doc.text().to_string(), adjust::propose(&s.doc)));
                }
            });
        }
        Some((_, list)) if list.is_empty() => {
            ui.label(cat.t("fe.adjust.none"));
        }
        Some((_, list)) => {
            ui.label(cat.t("fe.adjust.ask"));
            for p in list {
                // the bodies it will drive are named: equal numbers alone do not make them one size
                let mut bodies: Vec<&str> = p.uses.iter().map(|u| u.0.as_str()).collect();
                bodies.dedup();
                ui.label(format!("{} = {} {}  ({})", p.name, format_length(p.value, units), unit_label(units), bodies.join(", ")));
            }
            ui.horizontal(|ui| {
                take = Button::primary(&cat.t("fe.apply")).show(ui, th).clicked();
                back = Button::quiet(&cat.t("fe.name.cancel")).show(ui, th).clicked();
            });
        }
    }
    if take {
        if let Some((_, list)) = s.view3d.offer.take() {
            match adjust::apply(&s.doc, &list) {
                Some(text) => {
                    let r = s.doc.set_text(text);
                    s.apply(cat, r);
                }
                // the shape would move: nothing is changed
                None => s.view3d.offer = Some((s.doc.text().to_string(), vec![])),
            }
        }
    } else if back {
        s.view3d.offer = None;
    }
}

/// Orthographic view that fits `bbox` into `rect`: screen point and depth.
fn projector(rect: Rect, bbox: [V3; 2], yaw: f32, pitch: f32) -> impl Fn(V3) -> Option<(Pos2, f32)> {
    let (sy, cy) = (yaw as f64 - std::f64::consts::FRAC_PI_4).sin_cos();
    let (sp, cp) = (pitch as f64 + 0.55).sin_cos();
    let mid = V3 { x: (bbox[0].x + bbox[1].x) / 2.0, y: (bbox[0].y + bbox[1].y) / 2.0, z: (bbox[0].z + bbox[1].z) / 2.0 };
    let d = bbox[1] - bbox[0];
    // room around the body for the labels
    let k = 0.58 * rect.width().min(rect.height()) as f64 / d.len().max(0.05);
    move |p: V3| {
        let q = p - mid;
        let (x, y) = (q.x * cy - q.y * sy, q.x * sy + q.y * cy);
        let (up, depth) = (q.z * cp + y * sp, y * cp - q.z * sp);
        Some((Pos2::new(rect.center().x + (x * k) as f32, rect.center().y - (up * k) as f32), depth as f32))
    }
}

/// Writes a dragged value: into the shown type when it holds or can hold it, else the default.
fn write(cat: &Catalog, s: &mut Session, name: &str, v: f64) {
    let Some(f) = s.eval.family.clone() else { return };
    let Some(p) = f.param(name) else { return };
    let shown = s.ty.clone().or_else(|| f.types.first().map(|t| t.name.clone()));
    let mut types = f.types.clone();
    let typed = types.iter_mut().find(|t| Some(&t.name) == shown.as_ref()).and_then(|t| t.values.iter_mut().find(|x| x.0 == name));
    let r = match typed {
        Some(x) => {
            x.1 = Value::Num(v);
            s.doc.set_types(&f, &types)
        }
        None if p.kind == Kind::Length => s.doc.set_param(name, p.kind, p.instance, &ddc_geom::component::doc::mm(v)),
        None => return,
    };
    s.apply(cat, r);
}

pub fn show(ui: &mut egui::Ui, th: &Theme, cat: &Catalog, s: &mut Session, units: Units) {
    offer(ui, th, cat, s, units);
    let key = format!("{}\n{:?}", s.doc.text(), s.ty);
    let eval = &s.eval;
    s.view3d.joints.follow(&key, || {
        let f = eval.family.clone()?;
        let tv = eval.ty.as_deref().and_then(|t| f.type_values(t)).map(|v| v.to_vec()).or_else(|| f.types.first().map(|t| t.values.clone())).unwrap_or_default();
        let motion = f.motion(&f.resolve(&tv, &[]).ok()?).ok()?;
        (!motion.is_empty()).then_some(Source { motion, drawn: eval.built.clone()?, saved: vec![] })
    });
    // only a preview here: a family has no saved position, its rest is how it is drawn
    s.view3d.joints.rows(ui, units, false);
    let size = egui::vec2(ui.available_width(), ui.available_height().clamp(180.0, 640.0));
    let (resp, painter) = ui.allocate_painter(size, Sense::click_and_drag());
    let rect = resp.rect;
    painter.rect_filled(rect, ddc_ui::theme::radius::MD, th.c("canvas.paper"));
    s.view3d.dims.follow(&key, || {
        let f = eval.family.clone()?;
        let tv = eval.ty.as_deref().and_then(|t| f.type_values(t)).map(|v| v.to_vec()).or_else(|| f.types.first().map(|t| t.values.clone())).unwrap_or_default();
        Some((f, tv, vec![]))
    });
    let State { yaw, pitch, dims, joints, .. } = &mut s.view3d;
    let over = resp.interact_pointer_pos().is_some_and(|p| dims.over(p) || joints.over(p));
    if resp.dragged() && !over {
        let d = resp.drag_delta();
        *yaw += d.x * 0.008;
        *pitch = (*pitch + d.y * 0.006).clamp(-0.5, 0.9);
    }
    // the box the view is fitted to is the committed one, so the drag does not rescale under the finger
    let Some(fit) = s.eval.built.as_ref().map(|b| b.bbox) else {
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, cat.t("fe.canvas.none"), egui::FontId::proportional(ddc_ui::theme::type_size::BODY), th.c("text.secondary"));
        return;
    };
    let moved = joints.posed();
    let shape: Option<&Built> = moved.map(|m| m.0).or(dims.shape()).or(s.eval.built.as_ref());
    // a shape grown past the committed one still stays in the frame
    let fit = shape.map_or(fit, |b| {
        let (lo, hi) = (b.bbox[0], b.bbox[1]);
        [V3 { x: fit[0].x.min(lo.x), y: fit[0].y.min(lo.y), z: fit[0].z.min(lo.z) }, V3 { x: fit[1].x.max(hi.x), y: fit[1].y.max(hi.y), z: fit[1].z.max(hi.z) }]
    });
    let project = projector(rect, fit, *yaw, *pitch);
    if let Some(b) = shape {
        let inside = painter.with_clip_rect(rect);
        // faces lighter than the background's text, as a model in the 3D view
        let (face, paper) = (th.c("text.disabled"), th.c("canvas.paper"));
        let base = if paper.r() > 128 { face.lerp_to_gamma(paper, 0.45) } else { face.lerp_to_gamma(th.c("text.primary"), 0.25) };
        // before the first rebuild answers, the committed shape is shown
        let own = (moved.is_none() && dims.shape().is_none()).then(|| edges(b));
        let lines = moved.map(|m| m.1).or(own.as_deref()).unwrap_or(dims.edges());
        paint_shape(&inside, b, lines, &project, base, th.c("text.primary").gamma_multiply(0.7));
        if dims.dragging() {
            paint_outline(&inside, dims.base_edges(), &project, th.c("accent").gamma_multiply(0.6));
        }
    }
    joints.handle(ui, resp.id, rect, &project, units);
    // the arrows measure the drawn shape: not while it is shown moved
    if joints.changed() {
        return;
    }
    if let Some((name, v)) = dims.show(ui, resp.id, rect, &project, units) {
        write(cat, s, &name, v);
    }
    // no free room over the view: said on hover
    if let Some(why) = s.view3d.dims.unplaced() {
        let _ = resp.on_hover_text(why);
    }
}
