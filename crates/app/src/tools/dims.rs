// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Dimensions: DI, a linear chain (click walls: nearest end, axis
//! or face by the click side; or grid lines; Tab: axis/face; click in empty space: line position, whole
//! chain in one operation), DA — angular (two walls), DR — radial (arc wall).

use crate::fault::Said as _;
use crate::editor::{Editor, OpFn};
use crate::ui_kit::Tokens;
use ddc_geom::datum::{intersections, Curve};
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
    /// The radius tool measures the length of the arc instead (Tab).
    pub arc: bool,
    /// Direction of the wall each picked reference lies on.
    slants: Vec<(DimRef, V2)>,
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

fn straight(ed: &Editor, wall: i64) -> bool {
    ed.walls.iter().any(|w| w.id == wall && w.bulge == 0.0)
}

/// The edge of a door or window of straight wall `wall` a click at `p` means: the nearer edge of
/// the opening under it, else an edge within `r` that is nearer than the wall's end.
/// (opening, edge, distance along the wall)
fn opening_edge(ed: &Editor, wall: i64, p: V2, r: f64) -> Option<(i64, u8, f64)> {
    let w = ed.walls.iter().find(|w| w.id == wall && w.bulge == 0.0)?;
    let l = (w.b - w.a).len();
    let u = (p - w.a).dot(w.b - w.a) / l.max(1e-12);
    let end = u.abs().min((l - u).abs());
    ed.openings
        .iter()
        .filter(|o| o.wall == wall)
        .flat_map(|o| {
            let inside = (o.along..=o.along + o.width).contains(&u);
            [(0, o.along), (1, o.along + o.width)].map(|(edge, at)| (inside, o.id, edge, at))
        })
        .filter(|e| e.0 || ((e.3 - u).abs() <= r && (e.3 - u).abs() < end))
        .min_by(|x, y| (x.3 - u).abs().total_cmp(&(y.3 - u).abs()))
        .map(|e| (e.1, e.2, e.3))
}

/// The face of arc wall `wall` on the side of `p`; on the axis itself the one the assistant takes.
fn arc_face(ed: &Editor, wall: i64, p: V2) -> u8 {
    let Some(w) = ed.walls.iter().find(|w| w.id == wall) else { return 1 };
    let Ok(ax) = ddc_geom::arc::ArcAxis::new(w.a, w.b, w.bulge, ddc_geom::Tol::default()) else { return 1 };
    let miss = |face: u8| {
        let q = ed.model.dim_ref_point(&DimRef::WallEnd { wall, face, end: 0 }).ok().flatten();
        q.map_or(f64::MAX, |q| ((v2(q.0, q.1) - ax.center).len() - (p - ax.center).len()).abs())
    };
    u8::from(miss(0) + 1e-6 >= miss(1))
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
            slants: vec![],
            cursor: v2(0.0, 0.0),
            r: 0.15,
            far: false,
            arc: false,
        }
    }

    pub fn step(&self) -> &'static str {
        match (self.mode, self.refs.len()) {
            (DimMode::Linear, 0) => "first",
            (DimMode::Linear, 1) => "next",
            (DimMode::Linear, _) => "place",
            (DimMode::Angular, 0) => "first",
            (DimMode::Angular, _) => "next",
            (DimMode::Radial, _) if self.arc => "arc",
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
        let Some((wall, a, b, half)) = wall_at(ed, p, r) else {
            return self.pick_grid(ed, p, r);
        };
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
                if let Some((opening, edge, u)) = opening_edge(ed, wall, p, r) {
                    let at = a + d * (u / l) + off;
                    return Some((DimRef::OpeningEdge { opening, edge, face }, at, (a + off, b + off)));
                }
                Some((DimRef::WallEnd { wall, face, end }, e + off, (a + off, b + off)))
            }
        }
    }

    /// The grid line under the cursor and the line it runs along there (a curved one: its
    /// tangent). A chain that can already be placed takes only a line across it at a new offset;
    /// beside any other grid line the click places the chain.
    fn grid_at(&self, ed: &Editor, p: V2, r: f64) -> Option<(i64, V2, V2)> {
        if self.mode != DimMode::Linear {
            return None;
        }
        let m = &ed.model;
        let grids = m.grids().ok()?;
        let (grid, a, b, _) = m
            .plan_grid_axes(ed.level)
            .ok()?
            .into_iter()
            .filter_map(|(g, _)| {
                let found = grids.iter().find(|x| x.name == g.label)?;
                if found.spec.bulge == 0.0 {
                    let (a, b) = (v2(g.a.0, g.a.1), v2(g.b.0, g.b.1));
                    return Some((found.id, a, b, (crate::snap::closest_on_segment(p, a, b).0 - p).len()));
                }
                let curve = found.spec.curve();
                let (q, near) = curve.nearest(p);
                let (centre, ..) = curve.arc()?;
                let out = (q - centre) * (1.0 / (q - centre).len().max(1e-12));
                let tangent = v2(-out.y, out.x);
                Some((found.id, q - tangent, q + tangent, near))
            })
            .filter(|g| g.3 <= r)
            .min_by(|x, y| x.3.total_cmp(&y.3))?;
        let paint = m.view_paint(ddc_model::ViewKey::Plan(ed.level)).ok();
        if paint.is_some_and(|g| g.hidden_cats.iter().any(|c| c == "grid") || g.hidden("grid", grid)) {
            return None;
        }
        if self.refs.len() >= 2 {
            let (dir, g) = (self.dir(), b - a);
            let across = dir.x * g.y - dir.y * g.x;
            if across.abs() < 0.9 * g.len() {
                return None;
            }
            // offset of the grid line along the chain, seen from each reference
            let new = |q: V2| (((a.x - q.x) * g.y - (a.y - q.y) * g.x) / across).abs() > 1e-3;
            if !self.refs.iter().all(|x| new(x.1)) {
                return None;
            }
        }
        Some((grid, a, b))
    }

    /// The grid line under the cursor, held where it crosses a straight wall: the wall whose
    /// crossing lies nearest to the reference picked last, so a chain stays on one line.
    fn pick_grid(&self, ed: &Editor, p: V2, r: f64) -> Option<(DimRef, V2, (V2, V2))> {
        let (grid, a, b) = self.grid_at(ed, p, r)?;
        let from = self.refs.last().map_or(p, |x| x.1);
        let g = b - a;
        let arc = ed.model.grid(grid).ok().filter(|x| x.spec.bulge != 0.0).map(|x| x.spec.curve());
        ed.walls
            .iter()
            .filter(|w| w.bulge == 0.0)
            .filter_map(|w| {
                if let Some(arc) = &arc {
                    let d = w.b - w.a;
                    let over = d * ((w.plan_area / d.len().powi(2) / 2.0 * d.len() + 1e-6) / d.len().max(1e-12));
                    let line = Curve::line(w.a - over, w.b + over);
                    let q = intersections(arc, &line).into_iter().min_by(|x, y| (*x - p).len().total_cmp(&(*y - p).len()))?;
                    return Some((w.id, q, ddc_model::grid_side(arc, q, d)));
                }
                let d = w.b - w.a;
                let den = d.x * g.y - d.y * g.x;
                if den.abs() < 1e-6 * d.len() * g.len() {
                    return None;
                }
                let t = ((a.x - w.a.x) * g.y - (a.y - w.a.y) * g.x) / den;
                // a grid line on the outer face of the corner still counts as on the wall
                let half = w.plan_area / d.len().powi(2) / 2.0 + 1e-6;
                (-half..=1.0 + half).contains(&t).then(|| (w.id, w.a + d * t, 0))
            })
            .min_by(|x, y| (x.1 - from).len().total_cmp(&(y.1 - from).len()))
            .map(|(wall, q, side)| (DimRef::GridAt { grid, wall, side }, q, (a, b)))
    }

    /// Takes a reference, noting which way its line runs: the tool's click and the assistant.
    pub fn add_ref(&mut self, model: &ddc_model::Model, dim_ref: DimRef, at: V2) {
        let ends = match dim_ref {
            DimRef::WallEnd { wall, face, .. } => Some([0, 1].map(|end| DimRef::WallEnd { wall, face, end })),
            DimRef::OpeningEdge { opening, face, .. } => {
                Some([0, 1].map(|edge| DimRef::OpeningEdge { opening, edge, face }))
            }
            // a grid crossing lies on its wall's axis
            DimRef::AxisEnd { wall, .. } | DimRef::GridAt { wall, .. } => {
                Some([0, 1].map(|end| DimRef::AxisEnd { wall, end }))
            }
            _ => None,
        };
        if let Some([Some(a), Some(b)]) = ends.map(|e| e.map(|r| model.dim_ref_point(&r).ok().flatten())) {
            let d = v2(b.0 - a.0, b.1 - a.1);
            self.slants.push((dim_ref, d * (1.0 / d.len().max(1e-12))));
        }
        // a chain may also run along the grid line itself
        if let DimRef::GridAt { grid, .. } = dim_ref {
            if let Some(g) = model.grid(grid).ok().filter(|g| g.spec.bulge == 0.0) {
                let d = v2(g.spec.b.0 - g.spec.a.0, g.spec.b.1 - g.spec.a.1);
                self.slants.push((dim_ref, d * (1.0 / d.len().max(1e-12))));
            }
        }
        self.refs.push((dim_ref, at));
    }

    /// Along the walls, when every reference lies on one slanted line of walls running that way.
    fn aligned(&self) -> Option<V2> {
        let o = self.refs.first()?.1;
        let far = self.refs.iter().map(|r| r.1 - o).max_by(|a, b| a.len().total_cmp(&b.len()))?;
        let t = far * (1.0 / far.len().max(1e-12));
        if t.x.abs() < 0.02 || t.y.abs() < 0.02 {
            return None;
        }
        let along = |r: &(DimRef, V2)| {
            (r.1 - o).cross(t).abs() < 1e-3
                && self.slants.iter().any(|s| s.0 == r.0 && s.1.cross(t).abs() < 1e-3)
        };
        self.refs.iter().all(along).then_some(if t.x > 0.0 { t } else { t * -1.0 })
    }

    /// Chain direction: along slanted walls, else along the larger spread of references.
    pub fn dir(&self) -> V2 {
        if let Some(t) = self.aligned() {
            return t;
        }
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
                if let Some((dim_ref, at)) = self.pick_ref(ed, p, r) {
                    if !self.refs.iter().any(|x| x.0 == dim_ref) {
                        self.add_ref(&ed.model, dim_ref, at);
                    }
                    return DimOut::Nothing;
                }
                if self.grid_at(ed, p, r).is_some() {
                    return DimOut::Error(crate::tr("edit_panels.dim.no_wall", &[]));
                }
                if self.refs.len() < 2 {
                    return DimOut::Error(crate::tr("edit_panels.dim.min_refs", &[]));
                }
                let specs = self.chain(ed.level, p);
                if specs.is_empty() {
                    return DimOut::Error(crate::tr("edit_panels.dim.min_refs", &[]));
                }
                self.commit(ed, specs)
            }
            DimMode::Angular => {
                let ask = |t: &Self| DimOut::Error(crate::tr(&format!("hint.dim_angular.{}", t.step()), &[]));
                let Some((wall, a, b, _)) = wall_at(ed, p, r) else {
                    return ask(self);
                };
                let pick = DimRef::AxisLine { wall };
                let Some(first) = self.refs.first().map(|x| x.0) else {
                    if !straight(ed, wall) {
                        return DimOut::Error(crate::tr("edit_panels.dim.angle_lines", &[]));
                    }
                    self.refs.push((pick, p));
                    return DimOut::Nothing;
                };
                if first == pick {
                    return ask(self);
                }
                let along = |r: &DimRef| match r {
                    DimRef::AxisLine { wall } => ed.walls.iter().find(|w| w.id == *wall).map(|w| w.b - w.a),
                    _ => None,
                };
                let parallel = along(&first).is_some_and(|d| {
                    let e = b - a;
                    d.cross(e).abs() < 1e-6 * d.len() * e.len()
                });
                if parallel || !straight(ed, wall) {
                    return DimOut::Error(crate::tr("edit_panels.dim.angle_lines", &[]));
                }
                self.commit(ed, vec![Self::angular_spec(ed.level, first, pick)])
            }
            DimMode::Radial => {
                let arc = wall_at(ed, p, r).map(|x| x.0).filter(|&w| !straight(ed, w));
                let Some(wall) = arc else {
                    return DimOut::Error(crate::tr(&format!("hint.dim_radial.{}", self.step()), &[]));
                };
                if self.arc {
                    return self.commit(ed, vec![Self::arc_spec(ed, wall)]);
                }
                let mut s = Self::radial_spec(ed.level, wall);
                s.refs = vec![DimRef::ArcFace { wall, face: arc_face(ed, wall, p) }];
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

    /// The length of an arc wall along its outer face, set out from the wall like a chain.
    pub fn arc_spec(ed: &Editor, wall: i64) -> DimSpec {
        let axis = ed.walls.iter().find(|w| w.id == wall).and_then(|w| {
            ddc_geom::arc::ArcAxis::new(w.a, w.b, w.bulge, ddc_geom::Tol::default()).ok()
        });
        let radius = |face: u8| {
            let q = ed.model.dim_ref_point(&DimRef::WallEnd { wall, face, end: 0 }).ok().flatten();
            q.zip(axis.as_ref()).map_or(0.0, |(q, ax)| (v2(q.0, q.1) - ax.center).len())
        };
        let face = u8::from(radius(1) >= radius(0));
        DimSpec {
            kind: DimKind::ArcLength,
            refs: [0, 1].map(|end| DimRef::WallEnd { wall, face, end }).to_vec(),
            tier: 0,
            ..Self::radial_spec(ed.level, wall)
        }
    }

    /// A refused dimension keeps its picks: only a placed one starts the tool afresh.
    fn commit(&mut self, ed: &mut Editor, specs: Vec<DimSpec>) -> DimOut {
        let n = specs.len();
        let f = OpFn(Arc::new(move |m| m.add_dims(&specs).map(|_| ())));
        match ed.run_op(f) {
            Ok(()) => {
                self.refs.clear();
                self.slants.clear();
                DimOut::Done(n)
            }
            Err(e) => DimOut::Error(crate::tr("edit_panels.dim.fail", &[("e", e.in_words().as_str())])),
        }
    }

    /// Esc takes back the reference picked last; with none left it leaves the tool.
    pub fn escape(&mut self) -> DimOut {
        match self.refs.pop() {
            None => DimOut::Exit,
            Some((gone, _)) => {
                self.slants.retain(|s| s.0 != gone);
                DimOut::Nothing
            }
        }
    }

    /// Another level: the picks belong to the walls of the one before.
    pub fn drop_picks(&mut self) {
        self.refs.clear();
        self.slants.clear();
    }

    /// Tab: near face, axis, far face, then the near face again; for an arc its radius or its length.
    pub fn tab(&mut self) {
        if self.mode == DimMode::Radial {
            self.arc = !self.arc;
            return;
        }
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
    /// A filled end mark: arrow or dot.
    Fill(Vec<V2>),
    Label(V2, String),
}

/// Tick half-size, witness overshoot and label lift in the model, m (as the chain preview).
const TICK: f64 = 0.08;
const OVER: f64 = 0.15;
const LIFT: f64 = 0.12;

/// Sizes a dimension is drawn with, m in the model.
struct Look<'a> {
    over: f64,
    lift: f64,
    gap: f64,
    witness: bool,
    /// The style and the metres of a sheet millimetre in this view.
    style: Option<(&'a ddc_model::DimStyle, f64)>,
}

impl<'a> Look<'a> {
    const PLAIN: Look<'static> = Look { over: OVER, lift: LIFT, gap: 0.0, witness: true, style: None };

    fn of(s: &'a ddc_model::DimStyle, mm: f64) -> Self {
        Look {
            over: s.over_mm * mm,
            lift: (s.text_gap_mm + s.height_mm / 2.0) * mm,
            gap: s.gap_mm * mm,
            witness: s.witness,
            style: Some((s, mm)),
        }
    }

    /// The end mark at `m` of a line along `d` with normal `n`; `side`: the line runs from `m`
    /// along `d` (1) or against it (-1).
    fn end(&self, out: &mut Vec<Prim>, m: V2, d: V2, n: V2, side: f64) {
        let Some((s, mm)) = self.style else { return tick(out, m, d, n) };
        let size = s.ends_mm * mm;
        if size <= 0.0 {
            return;
        }
        match s.ends {
            ddc_model::DimEnds::Tick => {
                // one way at both ends, whichever way the line was drawn
                let d = if d.x < -1e-9 || (d.x.abs() <= 1e-9 && d.y < 0.0) { d * -1.0 } else { d };
                let k = (d + v2(-d.y, d.x)) * (size / 2.0 / std::f64::consts::SQRT_2);
                out.push(Prim::Seg(m - k, m + k, 1.5, Part::Witness));
            }
            ddc_model::DimEnds::Dot => {
                out.push(Prim::Fill((0..16).map(|i| polar(m, s.dot_mm() * mm, f64::from(i) * 22.5)).collect()));
            }
            ddc_model::DimEnds::Arrow => {
                let (base, w) = (m + d * (side * size), n * (size / 6.0));
                out.push(Prim::Fill(vec![m, base + w, base - w]));
            }
        }
    }
}

/// Metres of a sheet millimetre on the plan of `level`; read only when a dimension has a style.
fn mm_on(ed: &Editor, level: i64) -> f64 {
    ed.model.anno_scale(ddc_model::AnnoView::Plan(level)).unwrap_or(100.0) / 1000.0
}

/// Moves the rows of the chains among `ds` out from the wall as the sheet prints them, at
/// 1:`scale`; None: `ds` come from the model and take the scale of the plan of `level`, else
/// they already stand for that scale.
pub(crate) fn set_out(ed: &Editor, level: i64, ds: &mut [ddc_model::Annot], scale: Option<f64>) {
    use ddc_model::DimGeom as G;
    if ds.iter().all(|d| d.spec.tier < 0) {
        return;
    }
    let (first, step) = ddc_io::sheets::dim_rows(&crate::sheet_view::project_standard(&ed.model).unwrap_or_default());
    let mm = scale.map_or(mm_on(ed, level), |n| n / 1000.0 - mm_on(ed, level));
    for d in ds.iter_mut().filter(|d| d.spec.tier >= 0) {
        let by = (first + step * f64::from(d.spec.tier)) * mm;
        match &mut d.geom {
            G::Linear(l) => l.base = l.base + l.n * by,
            G::Arc { radius, .. } => *radius += by,
            _ => {}
        }
    }
}

/// `g`, the geometry of `a` now, as its style draws it at 1:`scale` (None: the scale of the plan).
fn prims_of(ed: &Editor, a: &ddc_model::Annot, g: &ddc_model::DimGeom, len: &dyn Fn(f64) -> String, scale: Option<f64>) -> Vec<Prim> {
    let mut out = match a.style.as_deref() {
        None => prims(g, len),
        Some(s) => styled(ed, s, g, scale.map_or_else(|| mm_on(ed, a.spec.level), |n| n / 1000.0)),
    };
    // an elevation reads on screen as the sheet prints it
    if let ddc_model::DimGeom::Spot { value, .. } = g {
        for pr in &mut out {
            if let Prim::Label(_, text) = pr {
                *text = elevation_text(ed, *value);
            }
        }
    }
    out
}

/// Where the figure of a dimension stands in a drawing: off its natural place, m, and turned,
/// degrees (None: level with the screen).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spot {
    pub by: V2,
    pub rot: Option<f64>,
}

/// Middle of the line a figure stands on, the line's direction and the side of the figure.
fn figure_line(g: &ddc_model::DimGeom) -> Option<(V2, V2, V2)> {
    use ddc_model::DimGeom as G;
    let round = |c: &(f64, f64), r: f64, a0: f64, a1: f64| {
        let mid = a0 + (a1 - a0).rem_euclid(360.0) / 2.0;
        let e = unit(mid);
        (polar(v2(c.0, c.1), r, mid), v2(-e.y, e.x), e)
    };
    match g {
        G::Linear(l) => {
            let (a, b) = l.line(0.0);
            let d = b - a;
            (d.len() > 1e-9).then(|| ((a + b) * 0.5 + l.text_shift(), d * (1.0 / d.len()), l.n))
        }
        G::Angular { center, radius, a0, a1, .. } | G::Arc { center, radius, a0, a1, .. } => {
            Some(round(center, *radius, *a0, *a1))
        }
        G::Radial { center, radius, angle } => {
            let e = unit(*angle);
            Some((v2(center.0, center.1) + e * (radius * 0.5), e, v2(-e.y, e.x)))
        }
        G::Spot { .. } => None,
    }
}

/// The places of the figures of `level`, one per dimension, by the rule the sheets are laid out
/// by: what is drawn, picked and dragged stands there.
fn spots(ed: &Editor, level: i64, scale: Option<f64>) -> Arc<Vec<Spot>> {
    let feet = ed.tool.units == crate::units::Units::Imperial;
    let comma = crate::units::decimal_comma(crate::ui_lang());
    ed.dim_spots(level, (scale.map(f64::to_bits), feet, comma), |ds| {
        let mm = scale.map_or_else(|| mm_on(ed, level), |n| n / 1000.0);
        let (len, plain) = (len_fn(ed), ddc_model::DimStyle::default());
        let mut at = vec![];
        let mut figures = vec![];
        for (i, d) in ds.iter().enumerate() {
            let Some((mid, along, out)) = figure_line(&d.geom) else { continue };
            let text = prims_of(ed, d, &d.geom, &len, scale).into_iter().find_map(|x| match x {
                Prim::Label(_, s) => Some(s),
                _ => None,
            });
            let st = d.style.as_deref().unwrap_or(&plain);
            at.push(i);
            figures.push(ddc_io::sheets::Figure {
                text: text.unwrap_or_default(),
                mid: [mid.x / mm, mid.y / mm],
                along: [along.x, along.y],
                out: [out.x, out.y],
                height: st.height_mm,
                gap: st.text_gap_mm,
            });
        }
        let mut all = vec![Spot::default(); ds.len()];
        for (i, (by, rot)) in at.into_iter().zip(ddc_io::sheets::place_figures(&figures)) {
            all[i] = Spot { by: v2(by[0], by[1]) * mm, rot: Some(rot) };
        }
        all
    })
}

/// The place of the figure of dimension `id` of `level`.
fn spot_of(ed: &Editor, level: i64, id: i64, scale: Option<f64>) -> Spot {
    let i = ed.dims_on(level).ok().and_then(|ds| ds.iter().position(|d| d.id == id));
    i.and_then(|i| spots(ed, level, scale).get(i).copied()).unwrap_or_default()
}

/// `pr` with its figure moved by `by`.
fn moved_label(mut pr: Vec<Prim>, by: V2) -> Vec<Prim> {
    for x in &mut pr {
        if let Prim::Label(c, _) = x {
            *c = *c + by;
        }
    }
    pr
}

/// `+3.000`, `±0.000`, `-0.300`, or feet and inches.
fn elevation_text(ed: &Editor, e: f64) -> String {
    if ed.tool.units == crate::units::Units::Imperial {
        return ddc_model::level_in_feet(e);
    }
    let sign = match e {
        _ if e.abs() < 5e-4 => "\u{b1}",
        _ if e > 0.0 => "+",
        _ => "-",
    };
    let n = format!("{:.3}", if e.abs() < 5e-4 { 0.0 } else { e.abs() });
    let n = if crate::units::decimal_comma(crate::ui_lang()) { n.replace('.', ",") } else { n };
    format!("{sign}{n}")
}

/// `g` as style `s` draws it; `mm`: metres of a sheet millimetre.
fn styled(ed: &Editor, s: &ddc_model::DimStyle, g: &ddc_model::DimGeom, mm: f64) -> Vec<Prim> {
    let feet = ed.tool.units == crate::units::Units::Imperial;
    let sep = if crate::units::decimal_comma(crate::ui_lang()) { "," } else { "." };
    prims_as(g, &|m| s.length(m, feet, sep), &Look::of(s, mm))
}

/// A size of a chain the view makes itself, in the style the view names: `ends` measured, the
/// line `off` metres out to `side`; `mm`: metres of a sheet millimetre.
pub(crate) fn chain_prims(ed: &Editor, s: &ddc_model::DimStyle, side: ddc_model::Side, ends: [(f64, f64); 2], off: f64, mm: f64) -> Vec<Prim> {
    use ddc_model::Side as S;
    let [a, b] = ends.map(|q| v2(q.0, q.1));
    let n = match side {
        S::South => v2(0.0, -1.0),
        S::North => v2(0.0, 1.0),
        S::West => v2(-1.0, 0.0),
        S::East => v2(1.0, 0.0),
    };
    let len = (b - a).len();
    if len.is_nan() || len <= 1e-9 {
        return vec![];
    }
    let g = ddc_geom::dim::Linear { a, b, dir: (b - a) * (1.0 / len), n, base: a + n * off, text: v2(0.0, 0.0) };
    styled(ed, s, &ddc_model::DimGeom::Linear(g), mm)
}

pub(crate) fn paint_chain(p: &egui::Painter, pr: &[Prim], s: &ddc_model::DimStyle, mm: f64, to_s: &dyn Fn(V2) -> Pos2, t: &Tokens) {
    let col = s.color.map_or(t.text, |c| Color32::from_rgb(c[0], c[1], c[2]));
    paint(p, pr, to_s, col, 0.0, Some(s.height_mm * mm), None, t);
}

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

/// The figure of an angle as the default style writes it.
fn deg_text(v: f64) -> String {
    angle_text(&ddc_model::DimStyle::default(), v)
}

fn angle_text(s: &ddc_model::DimStyle, v: f64) -> String {
    s.angle(v, if crate::units::decimal_comma(crate::ui_lang()) { "," } else { "." })
}

fn unit(a_deg: f64) -> V2 {
    let a = a_deg.to_radians();
    v2(a.cos(), a.sin())
}

/// Primitives of a dimension geometry; `len` formats a length for the label.
pub fn prims(g: &ddc_model::DimGeom, len: &dyn Fn(f64) -> String) -> Vec<Prim> {
    prims_as(g, len, &Look::PLAIN)
}

fn prims_as(g: &ddc_model::DimGeom, len: &dyn Fn(f64) -> String, k: &Look) -> Vec<Prim> {
    use ddc_model::DimGeom as G;
    let (over, lift) = (k.over, k.lift);
    let mut out = vec![];
    match g {
        G::Linear(l) => {
            let (a, b) = l.line(0.0);
            out.push(Prim::Seg(a, b, 1.0, Part::Line));
            for (q, m) in [(l.a, a), (l.b, b)] {
                let d = m - q;
                let from = q + d * (k.gap / d.len().max(1e-9)).min(1.0);
                if k.witness {
                    out.push(Prim::Seg(from, m + l.n * over, 0.75, Part::Witness));
                }
            }
            k.end(&mut out, a, l.dir, l.n, 1.0);
            k.end(&mut out, b, l.dir, l.n, -1.0);
            let mid = (a + b) * 0.5;
            let at = mid + l.n * lift + l.text_shift();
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
            for (a, side) in [(*a0, 1.0), (*a1, -1.0)] {
                let rad = unit(a);
                if k.witness {
                    out.push(Prim::Seg(c, polar(c, radius + over, a), 0.75, Part::Witness));
                }
                k.end(&mut out, polar(c, *radius, a), v2(-rad.y, rad.x), rad, side);
            }
            let at = polar(c, radius + lift * 1.5, mid);
            out.push(Prim::Label(at, k.style.map_or_else(|| deg_text(*value), |(s, _)| angle_text(s, *value))));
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
            for (a, side) in [(*a0, 1.0), (*a1, -1.0)] {
                let rad = unit(a);
                let m = polar(c, *radius, a);
                if k.witness {
                    out.push(Prim::Seg(m - rad * over, m + rad * over, 0.75, Part::Witness));
                }
                k.end(&mut out, m, v2(-rad.y, rad.x), rad, side);
            }
            out.push(Prim::Label(polar(c, radius + lift * 1.5, mid), len(*value)));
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
            if k.style.is_some() {
                k.end(&mut out, m, d, n, -1.0);
            } else {
                out.push(Prim::Seg(m, m - (d * 2.0 + n) * TICK, 1.5, Part::Witness));
                out.push(Prim::Seg(m, m - (d * 2.0 - n) * TICK, 1.5, Part::Witness));
            }
            out.push(Prim::Seg(c - d * TICK, c + d * TICK, 0.75, Part::Witness));
            out.push(Prim::Seg(c - n * TICK, c + n * TICK, 0.75, Part::Witness));
            let at = (c + m) * 0.5 + n * lift;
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
            out.push(Prim::Label((l + e) * 0.5 + v2(0.0, lift), text));
        }
    }
    out
}

fn len_fn(ed: &Editor) -> impl Fn(f64) -> String {
    let u = ed.tool.units;
    move |m| match u {
        // to the eighth of an inch, as the sheet prints it
        crate::units::Units::Imperial => ddc_model::feet_inches(m),
        crate::units::Units::Metric => crate::units::display_length(m, u),
    }
}

fn seg_dist(p: V2, a: V2, b: V2) -> f64 {
    (crate::snap::closest_on_segment(p, a, b).0 - p).len()
}

/// Placed dimension of the current level under `p` (capture radius `r`, m) and its part;
/// the nearest wins, a label counts as distance 0.
pub fn hit(ed: &Editor, p: V2, r: f64) -> Option<(i64, Part)> {
    hit_in(ed, ed.level, p, r, None)
}

/// [`hit`] among the dimensions of `level` (a viewport of a sheet shows another level).
pub fn hit_in(ed: &Editor, level: i64, p: V2, r: f64, scale: Option<f64>) -> Option<(i64, Part)> {
    let ds = ed.dims_at(level, scale).ok()?;
    let len = len_fn(ed);
    // r is 8 px in the model: label box from an approximate caption glyph size
    let px = r / 8.0;
    let mm = || scale.map_or_else(|| mm_on(ed, level), |n| n / 1000.0);
    let mut best: Option<(f64, i64, Part)> = None;
    let at = spots(ed, level, scale);
    for (i, d) in ds.iter().enumerate() {
        let spot = at.get(i).copied().unwrap_or_default();
        let turn = unit(spot.rot.unwrap_or(0.0));
        for pr in moved_label(prims_of(ed, d, &d.geom, &len, scale), spot.by) {
            let (dist, part) = match pr {
                Prim::Seg(a, b, _, part) => (seg_dist(p, a, b), part),
                Prim::Fill(_) => continue,
                Prim::Label(c, s) => {
                    // a styled value keeps its paper size: half its height, and as wide as its digits
                    let half = d.style.as_deref().map_or(0.0, |t| t.height_mm / 2.0 * mm());
                    let hw = s.chars().count() as f64 * (3.5 * px).max(half * 0.6);
                    let hh = (7.0 * px).max(half);
                    let q = p - c;
                    let q = v2(q.dot(turn), q.dot(v2(-turn.y, turn.x)));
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
    /// Dimensions selected besides `id` with Shift; they count only while `id` is there.
    pub more: Vec<i64>,
    /// (dimension, press point, current point), model coordinates.
    pub drag: Option<(i64, V2, V2)>,
    /// The drag moves this measured point (0 or 1) of a linear dimension, not its line.
    pub end: Option<usize>,
    /// The drag moves the value text of a linear dimension along and off its line.
    pub text: bool,
    /// How far the figure pressed on stood from its natural place.
    pub off: V2,
    /// The level whose dimensions these are; None: the level of the editor (a sheet viewport
    /// sets the level of its plan).
    pub level: Option<i64>,
    /// 1:n the view is drawn at; None: the scale of the plan's annotations.
    pub scale: Option<f64>,
}

/// Measured point of the selected linear dimension under `p`.
fn end_at(ed: &Editor, level: i64, id: i64, p: V2, r: f64) -> Option<usize> {
    let ddc_model::DimGeom::Linear(l) = find_in(ed, level, id, None)?.geom else {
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
    find_in(ed, ed.level, id, None)
}

fn find_in(ed: &Editor, level: i64, id: i64, scale: Option<f64>) -> Option<ddc_model::Annot> {
    ed.dims_at(level, scale).ok()?.iter().find(|a| a.id == id).cloned()
}

/// The pieces of the chain `a` belongs to, `a` among them: the dimensions of its line that are
/// joined to it by shared points.
fn chain_of(all: &[ddc_model::Annot], a: &ddc_model::Annot) -> Vec<ddc_model::Annot> {
    let ends = |d: &ddc_model::Annot| d.spec.refs.iter().take(2).copied().collect::<Vec<_>>();
    let mut left: Vec<&ddc_model::Annot> = all.iter().filter(|d| d.id != a.id && d.on_line_of(a)).collect();
    let mut out = vec![a.clone()];
    let mut i = 0;
    while i < out.len() {
        let mine = ends(&out[i]);
        left.retain(|d| {
            let joined = ends(d).iter().any(|r| mine.contains(r));
            if joined {
                out.push((*d).clone());
            }
            !joined
        });
        i += 1;
    }
    out
}

/// How far along `n` the point lies that carries the line of `s`, measured between `a` and `b`.
fn carrier(ed: &Editor, s: &DimSpec, a: V2, b: V2, n: V2) -> f64 {
    let base = s.refs.get(2).and_then(|r| ed.model.dim_ref_point(r).ok().flatten());
    base.map_or(a.dot(n).max(b.dot(n)), |p| v2(p.0, p.1).dot(n))
}

/// How far from the measured points an edge may lie that a click on the dimension line means, m.
const BESIDE: f64 = 1.0;

/// The wall end or opening edge whose extension line would meet the line of `l` at `p`: a click on
/// the dimension line itself, away from the walls. Of several the nearest to the measured points.
fn ref_across(ed: &Editor, l: &ddc_geom::dim::Linear, axis: bool, p: V2, r: f64) -> Option<DimRef> {
    let mut all = vec![];
    for wall in ed.walls.iter().map(|w| w.id) {
        for end in [0, 1] {
            if axis {
                all.push(DimRef::AxisEnd { wall, end });
            } else {
                all.extend([0, 1].map(|face| DimRef::WallEnd { wall, face, end }));
            }
        }
    }
    for opening in ed.openings.iter().filter(|_| !axis).map(|o| o.id) {
        for edge in [0, 1] {
            all.extend([0, 1].map(|face| DimRef::OpeningEdge { opening, edge, face }));
        }
    }
    let off = |q: V2| (q - l.a).dot(l.n).abs().min((q - l.b).dot(l.n).abs());
    let near = all.into_iter().filter_map(|x| {
        let q = ed.model.dim_ref_point(&x).ok().flatten()?;
        let q = v2(q.0, q.1);
        let along = (q - p).dot(l.dir).abs();
        (along <= r && off(q) <= BESIDE).then(|| ((along * 1e6).round(), off(q), x))
    });
    near.min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.total_cmp(&y.1))).map(|x| x.2)
}

/// Where the value of a dimension is written.
pub fn label_of(g: &ddc_model::DimGeom) -> Option<V2> {
    prims(g, &|_| String::new()).into_iter().find_map(|x| match x {
        Prim::Label(c, _) => Some(c),
        _ => None,
    })
}

/// Where the value of the selected dimension stands in the drawing.
pub fn label_at(ed: &Editor, s: &DimSel) -> Option<V2> {
    let a = s.current(ed)?;
    label_of(&a.geom).map(|c| c + spot_of(ed, s.lv(ed), a.id, s.scale).by)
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
            m.text = text_to(l, from - s.off, to);
            ddc_model::DimGeom::Linear(m)
        }
        g => dragged(a, from, to).map_or_else(|| g.clone(), |x| x.0),
    }
}

fn op_err(e: ddc_model::Error) -> String {
    crate::tr("dims.err", &[("e", &e.in_words())])
}

impl DimSel {
    fn lv(&self, ed: &Editor) -> i64 {
        self.level.unwrap_or(ed.level)
    }

    /// Every selected dimension.
    pub fn ids(&self) -> Vec<i64> {
        self.id.into_iter().flat_map(|i| std::iter::once(i).chain(self.more.iter().copied())).collect()
    }

    /// Selects `id` alone.
    pub fn pick(&mut self, id: i64) {
        self.id = Some(id);
        self.more.clear();
    }

    /// Shift+click: adds the dimension under `p` to the selection or takes it out; a miss keeps
    /// what is selected. False: nothing there and nothing selected.
    pub fn toggle(&mut self, ed: &mut Editor, p: V2, r: f64) -> bool {
        self.drag = None;
        let Some((id, _)) = hit_in(ed, self.lv(ed), p, r, self.scale) else {
            return self.id.is_some();
        };
        let mut ids = self.ids();
        match ids.iter().position(|i| *i == id) {
            Some(k) => _ = ids.remove(k),
            None => ids.push(id),
        }
        self.id = ids.first().copied();
        self.more = ids.into_iter().skip(1).collect();
        ed.selection.clear();
        true
    }

    /// An element selection made elsewhere replaces the dimension selection; a dimension that
    /// is no longer there leaves it.
    pub fn sync(&mut self, ed: &Editor) {
        let Some(id) = self.id.filter(|_| self.drag.is_none()) else {
            return;
        };
        if !ed.selection.is_empty() {
            self.id = None;
        } else if !self.more.is_empty() || find_in(ed, self.lv(ed), id, self.scale).is_none() {
            let there = ed.dims_on(self.lv(ed)).unwrap_or_default();
            let mut ids = self.ids();
            ids.retain(|i| there.iter().any(|a| a.id == *i));
            self.id = ids.first().copied();
            self.more = ids.into_iter().skip(1).collect();
        }
    }

    /// Plan click; `elem`: an element is under the cursor and wins. True: the click was taken.
    pub fn click(&mut self, ed: &mut Editor, p: V2, r: f64, elem: bool) -> bool {
        self.drag = None;
        if elem {
            self.id = None;
            return false;
        }
        match hit_in(ed, self.lv(ed), p, r, self.scale) {
            Some((id, _)) => {
                self.pick(id);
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
        match hit_in(ed, self.lv(ed), p, r, self.scale) {
            Some((id, part @ (Part::Line | Part::Label))) => {
                self.pick(id);
                self.text = part == Part::Label
                    && find_in(ed, self.lv(ed), id, self.scale).is_some_and(|a| matches!(a.geom, ddc_model::DimGeom::Linear(_)));
                self.off = spot_of(ed, self.lv(ed), id, self.scale).by;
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
        let Some(a) = find_in(ed, self.lv(ed), id, self.scale) else {
            self.id = None;
            return Ok(false);
        };
        if let Some(i) = self.end.take() {
            return self.move_end(ed, &a, i, to);
        }
        if std::mem::take(&mut self.text) {
            let ddc_model::DimGeom::Linear(l) = &a.geom else {
                return Ok(false);
            };
            let d = to - from;
            if d.len() < 1e-9 {
                return Ok(false);
            }
            let shift = text_to(l, from - self.off, to);
            let f = OpFn(Arc::new(move |m| m.set_dim_text(id, Some((shift.x, shift.y)))));
            return ed.run_op(f).map(|_| true).map_err(op_err);
        }
        let Some((_, offset)) = dragged(&a, from, to) else {
            return Ok(false);
        };
        let by = offset - a.spec.offset;
        if by.abs() < 1e-9 {
            return Ok(false);
        }
        let list = self.chain(ed, &a).into_iter().map(|d| {
            let mut spec = d.spec;
            spec.offset += match (&d.geom, &a.geom) {
                // a piece may hang on the other side of its points
                (ddc_model::DimGeom::Linear(l), ddc_model::DimGeom::Linear(m)) => by * l.n.dot(m.n),
                _ => by,
            };
            (d.id, spec)
        });
        let list: Vec<_> = list.collect();
        self.edit(ed, move |m| m.update_dims(&list))
    }

    /// The other pieces of the chain whose line is being dragged, where the drag has them now.
    pub(crate) fn dragged_along(&self, ed: &Editor, a: &ddc_model::Annot) -> Vec<(ddc_model::Annot, ddc_model::DimGeom)> {
        let Some((_, from, to)) = self.drag.filter(|_| self.end.is_none() && !self.text) else {
            return vec![];
        };
        let rest = self.chain(ed, a).into_iter().skip(1);
        rest.filter_map(|o| dragged(&o, from, to).map(|g| g.0).map(|g| (o, g))).collect()
    }

    /// `chain_of` in the view of this selection.
    fn chain(&self, ed: &Editor, a: &ddc_model::Annot) -> Vec<ddc_model::Annot> {
        ed.dims_at(self.lv(ed), self.scale).map_or_else(|_| vec![a.clone()], |all| chain_of(&all, a))
    }

    /// Re-anchors measured point `i` where it was dropped, as one undo step: the piece beside it
    /// keeps the point in common, and the line of the chain stays.
    fn move_end(&self, ed: &mut Editor, a: &ddc_model::Annot, i: usize, to: V2) -> Result<bool, String> {
        let ddc_model::DimGeom::Linear(l) = &a.geom else {
            return Ok(false);
        };
        let Some(old) = a.spec.refs.get(i) else {
            return Ok(false);
        };
        let other = if i == 0 { l.b } else { l.a };
        let new = end_ref(ed, old, to, 0.15);
        if new == *old || (to - other).len() < 1e-6 {
            return Ok(false);
        }
        let at = ed.model.dim_ref_point(&new).ok().flatten().map_or(to, |p| v2(p.0, p.1));
        let pieces = self.chain(ed, a);
        let mut list = vec![];
        for d in &pieces {
            let ddc_model::DimGeom::Linear(m) = &d.geom else { continue };
            let Some(k) = d.spec.refs.iter().take(2).position(|x| x == old).filter(|k| d.id != a.id || *k == i) else {
                continue;
            };
            let mut spec = d.spec.clone();
            spec.refs[k] = new;
            let ends = if k == 0 { (at, m.b) } else { (m.a, at) };
            // the moved point may be the end of its neighbour: a piece of no length is no piece
            if d.id != a.id && (ends.1 - ends.0).dot(m.dir).abs() < 1e-6 {
                return Ok(false);
            }
            if pieces.len() > 1 {
                spec.offset += carrier(ed, &d.spec, m.a, m.b, m.n) - carrier(ed, &spec, ends.0, ends.1, m.n);
                spec.dir = (m.dir.x, m.dir.y);
            }
            list.push((d.id, spec));
        }
        self.edit(ed, move |m| m.update_dims(&list))
    }

    /// The selected dimension with its geometry.
    pub fn current(&self, ed: &Editor) -> Option<ddc_model::Annot> {
        find_in(ed, self.lv(ed), self.id?, self.scale)
    }

    fn edit(&self, ed: &mut Editor, f: impl Fn(&mut ddc_model::Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static) -> Result<bool, String> {
        ed.run_op(OpFn(Arc::new(f))).map(|_| true).map_err(op_err)
    }

    /// The dimension line goes to the other side of the measured points, its whole chain with it.
    pub fn flip(&mut self, ed: &mut Editor) -> Result<bool, String> {
        let Some(a) = self.current(ed) else { return Ok(false) };
        let pieces = self.chain(ed, &a);
        let ddc_model::DimGeom::Linear(l) = &a.geom else { return Ok(false) };
        if pieces.len() < 2 {
            let id = a.id;
            return self.edit(ed, move |m| m.flip_dim(id));
        }
        // one line past the farthest point of the chain
        let n = l.n * -1.0;
        let far: Vec<f64> = pieces
            .iter()
            .map(|d| match &d.geom {
                ddc_model::DimGeom::Linear(m) => carrier(ed, &d.spec, m.a, m.b, n),
                _ => 0.0,
            })
            .collect();
        let line = far.iter().copied().fold(f64::MIN, f64::max) + a.spec.offset;
        let list = pieces.into_iter().zip(far).map(|(d, far)| {
            let mut spec = d.spec;
            let ddc_model::DimGeom::Linear(m) = &d.geom else { return (d.id, spec) };
            spec.side = if v2(-m.dir.y, m.dir.x).dot(n) >= 0.0 { 1.0 } else { -1.0 };
            spec.offset = line - far;
            (d.id, spec)
        });
        let list: Vec<_> = list.collect();
        self.edit(ed, move |m| m.update_dims(&list))
    }

    /// The straight walls the chain measures across, in their order along it; None below three.
    pub(crate) fn stepped_walls(&self, ed: &Editor) -> Option<Vec<i64>> {
        let a = self.current(ed)?;
        let ddc_model::DimGeom::Linear(l) = &a.geom else { return None };
        let mut at: Vec<(f64, i64)> = vec![];
        for d in self.chain(ed, &a) {
            for r in d.spec.refs.iter().take(2) {
                let (DimRef::WallEnd { wall, .. } | DimRef::AxisEnd { wall, .. }) = *r else { continue };
                let Some(w) = ed.walls.iter().find(|w| w.id == wall && w.bulge == 0.0) else { continue };
                let u = w.b - w.a;
                if u.dot(l.dir).abs() < 0.02 * u.len() {
                    at.push((w.a.dot(l.dir), wall));
                }
            }
        }
        at.sort_by(|a, b| a.0.total_cmp(&b.0));
        // walls in one line have no step between them
        at.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6);
        (at.len() >= 3).then(|| at.into_iter().map(|x| x.1).collect())
    }

    /// The rule that keeps the steps between `walls` equal.
    pub(crate) fn steps_rule(ed: &Editor, walls: &[i64]) -> Option<i64> {
        let same = |s: &ddc_model::ConstraintSpec| {
            s.kind == ddc_model::ConstraintKind::Equal && (s.walls == walls || s.walls.iter().rev().eq(walls))
        };
        ed.model.constraints().ok()?.into_iter().find(|(_, s)| same(s)).map(|(id, _)| id)
    }

    /// Switches the equal steps between the walls of the chain on or off.
    pub fn equal_steps(&mut self, ed: &mut Editor) -> Result<bool, String> {
        let Some(walls) = self.stepped_walls(ed) else { return Ok(false) };
        let rule = Self::steps_rule(ed, &walls);
        let f = move |m: &mut ddc_model::Model| match rule {
            Some(id) => m.delete_constraint(id),
            None => m.add_equal_steps(&walls).map(|_| ()),
        };
        ed.run_op(OpFn(Arc::new(f))).map_err(|e| crate::constraints_ui::report(&e))?;
        let title = crate::constraints_ui::title(ddc_model::ConstraintKind::Equal);
        let said = match rule {
            Some(_) => crate::tr("modify_ops.con.removed", &[]),
            None => crate::tr("modify_ops.con.added", &[("title", &title)]),
        };
        ed.say(crate::status::Severity::Info, said);
        Ok(true)
    }

    /// The value text goes back to its place on the line.
    pub fn reset_text(&mut self, ed: &mut Editor) -> Result<bool, String> {
        let Some(id) = self.id else { return Ok(false) };
        if self.current(ed).is_none_or(|a| !matches!(a.geom, ddc_model::DimGeom::Linear(l) if l.text.len() > 1e-9)) {
            return Ok(false);
        }
        self.edit(ed, move |m| m.set_dim_text(id, None))
    }

    /// A witness point at `p`: a wall end or opening edge there or straight across from there,
    /// else a free point on the measured axis. The dimension is cut in two that keep its line; the second becomes selected.
    pub fn add_point(&mut self, ed: &mut Editor, p: V2, r: f64) -> Result<bool, String> {
        let Some(a) = self.current(ed) else { return Ok(false) };
        let (ddc_model::DimGeom::Linear(l), Some(old)) = (&a.geom, a.spec.refs.first()) else {
            return Ok(false);
        };
        // walls of another level than the editor's are not on its plan: only a free point there
        let here = self.lv(ed) == ed.level;
        let hit = if here { end_ref(ed, old, p, r) } else { DimRef::Point((p.x, p.y)) };
        let hit = match hit {
            DimRef::Point(_) if here => ref_across(ed, l, matches!(old, DimRef::AxisEnd { .. }), p, r).unwrap_or(hit),
            x => x,
        };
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
        self.more.clear();
        Ok(true)
    }

    /// Removes the witness point of the selected dimension nearest to `p`: it joins the
    /// dimension of the same line that shares the point. At the end of a chain its last piece goes.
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
        let beside = |r: DimRef| {
            all.iter().find(|d| d.id != a.id && d.on_line_of(&a) && d.spec.refs.iter().take(2).any(|x| *x == r))
        };
        let Some(o) = beside(shared) else {
            let rest = a.spec.refs.get(1 - i).copied().and_then(beside);
            let Some(next) = rest.map(|d| d.id) else {
                return Err(crate::tr("annot.menu.no_neighbour", &[]));
            };
            let gone = a.id;
            self.edit(ed, move |m| m.delete_dims(&[gone]))?;
            self.pick(next);
            return Ok(true);
        };
        let (keep, gone) = (a.id, o.id);
        self.edit(ed, move |m| m.merge_dims(keep, gone))
    }

    /// Del: removes the selected dimensions as one undo step. Ok(false): nothing selected.
    pub fn delete(&mut self, ed: &mut Editor) -> Result<bool, String> {
        self.drag = None;
        let mut ids = self.ids();
        self.id = None;
        self.more.clear();
        let there = ed.dims_on(self.lv(ed)).map_err(op_err)?;
        ids.retain(|i| there.iter().any(|a| a.id == *i));
        if ids.is_empty() {
            return Ok(false);
        }
        let f = OpFn(Arc::new(move |m| m.delete_dims(&ids)));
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

/// A styled value shrinks with the zoom no further than this, px: it still shows as text.
const LEAST_TEXT: f32 = 4.0;

/// Height of a styled value in the model, m.
fn text_m(ed: &Editor, a: &ddc_model::Annot) -> Option<f64> {
    a.style.as_deref().map(|s| s.height_mm * mm_on(ed, a.spec.level))
}

/// `text_m`: height of the value in the model; None: the size of screen captions.
/// `rot`: turn of the values, degrees; None: level with the screen.
#[allow(clippy::too_many_arguments)]
fn paint(
    p: &egui::Painter,
    pr: &[Prim],
    to_s: &dyn Fn(V2) -> Pos2,
    col: Color32,
    extra: f32,
    text_m: Option<f64>,
    rot: Option<f64>,
    t: &Tokens,
) {
    for x in pr {
        match x {
            Prim::Seg(a, b, w, _) => _ = p.line_segment([to_s(*a), to_s(*b)], Stroke::new(w + extra, col)),
            Prim::Fill(ring) => _ = p.add(egui::Shape::convex_polygon(ring.iter().map(|q| to_s(*q)).collect(), col, Stroke::NONE)),
            Prim::Label(..) => {}
        }
    }
    let ppm = (to_s(v2(1.0, 0.0)) - to_s(v2(0.0, 0.0))).length();
    let size = text_m.map_or(ddc_ui::theme::type_size::CAPTION, |h| crate::annot_text::font_step((h as f32 * ppm).max(LEAST_TEXT)));
    for x in pr {
        if let Prim::Label(c, s) = x {
            let g = p.layout_no_wrap(
                s.clone(),
                egui::FontId::proportional(size),
                col,
            );
            let turn = rot.map_or(0.0, |deg| {
                let a = (to_s(polar(v2(0.0, 0.0), 1.0, deg)) - to_s(v2(0.0, 0.0))).angle();
                // read from below or from the right, also in a turned view
                let quarter = std::f32::consts::FRAC_PI_2;
                match a {
                    a if a >= quarter - 1e-4 => a - 2.0 * quarter,
                    a if a < -quarter - 1e-4 => a + 2.0 * quarter,
                    a => a,
                }
            });
            if turn.abs() < 1e-4 {
                let r = egui::Rect::from_center_size(to_s(*c), g.size());
                p.rect_filled(r.expand(1.0), ddc_ui::theme::radius::SM, t.paper);
                p.galley(r.min, g, col);
                continue;
            }
            let (half, by) = (g.size() / 2.0, egui::emath::Rot2::from_angle(turn));
            let at = |x: f32, y: f32| to_s(*c) + by * egui::vec2(x, y);
            let (w, h) = (half.x + 1.0, half.y + 1.0);
            p.add(egui::Shape::convex_polygon(vec![at(-w, -h), at(w, -h), at(w, h), at(-w, h)], t.paper, Stroke::NONE));
            p.add(egui::epaint::TextShape::new(at(-half.x, -half.y), g, col).with_angle(turn));
        }
    }
}

/// Every placed dimension of the level, each kind; a lost reference shows in the warning
/// colour. Returns how many were drawn.
pub fn draw(p: &egui::Painter, ed: &Editor, to_s: &dyn Fn(V2) -> Pos2, t: &Tokens) -> usize {
    draw_level(p, ed, ed.level, to_s, t)
}

/// The placed dimensions of `level`, drawn as on the live plan of that level, at its scale.
pub fn draw_level(p: &egui::Painter, ed: &Editor, level: i64, to_s: &dyn Fn(V2) -> Pos2, t: &Tokens) -> usize {
    let Ok(ds) = ed.dims_on(level) else {
        return 0;
    };
    let len = len_fn(ed);
    let at = spots(ed, level, None);
    for (i, d) in ds.iter().enumerate() {
        let spot = at.get(i).copied().unwrap_or_default();
        let own = d.style.as_deref().and_then(|s| s.color).map(|c| Color32::from_rgb(c[0], c[1], c[2]));
        let col = if d.orphan { t.ov().warning } else { own.unwrap_or(t.text) };
        let pr = moved_label(prims_of(ed, d, &d.geom, &len, None), spot.by);
        paint(p, &pr, to_s, col, 0.0, text_m(ed, d), spot.rot, t);
    }
    ds.len()
}

/// The selected dimensions over the plan, the grips on the first of them: selection colour, live drag preview, grips at the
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
    let len = len_fn(ed);
    for o in sel.more.iter().filter_map(|i| find(ed, *i)) {
        let spot = spot_of(ed, ed.level, o.id, None);
        let pr = moved_label(prims_of(ed, &o, &o.geom, &len, None), spot.by);
        paint(p, &pr, to_s, ov.selection, 0.75, text_m(ed, &o), spot.rot, t);
    }
    for (o, g) in sel.dragged_along(ed, &a) {
        let spot = spot_of(ed, ed.level, o.id, None);
        let pr = moved_label(prims_of(ed, &o, &g, &len, None), spot.by);
        paint(p, &pr, to_s, ov.selection, 0.75, text_m(ed, &o), spot.rot, t);
    }
    let spot = spot_of(ed, ed.level, a.id, None);
    // a dragged figure already carries its move
    let by = if sel.drag.is_some() && sel.text { v2(0.0, 0.0) } else { spot.by };
    let pr = moved_label(prims_of(ed, &a, &geom, &len, None), by);
    paint(p, &pr, to_s, ov.selection, 0.75, text_m(ed, &a), spot.rot, t);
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

    #[test]
    fn a_curved_grid_line_is_a_reference_where_it_crosses_a_wall() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (t, level) = (ed.types[1].id, ed.level);
        ed.model
            .add_wall(&ddc_model::WallSpec { a: (0.0, 0.0), b: (10.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None })
            .unwrap();
        let mut spec = ddc_model::GridSpec::line("A", (5.0, -3.0), (5.0, 3.0));
        spec.bulge = 0.3;
        let grid = ed.model.add_grid(&spec).unwrap();
        ed.reload().unwrap();
        let curve = spec.curve();
        let x = intersections(&curve, &Curve::line(v2(0.0, 0.0), v2(10.0, 0.0)))[0].x;
        let tool = DimTool::new(DimMode::Linear);
        let (got, at, _) = tool.pick_grid(&ed, v2(x, 0.1), 0.5).expect("the arc is found");
        assert!(matches!(got, DimRef::GridAt { grid: g, wall, .. } if g == grid && wall == ed.walls[0].id), "{got:?}");
        assert!((at.x - x).abs() < 1e-6 && at.y.abs() < 1e-6, "{at:?}");
        let there = ed.model.dim_ref_point(&got).unwrap().expect("the model measures to it");
        assert!((there.0 - x).abs() < 1e-6, "{there:?}");
    }

    #[test]
    fn each_crossing_of_a_curved_grid_line_keeps_its_own_measure() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (t, level) = (ed.types[1].id, ed.level);
        ed.model
            .add_wall(&ddc_model::WallSpec { a: (0.0, 0.0), b: (10.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None })
            .unwrap();
        // an arc that passes over the wall crosses it twice
        let mut spec = ddc_model::GridSpec::line("A", (2.0, -0.5), (8.0, -0.5));
        let wall = Curve::line(v2(0.0, 0.0), v2(10.0, 0.0));
        spec.bulge = 0.5;
        if intersections(&spec.curve(), &wall).len() != 2 {
            spec.bulge = -0.5;
        }
        let x: Vec<f64> = intersections(&spec.curve(), &wall).iter().map(|p| p.x).collect();
        assert_eq!(x.len(), 2, "{x:?}");
        let grid = ed.model.add_grid(&spec).unwrap();
        ed.reload().unwrap();
        let tool = DimTool::new(DimMode::Linear);
        let picked: Vec<DimRef> = x.iter().map(|&x| tool.pick_grid(&ed, v2(x, 0.02), 0.3).expect("found").0).collect();
        let measured = |ed: &Editor, r: &DimRef| ed.model.dim_ref_point(r).unwrap().expect("measured to").0;
        for (r, x) in picked.iter().zip(&x) {
            assert!((measured(&ed, r) - x).abs() < 1e-6, "{r:?} at {x}");
        }
        // the grid moved along the wall: each reference follows its own crossing
        (spec.a.0, spec.b.0) = (spec.a.0 + 0.5, spec.b.0 + 0.5);
        ed.model.update_grid(grid, &spec).unwrap();
        for (r, x) in picked.iter().zip(&x) {
            assert!((measured(&ed, r) - x - 0.5).abs() < 1e-6, "{r:?} at {x}");
        }
    }

    #[test]
    fn grid_lines_are_references_of_a_chain() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (10.0, 0.0)), ((0.0, 8.0), (10.0, 8.0))]);
        for (n, x) in [("1", 0.0), ("2", 6.0), ("3", 10.0)] {
            ed.model.add_grid(&ddc_model::GridSpec::line(n, (x, -1.0), (x, 9.0))).unwrap();
        }
        ed.reload().unwrap();
        let mut t = DimTool::new(DimMode::Linear);
        // the second click lies nearer to the other wall: the chain keeps to the first one
        for (x, y) in [(0.0, -0.7), (6.0, 7.0), (10.0, -0.7)] {
            assert!(matches!(t.click(&mut ed, v2(x, y), 0.1), DimOut::Nothing));
        }
        assert_eq!(t.refs.iter().map(|r| (r.1.x, r.1.y)).collect::<Vec<_>>(), [(0.0, 0.0), (6.0, 0.0), (10.0, 0.0)]);
        assert!(matches!(t.click(&mut ed, v2(3.0, -1.6), 0.1), DimOut::Done(2)));
        let mut v: Vec<f64> = ed.model.dims(ed.level).unwrap().iter().map(|d| (d.geom.value() * 1e6).round() / 1e6).collect();
        v.sort_by(f64::total_cmp);
        assert_eq!(v, [4.0, 6.0]);
    }

    fn grid(ed: &mut Editor, name: &str, a: (f64, f64), b: (f64, f64)) {
        ed.model.add_grid(&ddc_model::GridSpec::line(name, a, b)).unwrap();
    }

    #[test]
    fn a_click_beside_a_grid_that_adds_nothing_places_the_chain() {
        // on a grid line along the chain, and on one that is a reference already
        for at in [(3.0, -1.55), (0.05, -2.0)] {
            let mut ed = Editor::new_in_memory().unwrap();
            walls(&mut ed, &[((0.0, 0.0), (10.0, 0.0))]);
            grid(&mut ed, "1", (0.0, -3.0), (0.0, 9.0));
            grid(&mut ed, "2", (6.0, -3.0), (6.0, 9.0));
            grid(&mut ed, "A", (-1.0, -1.5), (11.0, -1.5));
            ed.reload().unwrap();
            let mut t = DimTool::new(DimMode::Linear);
            for x in [0.0, 6.0] {
                assert!(matches!(t.click(&mut ed, v2(x, -0.7), 0.1), DimOut::Nothing));
            }
            assert!(matches!(t.click(&mut ed, v2(at.0, at.1), 0.1), DimOut::Done(1)), "{at:?}");
            let ds = ed.model.dims(ed.level).unwrap();
            assert!((ds[0].geom.value() - 6.0).abs() < 1e-9);
        }
    }

    #[test]
    fn a_far_wall_does_not_hold_a_grid_line() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((20.0, 0.0), (30.0, 0.0))]);
        grid(&mut ed, "1", (0.0, -1.0), (0.0, 9.0));
        ed.reload().unwrap();
        let mut t = DimTool::new(DimMode::Linear);
        let DimOut::Error(why) = t.click(&mut ed, v2(0.0, 4.0), 0.1) else {
            panic!("the grid line was taken");
        };
        assert!(t.refs.is_empty());
        assert_eq!(why, crate::tr("edit_panels.dim.no_wall", &[]));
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

    /// Three pieces of 100 mm in one line at 1:100: every figure has a place of its own, and it is
    /// picked and dragged from there.
    #[test]
    fn figures_of_short_pieces_stand_apart_and_are_picked_where_they_stand() {
        let mut ed = Editor::new_in_memory().unwrap();
        let lv = ed.level;
        for k in 0..3 {
            let x = f64::from(k) * 0.1;
            let mut s = spec(lv, DimKind::Linear, vec![DimRef::Point((x, 0.0)), DimRef::Point((x + 0.1, 0.0))], 1.0);
            s.dir = (1.0, 0.0);
            s.side = -1.0;
            add(&mut ed, s);
        }
        let (ds, at) = (ed.dims_on(lv).unwrap(), spots(&ed, lv, Some(100.0)));
        let len = len_fn(&ed);
        let boxes: Vec<(i64, V2, f64)> = ds
            .iter()
            .zip(at.iter())
            .map(|(d, s)| {
                let pr = moved_label(prims_of(&ed, d, &d.geom, &len, Some(100.0)), s.by);
                let label = pr.into_iter().find_map(|x| if let Prim::Label(c, t) = x { Some((c, t)) } else { None });
                let (c, t) = label.unwrap();
                (d.id, c, ddc_io::sheets::text_width(&t, 2.5) * 0.1)
            })
            .collect();
        for (i, a) in boxes.iter().enumerate() {
            for b in &boxes[i + 1..] {
                let apart = (a.1.x - b.1.x).abs() >= (a.2 + b.2) / 2.0 - 1e-9 || (a.1.y - b.1.y).abs() >= 0.2 - 1e-9;
                assert!(apart, "{a:?} covers {b:?}");
            }
        }
        let (id, c, _) = boxes[1];
        assert_ne!(at[1].by, v2(0.0, 0.0));
        assert_eq!(hit_in(&ed, lv, c, 0.01, Some(100.0)), Some((id, Part::Label)));
        let mut s = DimSel { scale: Some(100.0), ..DimSel::default() };
        assert!(s.press(&mut ed, c, 0.01, false));
        assert!(s.text);
        let steps = ed.undo_len();
        assert_eq!(s.release(&mut ed), Ok(false), "a click moves nothing");
        assert_eq!(ed.undo_len(), steps);
        assert!(s.press(&mut ed, c, 0.01, false));
        let to = c + v2(1.0, -1.0);
        s.moved(to);
        let g = shown(&s.current(&ed).unwrap(), &s);
        let label = prims(&g, &len).into_iter().find_map(|x| if let Prim::Label(c, _) = x { Some(c) } else { None });
        let from = prims(&ds[1].geom, &len).into_iter().find_map(|x| if let Prim::Label(c, _) = x { Some(c) } else { None });
        let went = label.unwrap() - from.unwrap();
        assert!((went - (at[1].by + v2(1.0, -1.0))).len() < 1e-9, "the figure stays under the pointer");
    }

    /// The chains of a level stand outside the house in even rows, the whole size outermost, by
    /// their distance on paper: at 1:50 they are half as far as at 1:100. The house may be turned.
    #[test]
    fn automatic_chains_stand_outside_the_walls_in_even_rows() {
        for turn in [0.0f64, 30.0] {
            let mut ed = Editor::new_in_memory().unwrap();
            let lv = ed.level;
            let (s, c) = turn.to_radians().sin_cos();
            let at = |x: f64, y: f64| (x * c - y * s, x * s + y * c);
            let corners = [at(0.0, 0.0), at(10.0, 0.0), at(10.0, 8.0), at(0.0, 8.0)];
            let mut lines: Vec<_> = (0..4).map(|k| (corners[k], corners[(k + 1) % 4])).collect();
            lines.push((at(6.0, 0.0), at(6.0, 8.0)));
            walls(&mut ed, &lines);
            let ids: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
            for w in ids.iter().copied() {
                let o = ddc_model::OpeningSpec { along: 3.0, width: 1.0, sill: 0.0, height: 2.1, kind: "door".into() };
                ed.run_op(OpFn(Arc::new(move |m| m.add_opening(w, &o).map(|_| ())))).unwrap();
            }
            ed.run_op(OpFn(Arc::new(move |m| m.dimension_level(lv).map(|_| ())))).unwrap();
            let rows = |ed: &Editor, scale: Option<f64>| {
                // by the side the line stands on: how far out of the house, and the size
                let mut by: std::collections::BTreeMap<(i64, i64), Vec<(f64, f64)>> = Default::default();
                let mut inner = vec![];
                for d in ed.dims_at(lv, scale).unwrap().iter() {
                    let ddc_model::DimGeom::Linear(l) = &d.geom else { panic!("{d:?}") };
                    let house = corners.iter().map(|q| v2(q.0, q.1).dot(l.n)).fold(f64::NEG_INFINITY, f64::max);
                    if l.base.dot(l.n) < house {
                        inner.push((l.base - v2(at(6.0, 0.0).0, at(6.0, 0.0).1)).dot(l.n));
                        continue;
                    }
                    let side = ((l.n.x * 1e3).round() as i64, (l.n.y * 1e3).round() as i64);
                    by.entry(side).or_default().push((l.base.dot(l.n) - house, l.value()));
                }
                (by, inner)
            };
            let (by, inner) = rows(&ed, None);
            assert_eq!(by.len(), 4, "{by:?}");
            for v in by.values() {
                let mut at: Vec<f64> = v.iter().map(|x| x.0).collect();
                at.sort_by(f64::total_cmp);
                at.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
                assert!(at.len() >= 2 && at[0] > 0.5, "{turn}: {at:?}");
                let step = at[1] - at[0];
                assert!(step > 0.5 && at.windows(2).all(|w| (w[1] - w[0] - step).abs() < 1e-6), "{turn}: {at:?}");
                let whole = v.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
                assert!((whole.0 - at[at.len() - 1]).abs() < 1e-6, "{turn}: {v:?}");
            }
            assert!(!inner.is_empty() && inner.iter().all(|d| *d > 0.5), "{turn}: {inner:?}");
            let gap = |r: &std::collections::BTreeMap<(i64, i64), Vec<(f64, f64)>>| {
                let v = r.values().next().unwrap();
                let lo = v.iter().map(|x| x.0).fold(f64::INFINITY, f64::min);
                v.iter().map(|x| x.0).fold(f64::NEG_INFINITY, f64::max) - lo
            };
            let near = rows(&ed, Some(50.0)).0;
            assert!((gap(&near) * 2.0 - gap(&by)).abs() < 1e-6, "{turn}");
            // a line is picked where it stands, and a pull keeps its row
            let d = ed.dims_on(lv).unwrap().iter().find(|d| d.spec.tier == 1).unwrap().clone();
            let ddc_model::DimGeom::Linear(l) = &d.geom else { unreachable!() };
            let (a, b) = l.line(0.0);
            let q = a + (b - a) * 0.1;
            assert_eq!(hit(&ed, q, 0.02).map(|h| h.0), Some(d.id));
            let mut sel = DimSel::default();
            assert!(sel.press(&mut ed, q, 0.02, false));
            sel.moved(q + l.n * 0.4);
            assert_eq!(sel.release(&mut ed), Ok(true));
            let after = ed.dims_on(lv).unwrap().iter().find(|x| x.id == d.id).unwrap().clone();
            let ddc_model::DimGeom::Linear(m) = &after.geom else { unreachable!() };
            assert!(((m.base - l.base).dot(l.n) - 0.4).abs() < 1e-6, "{turn}: {after:?}");
        }
    }

    /// An L-shaped house: each of its six sides has its own even rows outside the house, also the
    /// two sides of the inner corner.
    #[test]
    fn automatic_chains_go_round_an_l_shaped_house() {
        for turn in [0.0f64, 30.0] {
            let mut ed = Editor::new_in_memory().unwrap();
            let lv = ed.level;
            let (s, c) = turn.to_radians().sin_cos();
            let at = |x: f64, y: f64| (x * c - y * s, x * s + y * c);
            let corners = [(0.0, 0.0), (10.0, 0.0), (10.0, 4.0), (4.0, 4.0), (4.0, 9.0), (0.0, 9.0)].map(|p| at(p.0, p.1));
            let sides: Vec<_> = (0..6).map(|k| (corners[k], corners[(k + 1) % 6])).collect();
            walls(&mut ed, &sides);
            let ids: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
            for w in ids {
                let o = ddc_model::OpeningSpec { along: 1.5, width: 1.0, sill: 0.0, height: 2.1, kind: "door".into() };
                ed.run_op(OpFn(Arc::new(move |m| m.add_opening(w, &o).map(|_| ())))).unwrap();
            }
            ed.run_op(OpFn(Arc::new(move |m| m.dimension_level(lv).map(|_| ())))).unwrap();
            let ring = corners.map(|q| v2(q.0, q.1));
            // by side: how far out of it a line stands, and the size
            let mut by: Vec<Vec<(f64, f64)>> = vec![vec![]; 6];
            for d in ed.dims_on(lv).unwrap().iter() {
                let ddc_model::DimGeom::Linear(l) = &d.geom else { panic!("{d:?}") };
                let (a, b) = l.line(0.0);
                for k in [0.25, 0.5, 0.75] {
                    assert!(!crate::selection::inside_poly(a + (b - a) * k, &ring), "{turn}: over the house: {d:?}");
                }
                let out = |k: usize| {
                    let u = ring[(k + 1) % 6] - ring[k];
                    let faces = (v2(u.y, -u.x) * (1.0 / u.len()) - l.n).len() < 1e-6;
                    Some((l.base - ring[k]).dot(l.n)).filter(|o| faces && *o > 0.0)
                };
                let near = (0..6).filter_map(|k| Some((k, out(k)?))).min_by(|a, b| a.1.total_cmp(&b.1));
                let (k, o) = near.expect("faces out of a side");
                by[k].push((o, l.value()));
            }
            for (k, v) in by.iter().enumerate() {
                let mut at: Vec<f64> = v.iter().map(|x| x.0).collect();
                at.sort_by(f64::total_cmp);
                at.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
                assert!(at.len() >= 2 && at[0] > 0.5, "{turn}, side {k}: {v:?}");
                let step = at[1] - at[0];
                assert!(step > 0.5 && at.windows(2).all(|w| (w[1] - w[0] - step).abs() < 1e-6), "{turn}, side {k}: {at:?}");
                let whole = v.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
                let long = (ring[(k + 1) % 6] - ring[k]).len();
                assert!((whole.0 - at[at.len() - 1]).abs() < 1e-6 && (whole.1 - long).abs() < 0.5, "{turn}, side {k}: {v:?}");
            }
        }
    }

    /// The chain of a picked wall: the openings first, the whole wall one row further, both by
    /// their distance on paper from the outer face.
    #[test]
    fn a_chain_along_a_wall_stands_in_rows_of_the_sheet() {
        let mut ed = Editor::new_in_memory().unwrap();
        let lv = ed.level;
        walls(
            &mut ed,
            &[((0.0, 0.0), (10.0, 0.0)), ((10.0, 0.0), (10.0, 8.0)), ((10.0, 8.0), (0.0, 8.0)), ((0.0, 8.0), (0.0, 0.0))],
        );
        let w = ed.walls[0].id;
        let o = ddc_model::OpeningSpec { along: 3.0, width: 1.0, sill: 0.0, height: 2.1, kind: "door".into() };
        ed.run_op(OpFn(Arc::new(move |m| m.add_opening(w, &o).map(|_| ())))).unwrap();
        ed.run_op(OpFn(Arc::new(move |m| m.auto_dimension_chain(lv, &[w]).map(|_| ())))).unwrap();
        let (first, step) = ddc_io::sheets::dim_rows(&crate::sheet_view::project_standard(&ed.model).unwrap_or_default());
        assert!(first > 0.0 && step > 0.0);
        let bare = ed.model.dims(lv).unwrap();
        for scale in [100.0, 50.0] {
            let ds = ed.dims_at(lv, Some(scale)).unwrap();
            assert_eq!(ds.len(), 4, "three pieces and the whole wall: {ds:?}");
            for (d, face) in ds.iter().zip(&bare) {
                let (ddc_model::DimGeom::Linear(l), ddc_model::DimGeom::Linear(f)) = (&d.geom, &face.geom) else { panic!("{d:?}") };
                assert!(l.n.y < -0.5, "outside the house: {d:?}");
                let row = if l.value() > 9.0 { 1.0 } else { 0.0 };
                let want = (first + step * row) * scale / 1000.0;
                assert!(((l.base - f.base).dot(l.n) - want).abs() < 1e-6, "1:{scale}, row {row}: {d:?}");
            }
        }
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

    /// Tab turns the radius tool to the length of the arc: that of the outer face, outside the wall,
    /// and the wall moved takes it along.
    #[test]
    fn the_radius_tool_measures_the_length_of_an_arc_after_tab() {
        use ddc_model::{DimGeom, WallSpec};
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let wall_type = ed.current_type().expect("type").id;
        for (a, b) in [((15.0, 0.0), (5.0, 0.0)), ((20.0, 0.0), (30.0, 0.0))] {
            let s = WallSpec { a, b, level: ed.level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
            ed.model.add_arc_wall(&s, 1.0).unwrap();
        }
        ed.reload().unwrap();
        let mut t = DimTool::new(DimMode::Radial);
        t.tab();
        assert_eq!(t.step(), "arc");
        match t.click(&mut ed, v2(2.0, 0.0), 0.15) {
            DimOut::Error(e) => assert_eq!(e, crate::tr("hint.dim_radial.arc", &[])),
            _ => panic!("a straight wall has no arc"),
        }
        for w in ed.walls.clone().iter().filter(|w| w.bulge != 0.0) {
            let ax = ddc_geom::arc::ArcAxis::new(w.a, w.b, w.bulge, ddc_geom::Tol::default()).unwrap();
            let before = ed.model.dims(ed.level).unwrap().len();
            assert!(matches!(t.click(&mut ed, ax.point_at(ax.length() / 2.0), 0.15), DimOut::Done(1)));
            let d = ed.model.dims(ed.level).unwrap().last().unwrap().clone();
            assert_eq!((d.spec.kind, ed.model.dims(ed.level).unwrap().len()), (DimKind::ArcLength, before + 1));
            let DimGeom::Arc { radius, value, .. } = d.geom else { panic!("{:?}", d.geom) };
            assert!(radius > ax.radius + 0.01, "the outer face");
            assert!((value - ax.length() * radius / ax.radius).abs() < 1e-6, "{value}");
            let shown = ed.dims_on(ed.level).unwrap().iter().find(|x| x.id == d.id).unwrap().geom.clone();
            let DimGeom::Arc { radius: out, .. } = shown else { panic!("{shown:?}") };
            assert!(out > radius + 0.1, "set out from the wall");
        }
        t.tab();
        assert_eq!(t.step(), "first");
    }

    /// The radius belongs to the face on the side of the click, not always to the same one.
    #[test]
    fn a_radius_takes_the_face_on_the_side_of_the_click() {
        use ddc_model::WallSpec;
        let mut ed = Editor::new_in_memory().unwrap();
        let wall_type = ed.current_type().expect("type").id;
        let s = WallSpec { a: (15.0, 0.0), b: (5.0, 0.0), level: ed.level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        ed.model.add_arc_wall(&s, 1.0).unwrap();
        ed.reload().unwrap();
        let w = ed.walls[0].clone();
        let ax = ddc_geom::arc::ArcAxis::new(w.a, w.b, w.bulge, ddc_geom::Tol::default()).unwrap();
        let top = ax.point_at(ax.length() / 2.0);
        let out = (top - ax.center) * (1.0 / ax.radius);
        let mut read = vec![];
        for by in [-0.05, 0.05] {
            let mut t = DimTool::new(DimMode::Radial);
            assert!(matches!(t.click(&mut ed, top + out * by, 0.15), DimOut::Done(1)));
            read.push(ed.model.dims(ed.level).unwrap().last().unwrap().geom.value());
        }
        assert!(read[0] < ax.radius - 0.01, "inner face: {read:?}");
        assert!(read[1] > ax.radius + 0.01, "outer face: {read:?}");
    }

    /// Edges of a door are references of a chain: end of wall, door, end of wall.
    #[test]
    fn a_chain_takes_the_edges_of_a_door() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (6.0, 0.0))]);
        let wall = ed.walls[0].id;
        let door = ddc_model::OpeningSpec { along: 2.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
        ed.model.add_opening(wall, &door).unwrap();
        ed.reload().unwrap();
        let mut t = DimTool::new(DimMode::Linear);
        for x in [0.05, 2.1, 2.8, 5.95] {
            assert!(matches!(t.click(&mut ed, v2(x, 0.05), 0.15), DimOut::Nothing));
        }
        assert!(matches!(t.click(&mut ed, v2(3.0, 2.0), 0.15), DimOut::Done(3)));
        let ds = ed.model.dims(ed.level).unwrap();
        let mut v: Vec<i64> = ds.iter().map(|d| (d.geom.value() * 1000.0).round() as i64).collect();
        v.sort_unstable();
        assert_eq!(v, [900, 2000, 3100]);
    }

    /// Esc takes back one pick at a time and leaves the tool only when none is left.
    #[test]
    fn escape_takes_back_the_last_reference_only() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (0.0, 4.0)), ((3.0, 0.0), (3.0, 4.0)), ((7.0, 0.0), (7.0, 4.0))]);
        let mut t = DimTool::new(DimMode::Linear);
        t.attach = Attach::Axis;
        for x in [0.0, 3.0, 7.0] {
            let _ = t.click(&mut ed, v2(x, 0.3), 0.1);
        }
        assert!(matches!(t.escape(), DimOut::Nothing));
        assert_eq!(t.refs.len(), 2, "one wrong pick does not cost the whole chain");
        assert!(matches!(t.click(&mut ed, v2(3.5, -1.0), 0.1), DimOut::Done(1)));
        assert!(matches!(t.escape(), DimOut::Exit));
    }

    /// A second wall that gives no angle is refused in words and the first pick stays.
    #[test]
    fn an_angle_keeps_its_first_wall_when_the_second_gives_none() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0)), ((0.0, 3.0), (4.0, 3.0)), ((0.0, 0.0), (0.0, 3.0))]);
        let said = |o: DimOut| match o {
            DimOut::Error(e) => e,
            _ => panic!("expected a refusal"),
        };
        let mut t = DimTool::new(DimMode::Angular);
        assert_eq!(said(t.click(&mut ed, v2(9.0, 9.0), 0.1)), crate::tr("hint.dim_angular.first", &[]));
        assert!(matches!(t.click(&mut ed, v2(2.0, 0.0), 0.1), DimOut::Nothing));
        assert_eq!(said(t.click(&mut ed, v2(2.5, 0.0), 0.1)), crate::tr("hint.dim_angular.next", &[]));
        assert_eq!(said(t.click(&mut ed, v2(2.0, 3.0), 0.1)), crate::tr("edit_panels.dim.angle_lines", &[]));
        assert_eq!(t.refs.len(), 1);
        assert!(matches!(t.click(&mut ed, v2(0.0, 1.5), 0.1), DimOut::Done(1)));
    }

    /// The number on screen is the number on the sheet.
    #[test]
    fn elevations_and_angles_read_as_printed() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (4.0, 0.0))]);
        let wall = ed.walls[0].id;
        let top = ed.walls[0].height;
        let refs = vec![DimRef::WallLevel { wall, top: true }, DimRef::Point((1.0, 1.0))];
        let s = spec(ed.level, DimKind::Spot, refs, 0.0);
        add(&mut ed, s);
        let d = ed.model.dims(ed.level).unwrap().remove(0);
        let len = len_fn(&ed);
        let label = prims_of(&ed, &d, &d.geom, &len, None)
            .into_iter()
            .find_map(|x| match x {
                Prim::Label(_, s) => Some(s),
                _ => None,
            })
            .expect("a label");
        assert_eq!(label.replace(',', "."), format!("+{:.3}", d.geom.value()), "wall top {top}");
        assert_eq!(deg_text(53.130102354).replace(',', "."), "53.13\u{b0}");
        assert_eq!(deg_text(90.0), "90\u{b0}");
    }

    /// The finer fraction of the settings is for fields: a dimension reads as it is printed.
    #[test]
    fn a_dimension_in_feet_has_the_fraction_of_the_sheet() {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.tool.units = crate::units::Units::Imperial;
        let m = 0.0254 * (30.0 + 1.0 / 64.0 + 0.25);
        let shown = len_fn(&ed)(m);
        assert_eq!(shown, "2'-6 1/4\"");
        assert_eq!(shown, ddc_io::sheets::format_length(m, ddc_io::sheets::LengthUnits::Imperial));
        assert_ne!(shown, crate::units::format_length_den(m, crate::units::Units::Imperial, 64));
    }

    /// A wall at a slant reads its own length, not its shadow on an axis.
    #[test]
    fn a_slanted_wall_is_measured_along_itself() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (3.0, 4.0))]);
        let mut t = DimTool::new(DimMode::Linear);
        for p in [v2(0.0, 0.0), v2(3.0, 4.0)] {
            assert!(matches!(t.click(&mut ed, p, 0.15), DimOut::Nothing));
        }
        assert!(matches!(t.click(&mut ed, v2(0.0, 4.0), 0.15), DimOut::Done(1)));
        let d = ed.model.dims(ed.level).unwrap().remove(0);
        assert!((d.geom.value() - 5.0).abs() < 1e-6, "{}", d.geom.value());
    }

    /// A grid crossing a slanted wall is measured along the wall too.
    #[test]
    fn a_grid_crossing_a_slanted_wall_is_measured_along_it() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((0.0, 0.0), (3.0, 4.0))]);
        grid(&mut ed, "1", (4.2, 0.6), (-0.6, 4.2));
        ed.reload().unwrap();
        let mut t = DimTool::new(DimMode::Linear);
        t.attach = Attach::Axis;
        for p in [v2(0.0, 0.0), v2(3.0, 1.5)] {
            assert!(matches!(t.click(&mut ed, p, 0.15), DimOut::Nothing));
        }
        assert!(matches!(t.click(&mut ed, v2(0.0, 6.0), 0.15), DimOut::Done(1)));
        let d = ed.model.dims(ed.level).unwrap().remove(0);
        assert!((d.geom.value() - 3.0).abs() < 1e-6, "{}", d.geom.value());
    }

    /// Crossings of one slanted grid line are measured along the grid.
    #[test]
    fn crossings_of_a_slanted_grid_read_the_distance_along_it() {
        let mut ed = Editor::new_in_memory().unwrap();
        walls(&mut ed, &[((-0.4, 2.8), (2.8, 0.4)), ((2.6, 6.8), (5.8, 4.4))]);
        grid(&mut ed, "1", (0.0, 0.0), (6.0, 8.0));
        ed.reload().unwrap();
        let grid = ed.model.grids().unwrap()[0].id;
        let ids: Vec<i64> = ed.walls.iter().map(|w| w.id).collect();
        let mut t = DimTool::new(DimMode::Linear);
        for wall in ids {
            let r = DimRef::GridAt { grid, wall, side: 0 };
            let p = ed.model.dim_ref_point(&r).unwrap().unwrap();
            t.add_ref(&ed.model, r, v2(p.0, p.1));
        }
        assert!(matches!(t.click(&mut ed, v2(6.0, 0.0), 0.15), DimOut::Done(1)));
        let d = ed.model.dims(ed.level).unwrap().remove(0);
        assert!((d.geom.value() - 5.0).abs() < 1e-6, "{}", d.geom.value());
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
            ..Default::default()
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
