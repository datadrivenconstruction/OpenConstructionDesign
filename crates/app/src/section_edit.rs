// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Hand edits in a section or elevation: the 3D grips projected on the drawing (s along a->b, z up)
//! and the move of the selected elements. A drag is one undo step; nothing is written until release.

use crate::edit3d::grips::{self, Axis3, Grip3, Role3};
use crate::edit3d::pick::Target;
use crate::edit3d::xform::{self, Xform};
use crate::editor::{Editor, OpFn, Sel};
use crate::grips::Role;
use crate::overlay;
use ddc_geom::{v2, V2};
use ddc_render::glam::Vec3;
use egui::{Pos2, Stroke};
use std::sync::Arc;

/// Rounding of a drag, m.
const STEP: f64 = 0.01;
/// Grips closer than this on the drawing are one point, m.
const SAME: f64 = 0.05;

/// Section line frame: `z0` is the active level elevation (3D scene z = absolute - z0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub view: i64,
    a: V2,
    e: V2,
    z0: f64,
}

impl Frame {
    /// `None` for a section line of zero length.
    pub fn new(view: i64, a: V2, b: V2, z0: f64) -> Option<Frame> {
        let d = b - a;
        (d.len() > 1e-9).then(|| Frame { view, a, e: d * (1.0 / d.len()), z0 })
    }

    fn along(&self) -> Vec3 {
        Vec3::new(self.e.x as f32, self.e.y as f32, 0.0)
    }

    fn normal(&self) -> Vec3 {
        Vec3::new(-self.e.y as f32, self.e.x as f32, 0.0)
    }

    /// Drawing point (s, z) of a scene point.
    pub fn project(&self, p: Vec3) -> V2 {
        let d = v2(p.x as f64, p.y as f64) - self.a;
        v2(d.x * self.e.x + d.y * self.e.y, p.z as f64 + self.z0)
    }

    fn shift(&self, d: V2) -> Vec3 {
        self.along() * d.x as f32 + Vec3::Z * d.y as f32
    }
}

fn round(v: f64) -> f64 {
    (v / STEP).round() * STEP
}

/// The larger part of a shift; `free` keeps both.
fn ortho(d: V2, free: bool) -> V2 {
    match d.x.abs() >= d.y.abs() {
        _ if free => d,
        true => v2(d.x, 0.0),
        false => v2(0.0, d.y),
    }
}

/// Plan direction between two plan grips of the element.
fn between(gs: &[Grip3], a: &Role, b: &Role) -> Option<Vec3> {
    let at = |r: &Role| gs.iter().find(|g| matches!(&g.role, Role3::Plan(p) if p.role == *r)).map(|g| g.pos);
    (at(b)? - at(a)?).with_z(0.0).try_normalize()
}

/// The grip moves its element within the drawing plane, not only into the depth.
fn in_plane(f: &Frame, g: &Grip3, all: &[Grip3]) -> bool {
    let (e, n) = (f.along(), f.normal());
    match (&g.axis, &g.role) {
        (Axis3::Line(d), _) => d.dot(n).abs() < 0.1,
        (Axis3::Ring { axis, .. }, _) => axis.dot(n).abs() > 0.99,
        (_, Role3::Plan(p)) => match p.role {
            Role::Move => true,
            Role::End(_) => between(all, &Role::End(0), &Role::End(1)).is_some_and(|d| d.dot(n).abs() < 0.1),
            Role::Edge(i) => {
                let next = if all
                    .iter()
                    .any(|g| matches!(&g.role, Role3::Plan(p) if p.role == Role::Vertex(i + 1)))
                {
                    i + 1
                } else {
                    0
                };
                between(all, &Role::Vertex(i), &Role::Vertex(next)).is_some_and(|d| d.dot(e).abs() < 0.1)
            }
            _ => false,
        },
        (_, Role3::End3(_)) => (g.pos - g.anchor)
            .with_z(0.0)
            .try_normalize()
            .is_some_and(|d| d.dot(n).abs() < 0.1),
        // points behind one another would be dragged blindly
        _ => {
            let p = f.project(g.pos);
            all.iter()
                .filter(|o| *o != g && matches!(o.axis, Axis3::Plane(_)))
                .all(|o| (f.project(o.pos) - p).len() > SAME)
        }
    }
}

/// Grips of the only selected element with their drawing points.
pub fn grips_in(ed: &Editor, f: &Frame) -> Vec<(Grip3, V2)> {
    let [s] = ed.selection.as_slice() else {
        return vec![];
    };
    let Some(t) = Target::from_sel(*s) else {
        return vec![];
    };
    let all = grips::grips_of(&ed.model, crate::scene_origin::SceneOrigin::level(f.z0), t);
    let mut out: Vec<(Grip3, V2)> = all
        .iter()
        .filter(|g| in_plane(f, g, &all))
        .map(|g| (g.clone(), f.project(g.pos)))
        .collect();
    // one point, one meaning: a height grip wins over the move (the body drag moves too) and the lean
    let heights: Vec<V2> = out
        .iter()
        .filter(|x| matches!(x.0.axis, Axis3::Line(d) if d.z.abs() > 0.999))
        .map(|x| x.1)
        .collect();
    out.retain(|(g, p)| {
        !(g.role == Role3::Lean || matches!(&g.role, Role3::Plan(q) if q.role == Role::Move))
            || heights.iter().all(|h| (*h - *p).len() > SAME)
    });
    out
}

/// Scene position of grip `g` for a drawing shift `d`; heights snap to `levels` within `r`.
fn grip_to(f: &Frame, g: &Grip3, d: V2, free: bool, levels: &[f64], r: f64) -> Vec3 {
    match g.axis {
        Axis3::Line(dir) => {
            let q = v2(dir.dot(f.along()) as f64, dir.z as f64);
            let k = (d.x * q.x + d.y * q.y) / (q.x * q.x + q.y * q.y).max(1e-9);
            if q.y.abs() > 0.999 {
                let z = f.project(g.pos).y + d.y;
                if let Some(l) = levels.iter().find(|l| (**l - z).abs() <= r) {
                    return g.pos.with_z((l - f.z0) as f32);
                }
            }
            let raw = g.pos + dir * k as f32;
            g.typed(round(g.value(raw) as f64) as f32, raw)
        }
        Axis3::Plane(n) => {
            let d = if g.lifts() { ortho(d, free) } else { v2(d.x, 0.0) };
            let v = f.shift(v2(round(d.x), round(d.y)));
            g.pos + if g.lifts() { v } else { v - n * v.dot(n) }
        }
        Axis3::Ring { .. } => {
            let p = g.pos + f.shift(d);
            let a = if free { g.value(p) } else { (g.value(p) / 5.0).round() * 5.0 };
            g.typed(a, p)
        }
    }
}

enum What {
    Grip(Grip3),
    Body(Vec<Target>),
}

struct Drag {
    what: What,
    f: Frame,
    from: V2,
    /// Revision at the press: an undo or a change from elsewhere ends the drag.
    rev: u64,
    to: V2,
    free: bool,
    r: f64,
}

#[derive(Default)]
pub struct SectionEdit {
    drag: Option<Drag>,
}

impl SectionEdit {
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Starts a drag at `w`: a grip within `r` first, then the selected element `body` under it.
    pub fn press(&mut self, ed: &Editor, f: &Frame, w: V2, r: f64, body: Option<Sel>) -> bool {
        let what = grips_in(ed, f)
            .into_iter()
            .map(|(g, p)| ((p - w).len(), g))
            .filter(|x| x.0 <= r)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|x| What::Grip(x.1))
            .or_else(|| {
                body.filter(|s| ed.selection.contains(s))?;
                let ts: Vec<Target> = ed.selection.iter().filter_map(|s| Target::from_sel(*s)).collect();
                (!ts.is_empty()).then_some(What::Body(ts))
            });
        self.drag = what.map(|what| Drag { what, f: *f, from: w, rev: ed.revision, to: w, free: false, r });
        self.drag.is_some()
    }

    pub fn cancel(&mut self) {
        self.drag = None;
    }

    /// The pointer is at `w`; `free` (Shift) lets a move go in both directions at once.
    pub fn drag_to(&mut self, ed: &Editor, f: &Frame, w: V2, free: bool) {
        if self.drag.as_ref().is_some_and(|d| d.rev != ed.revision || d.f != *f) {
            self.drag = None;
        }
        if let Some(d) = &mut self.drag {
            (d.to, d.free) = (w, free);
        }
    }

    /// Writes the drag as one undo step; a refusal goes to the status line.
    pub fn release(&mut self, ed: &mut Editor) {
        let Some(d) = self.drag.take().filter(|d| d.rev == ed.revision) else {
            return;
        };
        let z0 = d.f.z0;
        let r = match &d.what {
            What::Grip(g) => {
                let to = d.grip_to(ed, g);
                if (to - g.pos).length() < 1e-6 {
                    return;
                }
                let g = g.clone();
                ed.run_op(OpFn(Arc::new(move |m: &mut ddc_model::Model| grips::apply(m, crate::scene_origin::SceneOrigin::level(z0), &g, to))))
            }
            What::Body(ts) => {
                let x = Xform::Move(d.body_shift());
                if x.is_identity() {
                    return;
                }
                let (ts, note) = (ts.clone(), xform::partial_note(ts, &x, false));
                let r = ed.apply_ext(crate::tools::Rec::new("edit3d_xform", move |m| {
                    xform::apply(m, crate::scene_origin::SceneOrigin::level(z0), &ts, &x, false)
                }));
                if let (Ok(()), Some(n)) = (&r, note) {
                    ed.say(crate::status::Severity::Warning, n);
                }
                r
            }
        };
        match r {
            // nothing to move is no message, like in 3D
            Err(ddc_model::Error::Invalid(k)) if k == "e3d.err.noop" => {}
            Err(e) => {
                let text = crate::edit3d::err_text(crate::ui_is_ru(), &e);
                ed.say(crate::status::Severity::Refusal, text);
            }
            Ok(()) => {}
        }
    }

    /// Shift of the dragged elements' drawing for their ghost.
    pub fn body_ghost(&self) -> Option<V2> {
        let d = self.drag.as_ref()?;
        matches!(d.what, What::Body(_)).then(|| d.body_delta())
    }

    /// Grips, or the dragged grip with its preview and value.
    pub fn paint(
        &self,
        p: &egui::Painter,
        ed: &Editor,
        f: &Frame,
        to_s: &impl Fn(V2) -> Pos2,
        hover: Option<Pos2>,
        ov: &overlay::Palette,
    ) {
        use overlay::Grip as Shape;
        let Some(d) = &self.drag else {
            for (g, q) in grips_in(ed, f) {
                let at = to_s(q);
                let hot = hover.is_some_and(|h| h.distance(at) < overlay::GRIP_HIT_PX);
                let shape = match (&g.axis, &g.role) {
                    (Axis3::Line(d), _) => Shape::Arrows(egui::vec2(d.dot(f.along()), -d.z)),
                    (Axis3::Ring { .. }, _) => Shape::Ring,
                    (_, Role3::Plan(q)) if q.role == Role::Move => Shape::Circle,
                    _ => Shape::Square,
                };
                overlay::grip(p, at, shape, hot, ov);
            }
            return;
        };
        let units = ed.tool.units;
        let (at, text, col) = match &d.what {
            What::Grip(g) => {
                let to = d.grip_to(ed, g);
                let shown = grips::preview(&ed.model, crate::scene_origin::SceneOrigin::level(f.z0), g, to);
                let col = if shown.is_ok() { ov.preview } else { ov.error };
                for l in shown.unwrap_or_default() {
                    let pts: Vec<Pos2> = l.iter().map(|q| to_s(f.project(*q))).collect();
                    p.add(egui::Shape::line(pts, Stroke::new(1.5, col)));
                }
                let (a, b) = (to_s(f.project(g.anchor)), to_s(f.project(to)));
                p.line_segment([a, b], Stroke::new(1.0, col));
                let v = g.value(to);
                let text = if matches!(g.axis, Axis3::Ring { .. }) {
                    format!("{}\u{b0}", crate::units::fmt_num(v as f64, 1))
                } else {
                    crate::units::format_length(v as f64, units)
                };
                (b, text, col)
            }
            What::Body(_) => {
                let v = d.body_delta();
                let l = crate::units::format_length(v.len(), units);
                (to_s(d.from + v), l, ov.preview)
            }
        };
        let font = egui::FontId::proportional(ddc_ui::theme::type_size::CAPTION);
        let g = p.layout_no_wrap(text, font, col);
        let r = egui::Rect::from_min_size(at + egui::vec2(12.0, 12.0), g.size()).expand2(egui::vec2(6.0, 3.0));
        p.rect_filled(r, 4.0, ov.plate);
        p.galley(at + egui::vec2(12.0, 12.0), g, col);
    }
}

impl Drag {
    fn delta(&self) -> V2 {
        self.to - self.from
    }

    fn grip_to(&self, ed: &Editor, g: &Grip3) -> Vec3 {
        let levels: Vec<f64> = ed.levels().iter().map(|l| l.2).collect();
        grip_to(&self.f, g, self.delta(), self.free, &levels, self.r)
    }

    fn body_delta(&self) -> V2 {
        let d = ortho(self.delta(), self.free);
        v2(round(d.x), round(d.y))
    }

    fn body_shift(&self) -> Vec3 {
        self.f.shift(self.body_delta())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::{BeamJoin, BeamSpec, ColumnSpec, Just, LayerSpec, WallSpec};

    fn editor() -> (Editor, i64) {
        let mut ed = Editor::new_in_memory().unwrap();
        let layer = [LayerSpec {
            material: "c".into(),
            thickness: 0.2,
        }];
        let t = ed.model.add_wall_type("W section", &layer).unwrap();
        ed.reload().unwrap();
        (ed, t)
    }

    fn wall(ed: &mut Editor, t: i64, a: (f64, f64), b: (f64, f64)) -> i64 {
        let spec = WallSpec { a, b, level: ed.level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
        let id = ed.model.add_wall(&spec).unwrap();
        ed.reload().unwrap();
        ed.selection = vec![Sel::Wall(id)];
        id
    }

    /// Section along x at y = 1, looking towards +y.
    fn frame(ed: &Editor) -> Frame {
        Frame::new(7, v2(0.0, 1.0), v2(10.0, 1.0), ed.elevation).unwrap()
    }

    fn spec(ed: &Editor, id: i64) -> WallSpec {
        crate::edit3d::grips::wall_spec(&ed.model, id).unwrap()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-5
    }

    fn drag(ed: &mut Editor, f: &Frame, from: V2, to: V2, body: Option<Sel>) -> bool {
        let mut s = SectionEdit::default();
        let hit = s.press(ed, f, from, 0.1, body);
        s.drag_to(ed, f, to, false);
        s.release(ed);
        hit
    }

    #[test]
    fn a_wall_top_dragged_in_a_section_sets_the_height_in_one_undo() {
        let (mut ed, t) = editor();
        let id = wall(&mut ed, t, (4.0, 0.0), (4.0, 4.0));
        let (f, n) = (frame(&ed), ed.undo_depth());
        let z = ed.elevation;
        assert!(drag(&mut ed, &f, v2(4.0, z + 3.0), v2(4.02, z + 3.5), None));
        assert!(near(spec(&ed, id).height, 3.5), "{}", spec(&ed, id).height);
        assert_eq!(ed.undo_depth(), n + 1);
        ed.undo();
        assert!(near(spec(&ed, id).height, 3.0));
    }

    #[test]
    fn a_height_snaps_to_a_level() {
        let (mut ed, t) = editor();
        let z = ed.elevation;
        ed.model.add_level("Snap", z + 3.737).unwrap();
        let id = wall(&mut ed, t, (4.0, 0.0), (4.0, 4.0));
        let f = frame(&ed);
        drag(&mut ed, &f, v2(4.0, z + 3.0), v2(4.0, z + 3.7), None);
        assert!(near(spec(&ed, id).height, 3.737), "{}", spec(&ed, id).height);
    }

    #[test]
    fn a_selected_body_moves_along_the_section_or_up() {
        let (mut ed, t) = editor();
        let id = wall(&mut ed, t, (4.0, 0.0), (4.0, 4.0));
        let f = frame(&ed);
        let (z, s) = (ed.elevation, Some(Sel::Wall(id)));
        // the smaller part of the drag is dropped
        assert!(drag(&mut ed, &f, v2(4.0, z + 1.2), v2(5.0, z + 1.4), s));
        let w = spec(&ed, id);
        assert!(near(w.a.0, 5.0) && near(w.b.0, 5.0) && near(w.a.1, 0.0) && near(w.base_offset, 0.0), "{w:?}");
        assert!(drag(&mut ed, &f, v2(5.0, z + 1.2), v2(5.1, z + 1.7), s));
        let w = spec(&ed, id);
        assert!(near(w.a.0, 5.0) && near(w.base_offset, 0.5), "{w:?}");
        ed.undo();
        ed.undo();
        let w = spec(&ed, id);
        assert!(near(w.a.0, 4.0) && near(w.base_offset, 0.0), "{w:?}");
    }

    #[test]
    fn what_is_not_selected_is_not_dragged() {
        let (mut ed, t) = editor();
        let id = wall(&mut ed, t, (4.0, 0.0), (4.0, 4.0));
        ed.selection.clear();
        let (f, z) = (frame(&ed), ed.elevation);
        assert!(!drag(&mut ed, &f, v2(4.0, z + 1.2), v2(5.0, z + 1.2), Some(Sel::Wall(id))));
        assert!(near(spec(&ed, id).a.0, 4.0));
    }

    #[test]
    fn an_end_is_dragged_only_along_the_section() {
        let (mut ed, t) = editor();
        let ends = |ed: &Editor, f: &Frame| {
            let is_end = |g: &Grip3| matches!(&g.role, Role3::Plan(p) if matches!(p.role, Role::End(_)));
            grips_in(ed, f).into_iter().filter(|x| is_end(&x.0)).count()
        };
        wall(&mut ed, t, (2.0, 2.0), (6.0, 2.0));
        let f = frame(&ed);
        assert_eq!(ends(&ed, &f), 2);
        // across the section both ends are one point: no end grip there
        wall(&mut ed, t, (4.0, 0.0), (4.0, 4.0));
        assert_eq!(ends(&ed, &f), 0);
    }

    #[test]
    fn a_refused_height_changes_nothing_and_is_said() {
        let (mut ed, t) = editor();
        let id = wall(&mut ed, t, (4.0, 0.0), (4.0, 4.0));
        let (f, z, n) = (frame(&ed), ed.elevation, ed.undo_depth());
        assert!(drag(&mut ed, &f, v2(4.0, z + 3.0), v2(4.0, z - 1.0), None));
        assert!(near(spec(&ed, id).height, 3.0));
        assert_eq!(ed.undo_depth(), n);
        assert!(ed.status.as_ref().is_some_and(|s| !s.is_empty()));
    }

    #[test]
    fn an_undo_in_the_middle_ends_the_drag() {
        let (mut ed, t) = editor();
        let id = wall(&mut ed, t, (4.0, 0.0), (4.0, 4.0));
        let (f, z) = (frame(&ed), ed.elevation);
        drag(&mut ed, &f, v2(4.0, z + 3.0), v2(4.0, z + 3.5), None);
        let mut s = SectionEdit::default();
        assert!(s.press(&ed, &f, v2(4.0, z + 3.5), 0.1, None));
        ed.undo();
        s.drag_to(&ed, &f, v2(4.0, z + 4.5), false);
        assert!(!s.dragging());
        s.release(&mut ed);
        assert!(near(spec(&ed, id).height, 3.0));
    }

    #[test]
    fn a_column_and_a_beam_have_their_height_grips() {
        let (mut ed, _) = editor();
        let mt = ed.model.add_catalog_member_type("R 400x400").unwrap();
        let c = ed
            .model
            .add_column(&ColumnSpec {
                level: ed.level,
                top_level: None,
                member_type: mt,
                structural: true,
                at: (3.0, 2.0),
                base_offset: 0.0,
                top_offset: 3.0,
                rotation: 0.0,
                top_at: None,
            })
            .unwrap();
        let b = ed
            .model
            .add_beam(&BeamSpec {
                top_level: None,
                level: ed.level,
                member_type: mt,
                a: (3.0, 2.0, 2.8),
                b: (7.0, 2.0, 2.8),
                bulge: 0.0,
                yjust: Just::Center,
                zjust: Just::Center,
                rotation: 0.0,
                start_ext: 0.0,
                end_ext: 0.0,
                join_start: BeamJoin::default(),
                join_end: BeamJoin::default(),
            })
            .unwrap();
        ed.reload().unwrap();
        let (f, z) = (frame(&ed), ed.elevation);
        ed.selection = vec![Sel::Body(crate::editor::bodies::BodyKind::Column, c)];
        let top = grips_in(&ed, &f).into_iter().find(|x| x.0.role == Role3::Top).expect("top").1;
        drag(&mut ed, &f, top, v2(top.x, top.y + 0.5), None);
        assert!(near(ed.model.column(c).unwrap().top_offset, 3.5));
        ed.selection = vec![Sel::Body(crate::editor::bodies::BodyKind::Beam, b)];
        drag(&mut ed, &f, v2(7.0, z + 2.8), v2(7.0, z + 3.2), None);
        let s = ed.model.beam(b).unwrap();
        assert!(near(s.b.2, 3.2) && near(s.b.0, 7.0) && near(s.a.2, 2.8), "{s:?}");
    }
}
