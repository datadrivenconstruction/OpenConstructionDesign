// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Door/Window tool without UI: cursor over a wall -> snapped position along the axis,
//! checks (outside the wall, above the wall, overlap), plan symbol.

use crate::snap::{closest_on_segment, dot};
use crate::units::Units;
use crate::wall_tool::{Event, Key};
use ddc_geom::detail::opening::{DoorType, Placement};
use ddc_geom::detail::plan::{door_symbol, PlanPrim};
use ddc_geom::detail::rules::DetailRules;
use ddc_geom::arc::ArcAxis;
use ddc_geom::{v2, Tol, V2};
use std::fmt;
use std::sync::Arc;

/// Position comparison tolerance, m.
const EPS: f64 = 1e-9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Door,
    Window,
    /// Empty opening: no infill.
    Void,
}

impl Kind {
    pub fn model_name(self) -> &'static str {
        match self {
            Kind::Door => "door",
            Kind::Window => "window",
            Kind::Void => "void",
        }
    }

    pub fn from_model(s: &str) -> Self {
        match s {
            "door" => Kind::Door,
            "void" => Kind::Void,
            _ => Kind::Window,
        }
    }
}

/// Parameters of the opening being placed, m.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpeningType {
    pub kind: Kind,
    pub width: f64,
    pub height: f64,
    pub sill: f64,
    /// Door/window type (`comp_type` id) the fill is typed from: its family gives the next
    /// placed fill, its sizes match this one unless edited. `None`: the generated family.
    pub like: Option<i64>,
}

impl OpeningType {
    /// A default size in feet and inches is a round one: door 3'-0" x 7'-0", window
    /// 4'-0" x 4'-8" on a 3'-0" sill. Any other size stays.
    pub fn for_units(self, u: crate::units::Units) -> Self {
        const IN: f64 = 0.0254;
        if u != crate::units::Units::Imperial {
            return self;
        }
        let (width, height, sill) = if self == Self::door() {
            (36.0, 84.0, 0.0)
        } else if self == Self::window() {
            (48.0, 56.0, 36.0)
        } else if self == Self::void() {
            (40.0, 84.0, 0.0)
        } else {
            return self;
        };
        Self { width: width * IN, height: height * IN, sill: sill * IN, ..self }
    }

    pub fn door() -> Self {
        Self {
            kind: Kind::Door,
            width: 0.9,
            height: 2.1,
            sill: 0.0,
            like: None,
        }
    }

    pub fn window() -> Self {
        Self {
            kind: Kind::Window,
            width: 1.2,
            height: 1.4,
            sill: 0.9,
            like: None,
        }
    }

    pub fn void() -> Self {
        Self {
            kind: Kind::Void,
            width: 1.0,
            height: 2.1,
            sill: 0.0,
            like: None,
        }
    }
}

/// Host wall: axis a→b, height, half thickness.
#[derive(Clone, Debug, PartialEq)]
pub struct HostWall {
    pub id: i64,
    pub a: V2,
    pub b: V2,
    pub height: f64,
    pub half: f64,
    /// Highest point of the wall's top: `height` unless a gable or roof line rises above it.
    pub peak: f64,
    /// Its sloped top line (position along the axis, height above the bottom).
    pub top: Option<Arc<[(f64, f64)]>>,
    /// A roof made that line and may leave the wall standing over an opening: the model decides.
    pub roofed: bool,
    /// Middle of the body from the axis along the left normal; 0 for a centred wall.
    pub mid: f64,
    /// Axis length along the arc: the opening's `along` is measured along it, as in the model.
    pub run: f64,
    /// Curvature of the axis; 0 is straight.
    pub bulge: f64,
}

impl HostWall {
    pub fn len(&self) -> f64 {
        self.run
    }

    /// The lowest point of the wall top over an opening, as the model takes it.
    pub fn low(&self, along: f64, width: f64) -> f64 {
        let m = self.margin(width);
        let min = |t: &Arc<[(f64, f64)]>| ddc_geom::top::min_height(t, along - m, along + width + m);
        self.top.as_ref().map_or(self.peak, min)
    }

    /// How high an opening may reach there without asking the model.
    fn limit(&self, along: f64, width: f64) -> f64 {
        if self.roofed { self.peak } else { self.low(along, width) }
    }

    /// Chord length per unit of axis length; 1 for a straight wall.
    fn chord_per_run(&self) -> f64 {
        let c = (self.b - self.a).len();
        if self.run > EPS && c > EPS {
            c / self.run
        } else {
            1.0
        }
    }

    pub(crate) fn arc(&self) -> Option<ArcAxis> {
        (self.bulge != 0.0).then(|| ArcAxis::new(self.a, self.b, self.bulge, Tol::default()).ok()).flatten()
    }

    /// The straight wall an opening at `along` stands in: a straight wall is its own, an arc
    /// wall gives the chord at the opening's middle. The hole is cut square to the same chord.
    pub fn flat(&self, along: f64, width: f64) -> HostWall {
        match self.arc() {
            Some(ax) => {
                let (a, b) = ax.opening_axis(along, width);
                HostWall { a, b, bulge: 0.0, ..self.clone() }
            }
            None => self.clone(),
        }
    }

    /// Wall length the hole needs beyond the opening on each side: on an arc its parallel sides
    /// reach further along the wall at the inner face, in a straight wall nothing.
    pub fn margin(&self, width: f64) -> f64 {
        self.arc().map_or(0.0, |ax| ax.opening_margin(width, self.mid - self.half, self.mid + self.half))
    }

    /// The nearest point of the axis and its position along it.
    pub fn nearest(&self, p: V2) -> (V2, f64) {
        match self.arc() {
            Some(ax) => {
                let s = ax.param_of(p).clamp(0.0, self.run);
                (ax.point_at(s), s)
            }
            None => {
                let q = closest_on_segment(p, self.a, self.b).0;
                (q, self.along_of(q))
            }
        }
    }

    /// Distance from `p` to the body (negative inside it) and the position along the axis.
    pub(crate) fn reach(&self, p: V2) -> (f64, f64) {
        let (q, s) = self.nearest(p);
        let n = match self.arc() {
            Some(ax) => {
                let t = ax.tangent_at(s);
                v2(-t.y, t.x)
            }
            None => self.normal(),
        };
        ((q + n * self.mid - p).len() - self.half, s)
    }

    /// Position along the axis (from a) for a plan point.
    pub fn along_of(&self, p: V2) -> f64 {
        if let Some(ax) = self.arc() {
            return ax.param_of(p);
        }
        dot(p - self.a, self.dir()) / self.chord_per_run()
    }

    pub fn dir(&self) -> V2 {
        let l = (self.b - self.a).len();
        if l > EPS {
            (self.b - self.a) * (1.0 / l)
        } else {
            v2(1.0, 0.0)
        }
    }

    /// Left normal to the axis.
    pub fn normal(&self) -> V2 {
        let d = self.dir();
        v2(-d.y, d.x)
    }

    /// Point: `s` along the axis from a, `o` along the normal.
    pub fn at(&self, s: f64, o: f64) -> V2 {
        self.a + self.dir() * (s * self.chord_per_run()) + self.normal() * o
    }
}

/// Nearest empty opening along the ray, if closer than `nearer_than`: it has no body (you can
/// see through it), so picking uses the opening volume. Returns the opening's scene element.
pub fn void_under_ray(
    ed: &crate::editor::Editor,
    o: [f64; 3],
    d: [f64; 3],
    nearer_than: f64,
) -> Option<u32> {
    let mut best: Option<(f64, u32)> = None;
    for (k, op) in ed.openings.iter().enumerate() {
        if op.kind != Kind::Void {
            continue;
        }
        let Some((w, op)) = ed.opening_stand(op) else {
            continue;
        };
        let (p, v) = (v2(o[0], o[1]) - w.a, v2(d[0], d[1]));
        let (dir, nor, c) = (w.dir(), w.normal(), w.chord_per_run());
        let slabs = [
            (
                dot(p, dir),
                dot(v, dir),
                op.along * c,
                (op.along + op.width) * c,
            ),
            (dot(p, nor), dot(v, nor), -w.half, w.half),
            (o[2], d[2], op.sill, op.sill + op.height),
        ];
        let (mut t0, mut t1) = (0.0f64, f64::INFINITY);
        for (at, step, lo, hi) in slabs {
            if step.abs() < 1e-12 {
                if at < lo || at > hi {
                    t1 = -1.0;
                }
                continue;
            }
            let (a, b) = ((lo - at) / step, (hi - at) / step);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
        }
        if t0 <= t1 && t0 < nearer_than && best.is_none_or(|b| t0 < b.0) {
            best = Some((t0, (ed.walls.len() + k) as u32));
        }
    }
    best.map(|b| b.1)
}

/// 3D click: an empty opening in front of the hit body takes the selection.
pub fn void_click(
    ed: &crate::editor::Editor,
    view: &mut crate::viewport::Viewport,
    click: Option<Option<u32>>,
) -> Option<Option<u32>> {
    let (Some(_), Some((o, d))) = (click, view.click_ray) else {
        return click;
    };
    let wide = |v: [f32; 3]| v.map(f64::from);
    let hit_at = view.selected.map_or(f64::INFINITY, |h| f64::from(h.t));
    match void_under_ray(ed, wide(o), wide(d), hit_at) {
        Some(el) => {
            view.selected = None;
            view.highlight_one(Some((el, el + 1)));
            Some(Some(el))
        }
        None => click,
    }
}

/// Existing opening (from the model) and its side/hinges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub id: i64,
    pub wall: i64,
    pub along: f64,
    pub width: f64,
    pub sill: f64,
    pub height: f64,
    pub kind: Kind,
    pub flip: Flip,
}

/// Swing side (Space) and hinge side (F).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flip {
    pub side: bool,
    pub hinge: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AlongSnap {
    Center,
    FromStart(f64),
    FromEnd(f64),
    Grid,
    Typed,
}

impl AlongSnap {
    pub fn label(self) -> String {
        self.label_in(crate::ui_is_ru(), crate::units::active_units())
    }

    pub fn label_in(self, ru: bool, u: Units) -> String {
        let at = |k: &str, o: f64| {
            crate::tr_lang(ru, k, &[("o", &crate::unit_text::len(o, ru, u))])
        };
        match self {
            AlongSnap::Center => crate::tr_lang(ru, "sketch_edit.along_center", &[]),
            AlongSnap::FromStart(o) => at("sketch_edit.along_start", o),
            AlongSnap::FromEnd(o) => at("sketch_edit.along_end", o),
            AlongSnap::Grid => crate::tr_lang(ru, "sketch_edit.along_grid", &[]),
            AlongSnap::Typed => crate::tr_lang(ru, "sketch_edit.along_typed", &[]),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlaceError {
    NoWall,
    NonPositive,
    Outside { len: f64, from: f64, to: f64 },
    TooTall { top: f64, height: f64 },
    Overlap { other: i64 },
    /// Wall `wall` stands against this one where the opening would be.
    Butts { wall: i64 },
    /// A wall edit after which hosted opening `opening` no longer fits (`err` says how).
    Hosts { opening: i64, err: Box<PlaceError> },
}

impl PlaceError {
    /// Error text in the UI language; lengths in project units.
    pub fn text(&self, ru: bool, u: Units) -> String {
        let l = |m: f64| crate::unit_text::len(m, ru, u);
        match self {
            PlaceError::NoWall => crate::tr_lang(ru, "sketch_edit.pe_nowall", &[]),
            PlaceError::NonPositive => crate::tr_lang(ru, "sketch_edit.pe_nonpos", &[]),
            PlaceError::Outside { len, from, to } => crate::tr_lang(
                ru,
                "sketch_edit.pe_outside",
                &[
                    ("wall", &format!("{}…{}", l(0.0), l(*len))),
                    ("need", &format!("{}…{}", l(*from), l(*to))),
                ],
            ),
            PlaceError::TooTall { top, height } => {
                crate::tr_lang(ru, "sketch_edit.pe_tall", &[("top", &l(*top)), ("h", &l(*height))])
            }
            PlaceError::Overlap { other } => {
                crate::tr_lang(ru, "sketch_edit.pe_overlap", &[("other", &other.to_string())])
            }
            PlaceError::Butts { wall } => crate::tr_lang(ru, "opening_grips.butts", &[("wall", &wall.to_string())]),
            PlaceError::Hosts { opening, err } => crate::tr_lang(
                ru,
                "xlval.pe_hosts",
                &[("id", &opening.to_string()), ("e", &err.text(ru, u))],
            ),
        }
    }
}

impl fmt::Display for PlaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}",
            self.text(crate::ui_is_ru(), crate::units::active_units())
        )
    }
}

/// Highest point of a wall top drawn at `height` with the line `top`.
pub fn peak(height: f64, top: Option<&[(f64, f64)]>) -> f64 {
    top.into_iter().flatten().fold(height, |h, p| h.max(p.1))
}

/// Validate an opening [along, along+width] × [sill, sill+height] on a wall; `skip` is the opening itself when editing.
pub fn validate(
    w: &HostWall,
    others: &[Placed],
    skip: Option<i64>,
    along: f64,
    t: &OpeningType,
) -> Result<(), PlaceError> {
    check(w, others, skip, None, along, t)
}

/// `validate` for the opening `was` with a new place or size: one that already stands above a
/// sloped top may stay as far above it, but goes no further.
pub fn validate_edit(w: &HostWall, others: &[Placed], was: &Placed, along: f64, t: &OpeningType) -> Result<(), PlaceError> {
    check(w, others, Some(was.id), Some(was), along, t)
}

fn check(
    w: &HostWall,
    others: &[Placed],
    skip: Option<i64>,
    was: Option<&Placed>,
    along: f64,
    t: &OpeningType,
) -> Result<(), PlaceError> {
    let finite = [along, t.width, t.height, t.sill]
        .iter()
        .all(|v| v.is_finite());
    if !finite || t.width <= 0.0 || t.height <= 0.0 || t.sill < 0.0 {
        return Err(PlaceError::NonPositive);
    }
    let len = w.len();
    let m = w.margin(t.width);
    let (from, to) = (along - m, along + t.width + m);
    if from < -EPS || to > len + EPS {
        return Err(PlaceError::Outside { len, from, to });
    }
    let (top, height) = (t.sill + t.height, w.limit(along, t.width));
    let stood = was
        .filter(|o| w.top.is_some() && o.wall == w.id)
        .map_or(0.0, |o| (o.sill + o.height - w.limit(o.along, o.width)).max(0.0));
    if top - height > stood + EPS {
        return Err(PlaceError::TooTall { top, height });
    }
    let hit = others.iter().find(|o| {
        o.wall == w.id
            && Some(o.id) != skip
            && along < o.along + o.width - EPS
            && o.along < along + t.width - EPS
            && t.sill < o.sill + o.height - EPS
            && o.sill < t.sill + t.height - EPS
    });
    match hit {
        Some(o) => Err(PlaceError::Overlap { other: o.id }),
        None => Ok(()),
    }
}

/// The wall of `walls` whose end stands against `w` within the opening's width. One no higher
/// than the sill passes under it.
pub(crate) fn butting(w: &HostWall, walls: &[HostWall], stands: &Stands, along: f64, t: &OpeningType) -> Option<i64> {
    if w.bulge != 0.0 {
        return None;
    }
    let (u, n) = (w.dir(), w.normal());
    let base = |id| stands.get(&id).copied().unwrap_or(Some(0.0));
    let floor = base(w.id).unwrap_or(0.0);
    // neither a demolished wall nor one wholly under or over the opening takes any room
    let beside = |o: &HostWall| {
        base(o.id).is_some_and(|b| b - floor < t.sill + t.height - EPS && b + o.height - floor > t.sill + EPS)
    };
    for o in walls.iter().filter(|o| o.id != w.id && o.bulge == 0.0 && beside(o)) {
        for (end, far) in [(o.a, o.b), (o.b, o.a)] {
            let run = (far - end).len();
            let rel = end - w.a;
            let off = rel.dot(n);
            if run <= EPS || off.abs() > w.half + w.mid.abs() + 0.01 {
                continue;
            }
            let d = (far - end) * (1.0 / run);
            let sin = d.dot(n);
            // a wall in line with this one goes on from it and takes nothing off
            if sin.abs() < 0.2 {
                continue;
            }
            // where the middle of the other body crosses the middle of this one
            let from = rel + v2(-d.y, d.x) * if end == o.a { o.mid } else { -o.mid };
            let at = from.dot(u) - (from.dot(n) - w.mid) * d.dot(u) / sin;
            let half = o.half / sin.abs() - 0.001;
            if along < at + half && along + t.width > at - half {
                return Some(o.id);
            }
        }
    }
    None
}

/// Bottom of each wall above its level, `None` once demolished; a wall not listed stands on it.
pub type Stands = std::collections::HashMap<i64, Option<f64>>;

/// Nearest wall within the radius: (index, projection along the axis from a).
pub fn nearest_wall(walls: &[HostWall], p: V2, radius: f64) -> Option<(usize, f64)> {
    walls
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let (d, s) = w.reach(p);
            (i, d, s)
        })
        .filter(|(_, d, _)| *d <= radius)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _, s)| (i, s))
}

/// Position along the axis for a cursor at `s`: center > from the end with an offset > `step` grid.
pub fn snap_along(
    len: f64,
    s: f64,
    width: f64,
    offset: f64,
    step: f64,
    radius: f64,
) -> (f64, AlongSnap) {
    let free = s - width / 2.0;
    let center = (len - width) / 2.0;
    let cands = [
        (center, AlongSnap::Center),
        (offset, AlongSnap::FromStart(offset)),
        (len - offset - width, AlongSnap::FromEnd(offset)),
    ];
    let best = cands
        .iter()
        .map(|&(a, k)| ((a - free).abs(), a, k))
        .filter(|c| c.0 <= radius)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    match best {
        Some((_, a, k)) => (a, k),
        None if step > 0.0 => ((free / step).round() * step, AlongSnap::Grid),
        None => (free, AlongSnap::Grid),
    }
}

/// The wall a 3D view shows under the pointer, on whatever level it stands.
#[derive(Clone, Debug, PartialEq)]
pub struct SeenWall {
    pub wall: HostWall,
    pub openings: Vec<Placed>,
    pub level: i64,
    /// Model height of its base.
    pub z: f64,
    /// Middle of its thickness from the axis, to the left.
    pub mid: f64,
}

/// Where the tool looks for the wall under the pointer.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Aim {
    /// The nearest wall of the active level.
    #[default]
    Near,
    /// The wall in sight in 3D, and no other.
    Seen(Option<Box<SeenWall>>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub wall: HostWall,
    pub along: f64,
    pub snap: AlongSnap,
    pub error: Option<PlaceError>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OpOutcome {
    Nothing,
    /// Place an opening on wall `wall` (id) at `along`.
    Place {
        wall: i64,
        along: f64,
        flip: Flip,
    },
    /// Esc on empty input exits the tool.
    Exit,
    Error(String),
}

pub struct OpeningTool {
    pub ty: OpeningType,
    pub units: Units,
    /// Decimal mark the typed offset is read in.
    pub mark: crate::units::DecimalMark,
    pub input: String,
    pub cursor: V2,
    /// "From end" snap offset, m.
    pub end_offset: f64,
    pub step: f64,
    pub radius: f64,
    pub flip: Flip,
    pub walls: Vec<HostWall>,
    pub stands: Stands,
    pub openings: Vec<Placed>,
    pub preview: Option<Preview>,
    pub aim: Aim,
    /// Walls the plan cut passes by: another wall at the pointer is taken before them.
    pub under: Vec<i64>,
}

impl Default for OpeningTool {
    fn default() -> Self {
        Self::new()
    }
}

impl OpeningTool {
    pub fn new() -> Self {
        Self {
            ty: OpeningType::door(),
            units: Units::Metric,
            mark: crate::units::ui_decimal_mark(),
            input: String::new(),
            cursor: v2(0.0, 0.0),
            end_offset: 0.25,
            step: 0.1,
            radius: 0.15,
            flip: Flip::default(),
            walls: vec![],
            openings: vec![],
            preview: None,
            aim: Aim::Near,
            under: vec![],
            stands: Default::default(),
        }
    }

    pub fn reset(&mut self) {
        self.input.clear();
        self.preview = None;
    }

    /// Recompute the preview under the cursor; `skip` is the opening being dragged.
    pub fn update(&mut self, p: V2, skip: Option<i64>) {
        self.cursor = p;
        let found = match &self.aim {
            Aim::Near => self.near(p),
            Aim::Seen(w) => w.as_ref().map(|w| (w.wall.clone(), w.wall.nearest(p).1)),
        };
        self.preview = found.map(|(w, s)| {
            let (along, snap) = snap_along(
                w.len(),
                s,
                self.ty.width,
                self.end_offset,
                self.step,
                self.radius,
            );
            // a typed offset shows where Enter or a click would place the opening
            let (along, snap) = match self.typed_offset() {
                Ok(off) if skip.is_none() => (self.along_from_end(&w, off), AlongSnap::Typed),
                _ => (along, snap),
            };
            let error = self.fault(&w, skip, along);
            Preview {
                wall: w,
                along,
                snap,
                error,
            }
        });
    }

    /// The wall of the plan at `p`: where walls stand one over another, the one the cut shows.
    fn near(&self, p: V2) -> Option<(HostWall, f64)> {
        let shown: Vec<HostWall> = self.walls.iter().filter(|w| !self.under.contains(&w.id)).cloned().collect();
        nearest_wall(&shown, p, self.radius)
            .map(|(i, s)| (shown[i].clone(), s))
            .or_else(|| nearest_wall(&self.walls, p, self.radius).map(|(i, s)| (self.walls[i].clone(), s)))
    }

    /// Why the opening cannot be at `along` of `w`: the wall itself, then the walls standing
    /// against it at a corner or a T.
    fn fault(&self, w: &HostWall, skip: Option<i64>, along: f64) -> Option<PlaceError> {
        validate(w, self.others(), skip, along, &self.ty).err().or_else(|| {
            let wall = butting(w, &self.walls, &self.stands, along, &self.ty)?;
            Some(PlaceError::Butts { wall })
        })
    }

    /// The wall in sight in 3D.
    pub fn in_sight(&self) -> Option<&SeenWall> {
        match &self.aim {
            Aim::Seen(w) => w.as_deref(),
            Aim::Near => None,
        }
    }

    /// The openings the next one must not run into.
    fn others(&self) -> &[Placed] {
        self.in_sight().map_or(&self.openings, |w| &w.openings)
    }

    fn typed_offset(&self) -> Result<f64, crate::units::InputError> {
        let none = crate::expr_field::Scope::none();
        crate::units::parse_edit_length_lang(&self.input, self.units, &none, self.mark)
    }

    pub fn typed_bad(&self) -> bool {
        !self.input.is_empty() && self.typed_offset().is_err()
    }

    /// Offset `off` of the opening edge from the wall end nearest the cursor.
    fn along_from_end(&self, w: &HostWall, off: f64) -> f64 {
        if w.along_of(self.cursor) <= w.len() / 2.0 {
            off
        } else {
            w.len() - off - self.ty.width
        }
    }

    fn commit(&self) -> OpOutcome {
        match &self.preview {
            None => OpOutcome::Error(PlaceError::NoWall.to_string()),
            Some(Preview { error: Some(e), .. }) => OpOutcome::Error(e.to_string()),
            Some(pv) => OpOutcome::Place {
                wall: pv.wall.id,
                along: pv.along,
                flip: self.flip,
            },
        }
    }

    /// Typing `1000` Enter: offset of the opening edge from the wall end nearest the cursor.
    fn apply_typed(&mut self) -> OpOutcome {
        let parsed = self.typed_offset();
        let Some(pv) = self.preview.clone() else {
            return OpOutcome::Error(PlaceError::NoWall.to_string());
        };
        let off = match parsed {
            Ok(v) => v,
            Err(e) => {
                return OpOutcome::Error(e.in_unit_field(crate::units::UnitField::Offset, crate::ui_is_ru()));
            }
        };
        self.input.clear();
        let w = pv.wall;
        let along = self.along_from_end(&w, off);
        let error = self.fault(&w, None, along);
        self.preview = Some(Preview {
            wall: w,
            along,
            snap: AlongSnap::Typed,
            error,
        });
        self.commit()
    }

    /// The preview after the typed text changed; without one the cursor is on no wall yet.
    fn retype(&mut self) {
        if self.preview.is_some() {
            self.update(self.cursor, None);
        }
    }

    pub fn handle(&mut self, e: Event) -> OpOutcome {
        match e {
            Event::Move(p) | Event::Press(p) | Event::Release(p) => {
                self.update(p, None);
                OpOutcome::Nothing
            }
            Event::Click(p) => {
                self.update(p, None);
                // a mistyped offset is told and stays, as after Enter; so does one that does not fit
                if self.preview.is_some() && self.typed_bad() && self.input.contains(char::is_numeric) {
                    return self.apply_typed();
                }
                let out = self.commit();
                if matches!(out, OpOutcome::Place { .. }) {
                    self.input.clear();
                }
                out
            }
            Event::Char(' ') if self.input.is_empty() => {
                self.flip.side = !self.flip.side;
                OpOutcome::Nothing
            }
            Event::Char('f' | 'F' | '\u{430}' | '\u{410}') if self.input.is_empty() => {
                self.flip.hinge = !self.flip.hinge;
                OpOutcome::Nothing
            }
            Event::Char(c) => {
                if crate::units::typed_char(&self.input, c) {
                    self.input.push(c);
                    self.retype();
                }
                OpOutcome::Nothing
            }
            Event::Key(Key::Backspace) => {
                self.input.pop();
                self.retype();
                OpOutcome::Nothing
            }
            Event::Key(Key::Escape) if self.input.is_empty() => OpOutcome::Exit,
            Event::Key(Key::Escape) => {
                self.input.clear();
                self.retype();
                OpOutcome::Nothing
            }
            Event::Key(Key::Enter) if !self.input.is_empty() => self.apply_typed(),
            Event::Key(_) => OpOutcome::Nothing,
        }
    }
}

/// Opening symbol in plan: closed opening outline in the wall (`gap`) and symbol lines.
pub struct Symbol {
    pub gap: Vec<V2>,
    pub lines: Vec<Vec<V2>>,
}

/// Door: leaf perpendicular to the wall from the hinge + 90° arc; window: two glass lines.
pub fn symbol(w: &HostWall, along: f64, width: f64, kind: Kind, flip: Flip, rules: &DetailRules) -> Symbol {
    let w = w.flat(along, width);
    let h = w.half;
    let (s0, s1) = (along, along + width);
    let on = |s: f64, o: f64| w.at(s, w.mid + o);
    let gap = vec![on(s0, -h), on(s1, -h), on(s1, h), on(s0, h)];
    let mut lines = vec![vec![on(s0, -h), on(s0, h)], vec![on(s1, -h), on(s1, h)]];
    match kind {
        Kind::Void => {}
        Kind::Window => {
            lines.push(vec![on(s0, -h / 3.0), on(s1, -h / 3.0)]);
            lines.push(vec![on(s0, h / 3.0), on(s1, h / 3.0)]);
        }
        Kind::Door => {
            // the same type the 3D fill is built from: leaves open at 90° from the frame, arcs
            let t = DoorType::for_width(width, rules);
            let p = Placement {
                width,
                height: 2.1,
                wall_t: 2.0 * h,
                swing_flip: flip.side,
                hinge_flip: flip.hinge,
            };
            let at = |q: V2| on(s0 + q.x, q.y);
            for g in door_symbol(&t, &p) {
                lines.push(match g {
                    PlanPrim::Line(a, b) => vec![at(a), at(b)],
                    PlanPrim::Arc { c, r, a0, a1 } => (0..=24)
                        .map(|k| {
                            let a = a0 + (a1 - a0) * k as f64 / 24.0;
                            at(c + v2(r * a.cos(), r * a.sin()))
                        })
                        .collect(),
                });
            }
        }
    }
    Symbol { gap, lines }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall() -> HostWall {
        HostWall {
            id: 7,
            a: v2(0.0, 0.0),
            b: v2(6.0, 0.0),
            height: 3.0,
            half: 0.1,
            peak: 3.0,
            top: None,
            roofed: false,
            mid: 0.0,
            run: 6.0,
            bulge: 0.0,
        }
    }

    #[test]
    fn arc_host_is_measured_along_the_arc() {
        let w = HostWall { run: 7.0, ..wall() };
        assert_eq!(w.len(), 7.0);
        assert!((w.at(7.0, 0.0) - w.b).len() < 1e-12);
        assert!((w.along_of(w.b) - 7.0).abs() < 1e-12);
        let ty = OpeningType {
            width: 0.5,
            ..OpeningType::void()
        };
        assert!(
            validate(&w, &[], None, 6.2, &ty).is_ok(),
            "past the chord, on the arc"
        );
        assert!(matches!(
            validate(&w, &[], None, 6.6, &ty),
            Err(PlaceError::Outside { .. })
        ));
    }

    fn tool() -> OpeningTool {
        let mut t = OpeningTool::new();
        t.walls = vec![wall()];
        t
    }

    #[test]
    fn snaps_center_end_and_grid() {
        let (a, k) = snap_along(6.0, 3.05, 0.9, 0.25, 0.1, 0.15);
        assert_eq!(k, AlongSnap::Center);
        assert!((a - 2.55).abs() < 1e-12);
        let (a, k) = snap_along(6.0, 0.75, 0.9, 0.25, 0.1, 0.15);
        assert_eq!(k, AlongSnap::FromStart(0.25));
        assert!((a - 0.25).abs() < 1e-12);
        let (a, k) = snap_along(6.0, 5.3, 0.9, 0.25, 0.1, 0.15);
        assert_eq!(k, AlongSnap::FromEnd(0.25));
        assert!((a - 4.85).abs() < 1e-12);
        let (a, k) = snap_along(6.0, 2.03, 0.9, 0.25, 0.1, 0.15);
        assert_eq!(k, AlongSnap::Grid);
        assert!((a - 1.6).abs() < 1e-12, "{a}");
    }

    #[test]
    fn validate_errors_name_numbers() {
        let w = wall();
        let d = OpeningType::door();
        assert!(validate(&w, &[], None, 0.0, &d).is_ok());
        assert!(validate(&w, &[], None, 5.1, &d).is_ok());
        let e = validate(&w, &[], None, 5.2, &d).unwrap_err();
        assert!(matches!(e, PlaceError::Outside { .. }));
        assert!(e.text(false, Units::Metric).contains("6,000"), "{e}");
        assert!(e.text(true, Units::Metric).contains("6\u{a0}000"), "{e}");
        assert!(validate(&w, &[], None, -0.01, &d).is_err());
        let tall = OpeningType {
            height: 2.5,
            sill: 0.6,
            ..d
        };
        let e = validate(&w, &[], None, 1.0, &tall).unwrap_err();
        assert_eq!(
            e,
            PlaceError::TooTall {
                top: 3.1,
                height: 3.0
            }
        );
        let bad = OpeningType { width: 0.0, ..d };
        assert_eq!(
            validate(&w, &[], None, 1.0, &bad),
            Err(PlaceError::NonPositive)
        );
        let nan = OpeningType {
            width: f64::NAN,
            ..d
        };
        assert_eq!(
            validate(&w, &[], None, 1.0, &nan),
            Err(PlaceError::NonPositive)
        );
        let other = Placed {
            id: 3,
            wall: 7,
            along: 2.0,
            width: 1.0,
            sill: 0.0,
            height: 2.0,
            kind: Kind::Door,
            flip: Flip::default(),
        };
        let os = [other];
        assert_eq!(
            validate(&w, &os, None, 2.5, &d),
            Err(PlaceError::Overlap { other: 3 })
        );
        // touching edges is not an overlap; the opening itself is skipped when editing
        assert!(validate(&w, &os, None, 3.0, &d).is_ok());
        assert!(validate(&w, &os, None, 1.1, &d).is_ok());
        assert!(validate(&w, &os, Some(3), 2.5, &d).is_ok());
        // an opening on another wall does not interfere
        let other_wall = Placed { wall: 8, ..other };
        assert!(validate(&w, &[other_wall], None, 2.5, &d).is_ok());
    }

    /// Over a door 2.0 high: a transom from 2.0 up touches it, one from 1.9 cuts into it.
    #[test]
    fn an_opening_stands_above_another_one() {
        let w = wall();
        let door = Placed {
            id: 3,
            wall: 7,
            along: 2.0,
            width: 1.0,
            sill: 0.0,
            height: 2.0,
            kind: Kind::Door,
            flip: Flip::default(),
        };
        let transom = |sill: f64| OpeningType { width: 1.0, height: 0.6, sill, ..OpeningType::window() };
        assert_eq!(validate(&w, &[door], None, 2.0, &transom(2.0)), Ok(()));
        assert_eq!(validate(&w, &[door], None, 2.0, &transom(1.9)), Err(PlaceError::Overlap { other: 3 }));
        let above = Placed { id: 4, sill: 2.0, height: 0.6, kind: Kind::Window, ..door };
        let lower = |height: f64| OpeningType { width: 1.0, height, ..OpeningType::door() };
        assert_eq!(validate(&w, &[door, above], Some(3), 2.3, &lower(2.0)), Ok(()));
        assert_eq!(validate(&w, &[door, above], Some(3), 2.3, &lower(2.1)), Err(PlaceError::Overlap { other: 4 }));
    }

    #[test]
    fn default_sizes_are_whole_inches_in_a_feet_project() {
        use crate::units::Units;
        let inches = |t: OpeningType| [t.width, t.height, t.sill].map(|v| (v / 0.0254 * 1e6).round() / 1e6);
        assert_eq!(inches(OpeningType::door().for_units(Units::Imperial)), [36.0, 84.0, 0.0]);
        assert_eq!(inches(OpeningType::window().for_units(Units::Imperial)), [48.0, 56.0, 36.0]);
        assert_eq!(OpeningType::window().for_units(Units::Metric), OpeningType::window());
    }

    #[test]
    fn tool_click_typed_flip_and_no_wall() {
        let mut t = tool();
        assert_eq!(
            t.handle(Event::Click(v2(3.0, 2.0))),
            OpOutcome::Error(PlaceError::NoWall.to_string())
        );
        t.handle(Event::Char(' '));
        t.handle(Event::Char('F'));
        assert_eq!(
            t.flip,
            Flip {
                side: true,
                hinge: true
            }
        );
        match t.handle(Event::Click(v2(3.02, 0.05))) {
            OpOutcome::Place { wall, along, flip } => {
                assert_eq!(wall, 7);
                assert!((along - 2.55).abs() < 1e-12);
                assert!(flip.side && flip.hinge);
            }
            o => panic!("{o:?}"),
        }
        // number measured from the nearest end: cursor is at end b
        t.handle(Event::Move(v2(5.5, 0.0)));
        for c in "1000".chars() {
            t.handle(Event::Char(c));
        }
        match t.handle(Event::Key(Key::Enter)) {
            OpOutcome::Place { along, .. } => assert!((along - (6.0 - 1.0 - 0.9)).abs() < 1e-12),
            o => panic!("{o:?}"),
        }
        assert!(t.input.is_empty());
        for c in "1abc".chars() {
            t.handle(Event::Char(c));
        }
        assert!(matches!(
            t.handle(Event::Key(Key::Enter)),
            OpOutcome::Error(_)
        ));
        t.handle(Event::Key(Key::Escape));
        assert!(t.input.is_empty());
        assert_eq!(t.handle(Event::Key(Key::Escape)), OpOutcome::Exit);
    }

    #[test]
    fn a_click_keeps_a_mistyped_offset() {
        let mut t = tool();
        t.handle(Event::Move(v2(1.0, 0.0)));
        for c in "1..5".chars() {
            t.handle(Event::Char(c));
        }
        assert!(matches!(t.handle(Event::Click(v2(1.0, 0.0))), OpOutcome::Error(_)));
        assert_eq!(t.input, "1..5");
        t.handle(Event::Key(Key::Escape));
        for c in "1500".chars() {
            t.handle(Event::Char(c));
        }
        let OpOutcome::Place { along, .. } = t.handle(Event::Click(v2(1.0, 0.0))) else { panic!("not placed") };
        assert!((along - 1.5).abs() < 1e-9 && t.input.is_empty());
    }

    #[test]
    fn door_symbol_swings_to_flipped_side() {
        let w = wall();
        let r = DetailRules::default();
        // the leaf hangs in the frame: hinge 45 mm in from the jamb, leaf as wide as the clear opening
        let ends = |l: &Vec<V2>, a: V2, b: V2| {
            let (p, q) = (l[0], *l.last().unwrap());
            ((p - a).len() < 1e-9 && (q - b).len() < 1e-9) || ((p - b).len() < 1e-9 && (q - a).len() < 1e-9)
        };
        let s = symbol(&w, 1.0, 0.9, Kind::Door, Flip::default(), &r);
        assert_eq!(s.gap.len(), 4);
        assert!(ends(&s.lines[2], v2(1.045, 0.1), v2(1.045, 0.91)), "{:?}", s.lines[2]);
        assert!(ends(&s.lines[3], v2(1.045, 0.91), v2(1.855, 0.1)));
        // a true quarter circle about the hinge, not a chord
        for p in &s.lines[3] {
            assert!(((*p - v2(1.045, 0.1)).len() - 0.81).abs() < 1e-9);
        }
        let d = symbol(&w, 1.0, 1.6, Kind::Door, Flip::default(), &r);
        assert_eq!(d.lines.len(), 6, "jambs, two leaves, two arcs");
        assert!(ends(&d.lines[3], v2(1.045, 0.855), v2(1.8, 0.1)));
        assert!(ends(&d.lines[5], v2(2.555, 0.855), v2(1.8, 0.1)));
        let f = symbol(&w, 1.0, 0.9, Kind::Door, Flip { side: true, hinge: true }, &r);
        assert!(ends(&f.lines[2], v2(1.855, -0.1), v2(1.855, -0.91)));
        assert!(ends(&f.lines[3], v2(1.855, -0.91), v2(1.045, -0.1)));
        // the leaf count follows the rule set
        let wide = DetailRules { door_double_from: 2.0, ..r };
        assert_eq!(symbol(&w, 1.0, 1.6, Kind::Door, Flip::default(), &wide).lines.len(), 4);
        let win = symbol(&w, 1.0, 1.2, Kind::Window, Flip::default(), &r);
        assert_eq!(win.lines.len(), 4);
    }

    fn stub(id: i64, a: V2, b: V2) -> HostWall {
        HostWall { id, a, b, run: (b - a).len(), ..wall() }
    }

    #[test]
    fn a_wall_against_the_wall_refuses_the_opening_and_names_itself() {
        let w = stub(1, v2(0.0, 0.0), v2(6.0, 0.0));
        let tee = stub(2, v2(3.0, 0.0), v2(3.0, 4.0));
        let corner = stub(3, v2(0.0, 4.0), v2(0.0, 0.0));
        let walls = [w.clone(), tee.clone(), corner];
        let t = OpeningType::door();
        let half = tee.half;
        let up = Stands::new();
        assert_eq!(butting(&w, &walls, &up, 2.5, &t), Some(2));
        assert_eq!(butting(&w, &walls, &up, 3.0 + half, &t), None);
        assert_eq!(butting(&w, &walls, &up, 0.0, &t), Some(3));
        assert_eq!(butting(&w, &walls, &up, half, &t), None);
        // a wall off its axis takes the room where its body is
        let off = HostWall { mid: half, ..stub(4, v2(3.0, 0.0), v2(3.0, 4.0)) };
        assert_eq!(butting(&w, std::slice::from_ref(&off), &up, 3.0, &t), None);
        assert_eq!(butting(&w, std::slice::from_ref(&off), &up, 3.0 - half, &t), Some(4));
        assert_eq!(butting(&w, &[off], &up, 3.0 - 2.0 * half - t.width, &t), None);
        for gone in [None, Some(t.sill + t.height)] {
            let stands = Stands::from([(2, gone)]);
            assert_eq!(butting(&w, &walls, &stands, 2.5, &t), None, "{gone:?}");
        }
        // a parapet passes under a window
        let low = HostWall { height: 0.5, ..tee };
        let window = OpeningType { sill: 0.9, ..OpeningType::window() };
        assert_eq!(butting(&w, &[low], &up, 2.5, &window), None);
    }

    #[test]
    fn the_wall_the_cut_shows_takes_the_opening_where_two_stand_in_one_place() {
        let mut t = tool();
        t.walls = vec![stub(7, v2(0.0, 0.0), v2(6.0, 0.0)), stub(8, v2(0.0, 0.0), v2(6.0, 0.0))];
        t.under = vec![7];
        t.handle(Event::Move(v2(3.0, 0.0)));
        assert_eq!(t.preview.as_ref().unwrap().wall.id, 8);
        t.under = vec![7, 8];
        t.handle(Event::Move(v2(3.0, 0.0)));
        assert!(t.preview.is_some(), "a wall out of the cut is still taken when alone");
    }

    #[test]
    fn degenerate_wall_no_panic() {
        let mut t = tool();
        t.walls.push(HostWall {
            id: 9,
            a: v2(10.0, 10.0),
            b: v2(10.0, 10.0),
            height: 3.0,
            half: 0.1,
            peak: 3.0,
            top: None,
            roofed: false,
            mid: 0.0,
            run: 0.0,
            bulge: 0.0,
        });
        t.handle(Event::Move(v2(10.0, 10.0)));
        assert!(t.preview.as_ref().is_some_and(|p| p.error.is_some()));
    }
}
