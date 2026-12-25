// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Realism critic: code, not a prompt. A bent
//! straight profile, axes that miss a node, slivers, thick plates, bolt distances, rebar cover,
//! stairs, doors and windows, parts hanging in the air. The rules run on `Input`, plain data in
//! metres, so every rule has a pass and a fail fixture without a database; `realism_input.rs`
//! fills it from the model. Findings go to the AI as tasks (`ai.realism.*`).

use std::collections::HashMap;
use std::sync::Arc;

use ddc_geom::math::{v3, V3};
use ddc_geom::mesh::Mesh;
use ddc_geom::mesh_dist;

use super::util::{Sink, Within};
use super::{CheckRule, CheckScope, Finding, Fix, Measure, Severity};
use crate::{ElKey, Error, Model};

/// Axes of members meeting at a node agree within this, m.
pub const AXIS_TOL: f64 = 0.001;
/// Parts thinner than this in any direction are not buildable, m.
pub const MIN_PART: f64 = 0.005;
/// A part of a material that comes as sheet or thin profile may be this thin, m.
pub const MIN_SHEET: f64 = 0.0005;
/// Walls of hollow and open sections below this are not buildable (the thinnest catalogue
/// hollow sections have 2 mm walls; CHS 48.3x4 handrails and CHS 42.4x3.2 posts are standard), m.
pub const MIN_WALL: f64 = 0.002;
/// Gaps between parts: GRID_GAP < g < SLIVER_MAX is a sliver, m.
pub const SLIVER_MAX: f64 = 0.001;
/// Faces meant to meet can end this far apart: machine input is put on a 0.1 mm grid, point by
/// point and length by length.
const GRID_GAP: f64 = 0.0003;
/// A plate may be this many times thicker than the thinnest element it joins.
pub const PLATE_RATIO_MAX: f64 = 4.0;
/// Bolt diameters of the catalog series, mm.
pub const BOLT_SERIES_MM: [f64; 22] = [
    6.0, 8.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 27.0, 30.0, 33.0, 36.0, 39.0,
    42.0, 45.0, 48.0, 52.0, 56.0, 60.0, 64.0,
];
/// Hole minus bolt diameter, mm: from close fit to the largest normal clearance.
pub const HOLE_CLEARANCE_MM: (f64, f64) = (0.5, 3.0);
/// Minimum end/edge distance and pitch, in hole diameters.
pub const EDGE_MIN: f64 = 1.2;
pub const PITCH_MIN: f64 = 2.2;
/// Stirrup spacing limits, m.
pub const STIRRUP_SPACING: (f64, f64) = (0.05, 0.30);
/// Cover floor whatever the host asks, m.
pub const COVER_FLOOR: f64 = 0.015;
/// Stair limits, m (planning defaults, not a code claim).
pub const RISER: (f64, f64) = (0.10, 0.20);
pub const TREAD: (f64, f64) = (0.22, 0.40);
/// Glazing thicker than this (mean thickness, twice volume over surface) is a solid block, m.
pub const GLASS_MAX: f64 = 0.1;
/// A body bigger than this volume with a mean thickness above `BULK_THICK` is a filled block, m3, m.
pub const BULK_VOLUME: f64 = 1000.0;
pub const BULK_THICK: f64 = 5.0;
/// No single part of a building is longer than this: more means a unit slip (mm taken as m), m.
pub const PART_SIZE_MAX: f64 = 2000.0;
/// A body reaching further than this past the walls, slabs and columns that carry it is not part of
/// the building as drawn, m.
pub const OUTLINE_MARGIN: f64 = 2.0;
/// Parts may rest on the lowest level within this, m.
pub const GROUND_TOL: f64 = 0.005;
/// Gap up to which a drawn wall, floor, column or roof counts as carried.
const BUILT_TOL: f64 = 0.05 + 1e-6;
const MAX_PAIRS: usize = 3_000_000;
/// Mesh pairs measured for gaps in one run; the rest are counted as not measured.
const EXACT_GAP_PAIRS: usize = 500_000;

/// Section class for the bend table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// I, H, C, T, Z, L.
    Open,
    /// Tubes and rings.
    Hollow,
    /// Solid rect or round.
    Bar,
}

impl Shape {
    pub fn name(self) -> &'static str {
        match self {
            Shape::Open => "open",
            Shape::Hollow => "hollow",
            Shape::Bar => "bar",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BendMethod {
    Cold,
    Hot,
}

impl BendMethod {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "cold" => Some(BendMethod::Cold),
            "hot" => Some(BendMethod::Hot),
            _ => None,
        }
    }
}

/// Smallest centreline radius a section may be bent to, m. Planning values: the radius as a
/// multiple of the section depth, by class and method.
pub fn min_bend_radius(shape: Shape, depth: f64, method: BendMethod) -> f64 {
    let k = match (shape, method) {
        (Shape::Open, BendMethod::Cold) => 25.0,
        (Shape::Open, BendMethod::Hot) => 10.0,
        (Shape::Hollow, BendMethod::Cold) => 3.5,
        (Shape::Hollow, BendMethod::Hot) => 2.0,
        (Shape::Bar, BendMethod::Cold) => 2.0,
        (Shape::Bar, BendMethod::Hot) => 1.0,
    };
    k * depth
}

/// A linear member: a rolled or built-up section along an axis.
#[derive(Clone, Debug)]
pub struct Member {
    pub key: ElKey,
    pub shape: Shape,
    /// Largest section dimension.
    pub depth: f64,
    /// An angle section, the only kind that can be a fixing.
    pub angle: bool,
    /// Axis points; arcs are sampled finely enough for 0.1 mm of sag.
    pub axis: Vec<[f64; 3]>,
    pub closed: bool,
    /// Smallest radius of curvature of the axis; `Some(0.0)` is a sharp kink; `None` straight.
    pub radius: Option<f64>,
    /// Typed as bent, with the method.
    pub bend: Option<BendMethod>,
    /// The eccentricity at the ends is declared on purpose.
    pub ecc: bool,
    /// Part of a load-bearing frame: its axis has nodes to meet.
    pub bearing: bool,
}

/// Any solid body.
#[derive(Clone, Debug, Default)]
pub struct Part {
    pub key: ElKey,
    pub bbox: [f64; 6],
    /// Volume, m3, and surface area, m2 (0 when not measured).
    pub volume: f64,
    pub area: f64,
    /// The material is glazing.
    pub glass: bool,
    /// Its material and section may be as thin as `MIN_SHEET`.
    pub thin_ok: bool,
    /// Thinnest extent: section side or length, whichever is smaller.
    pub min_dim: f64,
    pub mesh: Option<Arc<Mesh>>,
}

#[derive(Clone, Debug)]
pub struct Plate {
    pub key: ElKey,
    pub thick: f64,
    /// Elements it joins with their thickness.
    pub joined: Vec<(ElKey, f64)>,
}

#[derive(Clone, Debug)]
pub struct Bolt {
    pub key: ElKey,
    pub d: f64,
    pub hole: Option<f64>,
    /// Distance from the bolt axis to the nearest plate edge.
    pub edge: Option<f64>,
    /// Distance to the nearest other bolt in the same plate.
    pub pitch: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct Rebar {
    pub key: ElKey,
    pub d: f64,
    /// Smallest configured cover over the faces of the host.
    pub cover: Option<f64>,
    /// Smallest and largest stirrup spacing the layout allows.
    pub spacing: Option<(f64, f64)>,
}

#[derive(Clone, Debug)]
pub struct Stair {
    pub key: ElKey,
    pub riser: f64,
    pub tread: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Input {
    pub parts: Vec<Part>,
    pub members: Vec<Member>,
    pub plates: Vec<Plate>,
    pub bolts: Vec<Bolt>,
    pub rebar: Vec<Rebar>,
    pub stairs: Vec<Stair>,
    /// Bounds of walls, slabs, columns and footings that carry parts.
    pub supports: Vec<[f64; 6]>,
    /// Walls, floors, columns and roofs: they carry parts too, and must themselves be carried.
    pub built: Vec<(ElKey, [f64; 6])>,
    /// Built elements that start (a floor: ends) exactly on a level.
    pub on_level: std::collections::HashSet<ElKey>,
    /// Curtain walls widened to the floor edges they hold.
    pub facades: Vec<[f64; 6]>,
    /// Top of the lowest level: parts resting here are grounded. `None` skips "floating".
    pub ground_z: Option<f64>,
}

/// One finding of the pure rules.
#[derive(Clone, Debug)]
pub struct Issue {
    pub severity: Severity,
    pub keys: Vec<ElKey>,
    pub at: Option<[f64; 3]>,
    pub msg_key: &'static str,
    pub args: Vec<(&'static str, String)>,
    pub measure: Option<Measure>,
}

pub const K_BENT: &str = "ai.realism.bent_straight";
pub const K_RADIUS: &str = "ai.realism.bend_radius";
pub const K_AXIS: &str = "ai.realism.axis_miss";
pub const K_FIXING: &str = "ai.realism.taken_as_fixing";
pub const K_UNMEASURED: &str = "ai.realism.gaps_unmeasured";
pub const K_TINY: &str = "ai.realism.tiny_part";
pub const K_SLIVER: &str = "ai.realism.sliver_gap";
pub const K_PLATE: &str = "ai.realism.plate_thick";
pub const K_BOLT_D: &str = "ai.realism.bolt_dia";
pub const K_BOLT_HOLE: &str = "ai.realism.bolt_hole";
pub const K_BOLT_EDGE: &str = "ai.realism.bolt_edge";
pub const K_BOLT_PITCH: &str = "ai.realism.bolt_pitch";
pub const K_COVER: &str = "ai.realism.cover";
pub const K_STIRRUP: &str = "ai.realism.stirrup";
pub const K_RISER: &str = "ai.realism.stair_riser";
pub const K_TREAD: &str = "ai.realism.stair_tread";
pub const K_FLOAT: &str = "ai.realism.floating";
pub const K_GLASS: &str = "ai.realism.solid_glass";
pub const K_BULK: &str = "ai.realism.filled_block";
pub const K_SIZE: &str = "ai.realism.part_size";
pub const K_OUTSIDE: &str = "ai.realism.outside_outline";

/// Every message key of the pure rules.
pub const KEYS: [&str; 21] = [
    K_BENT, K_RADIUS, K_AXIS, K_TINY, K_SLIVER, K_PLATE, K_BOLT_D, K_BOLT_HOLE, K_BOLT_EDGE,
    K_BOLT_PITCH, K_COVER, K_STIRRUP, K_RISER, K_TREAD, K_FLOAT, K_GLASS, K_BULK, K_SIZE,
    K_OUTSIDE, K_FIXING, K_UNMEASURED,
];

fn name(k: &ElKey) -> String {
    format!("{}:{}", k.0, k.1)
}

fn mm(v: f64) -> f64 {
    v * 1000.0
}

fn issue(
    severity: Severity,
    keys: Vec<ElKey>,
    at: Option<[f64; 3]>,
    msg_key: &'static str,
    args: Vec<(&'static str, String)>,
    measure: Option<Measure>,
) -> Issue {
    Issue { severity, keys, at, msg_key, args, measure }
}

fn txt(v: f64) -> String {
    format!("{:.1}", mm(v))
}

fn mid(a: &[[f64; 3]]) -> Option<[f64; 3]> {
    a.get(a.len() / 2).copied()
}

// ---------- geometry helpers ----------

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn dist_seg(p: [f64; 3], a: [f64; 3], b: [f64; 3]) -> f64 {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    let t = if l2 < 1e-24 { 0.0 } else { (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0) };
    let q = [a[0] + ab[0] * t, a[1] + ab[1] * t, a[2] + ab[2] * t];
    dot(sub(p, q), sub(p, q)).sqrt()
}

fn dist_polyline(p: [f64; 3], pts: &[[f64; 3]]) -> f64 {
    match pts {
        [] => f64::MAX,
        [one] => dot(sub(p, *one), sub(p, *one)).sqrt(),
        _ => pts.windows(2).map(|w| dist_seg(p, w[0], w[1])).fold(f64::MAX, f64::min),
    }
}

fn box_gap(a: &[f64; 6], b: &[f64; 6]) -> f64 {
    let mut s = 0.0;
    for k in 0..3 {
        let d = (a[k] - b[k + 3]).max(b[k] - a[k + 3]).max(0.0);
        s += d * d;
    }
    s.sqrt()
}

/// Boxes on 1 m cells; one over too many cells (or not finite) is in `wide`, met by every query.
#[derive(Default)]
struct BoxCells {
    map: HashMap<[i64; 3], Vec<usize>>,
    wide: Vec<usize>,
    boxes: usize,
    entries: usize,
}

const BOX_CELLS_MAX: f64 = 512.0;
/// Cell entries kept in all; boxes added past it are `wide`.
const CELL_ENTRIES_MAX: usize = 1_000_000;

impl BoxCells {
    /// Cells of a box grown by `pad`; `None` when there are too many of them.
    fn cells(b: &[f64; 6], pad: f64) -> Option<impl Iterator<Item = [i64; 3]>> {
        let lo: [f64; 3] = std::array::from_fn(|k| (b[k] - pad).floor());
        let hi: [f64; 3] = std::array::from_fn(|k| (b[k + 3] + pad).floor());
        let n: f64 = (0..3).map(|k| hi[k] - lo[k] + 1.0).product();
        let small = |v: &f64| v.abs() < 1e9;
        if !lo.iter().chain(&hi).all(small) || (0..3).any(|k| hi[k] < lo[k]) || n > BOX_CELLS_MAX {
            return None;
        }
        let (a, z) = (lo.map(|v| v as i64), hi.map(|v| v as i64));
        Some((a[0]..=z[0]).flat_map(move |x| {
            (a[1]..=z[1]).flat_map(move |y| (a[2]..=z[2]).map(move |w| [x, y, w]))
        }))
    }

    fn add(&mut self, n: usize, b: &[f64; 6]) {
        self.boxes += 1;
        match Self::cells(b, 0.0).filter(|_| self.entries < CELL_ENTRIES_MAX) {
            Some(c) => {
                for k in c {
                    self.map.entry(k).or_default().push(n);
                    self.entries += 1;
                }
            }
            None => self.wide.push(n),
        }
    }

    /// Numbers of the boxes that may lie within `tol` of `b`, rising; `None`: all may.
    fn near(&self, b: &[f64; 6], tol: f64) -> Option<Vec<usize>> {
        let cells = Self::cells(b, tol + 1e-6)?;
        let mut v = self.wide.clone();
        for k in cells {
            v.extend(self.map.get(&k).into_iter().flatten());
            // more hits than boxes: a plain scan is cheaper
            if v.len() > self.boxes {
                return None;
            }
        }
        v.sort_unstable();
        v.dedup();
        Some(v)
    }
}

/// Index pairs of boxes whose gap is at most `tol`, in the order of a sweep along x.
pub(super) fn near_pairs(boxes: &[[f64; 6]], tol: f64) -> Vec<(usize, usize)> {
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&a, &b| boxes[a][0].total_cmp(&boxes[b][0]));
    let mut out = vec![];
    let mut placed = BoxCells::default();
    // all placed boxes, pruned along x only when a box has to scan them
    let mut active: Vec<usize> = vec![];
    for (n, &i) in order.iter().enumerate() {
        let x = boxes[i][0];
        // nothing placed before reaches a box without a start along x, nor any box after it
        if x.is_nan() {
            placed = BoxCells::default();
            active.clear();
        }
        let reaches = |r: &usize| boxes[order[*r]][3] + tol >= x;
        placed.wide.retain(reaches);
        let found = match placed.near(&boxes[i], tol) {
            Some(v) => v,
            None => {
                active.retain(reaches);
                active.clone()
            }
        };
        for j in found.into_iter().map(|r| order[r]) {
            if boxes[j][3] + tol >= boxes[i][0] && box_gap(&boxes[i], &boxes[j]) <= tol {
                out.push((i.min(j), i.max(j)));
                if out.len() >= MAX_PAIRS {
                    return out;
                }
            }
        }
        placed.add(n, &boxes[i]);
        active.push(n);
    }
    out
}

fn center(b: &[f64; 6]) -> [f64; 3] {
    [(b[0] + b[3]) / 2.0, (b[1] + b[4]) / 2.0, (b[2] + b[5]) / 2.0]
}

// ---------- rules ----------

fn rule_bent(inp: &Input, out: &mut Vec<Issue>) {
    for m in &inp.members {
        let Some(r) = m.radius else { continue };
        let at = mid(&m.axis);
        match m.bend {
            // tubes and bars are bent or mitred as a matter of course: elbows, rails, hoops
            None if m.shape != Shape::Open => {}
            None => out.push(issue(
                Severity::Error,
                vec![m.key.clone()],
                at,
                K_BENT,
                vec![("name", name(&m.key)), ("shape", m.shape.name().to_string())],
                Some(Measure::flag()),
            )),
            Some(method) => {
                let need = min_bend_radius(m.shape, m.depth, method);
                if r + 1e-9 < need {
                    out.push(issue(
                        Severity::Error,
                        vec![m.key.clone()],
                        at,
                        K_RADIUS,
                        vec![
                            ("name", name(&m.key)),
                            ("radius", txt(r)),
                            ("min", txt(need)),
                        ],
                        Some(Measure::new(mm(r), mm(need), "mm")),
                    ));
                }
            }
        }
    }
}

/// Members indexed by their bounds grown by the reach of a node, 1 m cells.
struct Grid {
    cells: HashMap<(i64, i64, i64), Vec<usize>>,
    wide: Vec<usize>,
}

fn cell(v: f64) -> i64 {
    v.floor() as i64
}

fn reach(m: &Member) -> f64 {
    0.5 * m.depth + 0.05
}

impl Grid {
    fn new(members: &[Member]) -> Grid {
        let mut g = Grid { cells: HashMap::new(), wide: vec![] };
        for (i, m) in members.iter().enumerate() {
            let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
            for p in &m.axis {
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
            if lo[0] > hi[0] {
                continue;
            }
            let r = reach(m);
            let a = (cell(lo[0] - r), cell(lo[1] - r), cell(lo[2] - r));
            let b = (cell(hi[0] + r), cell(hi[1] + r), cell(hi[2] + r));
            let n = (b.0 - a.0 + 1) * (b.1 - a.1 + 1) * (b.2 - a.2 + 1);
            if n > 4096 {
                g.wide.push(i);
                continue;
            }
            for x in a.0..=b.0 {
                for y in a.1..=b.1 {
                    for z in a.2..=b.2 {
                        g.cells.entry((x, y, z)).or_default().push(i);
                    }
                }
            }
        }
        g
    }

    fn near(&self, p: [f64; 3]) -> impl Iterator<Item = usize> + '_ {
        let c = (cell(p[0]), cell(p[1]), cell(p[2]));
        self.cells.get(&c).into_iter().flatten().chain(self.wide.iter()).copied()
    }
}

/// The way across the straight axis of `m` to `p`, when most of the axis runs within half its
/// depth of the surface of `p`.
fn lies_along(m: &Member, p: &Mesh) -> Option<V3> {
    const STATIONS: usize = 9;
    let (a, b) = (m.axis[0], m.axis[1]);
    let near = 0.5 * m.depth + AXIS_TOL;
    let along = v3(b[0] - a[0], b[1] - a[1], b[2] - a[2]);
    let along = along * (1.0 / along.len());
    let (mut count, mut way) = (0, v3(0.0, 0.0, 0.0));
    for k in 0..STATIONS {
        let t = (k as f64 + 0.5) / STATIONS as f64;
        let [x, y, z] = std::array::from_fn(|i| a[i] + t * (b[i] - a[i]));
        let q = v3(x, y, z);
        let closest = p.triangles.iter().map(|tri| {
            let [a, b, c] = tri.map(|i| p.positions[i as usize]);
            mesh_dist::closest_on_triangle(q, a, b, c) - q
        });
        let Some(d) = closest.min_by(|a, b| a.len().total_cmp(&b.len())) else { continue };
        if d.len() <= near {
            count += 1;
            let across = d - along * d.dot(along);
            if across.len() > 1e-9 {
                way = way + across * (1.0 / across.len());
            }
        }
    }
    (2 * count > STATIONS && way.len() > 1e-9).then(|| way * (1.0 / way.len()))
}

/// A cleat or connection angle, however long: an angle section between two others. Both are at
/// least twice its section, run along it and bear on faces at an angle to each other; covers,
/// boards and packings do not. In doubt it is a member.
fn is_fixing(inp: &Input, m: &Member, cells: &BoxCells) -> bool {
    /// The other part's section over the fixing's, at least.
    const LARGER: f64 = 2.0;
    if m.axis.len() != 2 || !m.angle {
        return false;
    }
    let Some(own) = inp.parts.iter().find(|p| p.key == m.key) else { return false };
    let Some(mesh) = &own.mesh else { return false };
    let length = v3(m.axis[1][0] - m.axis[0][0], m.axis[1][1] - m.axis[0][1], m.axis[1][2] - m.axis[0][2]).len();
    let section = own.volume / length;
    let longest = |b: &[f64; 6]| (0..3).map(|k| b[k + 3] - b[k]).fold(0.0, f64::max);
    let around = cells.near(&own.bbox, AXIS_TOL).unwrap_or_else(|| (0..inp.parts.len()).collect());
    let mut ways: Vec<V3> = vec![];
    for k in around {
        let o = &inp.parts[k];
        // a member's own length: the box of a diagonal one is shorter than it
        let run = inp.members.iter().find(|x| x.key == o.key).map(|x| {
            x.axis.windows(2).map(|w| dot(sub(w[1], w[0]), sub(w[1], w[0])).sqrt()).sum::<f64>()
        });
        let larger = o.volume / run.unwrap_or_else(|| longest(&o.bbox)) >= LARGER * section;
        if o.key == m.key || !larger || box_gap(&own.bbox, &o.bbox) > AXIS_TOL {
            continue;
        }
        let Some(om) = &o.mesh else { continue };
        if !mesh_dist::mesh_distance(mesh, om).is_some_and(|c| c.dist <= AXIS_TOL) {
            continue;
        }
        let Some(way) = lies_along(m, om) else { continue };
        // faces 45 to 135 degrees apart, as the two legs of an angle
        if ways.iter().any(|w| w.dot(way).abs() <= std::f64::consts::FRAC_1_SQRT_2) {
            return true;
        }
        ways.push(way);
    }
    false
}

/// Whether two straight members run parallel past one another: such axes never meet at a node.
fn side_by_side(m: &Member, o: &Member) -> bool {
    let (&[a, b], &[c, d]) = (&m.axis[..], &o.axis[..]) else { return false };
    let (u, v) = (sub(b, a), sub(d, c));
    let (lu, lv) = (dot(u, u).sqrt(), dot(v, v).sqrt());
    if lu < 1e-9 || lv < 1e-9 || (dot(u, v) / (lu * lv)).abs() < 1.0 - 1e-6 {
        return false;
    }
    let at = |p: [f64; 3]| dot(sub(p, c), v) / lv;
    let (s, t) = (at(a), at(b));
    // further past each other than their sections: a lap or an offset splice stays a miss
    s.max(t).min(lv) - s.min(t).max(0.0) > m.depth.max(o.depth)
}

/// Room a cut-back end may leave to the face, for an end plate and its bolts, m.
const END_GAP_MAX: f64 = 0.05;

/// The way from the straight axis of `o` out to `end`, when the line of an axis coming from
/// `from` runs on from there into that axis at an angle.
fn runs_into(end: [f64; 3], from: [f64; 3], o: &Member) -> Option<(V3, V3)> {
    let &[c, d] = &o.axis[..] else { return None };
    let point = |p: [f64; 3]| v3(p[0], p[1], p[2]);
    let (e, c, d) = (point(end), point(c), point(d));
    let (way, along) = (e - point(from), d - c);
    if way.len() < 1e-9 || along.len() < 1e-9 || way.dot(along).abs() > (1.0 - 1e-6) * way.len() * along.len() {
        return None;
    }
    let on = e + way * (2.0 * reach(o) / way.len());
    let (p, node) = mesh_dist::closest_segments(e, on, c, d);
    let foot = c + along * ((e - c).dot(along) / along.dot(along));
    ((p - node).len() <= AXIS_TOL).then_some((foot, e - foot))
}

/// Whether the end `end` of an axis coming from `from` is cut back to the straight member `o` of
/// mesh `body`: its line runs on to the node, and it stops on a face of the body, a web included,
/// or just outside it.
fn cut_back(end: [f64; 3], from: [f64; 3], o: &Member, body: &Mesh) -> bool {
    let Some((foot, out)) = runs_into(end, from, o) else { return false };
    if out.len() < 1e-9 {
        return false;
    }
    let e = foot + out;
    let on_face = body.triangles.iter().any(|tri| {
        let [a, b, c] = tri.map(|i| body.positions[i as usize]);
        // a face turned towards the end, not a cap the end happens to lie in
        let normal = (b - a).cross(c - a);
        normal.dot(out).abs() > std::f64::consts::FRAC_1_SQRT_2 * normal.len() * out.len()
            && (mesh_dist::closest_on_triangle(e, a, b, c) - e).len() <= AXIS_TOL
    });
    let face = body.positions.iter().map(|&q| (q - foot).dot(out) / out.len()).fold(0.0, f64::max);
    on_face || (out.len() >= face - AXIS_TOL && out.len() <= face + END_GAP_MAX)
}

/// Whether an end of `o` has come to `m` to make its node there; how well it does is judged
/// from that end, and `m` running on past it by `at` misses nothing. A closed axis has no end
/// to judge it from, and an end far from `at` says nothing about it.
fn comes_to(o: &Member, m: &Member, at: [f64; 3]) -> bool {
    let n = o.axis.len();
    if o.closed {
        return false;
    }
    let at = v3(at[0], at[1], at[2]);
    [(o.axis[0], o.axis[1]), (o.axis[n - 1], o.axis[n - 2])]
        .into_iter()
        .any(|(end, from)| {
            runs_into(end, from, m)
                .is_some_and(|(foot, out)| out.len() <= reach(m) && (foot - at).len() <= reach(m) + reach(o))
        })
}

fn rule_axis(inp: &Input, out: &mut Vec<Issue>) {
    let mut cells = BoxCells::default();
    for (k, p) in inp.parts.iter().enumerate() {
        cells.add(k, &p.bbox);
    }
    let mut known: HashMap<usize, bool> = HashMap::new();
    let mut fixing = |i: usize| *known.entry(i).or_insert_with(|| is_fixing(inp, &inp.members[i], &cells));
    let grid = Grid::new(&inp.members);
    let bodies: HashMap<&ElKey, &Mesh> =
        inp.parts.iter().filter_map(|p| Some((&p.key, p.mesh.as_deref()?))).collect();
    // an end of `m` cut back to the face of `o`
    let cut = |m: &Member, o: &Member| {
        let n = m.axis.len();
        let Some(body) = bodies.get(&o.key) else { return [false; 2] };
        [cut_back(m.axis[0], m.axis[1], o, body), cut_back(m.axis[n - 1], m.axis[n - 2], o, body)]
    };
    let mut seen = std::collections::HashSet::new();
    // parts whose missed node went unreported because they are fixings
    let mut taken = std::collections::BTreeSet::new();
    for (i, m) in inp.members.iter().enumerate() {
        if !m.bearing || m.closed || m.ecc || m.axis.len() < 2 {
            continue;
        }
        for (side, end) in [m.axis[0], m.axis[m.axis.len() - 1]].into_iter().enumerate() {
            let mut touching = false;
            let mut nearest: Option<(usize, f64)> = None;
            let mut passed = vec![];
            for j in grid.near(end) {
                if j == i || inp.members[j].ecc {
                    continue;
                }
                let o = &inp.members[j];
                let d = dist_polyline(end, &o.axis);
                if d <= AXIS_TOL {
                    touching = true;
                    break;
                }
                // any body can be what an end rests on, only a frame member can be missed
                // asked of every member in reach, so the answer does not hang on their order
                if o.bearing && d <= reach(o) && cut(m, o)[side] {
                    touching = true;
                    break;
                }
                if o.bearing && d <= reach(o) && nearest.is_none_or(|n| d < n.1) {
                    // the other one ends on this one, or only runs beside it
                    if side_by_side(m, o) || comes_to(o, m, end) {
                        continue;
                    }
                    if fixing(j) {
                        passed.push(j);
                    } else {
                        nearest = Some((j, d));
                    }
                }
            }
            if !touching {
                taken.extend(passed);
            }
            if let (false, Some((j, d))) = (touching, nearest) {
                if fixing(i) {
                    taken.insert(i);
                    continue;
                }
                // One finding per pair of members, whichever end sees the miss first.
                if !seen.insert((i.min(j), i.max(j))) {
                    continue;
                }
                let o = &inp.members[j];
                out.push(issue(
                    Severity::Error,
                    vec![m.key.clone(), o.key.clone()],
                    Some(end),
                    K_AXIS,
                    vec![("a", name(&m.key)), ("b", name(&o.key)), ("gap", txt(d))],
                    Some(Measure::new(mm(d), mm(AXIS_TOL), "mm")),
                ));
            }
        }
    }
    if !taken.is_empty() {
        let keys: Vec<ElKey> = taken.iter().map(|&i| inp.members[i].key.clone()).collect();
        // the text goes into an AI's context: the first few stand for a long list
        let mut ids = keys.iter().take(10).map(name).collect::<Vec<_>>().join(", ");
        if keys.len() > 10 {
            ids.push_str(", …");
        }
        let count = keys.len();
        out.push(issue(
            Severity::Info,
            keys,
            None,
            K_FIXING,
            vec![("count", count.to_string()), ("ids", ids)],
            Some(Measure::new(count as f64, 0.0, "count")),
        ));
    }
}

fn rule_tiny(inp: &Input, out: &mut Vec<Issue>) {
    for p in &inp.parts {
        let floor = if p.thin_ok { MIN_SHEET } else { MIN_PART };
        if p.min_dim < floor {
            out.push(issue(
                Severity::Error,
                vec![p.key.clone()],
                Some(center(&p.bbox)),
                K_TINY,
                vec![("name", name(&p.key)), ("size", txt(p.min_dim))],
                Some(Measure::new(mm(p.min_dim), mm(floor), "mm")),
            ));
        }
    }
}

fn rule_sliver(inp: &Input, out: &mut Vec<Issue>) {
    slivers(inp, EXACT_GAP_PAIRS, out);
}

/// `cap` mesh pairs are measured. Boxes of shaped parts lie closer than the parts themselves, so
/// a pair of meshes left unmeasured is neither a gap nor passed: it is counted. A pair without two
/// meshes is judged by its boxes; `near_pairs` itself stops at `MAX_PAIRS`.
pub(super) fn slivers(inp: &Input, cap: usize, out: &mut Vec<Issue>) {
    let boxes: Vec<[f64; 6]> = inp.parts.iter().map(|p| p.bbox).collect();
    let mut exact = 0usize;
    let mut skipped = 0usize;
    for (i, j) in near_pairs(&boxes, SLIVER_MAX) {
        let (a, b) = (&inp.parts[i], &inp.parts[j]);
        let gap = match (&a.mesh, &b.mesh) {
            // probe only: the rule as it was, to time both in one run
            (Some(x), Some(y)) if std::env::var_os("DDC_OLD_GAPS").is_some() => {
                exact += 1;
                if exact <= 60_000 {
                    mesh_dist::mesh_distance(x, y).map(|c| c.dist)
                } else {
                    Some(box_gap(&a.bbox, &b.bbox))
                }
            }
            (Some(x), Some(y)) => {
                let measured = (exact < cap).then(|| mesh_dist::mesh_gap_below(x, y, SLIVER_MAX));
                exact += 1;
                let measured = measured.flatten();
                if measured.is_none() {
                    skipped += 1;
                }
                measured
            }
            _ => Some(box_gap(&a.bbox, &b.bbox)),
        };
        let Some(g) = gap else { continue };
        if g > GRID_GAP && g < SLIVER_MAX {
            out.push(issue(
                Severity::Warning,
                vec![a.key.clone(), b.key.clone()],
                Some(center(&a.bbox)),
                K_SLIVER,
                vec![("a", name(&a.key)), ("b", name(&b.key)), ("gap", format!("{:.3}", mm(g)))],
                Some(Measure::new(mm(g), mm(SLIVER_MAX), "mm")),
            ));
        }
    }
    if skipped > 0 {
        out.push(issue(Severity::Info, vec![], None, K_UNMEASURED, vec![("count", skipped.to_string())], None));
    }
}

fn rule_plate(inp: &Input, out: &mut Vec<Issue>) {
    for p in &inp.plates {
        let Some((thin, t)) = p
            .joined
            .iter()
            .filter(|j| j.1 > 0.0)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|j| (&j.0, j.1))
        else {
            continue;
        };
        if p.thick > PLATE_RATIO_MAX * t + 1e-9 {
            out.push(issue(
                Severity::Warning,
                vec![p.key.clone(), thin.clone()],
                None,
                K_PLATE,
                vec![("name", name(&p.key)), ("thick", txt(p.thick)), ("thin", txt(t))],
                Some(Measure::new(p.thick / t, PLATE_RATIO_MAX, "count")),
            ));
        }
    }
}

fn rule_bolt(inp: &Input, out: &mut Vec<Issue>) {
    for b in &inp.bolts {
        let dm = mm(b.d);
        let k = vec![b.key.clone()];
        if !BOLT_SERIES_MM.iter().any(|s| (s - dm).abs() < 0.05) {
            out.push(issue(
                Severity::Error,
                k.clone(),
                None,
                K_BOLT_D,
                vec![("name", name(&b.key)), ("d", txt(b.d))],
                Some(Measure::flag()),
            ));
        }
        let d0 = b.hole.unwrap_or(b.d + 0.002);
        if let Some(h) = b.hole {
            let c = mm(h - b.d);
            if c < HOLE_CLEARANCE_MM.0 - 1e-9 || c > HOLE_CLEARANCE_MM.1 + 1e-9 {
                out.push(issue(
                    Severity::Error,
                    k.clone(),
                    None,
                    K_BOLT_HOLE,
                    vec![("name", name(&b.key)), ("hole", txt(h)), ("d", txt(b.d))],
                    Some(Measure::new(c, HOLE_CLEARANCE_MM.1, "mm")),
                ));
            }
        }
        for (v, f, key) in [(b.edge, EDGE_MIN, K_BOLT_EDGE), (b.pitch, PITCH_MIN, K_BOLT_PITCH)] {
            if let Some(v) = v.filter(|v| *v + 1e-9 < f * d0) {
                out.push(issue(
                    Severity::Error,
                    k.clone(),
                    None,
                    key,
                    vec![("name", name(&b.key)), ("dist", txt(v)), ("min", txt(f * d0))],
                    Some(Measure::new(mm(v), mm(f * d0), "mm")),
                ));
            }
        }
    }
}

fn rule_rebar(inp: &Input, out: &mut Vec<Issue>) {
    for r in &inp.rebar {
        if let Some(c) = r.cover {
            let need = r.d.max(COVER_FLOOR);
            if c + 1e-9 < need {
                out.push(issue(
                    Severity::Error,
                    vec![r.key.clone()],
                    None,
                    K_COVER,
                    vec![("name", name(&r.key)), ("cover", txt(c)), ("min", txt(need))],
                    Some(Measure::new(mm(c), mm(need), "mm")),
                ));
            }
        }
        if let Some((lo, hi)) = r.spacing {
            if lo + 1e-9 < STIRRUP_SPACING.0 || hi > STIRRUP_SPACING.1 + 1e-9 {
                let bad = if hi > STIRRUP_SPACING.1 { hi } else { lo };
                out.push(issue(
                    Severity::Error,
                    vec![r.key.clone()],
                    None,
                    K_STIRRUP,
                    vec![
                        ("name", name(&r.key)),
                        ("spacing", txt(bad)),
                        ("min", txt(STIRRUP_SPACING.0)),
                        ("max", txt(STIRRUP_SPACING.1)),
                    ],
                    Some(Measure::new(mm(bad), mm(STIRRUP_SPACING.1), "mm")),
                ));
            }
        }
    }
}

fn rule_stair(inp: &Input, out: &mut Vec<Issue>) {
    for s in &inp.stairs {
        for (v, lim, key) in [(s.riser, RISER, K_RISER), (s.tread, TREAD, K_TREAD)] {
            if v + 1e-9 < lim.0 || v > lim.1 + 1e-9 {
                let limit = if v > lim.1 { lim.1 } else { lim.0 };
                out.push(issue(
                    Severity::Error,
                    vec![s.key.clone()],
                    None,
                    key,
                    vec![
                        ("name", name(&s.key)),
                        ("value", txt(v)),
                        ("min", txt(lim.0)),
                        ("max", txt(lim.1)),
                    ],
                    Some(Measure::new(mm(v), mm(limit), "mm")),
                ));
            }
        }
    }
}

fn find(uf: &mut [usize], mut i: usize) -> usize {
    while uf[i] != i {
        uf[i] = uf[uf[i]];
        i = uf[i];
    }
    i
}

fn rule_floating(inp: &Input, out: &mut Vec<Issue>) {
    let Some(ground) = inp.ground_z else { return };
    let n = inp.parts.len();
    let mut boxes: Vec<[f64; 6]> =
        inp.parts.iter().map(|p| p.bbox).chain(inp.built.iter().map(|b| b.1)).collect();
    let mut pairs = near_pairs(&boxes, BUILT_TOL);
    let mut held = inp.supports.clone();
    // a cut list would call carried floors floating: then walls and floors only carry the parts
    if pairs.len() >= MAX_PAIRS {
        held.extend(boxes.split_off(n));
        pairs = near_pairs(&boxes, AXIS_TOL);
    }
    let key_of = |i: usize| if i < n { &inp.parts[i].key } else { &inp.built[i - n].0 };
    // a basement or site level below zero does not lift the ground floor off the ground
    let built_ground = ground.max(0.0);
    let mut uf: Vec<usize> = (0..boxes.len()).collect();
    for (i, j) in pairs {
        // drawn walls and floors are not set out to the axis tolerance
        if i < n && j < n && box_gap(&boxes[i], &boxes[j]) > AXIS_TOL {
            continue;
        }
        let (a, b) = (find(&mut uf, i), find(&mut uf, j));
        uf[a] = b;
    }
    let mut grounded = vec![false; boxes.len()];
    let mut supports = BoxCells::default();
    for (k, s) in held.iter().enumerate() {
        supports.add(k, s);
    }
    for (i, b) in boxes.iter().enumerate() {
        let tol = if i < n { AXIS_TOL } else { BUILT_TOL };
        let on = |k: usize| box_gap(b, &held[k]) <= tol;
        let on_support = || match supports.near(b, tol) {
            Some(v) => v.into_iter().any(on),
            None => (0..held.len()).any(on),
        };
        let on_facade = || i >= n && inp.facades.iter().any(|f| box_gap(b, f) <= BUILT_TOL);
        let floor = if i < n { ground + GROUND_TOL } else { built_ground + GROUND_TOL.max(BUILT_TOL) };
        if b[2] <= floor || on_support() || on_facade() {
            let r = find(&mut uf, i);
            grounded[r] = true;
        }
    }
    let mut comps: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..boxes.len() {
        let r = find(&mut uf, i);
        comps.entry(r).or_default().push(i);
    }
    let mut floating: Vec<Vec<usize>> =
        comps.into_iter().filter(|(r, _)| !grounded[*r]).map(|(_, v)| v).collect();
    floating.sort_by_key(|v| v[0]);
    for c in floating {
        let low = c.iter().copied().min_by(|&a, &b| boxes[a][2].total_cmp(&boxes[b][2]));
        let Some(low) = low else { continue };
        // a second building or a split level starts on its own level with nothing under it
        if low >= n && inp.on_level.contains(key_of(low)) && !stands_over(&boxes, n, &held, &c, low) {
            continue;
        }
        let gap = boxes[low][2] - if low < n { ground } else { built_ground };
        // walls and floors are judged by their boxes alone: a warning, not an error
        let severity = if c.iter().any(|&i| i >= n) { Severity::Warning } else { Severity::Error };
        out.push(issue(
            severity,
            c.iter().take(5).map(|&i| key_of(i).clone()).collect(),
            Some(center(&boxes[low])),
            K_FLOAT,
            vec![("name", name(key_of(low))), ("count", c.len().to_string())],
            Some(Measure::new(mm(gap), 0.0, "mm")),
        ));
    }
}

/// Is anything outside the group `c` modelled below its lowest member, in plan under the group?
fn stands_over(boxes: &[[f64; 6]], n: usize, supports: &[[f64; 6]], c: &[usize], low: usize) -> bool {
    let under = |o: &[f64; 6]| {
        o[2] < boxes[low][2] - BUILT_TOL
            && c.iter().any(|&i| (0..2).all(|k| o[k] < boxes[i][k + 3] && o[k + 3] > boxes[i][k]))
    };
    let members: std::collections::HashSet<usize> = c.iter().copied().collect();
    // parts do not count: a buried pipe is no floor to stand on
    boxes.iter().enumerate().skip(n).any(|(i, o)| !members.contains(&i) && under(o)) || supports.iter().any(under)
}

/// Mean thickness of a closed body: twice the volume over the surface (exact for a slab).
fn mean_thick(p: &Part) -> Option<f64> {
    (p.volume > 0.0 && p.area > 0.0).then(|| 2.0 * p.volume / p.area)
}

/// Solid glass, filled blocks and sizes out of proportion with a building.
fn rule_mass(inp: &Input, out: &mut Vec<Issue>) {
    for p in &inp.parts {
        let size = (0..3).map(|k| p.bbox[k + 3] - p.bbox[k]).fold(0.0, f64::max);
        if size > PART_SIZE_MAX {
            out.push(issue(
                Severity::Warning,
                vec![p.key.clone()],
                Some(center(&p.bbox)),
                K_SIZE,
                vec![("name", name(&p.key)), ("size", format!("{size:.0}"))],
                Some(Measure::new(size, PART_SIZE_MAX, "m")),
            ));
            continue;
        }
        let Some(t) = mean_thick(p) else { continue };
        if p.glass && t > GLASS_MAX {
            out.push(issue(
                Severity::Warning,
                vec![p.key.clone()],
                Some(center(&p.bbox)),
                K_GLASS,
                vec![("name", name(&p.key)), ("thick", txt(t)), ("volume", format!("{:.0}", p.volume))],
                Some(Measure::new(mm(t), mm(GLASS_MAX), "mm")),
            ));
        } else if p.volume > BULK_VOLUME && t > BULK_THICK {
            out.push(issue(
                Severity::Warning,
                vec![p.key.clone()],
                Some(center(&p.bbox)),
                K_BULK,
                vec![("name", name(&p.key)), ("thick", format!("{t:.1}")), ("volume", format!("{:.0}", p.volume))],
                Some(Measure::new(t, BULK_THICK, "m")),
            ));
        }
    }
}

/// A body that sticks far out of the hull of the walls, slabs and columns: a gable turned flat
/// onto a facade, a part placed in the wrong frame.
fn rule_outline(inp: &Input, out: &mut Vec<Issue>) {
    // roofs overhang the walls, so they are left out
    let walls = inp.built.iter().filter(|b| b.0 .0 != "roof").map(|b| &b.1);
    let bounds: Vec<&[f64; 6]> = inp.supports.iter().chain(walls).collect();
    if bounds.len() < 4 {
        return;
    }
    let mut hull = [f64::MAX, f64::MAX, f64::MAX, f64::MIN, f64::MIN, f64::MIN];
    for s in bounds {
        for k in 0..3 {
            hull[k] = hull[k].min(s[k]);
            hull[k + 3] = hull[k + 3].max(s[k + 3]);
        }
    }
    for p in &inp.parts {
        let b = &p.bbox;
        let past = (0..2)
            .map(|k| (hull[k] - b[k]).max(b[k + 3] - hull[k + 3]))
            .fold(0.0, f64::max);
        // lowest part of the body above the hull's top is a roof or a mast, not outside
        if past > OUTLINE_MARGIN && b[2] < hull[5] {
            out.push(issue(
                Severity::Warning,
                vec![p.key.clone()],
                Some(center(b)),
                K_OUTSIDE,
                vec![("name", name(&p.key)), ("past", format!("{past:.1}"))],
                Some(Measure::new(past, OUTLINE_MARGIN, "m")),
            ));
        }
    }
}

/// All pure rules, in the order the person reads them.
pub fn analyze(inp: &Input) -> Vec<Issue> {
    let mut v = vec![];
    {
        let _s = crate::perf::span("realism.bent");
        rule_bent(inp, &mut v);
    }
    {
        let _s = crate::perf::span("realism.axis");
        rule_axis(inp, &mut v);
    }
    {
        let _s = crate::perf::span("realism.tiny");
        rule_tiny(inp, &mut v);
    }
    {
        let _s = crate::perf::span("realism.sliver");
        rule_sliver(inp, &mut v);
    }
    {
        let _s = crate::perf::span("realism.plate");
        rule_plate(inp, &mut v);
    }
    {
        let _s = crate::perf::span("realism.bolt");
        rule_bolt(inp, &mut v);
    }
    {
        let _s = crate::perf::span("realism.rebar");
        rule_rebar(inp, &mut v);
    }
    {
        let _s = crate::perf::span("realism.stair");
        rule_stair(inp, &mut v);
    }
    {
        let _s = crate::perf::span("realism.floating");
        rule_floating(inp, &mut v);
    }
    rule_mass(inp, &mut v);
    rule_outline(inp, &mut v);
    v
}

fn into_findings(
    issues: Vec<Issue>,
    w: &Within,
    id: &'static str,
    out: &mut Vec<Finding>,
) {
    // about the whole model: neither a scope nor the finding cap may hide it
    let (notes, issues): (Vec<_>, Vec<_>) = issues.into_iter().partition(|i| i.msg_key == K_UNMEASURED);
    out.extend(notes.into_iter().map(|i| Finding {
        rule: id,
        severity: i.severity,
        elements: i.keys,
        at: i.at,
        msg_key: i.msg_key,
        args: i.args,
        fix: Fix::None,
        measure: i.measure,
    }));
    let mut sink = Sink::new(out, id);
    for i in issues {
        if !i.keys.iter().any(|k| w.has(&k.0, k.1)) {
            continue;
        }
        let Some(m) = i.measure else { continue };
        // past the cap the sink counts, so the note of what did not fit is made
        sink.add(i.severity, i.keys, i.at, i.msg_key, i.args, Fix::None, m);
    }
    sink.done();
}

/// The critique without the fixing note: what there is to correct, the cap note included.
pub fn faults(m: &Model, scope: &CheckScope) -> Result<Vec<Finding>, Error> {
    let mut v = critique(m, scope)?;
    v.retain(|f| f.msg_key != K_FIXING && f.msg_key != K_UNMEASURED);
    Ok(v)
}

/// The registered rule: the pure checks over the solids, rebar and stairs of the model.
pub(super) struct Realism;

impl CheckRule for Realism {
    fn id(&self) -> &'static str {
        "realism"
    }
    fn run(&self, m: &Model, scope: &CheckScope, out: &mut Vec<Finding>) -> Result<(), Error> {
        let collect = crate::perf::span("realism.collect");
        let inp = super::realism_input::collect(m)?;
        drop(collect);
        into_findings(analyze(&inp), &Within::new(scope), self.id(), out);
        Ok(())
    }
}

/// What the AI sees after a step: the realism findings plus doors and windows that are not
/// hosted or intersect (the opening rules) and placement off a level or a shaft, all as plain
/// findings.
pub fn critique(m: &Model, scope: &CheckScope) -> Result<Vec<Finding>, Error> {
    let mut out = vec![];
    Realism.run(m, scope, &mut out)?;
    for r in [
        &super::rule_opening::NoHost as &dyn CheckRule,
        &super::rule_opening::OutsideWall,
        &super::rule_opening::OpeningOverlap,
        &super::rule_place::OffLevel,
        &super::rule_place::ShaftCutsNothing,
        &super::rule_place::StairOutsideShaft,
        &super::rule_follow::RoomAboveStorey,
        &super::rule_follow::WallInOpening,
    ] {
        r.run(m, scope, &mut out)?;
    }
    super::finalize(m, &mut out);
    out.sort_by_key(|f| f.severity);
    Ok(out)
}
