// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Temporary dimensions of one selected wall or opening in sections, elevations and 3D: the
//! distances of the plan (`sel_dims`), plus the sill and head heights of an opening.

use crate::editor::{Editor, OpFn, Sel};
use crate::sel_dims;
use crate::status::Severity;
use egui::{self, Pos2, Rect, Stroke, Vec2};
use std::sync::Arc;

/// Which value a plate holds; the number is the index in the plan's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Wall(usize),
    Gap(usize),
    Sill,
    Head,
}

/// One dimension in model coordinates (z absolute).
#[derive(Clone, Copy, Debug)]
pub struct Dim {
    pub a: [f64; 3],
    pub b: [f64; 3],
    pub value: f64,
    pub what: What,
}

/// Dimensions of the selection: nothing unless exactly one element is selected.
pub fn dims(ed: &Editor) -> Vec<Dim> {
    let [one] = ed.selection.as_slice() else {
        return vec![];
    };
    let foot = |wall: i64| {
        crate::editor::wall_index(&ed.walls, wall)
            .map_or((ed.elevation, 0.0), |i| (ed.elevation + ed.walls[i].base_offset, ed.walls[i].height))
    };
    let mut out = vec![];
    for (k, d) in sel_dims::for_selection(ed).iter().enumerate() {
        let z = match one {
            Sel::Wall(_) => {
                let (z, h) = foot(d.wall);
                z + h / 2.0
            }
            _ => ed.elevation,
        };
        out.push(Dim { a: [d.a.x, d.a.y, z], b: [d.b.x, d.b.y, z], value: d.value, what: What::Wall(k) });
    }
    let Sel::Opening(id) = *one else {
        return out;
    };
    let Some(o) = ed.opening(id) else {
        return out;
    };
    let Some(h) = ed.host_of(o.wall) else {
        return out;
    };
    let (z0, _) = foot(o.wall);
    let mid = z0 + o.sill + o.height / 2.0;
    for (k, g) in sel_dims::for_opening_selection(ed).iter().enumerate() {
        out.push(Dim { a: [g.a.x, g.a.y, mid], b: [g.b.x, g.b.y, mid], value: g.value, what: What::Gap(k) });
    }
    // sill at one jamb, head at the other, so the two plates stand apart
    for (what, along, value) in [(What::Sill, o.along, o.sill), (What::Head, o.along + o.width, o.sill + o.height)] {
        let p = h.at(along, h.mid);
        out.push(Dim { a: [p.x, p.y, z0], b: [p.x, p.y, z0 + value], value, what });
    }
    out
}

/// Takes a typed value: the plan's own moves for distances, the opening's sill for heights.
/// False, with the reason said, when it is not taken.
pub fn set(ed: &mut Editor, what: What, v: f64) -> bool {
    match what {
        What::Wall(k) => sel_dims::set_value(ed, k, v),
        What::Gap(k) => sel_dims::set_gap(ed, k, v),
        What::Sill | What::Head => {
            let [Sel::Opening(id)] = ed.selection.as_slice() else {
                return false;
            };
            let id = *id;
            let Some(o) = ed.opening(id).copied() else {
                return false;
            };
            let sill = if what == What::Sill { v } else { v - o.height };
            if !(sill.is_finite() && sill >= 0.0) {
                ed.say(Severity::Refusal, crate::tr("create_input.seldim.not_negative", &[]));
                return false;
            }
            let spec = ddc_model::OpeningSpec {
                along: o.along,
                width: o.width,
                sill,
                height: o.height,
                kind: o.kind.model_name().into(),
            };
            let op = OpFn(Arc::new(move |m: &mut ddc_model::Model| m.update_opening(id, &spec)));
            match ed.run_op(op) {
                Ok(()) => true,
                Err(e) => {
                    ed.say(Severity::Refusal, crate::constraints_ui::report(&e));
                    false
                }
            }
        }
    }
}

/// A line seen shorter than this on screen gets no plate: it points at the viewer.
const LEAST_PX: f32 = 12.0;

/// The typed text, while it belongs to the selection it was opened for.
type Typing = (Vec<Sel>, What, String);

/// Lines and value plates over a view; `to_screen` is the view's projection. A click on a plate
/// opens a field, Enter takes the value.
pub fn show(
    ctx: &egui::Context,
    painter: &egui::Painter,
    ed: &mut Editor,
    salt: &str,
    clip: Rect,
    to_screen: &dyn Fn([f64; 3]) -> Option<Pos2>,
    line: Stroke,
) {
    let key = egui::Id::new(("sel_dims_views", salt));
    let typing: Option<Typing> = ctx.data(|d| d.get_temp(key)).filter(|t: &Typing| t.0 == ed.selection);
    let mut next = typing.clone();
    let mut taken: Vec<Rect> = vec![];
    for (n, d) in dims(ed).into_iter().enumerate() {
        let (Some(pa), Some(pb)) = (to_screen(d.a), to_screen(d.b)) else {
            continue;
        };
        let open = typing.as_ref().is_some_and(|t| t.1 == d.what);
        // a zero sill has no length to show but is still a value to type
        let flat = d.value.abs() < 1e-9 && d.what == What::Sill;
        if (pa - pb).length() < LEAST_PX && !flat && !open {
            continue;
        }
        let mut at = Rect::from_center_size(pa + (pb - pa) * 0.5, Vec2::new(72.0, 22.0));
        while taken.iter().any(|r| r.intersects(at)) {
            at = at.translate(Vec2::new(0.0, 23.0));
        }
        if !clip.contains(at.center()) {
            continue;
        }
        taken.push(at);
        painter.line_segment([pa, pb], line);
        for p in [pa, pb] {
            painter.circle_filled(p, 2.0, line.color);
        }
        // without its size a new area takes the clicks of 600 x 400 points around it for a frame
        egui::Area::new(key.with(n)).fixed_pos(at.min).default_size(at.size()).show(ctx, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            if open {
                let mut text = typing.as_ref().map_or_else(String::new, |t| t.2.clone());
                let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(64.0));
                if r.lost_focus() {
                    next = None;
                    if crate::ui_kit::enter_left(ui, &r) {
                        match crate::units::parse_typed_signed(&text, ed.tool.units, ed.tool.mark) {
                            // a refused value stays to be put right
                            Ok(v) if !set(ed, d.what, v) => next = Some((ed.selection.clone(), d.what, text)),
                            Ok(_) => {}
                            Err(e) => {
                                ed.status = Some(e.in_unit_field(crate::units::UnitField::Value, crate::ui_is_ru()));
                                next = Some((ed.selection.clone(), d.what, text));
                            }
                        }
                    }
                } else {
                    r.request_focus();
                    next = Some((ed.selection.clone(), d.what, text));
                }
            } else {
                let th = ddc_ui::theme::of(ui.ctx());
                let text = crate::units::format_length(d.value, ed.tool.units);
                let plate = ddc_ui::widgets::Button::secondary(&text).small().min_width(0.0);
                // the area is sized for a short value: a longer one is not cut
                let w = plate.width(ui, &th);
                if plate.min_width(w).show(ui, &th).clicked() {
                    next = Some((ed.selection.clone(), d.what, String::new()));
                }
            }
        });
    }
    ctx.data_mut(|data| match next {
        Some(t) => data.insert_temp(key, t),
        None => data.remove::<Typing>(key),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_geom::v2;

    fn value(ed: &Editor, what: What) -> f64 {
        dims(ed).into_iter().find(|d| d.what == what).unwrap_or_else(|| panic!("no {what:?}")).value
    }

    #[test]
    fn a_window_has_sill_and_head_and_typed_values_move_it() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.commit_walls(vec![(v2(0.0, 0.0), v2(6.0, 0.0))]);
        let spec = ddc_model::OpeningSpec { along: 1.0, width: 1.2, sill: 0.9, height: 1.5, kind: "window".into() };
        let id = ed.model.add_opening(ed.walls[0].id, &spec).unwrap();
        ed.reload().unwrap();
        ed.selection = vec![Sel::Opening(id)];
        assert!((value(&ed, What::Sill) - 0.9).abs() < 1e-9);
        assert!((value(&ed, What::Head) - 2.4).abs() < 1e-9);
        let head = dims(&ed).into_iter().find(|d| d.what == What::Head).unwrap();
        assert!((head.b[2] - head.a[2] - 2.4).abs() < 1e-9);

        assert!(set(&mut ed, What::Head, 2.1));
        assert!((ed.opening(id).unwrap().sill - 0.6).abs() < 1e-9);
        ed.undo();
        assert!((ed.opening(id).unwrap().sill - 0.9).abs() < 1e-9, "one undo step");
        assert!(set(&mut ed, What::Sill, 0.4));
        assert!((ed.opening(id).unwrap().sill - 0.4).abs() < 1e-9);
        assert!(!set(&mut ed, What::Head, 1.0), "the head cannot be under the height");

        // the distance along the wall is the plan's own
        let gap = value(&ed, What::Gap(0));
        let along = ed.opening(id).unwrap().along;
        assert!(set(&mut ed, What::Gap(0), gap + 0.25));
        assert!(((ed.opening(id).unwrap().along - along).abs() - 0.25).abs() < 1e-9);

        ed.selection.push(Sel::Wall(ed.walls[0].id));
        assert!(dims(&ed).is_empty(), "only for one element");
    }

    #[test]
    fn a_wall_distance_typed_outside_the_plan_moves_the_selected_wall() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.commit_walls(vec![(v2(0.0, 0.0), v2(4.0, 0.0)), (v2(0.0, 3.0), v2(4.0, 3.0))]);
        let b = ed.walls[1].id;
        ed.selection = vec![Sel::Wall(b)];
        assert!((value(&ed, What::Wall(0)) - 3.0).abs() < 1e-9);
        assert!(set(&mut ed, What::Wall(0), 2.0));
        assert!((ed.walls.iter().find(|w| w.id == b).unwrap().a.y - 2.0).abs() < 1e-9);
        assert!(ed.walls[0].a.y.abs() < 1e-9);
    }
}
