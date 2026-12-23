// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Dimensions: DI, a linear chain (click walls: nearest end, axis
//! or face by the click side; Tab — axis/face; click in empty space — line position, whole
//! chain in one operation), DA — angular (two walls), DR — radial (arc wall).

use crate::editor::{Editor, OpFn};
use crate::ui_kit::Tokens;
use ddc_geom::{v2, V2};
use ddc_model::{DimKind, DimRef, DimSpec};
use egui::{self, Color32, Pos2, Stroke};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DimMode {
    Linear,
    Angular,
    Radial,
}

/// Anchor of a linear dimension reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attach {
    Axis,
    Face,
}

#[derive(Clone, Debug)]
pub struct DimTool {
    pub mode: DimMode,
    pub attach: Attach,
    /// References and their plan points.
    pub refs: Vec<(DimRef, V2)>,
    pub cursor: V2,
    /// Pick radius of the last frame, m: the hover highlight finds what a click there takes.
    pub r: f64,
    /// Face mode takes the face away from the cursor (Tab: near face, axis, far face).
    pub far: bool,
}

pub enum DimOut {
    Nothing,
    Done(usize),
    Exit,
    Error(String),
}

/// The point of a wall's axis nearest to `p`; on an arc wall also its chord counts, so a pick
/// from the arc or from the chord (its centre included) finds the wall.
fn nearest_on_axis(w: &crate::editor::Wall, p: V2) -> V2 {
    let chord = crate::snap::closest_on_segment(p, w.a, w.b).0;
    if w.bulge != 0.0 {
        if let Ok(ax) = ddc_geom::arc::ArcAxis::new(w.a, w.b, w.bulge, ddc_geom::Tol::default()) {
            let on_arc = ax.point_at(ax.param_of(p).clamp(0.0, ax.length()));
            return if (on_arc - p).len() <= (chord - p).len() { on_arc } else { chord };
        }
    }
    chord
}

/// Wall axis, its half-thickness and id under point `p` (pick radius `r`).
fn wall_at(ed: &Editor, p: V2, r: f64) -> Option<(i64, V2, V2, f64)> {
    ed.walls
        .iter()
        .map(|w| {
            let t = ed
                .types
                .iter()
                .find(|t| t.id == w.wall_type)
                .map_or(0.2, |t| t.thickness());
            let d = (nearest_on_axis(w, p) - p).len();
            (d - t / 2.0, w.id, w.a, w.b, t / 2.0)
        })
        .filter(|x| x.0 <= r)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|x| (x.1, x.2, x.3, x.4))
}

/// A dimension tool for tests of other modules (the acceptance test drags a dimension).
#[cfg(test)]
pub(crate) fn tool_for_tests(mode: DimMode) -> DimTool {
    DimTool::new(mode)
}

impl DimTool {
    pub fn new(mode: DimMode) -> Self {
        Self {
            mode,
            attach: Attach::Face,
            refs: vec![],
            cursor: v2(0.0, 0.0),
            r: 0.15,
            far: false,
        }
    }

    pub fn step(&self) -> &'static str {
        match (self.mode, self.refs.len()) {
            (DimMode::Linear, 0) => "first",
            (DimMode::Linear, 1) => "next",
            (DimMode::Linear, _) => "place",
            (DimMode::Angular, 0) => "first",
            (DimMode::Angular, _) => "next",
            (DimMode::Radial, _) => "first",
        }
    }

    pub fn hint_tool(&self) -> &'static str {
        match self.mode {
            DimMode::Linear => "dim",
            DimMode::Angular => "dim_angular",
            DimMode::Radial => "dim_radial",
        }
    }

    /// Reference under the cursor for a linear dimension: nearest wall end, axis/face by side.
    pub fn pick_ref(&self, ed: &Editor, p: V2, r: f64) -> Option<(DimRef, V2)> {
        self.pick(ed, p, r).map(|x| (x.0, x.1))
    }

    /// As `pick_ref`, with the referenced line (face or axis) for the hover highlight.
    pub fn pick(&self, ed: &Editor, p: V2, r: f64) -> Option<(DimRef, V2, (V2, V2))> {
        let (wall, a, b, half) = wall_at(ed, p, r)?;
        let d = b - a;
        let l = d.len().max(1e-12);
        let n = v2(-d.y / l, d.x / l);
        let end = u8::from((p - b).len() < (p - a).len());
        let e = if end == 0 { a } else { b };
        match self.attach {
            Attach::Axis => Some((DimRef::AxisEnd { wall, end }, e, (a, b))),
            Attach::Face => {
                let left = ((p - a).dot(n) > 0.0) != self.far;
                let face = u8::from(left);
                let off = n * if left { half } else { -half };
                Some((DimRef::WallEnd { wall, face, end }, e + off, (a + off, b + off)))
            }
        }
    }

    /// Chain direction: along the larger spread of references.
    pub fn dir(&self) -> V2 {
        let xs = self.refs.iter().map(|r| r.1.x);
        let ys = self.refs.iter().map(|r| r.1.y);
        let span = |it: &mut dyn Iterator<Item = f64>| {
            let v: Vec<f64> = it.collect();
            v.iter().cloned().fold(f64::MIN, f64::max) - v.iter().cloned().fold(f64::MAX, f64::min)
        };
        if span(&mut xs.into_iter()) >= span(&mut ys.into_iter()) {
            v2(1.0, 0.0)
        } else {
            v2(0.0, 1.0)
        }
    }

    /// Chain specs with the line through `at`: adjacent references by projection onto the direction.
    pub fn chain(&self, level: i64, at: V2) -> Vec<DimSpec> {
        let dir = self.dir();
        let pts: Vec<V2> = self.refs.iter().map(|r| r.1).collect();
        ddc_geom::dim::chain(&pts, dir, 1e-6)
            .into_iter()
            .map(|(i, j)| {
                let (a, b) = (pts[i], pts[j]);
                let left = v2(-dir.y, dir.x);
                let side = if (at - a).dot(left) >= 0.0 { 1.0 } else { -1.0 };
                let n = left * side;
                let b0 = if (a - b).dot(n) >= 0.0 { a } else { b };
                DimSpec {
                    level,
                    kind: DimKind::Linear,
                    refs: vec![self.refs[i].0, self.refs[j].0],
                    dir: (dir.x, dir.y),
                    side,
                    offset: (at - b0).dot(n),
                    tier: -1,
                    auto: false,
                }
            })
            .collect()
    }

    pub fn click(&mut self, ed: &mut Editor, p: V2, r: f64) -> DimOut {
        match self.mode {
            DimMode::Linear => {
                if let Some(rf) = self.pick_ref(ed, p, r) {
                    if !self.refs.iter().any(|x| x.0 == rf.0) {
                        self.refs.push(rf);
                    }
                    return DimOut::Nothing;
                }
                if self.refs.len() < 2 {
                    return DimOut::Error(crate::tr("edit_panels.dim.min_refs", &[]));
                }
                let specs = self.chain(ed.level, p);
                self.commit(ed, specs)
            }
            DimMode::Angular => {
                let Some((wall, ..)) = wall_at(ed, p, r) else {
                    return DimOut::Nothing;
                };
                self.refs.push((DimRef::AxisLine { wall }, p));
                if self.refs.len() < 2 {
                    return DimOut::Nothing;
                }
                let s = Self::angular_spec(ed.level, self.refs[0].0, self.refs[1].0);
                self.commit(ed, vec![s])
            }
            DimMode::Radial => {
                let Some((wall, ..)) = wall_at(ed, p, r) else {
                    return DimOut::Nothing;
                };
                if !ed.walls.iter().any(|w| w.id == wall && w.bulge != 0.0) {
                    return DimOut::Error(crate::tr("hint.dim_radial.first", &[]));
                }
                let s = Self::radial_spec(ed.level, wall);
                self.commit(ed, vec![s])
            }
        }
    }

    /// The angle between two wall axes, as the angular tool places it.
    pub fn angular_spec(level: i64, a: DimRef, b: DimRef) -> DimSpec {
        DimSpec {
            level,
            kind: DimKind::Angular,
            refs: vec![a, b],
            dir: (0.0, 0.0),
            side: 1.0,
            offset: 1.0,
            tier: -1,
            auto: false,
        }
    }

    /// The radius of an arc wall's outer face, as the radial tool places it.
    pub fn radial_spec(level: i64, wall: i64) -> DimSpec {
        DimSpec {
            level,
            kind: DimKind::Radial,
            refs: vec![DimRef::ArcFace { wall, face: 1 }],
            dir: (0.0, 0.0),
            side: 1.0,
            offset: 0.0,
            tier: -1,
            auto: false,
        }
    }

    fn commit(&mut self, ed: &mut Editor, specs: Vec<DimSpec>) -> DimOut {
        self.refs.clear();
        let n = specs.len();
        let f = OpFn(Arc::new(move |m| m.add_dims(&specs).map(|_| ())));
        match ed.run_op(f) {
            Ok(()) => DimOut::Done(n),
            Err(e) => DimOut::Error(crate::tr("edit_panels.dim.fail", &[("e", e.to_string().as_str())])),
        }
    }

    /// Esc: first press resets references, second exits.
    pub fn escape(&mut self) -> DimOut {
        if self.refs.is_empty() {
            DimOut::Exit
        } else {
            self.refs.clear();
            DimOut::Nothing
        }
    }

    /// Tab: near face, axis, far face, then the near face again.
    pub fn tab(&mut self) {
        (self.attach, self.far) = match (self.attach, self.far) {
            (Attach::Face, false) => (Attach::Axis, false),
            (Attach::Axis, _) => (Attach::Face, true),
            (Attach::Face, true) => (Attach::Face, false),
        };
    }
}

// ---------------------------------------------------------------------------------------------
// Placed dimensions: drawing of every kind, hit test, selection, delete and drag of the line.

/// Part of a placed dimension under the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Dimension line or arc (drag moves it).
    Line,
    /// Witness line, tick or marker at a measured point.
    Witness,
    /// Value text.
    Label,
}

/// Drawing primitive in model coordinates; a label anchor is its centre.
#[derive(Clone, Debug, PartialEq)]
pub enum Prim {
    Seg(V2, V2, f32, Part),
    Label(V2, String),
}

/// Tick half-size, witness overshoot and label lift in the model, m (as the chain preview).
const TICK: f64 = 0.08;
const OVER: f64 = 0.15;
const LIFT: f64 = 0.12;

fn polar(c: V2, r: f64, deg: f64) -> V2 {
    let a = deg.to_radians();
    c + v2(a.cos(), a.sin()) * r
}

/// Arc from `a0` counter-clockwise to `a1` (degrees) as segments; returns the mid angle.
fn arc_segs(out: &mut Vec<Prim>, c: V2, r: f64, a0: f64, a1: f64) -> f64 {
    let sweep = (a1 - a0).rem_euclid(360.0);
    let sweep = if sweep < 1e-9 { 360.0 } else { sweep };
    let n = ((sweep / 5.0).ceil() as usize).clamp(4, 72);
    let mut prev = polar(c, r, a0);
    for i in 1..=n {
        let q = polar(c, r, a0 + sweep * i as f64 / n as f64);
        out.push(Prim::Seg(prev, q, 1.0, Part::Line));
        prev = q;
    }
    a0 + sweep / 2.0
}

/// Oblique tick across the line at `m` (line direction `d`, normal `n`).
fn tick(out: &mut Vec<Prim>, m: V2, d: V2, n: V2) {
    let k = (d + n) * TICK;
    out.push(Prim::Seg(m - k, m + k, 1.5, Part::Witness));
}

/// Angle text: whole degrees when whole, else one decimal.
fn deg_text(v: f64) -> String {
    if (v - v.round()).abs() < 0.05 {
        format!("{}\u{b0}", v.round() as i64)
    } else {
        format!("{}\u{b0}", crate::units::fmt_num(v, 1))
    }
}

fn unit(a_deg: f64) -> V2 {
    let a = a_deg.to_radians();
    v2(a.cos(), a.sin())
}

/// Primitives of a dimension geometry; `len` formats a length for the label.
pub fn prims(g: &ddc_model::DimGeom, len: &dyn Fn(f64) -> String) -> Vec<Prim> {
    use ddc_model::DimGeom as G;
    let mut out = vec![];
    match g {
        G::Linear(l) => {
            let (a, b) = l.line(0.0);
            out.push(Prim::Seg(a, b, 1.0, Part::Line));
            for (q, m) in [(l.a, a), (l.b, b)] {
                out.push(Prim::Seg(q, m + l.n * OVER, 0.75, Part::Witness));
                tick(&mut out, m, l.dir, l.n);
            }
            let mid = (a + b) * 0.5;
            let at = mid + l.n * LIFT + l.text_shift();
            // the text taken off its line keeps a thin leader to the middle of the line
            if l.text.y.abs() > 1e-9 {
                out.push(Prim::Seg(mid, at, 0.5, Part::Label));
            }
            out.push(Prim::Label(at, len(l.value())));
        }
        G::Angular {
            center,
            radius,
            a0,
            a1,
            value,
        } => {
            let c = v2(center.0, center.1);
            let mid = arc_segs(&mut out, c, *radius, *a0, *a1);
            for a in [*a0, *a1] {
                let rad = unit(a);
                out.push(Prim::Seg(c, polar(c, radius + OVER, a), 0.75, Part::Witness));
                tick(&mut out, polar(c, *radius, a), v2(-rad.y, rad.x), rad);
            }
            let at = polar(c, radius + LIFT * 1.5, mid);
            out.push(Prim::Label(at, deg_text(*value)));
        }
        G::Arc {
            center,
            radius,
            a0,
            a1,
            value,
        } => {
            let c = v2(center.0, center.1);
            let mid = arc_segs(&mut out, c, *radius, *a0, *a1);
            for a in [*a0, *a1] {
                let rad = unit(a);
                let m = polar(c, *radius, a);
                out.push(Prim::Seg(m - rad * OVER, m + rad * OVER, 0.75, Part::Witness));
                tick(&mut out, m, v2(-rad.y, rad.x), rad);
            }
            out.push(Prim::Label(polar(c, radius + LIFT * 1.5, mid), len(*value)));
        }
        G::Radial {
            center,
            radius,
            angle,
        } => {
            let c = v2(center.0, center.1);
            let d = unit(*angle);
            let n = v2(-d.y, d.x);
            let m = polar(c, *radius, *angle);
            out.push(Prim::Seg(c, m, 1.0, Part::Line));
            // arrowhead on the arc, cross at the centre
            out.push(Prim::Seg(m, m - (d * 2.0 + n) * TICK, 1.5, Part::Witness));
            out.push(Prim::Seg(m, m - (d * 2.0 - n) * TICK, 1.5, Part::Witness));
            out.push(Prim::Seg(c - d * TICK, c + d * TICK, 0.75, Part::Witness));
            out.push(Prim::Seg(c - n * TICK, c + n * TICK, 0.75, Part::Witness));
            let at = (c + m) * 0.5 + n * LIFT;
            out.push(Prim::Label(at, format!("R {}", len(*radius))));
        }
        G::Spot { at, value } => {
            let p = v2(at.0, at.1);
            let h = TICK * 1.5;
            let (l, r) = (p + v2(-h, h * 1.4), p + v2(h, h * 1.4));
            out.push(Prim::Seg(p, l, 1.0, Part::Witness));
            out.push(Prim::Seg(p, r, 1.0, Part::Witness));
            out.push(Prim::Seg(l, r, 1.0, Part::Witness));
            let e = r + v2(OVER * 4.0, 0.0);
            out.push(Prim::Seg(l, e, 1.0, Part::Line));
            let sign = if *value > 1e-9 { "+" } else { "" };
            let text = format!("{sign}{}", len(*value));
            out.push(Prim::Label((l + e) * 0.5 + v2(0.0, LIFT), text));
        }
    }
    out
}

fn len_fn(ed: &Editor) -> impl Fn(f64) -> String {
    let u = ed.tool.units;
    move |m| crate::units::display_length(m, u)
}

fn seg_dist(p: V2, a: V2, b: V2) -> f64 {
    (crate::snap::closest_on_segment(p, a, b).0 - p).len()
}

/// Placed dimension of the current level under `p` (capture radius `r`, m) and its part;
/// the nearest wins, a label counts as distance 0.
pub fn hit(ed: &Editor, p: V2, r: f64) -> Option<(i64, Part)> {
    hit_in(ed, ed.level, p, r)
}

/// [`hit`] among the dimensions of `level` (a viewport of a sheet shows another level).
pub fn hit_in(ed: &Editor, level: i64, p: V2, r: f64) -> Option<(i64, Part)> {
    let ds = ed.dims_on(level).ok()?;
    let len = len_fn(ed);
    // r is 8 px in the model: label box from an approximate caption glyph size
    let px = r / 8.0;
    let mut best: Option<(f64, i64, Part)> = None;
    for d in ds.iter() {
        for pr in prims(&d.geom, &len) {
            let (dist, part) = match pr {
                Prim::Seg(a, b, _, part) => (seg_dist(p, a, b), part),
                Prim::Label(c, s) => {
                    let (hw, hh) = (s.chars().count() as f64 * 3.5 * px, 7.0 * px);
                    let q = p - c;
                    if q.x.abs() > hw || q.y.abs() > hh {
                        continue;
                    }
                    (0.0, Part::Label)
                }
            };
            if dist <= r && best.is_none_or(|b| dist < b.0) {
                best = Some((dist, d.id, part));
            }
        }
    }
    best.map(|b| (b.1, b.2))
}

/// An element the plan click would pick lies under `p`. Rooms and floors cover whole
/// interiors, so they do not hide a dimension drawn over them.
pub fn element_at(
    ed: &Editor,
    p: V2,
    r: f64,
    visible: impl Fn(crate::editor::Sel) -> bool,
) -> bool {
    use crate::editor::Sel;
    crate::selection::candidates(ed, p, r, visible)
        .iter()
        .flatten()
        .any(|s| !matches!(s, Sel::Room(_) | Sel::Slab(_)))
}

/// Geometry and spec offset after dragging the dimension line from `from` to `to`;
/// None: this kind has no movable line (its place follows the referenced elements).
pub fn dragged(a: &ddc_model::Annot, from: V2, to: V2) -> Option<(ddc_model::DimGeom, f64)> {
    use ddc_model::DimGeom as G;
    match &a.geom {
        G::Linear(l) => {
            let d = (to - from).dot(l.n);
            let mut m = *l;
            m.base = l.base + l.n * d;
            Some((G::Linear(m), a.spec.offset + d))
        }
        G::Angular {
            center,
            a0,
            a1,
            value,
            ..
        } => {
            let r = (to - v2(center.0, center.1)).len().max(0.05);
            let g = G::Angular {
                center: *center,
                radius: r,
                a0: *a0,
                a1: *a1,
                value: *value,
            };
            Some((g, r))
        }
        _ => None,
    }
}

/// Selected placed dimension of the plan and the drag of its line.
#[derive(Clone, Debug, Default)]
pub struct DimSel {
    pub id: Option<i64>,
    /// (dimension, press point, current point), model coordinates.
    pub drag: Option<(i64, V2, V2)>,
    /// The drag moves this measured point (0 or 1) of a linear dimension, not its line.
    pub end: Option<usize>,
    /// The drag moves the value text of a linear dimension along and off its line.
    pub text: bool,
    /// The level whose dimensions these are; None: the level of the editor (a sheet viewport
    /// sets the level of its plan).
    pub level: Option<i64>,
}

/// Measured point of the selected linear dimension under `p`.
fn end_at(ed: &Editor, level: i64, id: i64, p: V2, r: f64) -> Option<usize> {
    let ddc_model::DimGeom::Linear(l) = find_in(ed, level, id)?.geom else {
        return None;
    };
    [l.a, l.b].iter().position(|q| (*q - p).len() <= r)
}

/// The reference a measured point dropped at `p` takes: a wall end of the same kind
/// (axis or face) as before, otherwise a free point.
fn end_ref(ed: &Editor, old: &DimRef, p: V2, r: f64) -> DimRef {
    let mut t = DimTool::new(DimMode::Linear);
    t.attach = match old {
        DimRef::AxisEnd { .. } => Attach::Axis,
        _ => Attach::Face,
    };
    match old {
        DimRef::Point(_) => DimRef::Point((p.x, p.y)),
        _ => t.pick_ref(ed, p, r).map_or(DimRef::Point((p.x, p.y)), |x| x.0),
    }
}

fn find(ed: &Editor, id: i64) -> Option<ddc_model::Annot> {
    find_in(ed, ed.level, id)
}

fn find_in(ed: &Editor, level: i64, id: i64) -> Option<ddc_model::Annot> {
    ed.dims_on(level).ok()?.iter().find(|a| a.id == id).cloned()
}

/// Where the value of a dimension is written.
pub fn label_of(g: &ddc_model::DimGeom) -> Option<V2> {
    prims(g, &|_| String::new()).into_iter().find_map(|x| match x {
        Prim::Label(c, _) => Some(c),
        _ => None,
    })
}

/// The shift of the value text after a drag from `from` to `to`: (along the line, off it).
fn text_to(l: &ddc_geom::dim::Linear, from: V2, to: V2) -> V2 {
    let d = to - from;
    v2(l.text.x + d.dot(l.dir), l.text.y + d.dot(l.n))
}

/// The geometry of `a` as the drag of `s` shows it: the line follows only a drag of the line,
/// the value text only a drag of the text.
pub fn shown(a: &ddc_model::Annot, s: &DimSel) -> ddc_model::DimGeom {
    let Some((_, from, to)) = s.drag.filter(|d| d.0 == a.id && s.end.is_none()) else {
        return a.geom.clone();
    };
    match &a.geom {
        ddc_model::DimGeom::Linear(l) if s.text => {
            let mut m = *l;
            m.text = text_to(l, from, to);
            ddc_model::DimGeom::Linear(m)
        }
        g => dragged(a, from, to).map_or_else(|| g.clone(), |x| x.0),
    }
}

fn op_err(e: ddc_model::Error) -> String {
    crate::tr("dims.err", &[("e", &e.to_string())])
}

impl DimSel {
    fn lv(&self, ed: &Editor) -> i64 {
        self.level.unwrap_or(ed.level)
    }

    /// An element selection made elsewhere replaces the dimension selection; a dimension that
    /// is no longer there leaves it.
    pub fn sync(&mut self, ed: &Editor) {
        let Some(id) = self.id.filter(|_| self.drag.is_none()) else {
            return;
        };
        if !ed.selection.is_empty() || find_in(ed, self.lv(ed), id).is_none() {
            self.id = None;
        }
    }

    /// Plan click; `elem`: an element is under the cursor and wins. True: the click was taken.
    pub fn click(&mut self, ed: &mut Editor, p: V2, r: f64, elem: bool) -> bool {
        self.drag = None;
        if elem {
            self.id = None;
            return false;
        }
        match hit_in(ed, self.lv(ed), p, r) {
            Some((id, _)) => {
                self.id = Some(id);
                ed.selection.clear();
                true
            }
            None => {
                self.id = None;
                false
            }
        }
    }

    /// Press on a dimension line or label selects it and starts the drag. True: taken.
    pub fn press(&mut self, ed: &mut Editor, p: V2, r: f64, elem: bool) -> bool {
        self.end = None;
        self.text = false;
        if let Some(id) = self.id.filter(|_| self.lv(ed) == ed.level) {
            // a measured point sits on a wall end, so its grip wins over the element there
            if let Some(i) = end_at(ed, ed.level, id, p, r) {
                self.end = Some(i);
                self.drag = Some((id, p, p));
                return true;
            }
        }
        if elem {
            return false;
        }
        match hit_in(ed, self.lv(ed), p, r) {
            Some((id, part @ (Part::Line | Part::Label))) => {
                self.id = Some(id);
                self.text = part == Part::Label
                    && find_in(ed, self.lv(ed), id).is_some_and(|a| matches!(a.geom, ddc_model::DimGeom::Linear(_)));
                self.drag = Some((id, p, p));
                ed.selection.clear();
                true
            }
            _ => false,
        }
    }

    pub fn moved(&mut self, p: V2) {
        if let Some(d) = &mut self.drag {
            d.2 = p;
        }
    }

    /// Release: the new offset as one undo step. Ok(false): nothing changed.
    pub fn release(&mut self, ed: &mut Editor) -> Result<bool, String> {
        let Some((id, from, to)) = self.drag.take() else {
            return Ok(false);
        };
        let Some(a) = find_in(ed, self.lv(ed), id) else {
            self.id = None;
            return Ok(false);
        };
        if let Some(i) = self.end.take() {
            return Self::move_end(ed, &a, i, to);
        }
        if std::mem::take(&mut self.text) {
            let ddc_model::DimGeom::Linear(l) = &a.geom else {
                return Ok(false);
            };
            let d = to - from;
            if d.len() < 1e-9 {
                return Ok(false);
            }
            let shift = text_to(l, from, to);
            let f = OpFn(Arc::new(move |m| m.set_dim_text(id, Some((shift.x, shift.y)))));
            return ed.run_op(f).map(|_| true).map_err(op_err);
        }
        let Some((_, offset)) = dragged(&a, from, to) else {
            return Ok(false);
        };
        if (offset - a.spec.offset).abs() < 1e-9 {
            return Ok(false);
        }
        let mut spec = a.spec.clone();
        spec.offset = offset;
        let f = OpFn(Arc::new(move |m| m.update_dim(id, &spec)));
        ed.run_op(f).map(|_| true).map_err(op_err)
    }

    /// Re-anchors measured point `i` where it was dropped, as one undo step.
    fn move_end(ed: &mut Editor, a: &ddc_model::Annot, i: usize, to: V2) -> Result<bool, String> {
        let ddc_model::DimGeom::Linear(l) = &a.geom else {
            return Ok(false);
        };
        let Some(old) = a.spec.refs.get(i) else {
            return Ok(false);
        };
        let other = if i == 0 { l.b } else { l.a };
        let mut spec = a.spec.clone();
        spec.refs[i] = end_ref(ed, old, to, 0.15);
        if spec.refs == a.spec.refs || (to - other).len() < 1e-6 {
            return Ok(false);
        }
        let id = a.id;
        let f = OpFn(Arc::new(move |m| m.update_dim(id, &spec)));
        ed.run_op(f).map(|_| true).map_err(op_err)
    }

    /// The selected dimension with its geometry.
    pub fn current(&self, ed: &Editor) -> Option<ddc_model::Annot> {
        find_in(ed, self.lv(ed), self.id?)
    }

    fn edit(&mut self, ed: &mut Editor, f: impl Fn(&mut ddc_model::Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static) -> Result<bool, String> {
        ed.run_op(OpFn(Arc::new(f))).map(|_| true).map_err(op_err)
    }

    /// The dimension line goes to the other side of the measured points.
    pub fn flip(&mut self, ed: &mut Editor) -> Result<bool, String> {
        let Some(id) = self.id else { return Ok(false) };
        self.edit(ed, move |m| m.flip_dim(id))
    }

    /// The value text goes back to its place on the line.
    pub fn reset_text(&mut self, ed: &mut Editor) -> Result<bool, String> {
        let Some(id) = self.id else { return Ok(false) };
        if self.current(ed).is_none_or(|a| !matches!(a.geom, ddc_model::DimGeom::Linear(l) if l.text.len() > 1e-9)) {
            return Ok(false);
        }
        self.edit(ed, move |m| m.set_dim_text(id, None))
    }

    /// A witness point at `p`: a wall end or opening edge there, else a free point on the
    /// measured axis. The dimension is cut in two that keep its line; the second becomes selected.
    pub fn add_point(&mut self, ed: &mut Editor, p: V2, r: f64) -> Result<bool, String> {
        let Some(a) = self.current(ed) else { return Ok(false) };
        let (ddc_model::DimGeom::Linear(l), Some(old)) = (&a.geom, a.spec.refs.first()) else {
            return Ok(false);
        };
        // walls of another level than the editor's are not on its plan: only a free point there
        let hit = if self.lv(ed) == ed.level { end_ref(ed, old, p, r) } else { DimRef::Point((p.x, p.y)) };
        let at = match hit {
            DimRef::Point(_) => {
                let q = l.a + l.dir * (p - l.a).dot(l.dir);
                DimRef::Point((q.x, q.y))
            }
            x => x,
        };
        let id = a.id;
        let made = Arc::new(std::sync::atomic::AtomicI64::new(0));
        let out = made.clone();
        let f = OpFn(Arc::new(move |m| {
            out.store(m.split_dim(id, at)?, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }));
        ed.run_op(f).map_err(op_err)?;
        self.id = Some(made.load(std::sync::atomic::Ordering::Relaxed)).filter(|i| *i != 0).or(self.id);
        Ok(true)
    }

    /// Removes the witness point of the selected dimension nearest to `p`: it joins the
    /// dimension of the same line that shares the point.
    pub fn remove_point(&mut self, ed: &mut Editor, p: V2) -> Result<bool, String> {
        let Some(a) = self.current(ed) else { return Ok(false) };
        let ddc_model::DimGeom::Linear(l) = &a.geom else {
            return Ok(false);
        };
        let i = usize::from((l.b - p).len() < (l.a - p).len());
        let Some(shared) = a.spec.refs.get(i).copied() else {
            return Ok(false);
        };
        // other chains may share the point: the neighbour is the one on the same line
        let all = ed.dims_on(self.lv(ed)).map_err(op_err)?;
        let other = all.iter().find(|d| {
            d.id != a.id && d.spec.on_line_of(&a.spec) && d.spec.refs.iter().take(2).any(|r| *r == shared)
        });
        let Some(o) = other else {
            return Err(crate::tr("annot.menu.no_neighbour", &[]));
        };
        let (keep, gone) = (a.id, o.id);
        self.edit(ed, move |m| m.merge_dims(keep, gone))
    }

    /// Del: removes the selected dimension as one undo step. Ok(false): nothing selected.
    pub fn delete(&mut self, ed: &mut Editor) -> Result<bool, String> {
        self.drag = None;
        let Some(id) = self.id.take() else {
            return Ok(false);
        };
        if find_in(ed, self.lv(ed), id).is_none() {
            return Ok(false);
        }
        let f = OpFn(Arc::new(move |m| m.delete_dim(id)));
        ed.run_op(f).map(|_| true).map_err(op_err)
    }

    /// Esc: cancels the drag first, then clears the selection. True: something was cleared.
    pub fn escape(&mut self) -> bool {
        self.end = None;
        self.text = false;
        if self.drag.take().is_some() {
            return true;
        }
        self.id.take().is_some()
    }
}

fn paint(
    p: &egui::Painter,
    pr: &[Prim],
    to_s: &dyn Fn(V2) -> Pos2,
    col: Color32,
    extra: f32,
    t: &Tokens,
) {
    for x in pr {
        if let Prim::Seg(a, b, w, _) = x {
            p.line_segment([to_s(*a), to_s(*b)], Stroke::new(w + extra, col));
        }
    }
    for x in pr {
        if let Prim::Label(c, s) = x {
            let g = p.layout_no_wrap(
                s.clone(),
                egui::FontId::proportional(ddc_ui::theme::type_size::CAPTION),
                col,
            );
            let r = egui::Rect::from_center_size(to_s(*c), g.size());
            p.rect_filled(r.expand(1.0), ddc_ui::theme::radius::SM, t.paper);
            p.galley(r.min, g, col);
        }
    }
}

/// Every placed dimension of the level, each kind; a lost reference shows in the warning
/// colour. Returns how many were drawn.
pub fn draw(p: &egui::Painter, ed: &Editor, to_s: &dyn Fn(V2) -> Pos2, t: &Tokens) -> usize {
    draw_level(p, ed, ed.level, to_s, t)
}

/// The placed dimensions of `level`, drawn as on the live plan of that level.
pub fn draw_level(p: &egui::Painter, ed: &Editor, level: i64, to_s: &dyn Fn(V2) -> Pos2, t: &Tokens) -> usize {
    let Ok(ds) = ed.dims_on(level) else {
        return 0;
    };
    let len = len_fn(ed);
    for d in ds.iter() {
        let col = if d.orphan { t.ov().warning } else { t.text };
        paint(p, &prims(&d.geom, &len), to_s, col, 0.0, t);
    }
    ds.len()
}

/// The selected dimension over the plan: selection colour, live drag preview, grips at the
/// measured points and a move grip on the line.
pub fn draw_selected(
    p: &egui::Painter,
    ed: &Editor,
    sel: &DimSel,
    to_s: &dyn Fn(V2) -> Pos2,
    t: &Tokens,
) {
    use crate::overlay::{grip, Grip};
    use ddc_model::DimGeom as G;
    let Some(id) = sel.id else {
        return;
    };
    let Some(a) = find(ed, id) else {
        return;
    };
    let ov = t.ov();
    let geom = shown(&a, sel);
    paint(p, &prims(&geom, &len_fn(ed)), to_s, ov.selection, 0.75, t);
    let hot = sel.drag.is_some() && sel.end.is_none() && !sel.text;
    let arrows = |n: V2| Grip::Arrows(egui::vec2(n.x as f32, -n.y as f32).normalized());
    match &geom {
        G::Linear(l) => {
            for (i, q) in [l.a, l.b].into_iter().enumerate() {
                match (sel.end, sel.drag) {
                    (Some(e), Some((_, _, to))) if e == i => grip(p, to_s(to), Grip::Square, true, ov),
                    _ => grip(p, to_s(q), Grip::Square, false, ov),
                }
            }
            let (s, e) = l.line(0.0);
            grip(p, to_s((s + e) * 0.5), arrows(l.n), hot, ov);
        }
        G::Angular {
            center, radius, a0, a1, ..
        } => {
            let mid = a0 + (a1 - a0).rem_euclid(360.0) / 2.0;
            let c = v2(center.0, center.1);
            grip(p, to_s(polar(c, *radius, mid)), arrows(unit(mid)), hot, ov);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modify_tools::tests::walls;

    #[test]
    fn chain_of_three_walls_is_one_undo_step() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(
            &mut ed,
            &[
                ((0.0, 0.0), (0.0, 4.0)),
                ((3.0, 0.0), (3.0, 4.0)),
                ((7.0, 0.0), (7.0, 4.0)),
            ],
        );
        let mut t = DimTool::new(DimMode::Linear);
        t.attach = Attach::Axis;
        for x in [0.0, 3.0, 7.0] {
            assert!(matches!(t.click(&mut ed, v2(x, 0.3), 0.1), DimOut::Nothing));
        }
        assert_eq!(t.refs.len(), 3);
        assert!(matches!(
            t.click(&mut ed, v2(3.5, -1.0), 0.1),
            DimOut::Done(2)
        ));
        let ds = ed.model.dims(ed.level).unwrap();
        let mut v: Vec<f64> = ds
            .iter()
            .map(|d| (d.geom.value() * 1e6).round() / 1e6)
            .collect();
        v.sort_by(f64::total_cmp);
        assert_eq!(v, vec![3.0, 4.0]);
        ed.undo();
        assert!(ed.model.dims(ed.level).unwrap().is_empty());
        ed.redo();
        assert_eq!(ed.model.dims(ed.level).unwrap().len(), 2);
    }

    fn spec(level: i64, kind: DimKind, refs: Vec<DimRef>, offset: f64) -> DimSpec {
        DimSpec {
            level,
            kind,
            refs,
            dir: (0.0, 0.0),
            side: 1.0,
            offset,
            tier: -1,
            auto: false,
        }
    }

    fn add(ed: &mut Editor, s: DimSpec) {
        let f = OpFn(Arc::new(move |m| m.add_dim(&s).map(|_| ())));
        ed.run_op(f).unwrap();
    }

    /// Two walls x = 0 and x = 4 (y 0..4); one linear dimension between their start ends whose
    /// line runs at y = `line_y`. Returns the dimension id.
    fn linear_fixture(ed: &mut Editor, line_y: f64) -> i64 {
        walls(ed, &[((0.0, 0.0), (0.0, 4.0)), ((4.0, 0.0), (4.0, 4.0))]);
        let (w1, w2) = (ed.walls[0].id, ed.walls[1].id);
        let mut s = spec(
            ed.level,
            DimKind::Linear,
            vec![
                DimRef::AxisEnd { wall: w1, end: 0 },
                DimRef::AxisEnd { wall: w2, end: 0 },
            ],
            -line_y,
        );
        // side -1: normal (0, -1), so the line sits at y = -offset
        s.dir = (1.0, 0.0);
        s.side = -1.0;
        add(ed, s);
        let ds = ed.model.dims(ed.level).unwrap();
        assert_eq!(ds.len(), 1);
        let ddc_model::DimGeom::Linear(l) = &ds[0].geom else {
            panic!("linear expected")
        };
        assert!((l.line(0.0).0.y - line_y).abs() < 1e-9);
        ds[0].id
    }

    /// A radius is taken on the arc itself; on a straight wall the tool asks for an arc wall.
    #[test]
    fn a_radial_dimension_takes_an_arc_wall_where_it_is_drawn() {
        use ddc_model::WallSpec;
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let wall_type = ed.current_type().expect("type").id;
        let s = WallSpec { a: (15.0, 0.0), b: (5.0, 0.0), level: ed.level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        ed.model.add_arc_wall(&s, 1.0).unwrap();
        ed.reload().unwrap();
        let mut t = DimTool::new(DimMode::Radial);
        match t.click(&mut ed, v2(2.0, 0.0), 0.15) {
            DimOut::Error(e) => assert_eq!(e, crate::tr("hint.dim_radial.first", &[])),
            _ => panic!("a straight wall has no radius"),
        }
        let w = ed.walls.iter().find(|w| w.bulge != 0.0).unwrap();
        let ax = ddc_geom::arc::ArcAxis::new(w.a, w.b, w.bulge, ddc_geom::Tol::default()).unwrap();
        let top = ax.point_at(ax.length() / 2.0);
        let mid = (w.a + w.b) * 0.5;
        assert!(matches!(t.click(&mut ed, top, 0.15), DimOut::Done(1)), "the arc is picked at its middle");
        let mut t = DimTool::new(DimMode::Radial);
        assert!(matches!(t.click(&mut ed, mid, 0.15), DimOut::Done(1)), "the chord centre picks the arc wall too");
    }

    #[test]
    fn angular_and_radial_dims_drawn() {
        use ddc_model::WallSpec;
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 0.0), (0.0, 4.0))]);
        let (w1, w2) = (ed.walls[0].id, ed.walls[1].id);
        let lv = ed.level;
        let ty = ed.current_type().expect("type").id;
        let arc = ed
            .model
            .add_arc_wall(
                &WallSpec {
                    a: (15.0, 0.0),
                    b: (5.0, 0.0),
                    level: lv,
                    base_offset: 0.0,
                    height: 3.0,
                    wall_type: ty,
                    offset0: None,
                },
                1.0,
            )
            .unwrap();
        ed.reload().unwrap();
        let lines = vec![DimRef::AxisLine { wall: w1 }, DimRef::AxisLine { wall: w2 }];
        add(&mut ed, spec(lv, DimKind::Angular, lines, 1.0));
        let face = vec![DimRef::ArcFace { wall: arc, face: 1 }];
        add(&mut ed, spec(lv, DimKind::Radial, face, 0.0));
        let ds = ed.model.dims(lv).unwrap();
        assert_eq!(ds.len(), 2);
        let len = len_fn(&ed);
        for d in &ds {
            let pr = prims(&d.geom, &len);
            let segs = pr
                .iter()
                .filter(|x| matches!(x, Prim::Seg(_, _, _, Part::Line)))
                .count();
            let label: Vec<&String> = pr
                .iter()
                .filter_map(|x| match x {
                    Prim::Label(_, s) => Some(s),
                    _ => None,
                })
                .collect();
            assert!(segs >= 1, "{:?} has a dimension line", d.spec.kind);
            assert_eq!(label.len(), 1);
            match d.spec.kind {
                DimKind::Angular => {
                    assert!(segs >= 4, "arc drawn as segments");
                    assert_eq!(label[0], "90\u{b0}");
                }
                DimKind::Radial => assert!(label[0].starts_with("R ")),
                k => panic!("unexpected {k:?}"),
            }
        }
        // the arc of the angular dimension and the radius line are hit like a linear line
        let ang = ds.iter().find(|d| d.spec.kind == DimKind::Angular).unwrap().id;
        let rad = ds.iter().find(|d| d.spec.kind == DimKind::Radial).unwrap().id;
        assert_eq!(hit(&ed, polar(v2(0.0, 0.0), 1.0, 45.0), 0.05), Some((ang, Part::Line)));
        assert_eq!(hit(&ed, v2(10.0, 2.0), 0.05), Some((rad, Part::Line)));
        // painted through the plan painter: both drawn, with real shapes
        let ctx = egui::Context::default();
        let t = crate::ui_kit::light();
        let mut drawn = 0;
        let out = ctx.run(Default::default(), |ctx| {
            let p = ctx.layer_painter(egui::LayerId::background());
            let to_s = |q: V2| egui::pos2(400.0 + q.x as f32 * 40.0, 400.0 - q.y as f32 * 40.0);
            drawn = draw(&p, &ed, &to_s, &t);
        });
        assert_eq!(drawn, 2);
        assert!(out.shapes.len() > 20, "shapes: {}", out.shapes.len());
    }

    #[test]
    fn click_selects_dim_del_deletes_one_undo() {
        let mut ed = Editor::new_in_memory().unwrap();
        let id = linear_fixture(&mut ed, -1.0);
        let lv = ed.level;
        let (p, r) = (v2(2.0, -1.0), 0.1);
        let elem = element_at(&ed, p, r, |_| true);
        assert!(!elem, "nothing but the dimension under the line");
        let steps = ed.undo_len();
        let mut s = DimSel::default();
        assert!(s.click(&mut ed, p, r, elem));
        assert_eq!(s.id, Some(id));
        assert!(ed.selection.is_empty());
        assert_eq!(ed.undo_len(), steps, "selecting is not an edit");
        assert_eq!(s.delete(&mut ed), Ok(true));
        assert_eq!(s.id, None);
        assert!(ed.model.dims(lv).unwrap().is_empty());
        assert_eq!(ed.undo_len(), steps + 1, "one undo step");
        assert_eq!(s.delete(&mut ed), Ok(false), "nothing selected");
        assert_eq!(ed.undo_len(), steps + 1);
        ed.undo();
        let ds = ed.model.dims(lv).unwrap();
        assert_eq!(ds.len(), 1);
        ed.redo();
        assert!(ed.model.dims(lv).unwrap().is_empty());
        ed.undo();
        // Esc clears; a click on empty space clears
        let id = ed.model.dims(lv).unwrap()[0].id;
        assert!(s.click(&mut ed, p, r, false));
        assert_eq!(s.id, Some(id));
        assert!(s.escape());
        assert_eq!(s.id, None);
        assert!(!s.escape());
        assert!(s.click(&mut ed, p, r, false));
        assert!(!s.click(&mut ed, v2(2.0, -3.0), r, false));
        assert_eq!(s.id, None);
        assert_eq!(ed.model.dims(lv).unwrap().len(), 1);
    }

    #[test]
    fn drag_dim_line_changes_offset() {
        let mut ed = Editor::new_in_memory().unwrap();
        let id = linear_fixture(&mut ed, -1.0);
        let lv = ed.level;
        let r = 0.1;
        let steps = ed.undo_len();
        let mut s = DimSel::default();
        // a witness line is not a drag handle
        assert!(!s.press(&mut ed, v2(0.0, -0.5), r, false));
        assert!(s.drag.is_none());
        // press and release on the spot: no edit
        assert!(s.press(&mut ed, v2(1.0, -1.0), r, false));
        assert_eq!(s.release(&mut ed), Ok(false));
        assert_eq!(ed.undo_len(), steps);
        // Esc during the drag cancels it
        assert!(s.press(&mut ed, v2(1.0, -1.0), r, false));
        s.moved(v2(1.0, -4.0));
        assert!(s.escape());
        assert_eq!(s.release(&mut ed), Ok(false));
        assert_eq!(ed.undo_len(), steps);
        // drag 1.5 m away from the walls
        assert!(s.press(&mut ed, v2(1.0, -1.0), r, false));
        assert_eq!(s.id, Some(id));
        s.moved(v2(1.3, -2.0));
        s.moved(v2(1.6, -2.5));
        assert_eq!(s.release(&mut ed), Ok(true));
        assert_eq!(ed.undo_len(), steps + 1, "one undo step");
        let d = &ed.model.dims(lv).unwrap()[0];
        assert_eq!(d.id, id);
        assert!((d.spec.offset - 2.5).abs() < 1e-9, "offset {}", d.spec.offset);
        let ddc_model::DimGeom::Linear(l) = &d.geom else {
            panic!("linear expected")
        };
        assert!((l.line(0.0).0.y + 2.5).abs() < 1e-9);
        assert!((d.geom.value() - 4.0).abs() < 1e-9, "the measured value stays");
        ed.undo();
        let d = &ed.model.dims(lv).unwrap()[0];
        assert!((d.spec.offset - 1.0).abs() < 1e-9);
    }

    #[test]
    fn click_on_wall_still_selects_wall() {
        use crate::editor::Sel;
        use crate::wall_tool::{Event, Mode};
        let mut ed = Editor::new_in_memory().unwrap();
        // the dimension line crosses both walls at y = 2
        let id = linear_fixture(&mut ed, 2.0);
        ed.set_mode(Mode::Select);
        let w1 = ed.walls[0].id;
        let (p, r) = (v2(0.0, 2.0), 0.1);
        assert_eq!(hit(&ed, p, r).map(|h| h.0), Some(id), "the line passes here");
        let elem = element_at(&ed, p, r, |_| true);
        assert!(elem);
        let mut s = DimSel {
            id: Some(id),
            drag: None,
            end: None,
            text: false,
            level: None,
        };
        assert!(!s.press(&mut ed, p, r, elem), "the wall drag wins");
        assert!(!s.click(&mut ed, p, r, elem));
        assert_eq!(s.id, None, "a wall click drops the dimension selection");
        ed.handle(Event::Click(p));
        assert_eq!(ed.selection, vec![Sel::Wall(w1)]);
        // and the dimension line away from the walls still selects the dimension
        let away = element_at(&ed, v2(2.0, 2.0), r, |_| true);
        assert!(s.click(&mut ed, v2(2.0, 2.0), r, away));
        assert_eq!(s.id, Some(id));
        assert!(ed.selection.is_empty());
    }

    #[test]
    fn a_measured_point_grip_moves_to_another_wall_or_a_free_point() {
        let mut ed = Editor::new_in_memory().unwrap();
        let id = linear_fixture(&mut ed, -1.0);
        walls(&mut ed, &[((7.0, 0.0), (7.0, 4.0))]);
        let w3 = ed.walls[2].id;
        let lv = ed.level;
        let r = 0.1;
        let value = |ed: &Editor| ed.model.dims(lv).unwrap()[0].geom.value();
        let mut s = DimSel {
            id: Some(id),
            ..DimSel::default()
        };
        // the grip sits on the wall end, so it wins over the wall there
        assert!(s.press(&mut ed, v2(4.0, 0.0), r, true));
        assert_eq!(s.end, Some(1));
        s.moved(v2(7.0, 0.1));
        let steps = ed.undo_len();
        assert_eq!(s.release(&mut ed), Ok(true));
        assert_eq!(ed.undo_len(), steps + 1, "one undo step");
        let d = &ed.model.dims(lv).unwrap()[0];
        assert_eq!(d.spec.refs[1], DimRef::AxisEnd { wall: w3, end: 0 });
        assert!((value(&ed) - 7.0).abs() < 1e-9, "value {}", value(&ed));
        // dropped on empty space: a free point
        assert!(s.press(&mut ed, v2(0.0, 0.0), r, true));
        assert_eq!(s.end, Some(0));
        s.moved(v2(2.0, -3.0));
        assert_eq!(s.release(&mut ed), Ok(true));
        let d = &ed.model.dims(lv).unwrap()[0];
        assert_eq!(d.spec.refs[0], DimRef::Point((2.0, -3.0)));
        assert!((value(&ed) - 5.0).abs() < 1e-9, "value {}", value(&ed));
        // onto the other measured point: nothing changes
        let steps = ed.undo_len();
        assert!(s.press(&mut ed, v2(2.0, -3.0), r, false));
        s.moved(v2(7.0, 0.0));
        assert_eq!(s.release(&mut ed), Ok(false));
        assert_eq!(ed.undo_len(), steps);
        ed.undo();
        ed.undo();
        assert!((value(&ed) - 4.0).abs() < 1e-9, "undo brings back the walls");
    }
}
