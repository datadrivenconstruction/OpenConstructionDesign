// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The family in 3D with its dimension arrows: orbit by dragging empty space.

use ddc_geom::component::{Built, Kind, Value};
use ddc_geom::V3;
use ddc_ui::{Catalog, Theme};
use egui::{Pos2, Rect, Sense};

use super::Session;
use crate::dim_drag::{paint_shape, DimDrag};
use crate::units::Units;

#[derive(Default)]
pub struct State {
    pub open: bool,
    /// Turn from the standard isometric view and tilt above it, radians.
    yaw: f32,
    pitch: f32,
    pub dims: DimDrag,
}

/// Orthographic view that fits `bbox` into `rect`: screen point and depth.
fn projector(rect: Rect, bbox: [V3; 2], yaw: f32, pitch: f32) -> impl Fn(V3) -> Option<(Pos2, f32)> {
    let (sy, cy) = (yaw as f64 - std::f64::consts::FRAC_PI_4).sin_cos();
    let (sp, cp) = (pitch as f64 + 0.55).sin_cos();
    let mid = V3 { x: (bbox[0].x + bbox[1].x) / 2.0, y: (bbox[0].y + bbox[1].y) / 2.0, z: (bbox[0].z + bbox[1].z) / 2.0 };
    let d = bbox[1] - bbox[0];
    let k = 0.6 * rect.width().min(rect.height()) as f64 / d.len().max(0.05) * 1.2;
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
    let size = egui::vec2(ui.available_width(), ui.available_height().clamp(260.0, 640.0));
    let (resp, painter) = ui.allocate_painter(size, Sense::click_and_drag());
    let rect = resp.rect;
    painter.rect_filled(rect, ddc_ui::theme::radius::MD, th.c("canvas.paper"));
    let key = format!("{}\n{:?}", s.doc.text(), s.ty);
    let eval = &s.eval;
    s.view3d.dims.follow(&key, || {
        let f = eval.family.clone()?;
        let tv = eval.ty.as_deref().and_then(|t| f.type_values(t)).map(|v| v.to_vec()).or_else(|| f.types.first().map(|t| t.values.clone())).unwrap_or_default();
        Some((f, tv, vec![]))
    });
    let State { yaw, pitch, dims, .. } = &mut s.view3d;
    let over = resp.interact_pointer_pos().is_some_and(|p| dims.over(p));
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
    let project = projector(rect, fit, *yaw, *pitch);
    let shape: Option<&Built> = dims.shape().or(s.eval.built.as_ref());
    if let Some(b) = shape {
        paint_shape(&painter.with_clip_rect(rect), b, &project, th.c("text.disabled"), 255);
    }
    if let Some((name, v)) = dims.show(ui, resp.id, rect, &project, units) {
        write(cat, s, &name, v);
    }
}
