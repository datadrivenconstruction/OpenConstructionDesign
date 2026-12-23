// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Load take-down for preliminary sizing. Every floor and roof is cut into small cells, each cell
//! goes to the nearest beam, wall or column under it, members that rest on others pass their
//! reactions on, and what reaches the lowest members is the load on the foundations. Beams are
//! simply supported between what holds them. Works on any plan, regular grid or not. It is no
//! structural analysis: no earthquake, no second order effects; wind is a load of its own in
//! [`struct_wind`](super::struct_wind).

use super::member_fit::{stuff, Stuff, P};
use super::rows::sql_rows;
use super::struct_tools::ground;
use ddc_model::{Gravity, GravityPart, GravityShape, MemberShape, Model};
use std::collections::{BTreeMap, HashMap};

/// Reach in plan of a member end to what holds it, m.
const REACH: f64 = 0.35;
/// Least thickness of a wall that carries floors, m.
pub(super) const BEARING: f64 = 0.14;
/// Directions closer than this run along each other (cos 11.5 degrees).
const ALONG: f64 = 0.98;

use super::struct_punch::Punch;

/// Assumed loads, kN/m2, and the factor on all of them for strength.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loads {
    /// finishes, partitions and services on every floor, besides the floor's own weight
    pub dead: f64,
    pub live: f64,
    /// light roofing with snow or maintenance load, on roof beams that carry no slab
    pub roof: f64,
    pub factor: f64,
    /// Which of dead (1), live (2), roof (4) the request gave; the others are assumed.
    pub given: u8,
    /// Net wind pressure on the facade, kN/m2, and the one that lifts light roofs; never assumed.
    pub wind: Option<f64>,
    pub lift: Option<f64>,
    /// Bits of dead (1) and live (2) for which every slab has a load stored in the model.
    pub stored: u8,
    /// Own weight only: the loads stored in the model are left out too.
    pub own_only: bool,
    /// What size_members was given to check punching of flat slabs.
    pub punch: Punch,
}

impl Default for Loads {
    fn default() -> Self {
        Loads {
            dead: 1.5,
            live: 3.0,
            roof: 1.5,
            factor: 1.4,
            given: 0,
            wind: None,
            lift: None,
            stored: 0,
            own_only: false,
            punch: Punch::default(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Column,
    Beam,
    Truss,
    Wall,
}

/// One span of a beam at a support it continues over: the support, the other end of the span
/// (both distances along) and the length of the span on the far side of the support.
#[derive(Clone, Copy, Debug)]
pub(super) struct Tie {
    at: f64,
    far: f64,
    other: f64,
    /// The span beside it when it is another element: its unit, support and other end.
    peer: Option<(usize, f64, f64)>,
    /// That span's own moment at the support, filled once the loads are down.
    beside: f64,
}

/// A part of one line: a column, a wall, or a beam with the beams that continue it.
#[derive(Clone, Debug)]
pub(super) struct Unit {
    pub kind: Kind,
    pub ids: Vec<i64>,
    pub level: i64,
    pub mtype: i64,
    /// The axis; a column runs foot to top.
    pub pts: Vec<P>,
    /// Distance along the axis to every point of `pts`: in plan, for a column its length.
    s: Vec<f64>,
    pub b: f64,
    pub h: f64,
    pub stuff: Stuff,
    /// Own weight and the share of the decks, kN.
    pub own: f64,
    pub spread: f64,
    /// Where `spread` sits: distance along, kN and the length along that each lump covers.
    pub line: Vec<(f64, f64, f64)>,
    /// Point loads (distance along, kN).
    pub points: Vec<(f64, f64)>,
    /// What continuity may add to the loads on it (distance along, kN): for design, not in `total`.
    pub raised: Vec<(f64, f64)>,
    /// The supports it continues over.
    pub over: Vec<Tie>,
    /// What holds it: distance along, the unit below and the place on that unit.
    pub on: Vec<(f64, usize, f64)>,
    /// Places where others meet it (a column is held sideways there).
    pub held: Vec<f64>,
    /// Carries light roofing, no slab.
    pub roof: bool,
}

/// One span between supports (`cantilever`: beyond the last one), characteristic: moment and shear
/// of the simple beam; `d` the uniform-load moment that deflects as much; `fixed` the largest
/// moment with both ends held stiff.
#[derive(Clone, Copy, Debug)]
pub(super) struct Span {
    pub l: f64,
    pub m: f64,
    pub v: f64,
    pub d: f64,
    pub fixed: f64,
    pub cantilever: bool,
}

/// A simple span `l` under `w` per metre and `loads` (distance from its start, kN).
fn simple(l: f64, w: f64, loads: &[(f64, f64)]) -> Span {
    let mut loads = loads.to_vec();
    loads.sort_by(|a, b| a.0.total_cmp(&b.0));
    let ra = w * l / 2.0 + loads.iter().map(|(a, p)| p * (l - a) / l).sum::<f64>();
    let rb = w * l / 2.0 + loads.iter().map(|(a, p)| p * a / l).sum::<f64>();
    // moments of the held ends
    let (ma, mb) = loads.iter().fold((w * l * l / 12.0, w * l * l / 12.0), |(ma, mb), (a, p)| {
        let b = l - a;
        (ma + p * a * b * b / (l * l), mb + p * a * a * b / (l * l))
    });
    // largest moment between the ends, `ea` and `eb` hogging at them
    let peak = |ea: f64, eb: f64| {
        let start = ra + (ea - eb) / l;
        let (mut best, mut m, mut x, mut v) = (0.0f64, -ea, 0.0, start);
        for (a, p) in loads.iter().copied().chain([(l, 0.0)]) {
            if w > 0.0 && v > 0.0 && v / w < a - x {
                best = best.max(m + v * v / (2.0 * w));
            }
            let d = a - x;
            m += v * d - w * d * d / 2.0;
            v -= w * d + p;
            x = a;
            best = best.max(m);
        }
        best
    };
    let sag = (12..=28).map(|k| {
        let x = l * k as f64 / 40.0;
        let uniform = w * x * (l * l * l - 2.0 * l * x * x + x * x * x) / 24.0;
        uniform
            + loads
                .iter()
                .map(|(a, p)| {
                    let (near, x, b) = if x <= *a { (*p, x, l - a) } else { (*p, l - x, *a) };
                    near * b * x * (l * l - b * b - x * x) / (6.0 * l)
                })
                .sum::<f64>()
    });
    let d = sag.fold(0.0, f64::max) * 9.6 / (l * l);
    Span { l, m: peak(0.0, 0.0), v: ra.max(rb), d, fixed: peak(ma, mb).max(ma).max(mb), cantilever: false }
}

/// The highest load per metre of lumps over a sixth of the span, when they fill it so evenly that
/// the floor may as well span one way: then the whole span takes that much.
fn one_way(l: f64, lumps: &[(f64, f64, f64)]) -> Option<f64> {
    const N: usize = 6;
    let bin = l / N as f64;
    let mut at = [0.0f64; N];
    for (x, p, width) in lumps {
        let (lo, hi) = ((x - width / 2.0).max(0.0), (x + width / 2.0).min(l));
        for (k, v) in at.iter_mut().enumerate() {
            let over = hi.min((k + 1) as f64 * bin) - lo.max(k as f64 * bin);
            if over > 0.0 {
                *v += p * over / (hi - lo);
            }
        }
    }
    let top = at.iter().copied().fold(0.0, f64::max) / bin;
    let total: f64 = at.iter().sum();
    // a triangle fills 0.6 of its peak, two-way bays up to 1.8 : 1 less than 0.72
    (total > 0.0 && total >= 0.72 * top * l).then_some(top)
}

impl Unit {
    pub(super) fn len(&self) -> f64 {
        self.s.last().copied().unwrap_or(0.0)
    }

    pub(super) fn total(&self) -> f64 {
        self.own + self.spread + self.points.iter().map(|p| p.1).sum::<f64>()
    }

    /// The load to size for: the real one and what continuity may add.
    pub(super) fn design(&self) -> f64 {
        self.total() + self.raised.iter().map(|p| p.1).sum::<f64>()
    }

    /// The moment that would hold the span of `t` at its support, the other end free: its own
    /// weight, the floor and the point loads on it, not what continuity added above.
    fn propped(&self, t: &Tie) -> f64 {
        let l = (t.at - t.far).abs().max(1e-6);
        let w = self.own / self.len().max(1e-6);
        let inside = |x: f64| x > t.at.min(t.far) + 1e-6 && x < t.at.max(t.far) - 1e-6;
        let loads = self.line.iter().map(|x| (x.0, x.1)).chain(self.points.iter().copied());
        let point = |(x, p): (f64, f64)| {
            let a = (x - t.far).abs();
            p * a * (l * l - a * a) / (2.0 * l * l)
        };
        w * l * l / 8.0 + loads.filter(|x| inside(x.0)).map(point).sum::<f64>()
    }

    /// The moment to size the top of the beam for over the supports it continues over, never
    /// under that of the longer neighbour span under the same load per metre.
    pub(super) fn support_moment(&self) -> f64 {
        let at = |t: &Tie| self.propped(t) * (t.other / (t.at - t.far).abs().max(1e-6)).powi(2).max(1.0);
        self.over.iter().map(at).chain(self.over.iter().map(|t| t.beside)).fold(0.0, f64::max)
    }

    pub(super) fn z(&self) -> (f64, f64) {
        self.pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| (a.0.min(p.2), a.1.max(p.2)))
    }

    /// The axis point nearest to `p` in plan: distance in plan, distance along, its height.
    fn foot(&self, p: P) -> (f64, f64, f64) {
        let mut best = (f64::INFINITY, 0.0, 0.0);
        for k in 0..self.pts.len().saturating_sub(1) {
            let (a, b) = (self.pts[k], self.pts[k + 1]);
            let d = (b.0 - a.0, b.1 - a.1);
            let l2 = d.0 * d.0 + d.1 * d.1;
            let t = if l2 < 1e-12 { 0.0 } else { (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / l2).clamp(0.0, 1.0) };
            let q = (a.0 + d.0 * t, a.1 + d.1 * t);
            let off = (p.0 - q.0).hypot(p.1 - q.1);
            if off < best.0 - 1e-9 {
                best = (off, self.s[k] + (self.s[k + 1] - self.s[k]) * t, a.2 + (b.2 - a.2) * t);
            }
        }
        best
    }

    /// The axis point at `s` along.
    pub(super) fn at(&self, s: f64) -> P {
        for k in 0..self.pts.len() - 1 {
            if s <= self.s[k + 1] || k + 2 == self.pts.len() {
                let d = (self.s[k + 1] - self.s[k]).max(1e-9);
                let t = ((s - self.s[k]) / d).clamp(0.0, 1.0);
                let (a, b) = (self.pts[k], self.pts[k + 1]);
                return (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t);
            }
        }
        self.pts[0]
    }

    pub(super) fn dir(&self) -> (f64, f64) {
        let (a, b) = (self.pts[0], self.pts[self.pts.len() - 1]);
        let l = (b.0 - a.0).hypot(b.1 - a.1).max(1e-9);
        ((b.0 - a.0) / l, (b.1 - a.1) / l)
    }

    /// Supports along the axis, close ones as one.
    pub(super) fn supports(&self) -> Vec<f64> {
        let mut v: Vec<f64> = self.on.iter().map(|o| o.0).collect();
        v.sort_by(f64::total_cmp);
        v.dedup_by(|a, b| (*a - *b).abs() < REACH);
        v
    }

    /// Spans with the characteristic moment and shear of simple beams between the supports, under
    /// the floor load as it lies along the beam; a long, evenly filled span as one-way.
    pub(super) fn spans(&self) -> Vec<Span> {
        let l = self.len();
        let sup = self.supports();
        let w = self.own / l.max(1e-6);
        let given = || self.points.iter().chain(&self.raised).copied();
        let loads = || self.line.iter().map(|x| (x.0, x.1)).chain(given());
        let mut out = vec![];
        let (Some(&first), Some(&last)) = (sup.first(), sup.last()) else { return out };
        for (c, start) in [(first, true), (l - last, false)] {
            if c <= 0.05 {
                continue;
            }
            let (mut m, mut v) = (w * c * c / 2.0, w * c);
            for (x, p) in loads() {
                let arm = if start { first - x } else { x - last };
                if arm > 1e-6 {
                    m += p * arm;
                    v += p;
                }
            }
            out.push(Span { l: c, m, v, d: m, fixed: m, cantilever: true });
        }
        for k in sup.windows(2) {
            let d = k[1] - k[0];
            let inside = |x: f64| x > k[0] + 1e-6 && x < k[1] - 1e-6;
            let at = |v: &[(f64, f64)]| v.iter().filter(|p| inside(p.0)).map(|p| (p.0 - k[0], p.1)).collect::<Vec<_>>();
            let mut span = simple(d, w, &at(&loads().collect::<Vec<_>>()));
            let lumps: Vec<(f64, f64, f64)> = self.line.iter().filter(|x| inside(x.0)).map(|x| (x.0 - k[0], x.1, x.2)).collect();
            if let Some(top) = one_way(d, &lumps) {
                let even = simple(d, w + top, &at(&given().collect::<Vec<_>>()));
                span.m = span.m.max(even.m);
                span.v = span.v.max(even.v);
                span.d = span.d.max(even.d);
                span.fixed = span.fixed.max(even.fixed);
            }
            // what a cantilever beyond an end support adds to the shear there
            let at_end = |s: &Span| k[0] == first && (s.l - first).abs() < 1e-9 || k[1] == last && (s.l - (l - last)).abs() < 1e-9;
            let beyond = out.iter().filter(|s| s.cantilever && at_end(s));
            span.v += beyond.map(|s| s.m).fold(0.0, f64::max) / d;
            // and the support moment of a continuous beam, at most that of the longer side
            let ties = self.over.iter().filter(|t| (t.at.min(t.far) - k[0]).abs() < REACH && (t.at.max(t.far) - k[1]).abs() < REACH);
            span.v += ties.map(|t| (self.propped(t) * (t.other / d).powi(2).max(1.0)).max(t.beside) / d).fold(0.0, f64::max);
            out.push(span);
        }
        out
    }

    /// Longest length of a column between the places that hold it sideways.
    pub(super) fn buckling(&self) -> f64 {
        let l = self.len();
        let mut v: Vec<f64> = self.held.iter().copied().filter(|s| *s > 0.5 && *s < l - 0.3).collect();
        v.extend([0.0, l]);
        v.sort_by(f64::total_cmp);
        v.windows(2).map(|w| w[1] - w[0]).fold(0.0, f64::max)
    }

    /// No beam of another storey stands above: the member belongs to the roof.
    fn roof_level(&self, units: &[Unit]) -> bool {
        let z = bears_at(self);
        let c = self.middle();
        !units.iter().any(|u| matches!(u.kind, Kind::Beam | Kind::Truss) && bears_at(u) > z + 2.0 && u.foot(c).0 < 1.0)
    }

    fn middle(&self) -> P {
        let (a, b) = (self.pts[0], self.pts[self.pts.len() - 1]);
        ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, (a.2 + b.2) / 2.0)
    }
}

/// A floor or roof that loads what is under it.
#[derive(Clone, Debug)]
pub(super) struct Deck {
    /// `slab:3`, `roof:1` or the words for an assumed one.
    pub name: String,
    pub slab: Option<i64>,
    pub rings: Vec<Vec<(f64, f64)>>,
    pub top: f64,
    pub thick: f64,
    pub load: f64,
    /// Twice the largest distance to a support: the span the slab itself crosses, m.
    pub span: f64,
    /// Units that carry it.
    pub by: Vec<usize>,
    /// kN each of `by` takes, filled by `spread`.
    pub shares: Vec<f64>,
}

/// The building as loads on units.
pub(super) struct TakeDown {
    pub units: Vec<Unit>,
    pub decks: Vec<Deck>,
    /// What was assumed or left out, as sentences for the reply.
    pub notes: Vec<String>,
    pub balance: Balance,
}

/// Characteristic loads that must all end somewhere, kN: `applied` is counted where each load is
/// defined, not where the take-down brought it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Balance {
    /// Own weight of members and walls, floors and roofs, stored line loads.
    pub applied: f64,
    /// At the feet of columns and bearing walls.
    pub feet: f64,
    /// Floors lying on the ground.
    pub ground: f64,
    /// Walls too thin to bear that stand on no member: taken to no foundation.
    pub partitions: f64,
    /// Found no support.
    pub lost: f64,
}

impl Balance {
    /// What is in none of the places above: not zero means the take-down dropped or doubled a load.
    pub(super) fn open(&self) -> f64 {
        self.applied - self.feet - self.ground - self.partitions - self.lost
    }

    pub(super) fn said(&self) -> String {
        let mut out = format!(
            "equilibrium, loads without factors: {:.0} kN on the structure, {:.0} kN at the feet of columns and walls",
            self.applied, self.feet
        );
        for (kn, what) in [
            (self.ground, "on floors lying on the ground"),
            (self.partitions, "in partitions taken to no foundation"),
            (self.lost, "with NO support found (see the notes)"),
        ] {
            if kn > 0.5 {
                out += &format!(", {kn:.0} kN {what}");
            }
        }
        if self.open().abs() > (0.001 * self.applied).max(1.0) {
            out += &format!(": NOT in equilibrium, {:.0} kN unaccounted", self.open());
        } else {
            out += ": in equilibrium";
        }
        out
    }
}

/// kN/m3 by the words of a material name.
pub(super) fn weight(material: &str) -> f64 {
    let m = material.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|x| m.contains(x));
    if has(&["insul", "wool", "eps", "xps", "foam", "membrane"]) || m == "air" {
        return 0.5;
    }
    if has(&["glass"]) {
        return 25.0;
    }
    if has(&["brick", "masonry", "block", "stone", "screed", "plaster", "gypsum", "mortar", "tile"]) {
        return 18.0;
    }
    match stuff(material) {
        Stuff::Concrete => 25.0,
        Stuff::Timber => 5.0,
        Stuff::Steel if has(&["steel", "metal"]) => 78.5,
        Stuff::Steel => 18.0,
    }
}

pub(super) fn inside(rings: &[Vec<(f64, f64)>], p: (f64, f64)) -> bool {
    let mut odd = false;
    for r in rings {
        for k in 0..r.len() {
            let (a, b) = (r[k], r[(k + 1) % r.len()]);
            if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
                odd = !odd;
            }
        }
    }
    odd
}

/// Inside the outlines or within `tol` of any of their edges, the same on every side.
pub(super) fn at_plan(rings: &[Vec<(f64, f64)>], p: (f64, f64), tol: f64) -> bool {
    let edge = |a: (f64, f64), b: (f64, f64)| {
        let d = (b.0 - a.0, b.1 - a.1);
        let l2 = d.0 * d.0 + d.1 * d.1;
        let t = if l2 < 1e-12 {
            0.0
        } else {
            (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / l2).clamp(0.0, 1.0)
        };
        (p.0 - a.0 - d.0 * t).hypot(p.1 - a.1 - d.1 * t)
    };
    inside(rings, p)
        || rings
            .iter()
            .any(|r| (0..r.len()).any(|k| edge(r[k], r[(k + 1) % r.len()]) <= tol + 1e-9))
}

/// How far outside a floor's outline the axis of a unit may stand and still be under it.
fn reach_of(u: &Unit) -> f64 {
    let wide = if u.kind == Kind::Column {
        u.b.max(u.h)
    } else {
        u.b
    };
    (wide / 2.0 + 0.05).max(0.4)
}

/// Convex outline of plan points, counter-clockwise.
pub(super) fn hull(points: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut p = points.to_vec();
    p.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    p.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6);
    if p.len() < 3 {
        return p;
    }
    let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let half = |q: Vec<(f64, f64)>| {
        let mut h: Vec<(f64, f64)> = vec![];
        for c in q {
            while h.len() >= 2 && cross(h[h.len() - 2], h[h.len() - 1], c) <= 1e-9 {
                h.pop();
            }
            h.push(c);
        }
        h.pop();
        h
    };
    let mut out = half(p.clone());
    p.reverse();
    out.extend(half(p));
    out
}

pub(super) fn ring_area(r: &[(f64, f64)]) -> f64 {
    let twice: f64 = (0..r.len())
        .map(|k| {
            let (a, b) = (r[k], r[(k + 1) % r.len()]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum();
    twice.abs() / 2.0
}

fn gap(a: P, b: P) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2) + (a.2 - b.2).powi(2)).sqrt()
}

fn path(kind: Kind, pts: &[P]) -> Vec<f64> {
    let mut s = vec![0.0];
    for w in pts.windows(2) {
        let d = if kind == Kind::Column { gap(w[0], w[1]) } else { (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) };
        s.push(s[s.len() - 1] + d);
    }
    s
}

struct Bar {
    id: i64,
    level: i64,
    mtype: i64,
    a: P,
    b: P,
}

/// Width, depth, material and weight per metre of a section.
#[derive(Clone, Copy)]
struct Section {
    b: f64,
    h: f64,
    stuff: Stuff,
    g: f64,
}

/// Own weight of a member, kN/m.
pub(super) fn line_weight(shape: &MemberShape, material: &str) -> f64 {
    let rho = match stuff(material) {
        Stuff::Steel => 78.5,
        Stuff::Concrete => 25.0,
        Stuff::Timber => 5.0,
    };
    shape.area() * rho
}

fn sections(m: &Model) -> HashMap<i64, Section> {
    let mut out = HashMap::new();
    for (id, _, shape, mat) in m.member_types().unwrap_or_default() {
        let shape: MemberShape = shape;
        let (b, h) = shape.size();
        let stuff = stuff(&mat);
        out.insert(
            id,
            Section {
                b,
                h,
                stuff,
                g: line_weight(&shape, &mat),
            },
        );
    }
    out
}

fn unit_of(kind: Kind, b: &Bar, s: Section) -> Unit {
    let pts = vec![b.a, b.b];
    Unit {
        kind,
        ids: vec![b.id],
        level: b.level,
        mtype: b.mtype,
        own: s.g * gap(b.a, b.b),
        s: path(kind, &pts),
        pts,
        b: s.b,
        h: s.h,
        stuff: s.stuff,
        spread: 0.0,
        line: vec![],
        points: vec![],
        raised: vec![],
        over: vec![],
        on: vec![],
        held: vec![],
        roof: false,
    }
}

/// Line weights, kN/m, of columns (`col`) and beams (`beam`) that are about to get heavier sections.
pub(super) type Heavier = HashMap<(&'static str, i64), f64>;

/// Units of the model, not yet resting on each other.
fn units_of(m: &Model, heavier: &Heavier) -> Vec<Unit> {
    let z: HashMap<i64, f64> = m
        .level_list()
        .unwrap_or_default()
        .into_iter()
        .map(|l| (l.0, l.2))
        .collect();
    let lz = |id: i64| z.get(&id).copied().unwrap_or(0.0);
    let all = sections(m);
    let sec = |t: i64| all.get(&t).copied().unwrap_or(Section { b: 0.2, h: 0.2, stuff: Stuff::Steel, g: 0.5 });
    let mut out = vec![];
    let cols: Vec<(Bar, i64, f64)> = sql_rows(
        m,
        "SELECT id, level, mtype, x, y, base_offset, COALESCE(tx, x), COALESCE(ty, y), COALESCE(top_level, level), top_offset FROM col ORDER BY id",
        |r| {
            let bar = Bar {
                id: r.get(0)?,
                level: r.get(1)?,
                mtype: r.get(2)?,
                a: (r.get(3)?, r.get(4)?, r.get(5)?),
                b: (r.get(6)?, r.get(7)?, 0.0),
            };
            Ok((bar, r.get(8)?, r.get(9)?))
        },
    );
    for (mut b, top, off) in cols {
        b.a.2 += lz(b.level);
        b.b.2 = lz(top) + off;
        let mut s = sec(b.mtype);
        s.g = heavier.get(&("col", b.id)).map_or(s.g, |g| g.max(s.g));
        out.push(unit_of(Kind::Column, &b, s));
    }
    for (kind, sql) in [
        (Kind::Beam, "SELECT id, level, mtype, ax, ay, az, bx, by, bz, 0.0 FROM beam ORDER BY id"),
        (Kind::Truss, "SELECT id, level, chord_type, ax, ay, az, bx, by, bz, height FROM truss ORDER BY id"),
    ] {
        let bars: Vec<(Bar, f64)> = sql_rows(m, sql, |r| {
            let bar = Bar {
                id: r.get(0)?,
                level: r.get(1)?,
                mtype: r.get(2)?,
                a: (r.get(3)?, r.get(4)?, r.get(5)?),
                b: (r.get(6)?, r.get(7)?, r.get(8)?),
            };
            Ok((bar, r.get(9)?))
        });
        for (mut b, height) in bars {
            let e = lz(b.level);
            b.a.2 += e;
            b.b.2 += e;
            if (b.b.0 - b.a.0).hypot(b.b.1 - b.a.1) < 0.05 {
                continue;
            }
            let mut s = sec(b.mtype);
            if kind == Kind::Truss {
                // two chords, the web and the gussets
                s.h = height;
                s.g *= 3.5;
            } else {
                s.g = heavier.get(&("beam", b.id)).map_or(s.g, |g| g.max(s.g));
            }
            out.push(unit_of(kind, &b, s));
        }
    }
    let walls: Vec<(Bar, f64)> =
        sql_rows(m, "SELECT id, level, wtype, ax, ay, bx, by, base_offset, height FROM wall ORDER BY id", |r| {
            let bar = Bar {
                id: r.get(0)?,
                level: r.get(1)?,
                mtype: r.get(2)?,
                a: (r.get(3)?, r.get(4)?, r.get(7)?),
                b: (r.get(5)?, r.get(6)?, r.get(7)?),
            };
            Ok((bar, r.get(8)?))
        });
    let layers: Vec<(i64, String, f64)> = layers_of(m, "wall_type_layer", "wtype");
    for (mut b, height) in walls {
        let e = lz(b.level);
        b.a.2 += e;
        b.b.2 += e;
        if (b.b.0 - b.a.0).hypot(b.b.1 - b.a.1) < 0.05 {
            continue;
        }
        let mine: Vec<&(i64, String, f64)> = layers.iter().filter(|l| l.0 == b.mtype).collect();
        let thick: f64 = mine.iter().map(|l| l.2).sum();
        let g: f64 = mine.iter().map(|l| l.2 * weight(&l.1)).sum();
        let core = mine.iter().max_by(|a, b| a.2.total_cmp(&b.2)).map_or(Stuff::Concrete, |l| stuff(&l.1));
        out.push(unit_of(Kind::Wall, &b, Section { b: thick, h: height, stuff: core, g: g * height }));
    }
    out
}

/// (type, material, thickness) of every layer of a type table.
pub(super) fn layers_of(m: &Model, table: &str, key: &str) -> Vec<(i64, String, f64)> {
    let sql = format!("SELECT {key}, material, thickness FROM {table} ORDER BY {key}, pos");
    sql_rows(m, &sql, |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
}

/// Top of a wall or column, or the line a beam or truss offers to a floor.
fn bears_at(u: &Unit) -> f64 {
    match u.kind {
        Kind::Wall | Kind::Truss => (u.pts[0].2 + u.pts[1].2) / 2.0 + u.h,
        Kind::Column => u.pts[1].2,
        Kind::Beam => u.pts.iter().map(|p| p.2).sum::<f64>() / u.pts.len() as f64,
    }
}

/// A column or wall that holds the point `p` of a member `h` deep: which, and how far along it.
fn post_under(units: &[Unit], p: P, h: f64, me: usize) -> Option<(usize, f64)> {
    let mut best: Option<(f64, usize, f64)> = None;
    for (i, u) in units.iter().enumerate() {
        let (off, s) = match u.kind {
            _ if i == me => continue,
            Kind::Column => {
                let (a, b) = (u.pts[0], u.pts[1]);
                if p.2 < a.2 + 0.3 || p.2 > b.2 + h / 2.0 + 0.4 {
                    continue;
                }
                let t = ((p.2 - a.2) / (b.2 - a.2).max(1e-6)).clamp(0.0, 1.0);
                let q = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                ((p.0 - q.0).hypot(p.1 - q.1), u.len() * t)
            }
            Kind::Wall => {
                if u.b < BEARING || p.2 < u.pts[0].2 + 0.3 || p.2 > u.pts[0].2 + u.h + h / 2.0 + 0.4 {
                    continue;
                }
                let f = u.foot(p);
                // a column in the wall goes first
                ((f.0 - u.b / 2.0).max(0.0) + 0.1, f.1)
            }
            _ => continue,
        };
        if off <= REACH && best.is_none_or(|b| off < b.0) {
            best = Some((off, i, s));
        }
    }
    best.map(|b| (b.1, b.2))
}

/// The beam or truss that holds the point `p` of unit `me` away from its own ends.
fn on_beam(units: &[Unit], me: usize, p: P) -> Option<(usize, f64)> {
    let mut best: Option<(f64, usize, f64)> = None;
    for (i, u) in units.iter().enumerate() {
        if i == me || !matches!(u.kind, Kind::Beam | Kind::Truss) {
            continue;
        }
        let (off, s, z) = u.foot(p);
        let z = if u.kind == Kind::Truss { z + u.h } else { z };
        let dz = p.2 - z;
        let reach = (units[me].h.min(1.0) + u.h.min(1.0)) / 2.0 + 0.15;
        if off > 0.3 || dz.abs() > reach || s < 0.05 || s > u.len() - 0.05 {
            continue;
        }
        // a column whose foot is under the beam runs past it
        if units[me].kind == Kind::Column && dz < -0.1 {
            continue;
        }
        let (d, e) = (units[me].dir(), u.dir());
        if units[me].kind != Kind::Column && (d.0 * e.0 + d.1 * e.1).abs() > ALONG {
            continue;
        }
        let k = off + dz.abs() / 4.0;
        if best.is_none_or(|b| k < b.0) {
            best = Some((k, i, s));
        }
    }
    best.map(|b| (b.1, b.2))
}

fn end_of(u: &Unit, last: bool) -> P {
    if last {
        u.pts[u.pts.len() - 1]
    } else {
        u.pts[0]
    }
}

/// Two beams that meet end to end: their indices, and whether each meets at its last point.
type Joint = (usize, usize, bool, bool);

/// The best pair of beams in line that meet at a joint nothing else holds. First come those
/// whose far ends stand on columns, then the inclined ones, then the short ones.
fn next_joint(units: &[Unit]) -> Option<Joint> {
    let beams: Vec<usize> = (0..units.len()).filter(|i| units[*i].kind == Kind::Beam).collect();
    let mut best: Option<((i64, i64, i64), Joint)> = None;
    for (x, &i) in beams.iter().enumerate() {
        for &j in &beams[x + 1..] {
            let (di, dj) = (units[i].dir(), units[j].dir());
            if (di.0 * dj.0 + di.1 * dj.1).abs() < ALONG {
                continue;
            }
            for (ei, ej) in [(false, false), (false, true), (true, false), (true, true)] {
                let (p, q) = (end_of(&units[i], ei), end_of(&units[j], ej));
                if gap(p, q) > 0.1
                    || post_under(units, p, units[i].h, i).is_some()
                    || on_beam(units, i, p).is_some()
                    || on_beam(units, j, q).is_some()
                {
                    continue;
                }
                let far = |u: usize, last: bool| i64::from(post_under(units, end_of(&units[u], !last), units[u].h, u).is_some());
                let rise = |u: usize| ((units[u].z().1 - units[u].z().0) * 10.0).round() as i64;
                let long = ((units[i].len() + units[j].len()) * 10.0).round() as i64;
                let key = (far(i, ei) + far(j, ej), rise(i) + rise(j), -long);
                if best.as_ref().is_none_or(|b| key > b.0) {
                    best = Some((key, (i, j, ei, ej)));
                }
            }
        }
    }
    best.map(|b| b.1)
}

/// Beams that continue each other (rafters at a ridge, spliced girders) become one unit. Where
/// two such lines cross, the better pair of [`next_joint`] goes through and the other rests on it.
fn join_chains(units: &mut Vec<Unit>) {
    while let Some((i, j, ei, ej)) = next_joint(units) {
        let other = units.remove(j);
        let u = &mut units[i];
        let mut a = std::mem::take(&mut u.pts);
        if !ei {
            a.reverse();
        }
        let mut b = other.pts;
        if ej {
            b.reverse();
        }
        a.extend(b.into_iter().skip(1));
        u.s = path(Kind::Beam, &a);
        u.pts = a;
        u.ids.extend(other.ids);
        u.own += other.own;
        u.h = u.h.max(other.h);
    }
}

/// What unit `i` stands on.
fn held_by(units: &[Unit], i: usize) -> Vec<(f64, usize, f64)> {
    let u = &units[i];
    let mut on = vec![];
    match u.kind {
        Kind::Beam | Kind::Truss => {
            let last = u.pts.len() - 1;
            // a truss bears on its bottom chord
            let (lift, h) = if u.kind == Kind::Truss { (0.1, 0.4) } else { (0.0, u.h) };
            for (k, p) in u.pts.iter().enumerate() {
                if let Some((j, t)) = post_under(units, (p.0, p.1, p.2 + lift), h, i) {
                    on.push((u.s[k], j, t));
                } else if k == 0 || k == last {
                    if let Some((j, t)) = on_beam(units, i, *p) {
                        on.push((u.s[k], j, t));
                    }
                }
            }
            // columns it runs over, and beams it lies on top of
            for (j, o) in units.iter().enumerate().filter(|(j, _)| *j != i) {
                if o.kind == Kind::Column {
                    let (foot, top) = (o.pts[0], o.pts[1]);
                    let (off, s, z) = u.foot(top);
                    if off <= 0.25 && s > REACH && s < u.len() - REACH && top.2 > z - h / 2.0 - 0.4 && foot.2 < z - 0.3 {
                        on.push((s, j, (z - foot.2).clamp(0.0, o.len())));
                    }
                } else if matches!(o.kind, Kind::Beam | Kind::Truss) {
                    let Some((s, t, dz)) = crossing(u, o) else { continue };
                    let reach = (u.h.min(1.0) + o.h.min(1.0)) / 2.0 + 0.15;
                    if s > REACH && s < u.len() - REACH && dz > 0.08 && dz <= reach {
                        on.push((s, j, t));
                    }
                }
            }
        }
        Kind::Column => {
            let p = u.pts[0];
            let below = units.iter().position(|o| {
                let t = o.pts[1];
                o.kind == Kind::Column
                    && o.ids != u.ids
                    && (t.0 - p.0).hypot(t.1 - p.1) <= REACH
                    && (t.2 - p.2).abs() <= 0.8
                    && o.pts[0].2 < p.2 - 0.5
            });
            if let Some(j) = below {
                on.push((0.0, j, units[j].len()));
            } else if let Some(x) = on_beam(units, i, p).or_else(|| wall_under(units, i, p)) {
                on.push((0.0, x.0, x.1));
            }
        }
        Kind::Wall => {
            for t in [0.25, 0.75] {
                let p = u.at(u.len() * t);
                if let Some(x) = wall_under(units, i, p).or_else(|| beam_below(units, i, p)) {
                    on.push((u.len() * t, x.0, x.1));
                }
            }
        }
    }
    on
}

/// The supports each beam continues over: inner ones of one element, and a column where a
/// concrete beam goes on in line, cast as one with it.
fn continuity(units: &[Unit]) -> Vec<Vec<Tie>> {
    let beam = |i: usize| units[i].kind == Kind::Beam && units[i].stuff == Stuff::Concrete;
    let mut on_post: HashMap<usize, Vec<(usize, f64)>> = HashMap::new();
    for (i, u) in units.iter().enumerate().filter(|(i, _)| beam(*i)) {
        for o in &u.on {
            on_post.entry(o.1).or_default().push((i, o.0));
        }
    }
    // the supports of `u`, the one at `s`, and the ends of the spans beside it
    let beside = |u: &Unit, s: f64| {
        let sup = u.supports();
        let k = (0..sup.len()).min_by(|a, b| (sup[*a] - s).abs().total_cmp(&(sup[*b] - s).abs()))?;
        Some((sup[k], k.checked_sub(1).map(|j| sup[j]), sup.get(k + 1).copied()))
    };
    let goes_on = |i: usize, s: f64, post: usize| -> Option<(f64, (usize, f64, f64))> {
        let (u, at) = (&units[i], units[i].at(s));
        on_post.get(&post)?.iter().find_map(|(j, s2)| {
            let (v, d, e) = (&units[*j], u.dir(), units[*j].dir());
            let (a, b) = (u.middle(), v.middle());
            let on_line = *j != i
                && (d.0 * e.0 + d.1 * e.1).abs() > ALONG
                && (bears_at(u) - bears_at(v)).abs() < 0.3
                && (v.at(*s2).0 - at.0).hypot(v.at(*s2).1 - at.1) < 1.0
                && (a.0 - at.0) * (b.0 - at.0) + (a.1 - at.1) * (b.1 - at.1) < 0.0;
            let (here, before, after) = beside(v, *s2).filter(|_| on_line)?;
            before.or(after).map(|far| ((far - here).abs(), (*j, here, far)))
        })
    };
    units
        .iter()
        .enumerate()
        .map(|(i, u)| {
            let mut v = vec![];
            if !matches!(u.kind, Kind::Beam | Kind::Truss) {
                return v;
            }
            let sup = u.supports();
            for w in sup.windows(3) {
                v.push(Tie { at: w[1], far: w[0], other: w[2] - w[1], peer: None, beside: 0.0 });
                v.push(Tie { at: w[1], far: w[2], other: w[1] - w[0], peer: None, beside: 0.0 });
            }
            if beam(i) {
                for o in &u.on {
                    let Some((at, before, after)) = beside(u, o.0) else { continue };
                    let ((Some(far), None) | (None, Some(far))) = (before, after) else { continue };
                    let Some((other, peer)) = goes_on(i, o.0, o.1) else { continue };
                    v.push(Tie { at, far, other, peer: Some(peer), beside: 0.0 });
                }
            }
            v
        })
        .collect()
}

fn rest(units: &mut [Unit]) {
    let on: Vec<Vec<(f64, usize, f64)>> = (0..units.len()).map(|i| held_by(units, i)).collect();
    for (i, v) in on.into_iter().enumerate() {
        for (_, j, t) in &v {
            units[*j].held.push(*t);
        }
        units[i].on = v;
    }
    for (i, v) in continuity(units).into_iter().enumerate() {
        units[i].over = v;
    }
}

/// The wall whose top is under the foot `p` of unit `me`.
fn wall_under(units: &[Unit], me: usize, p: P) -> Option<(usize, f64)> {
    units.iter().enumerate().find_map(|(j, o)| {
        if j == me || o.kind != Kind::Wall || o.b < BEARING || o.pts[0].2 > p.2 - 0.5 || (o.pts[0].2 + o.h - p.2).abs() > 0.8 {
            return None;
        }
        let f = o.foot(p);
        (f.0 <= o.b / 2.0 + 0.1).then_some((j, f.1))
    })
}

/// A beam along which a wall stands.
fn beam_below(units: &[Unit], me: usize, p: P) -> Option<(usize, f64)> {
    units.iter().enumerate().find_map(|(j, o)| {
        if j == me || o.kind != Kind::Beam {
            return None;
        }
        let f = o.foot(p);
        (f.0 <= 0.3 && (-0.2..0.9).contains(&(p.2 - f.2))).then_some((j, f.1))
    })
}

/// Where two lines cross in plan: distance along each and how far `a` lies above `b`.
fn crossing(a: &Unit, b: &Unit) -> Option<(f64, f64, f64)> {
    let on_it = -1e-6..=1.0 + 1e-6;
    for i in 0..a.pts.len() - 1 {
        for j in 0..b.pts.len() - 1 {
            let (p, q, r, s) = (a.pts[i], a.pts[i + 1], b.pts[j], b.pts[j + 1]);
            let (u, v) = ((q.0 - p.0, q.1 - p.1), (s.0 - r.0, s.1 - r.1));
            let det = u.0 * v.1 - u.1 * v.0;
            if det.abs() < 1e-6 {
                continue;
            }
            let w = (r.0 - p.0, r.1 - p.1);
            let (t, k) = ((w.0 * v.1 - w.1 * v.0) / det, (w.0 * u.1 - w.1 * u.0) / det);
            if !on_it.contains(&t) || !on_it.contains(&k) {
                continue;
            }
            let zb = r.2 + (s.2 - r.2) * k + if b.kind == Kind::Truss { b.h } else { 0.0 };
            let za = p.2 + (q.2 - p.2) * t;
            return Some((a.s[i] + (a.s[i + 1] - a.s[i]) * t, b.s[j] + (b.s[j + 1] - b.s[j]) * k, za - zb));
        }
    }
    None
}

/// One row of the roof table: id, level, layers, kind, offset and the line of an extrusion.
struct RoofRow {
    id: i64,
    level: i64,
    stype: i64,
    kind: String,
    offset: f64,
    line: [Option<f64>; 5],
}

/// Floors and roofs of the model with their own weight and the assumed loads.
/// Stored area load of one slab in kN/m2, `None` when none of that kind is stored.
fn stored_area(g: &Gravity, slab: i64, part: GravityPart) -> Option<f64> {
    let key = format!("p:slab:{slab}");
    let mine = g.loads.iter().filter(|x| x.target == key && x.part() == part);
    mine.filter_map(|x| match x.shape {
        GravityShape::Area(p) => Some(p / 1000.0),
        GravityShape::Line { .. } => None,
    })
    .reduce(|a, b| a + b)
}

/// Slabs with stored loads in one note: how many, and which carry what.
fn said_of(said: &[(String, Vec<i64>)]) -> Option<String> {
    let count: usize = said.iter().map(|x| x.1.len()).sum();
    let each: Vec<String> = said
        .iter()
        .map(|(what, ids)| {
            let names: Vec<String> = ids.iter().take(12).map(|i| format!("slab:{i}")).collect();
            let more = if ids.len() > 12 { format!(" and {} more", ids.len() - 12) } else { String::new() };
            format!("{}{more}: {what}", names.join(", "))
        })
        .collect();
    (count > 0).then(|| format!("stored slab loads on {count} slabs; {}", each.join("; ")))
}

/// Which of dead (1) and live (2) every slab of the model has stored.
pub(super) fn covered(m: &Model) -> u8 {
    let g = m.gravity_loads().unwrap_or_default();
    let ids: Vec<i64> = sql_rows(m, "SELECT id FROM slab", |r| r.get(0));
    let all = |p: GravityPart| !ids.is_empty() && ids.iter().all(|i| stored_area(&g, *i, p).is_some());
    u8::from(all(GravityPart::Permanent)) | (u8::from(all(GravityPart::Imposed)) << 1)
}

fn tonnes(kn: f64) -> f64 {
    kn / 9.80665
}

/// Stored line loads go onto the beam or wall they name; what finds no member is said in tonnes.
/// Returns the kN laid on units and the kN that found none (where their length is known).
fn stored_lines(m: &Model, units: &mut [Unit], g: &Gravity, notes: &mut Vec<String>) -> (f64, f64) {
    let (mut laid, mut dropped) = (0.0, 0.0);
    for x in &g.loads {
        let GravityShape::Line { q1, q2, x1, x2 } = x.shape else { continue };
        let (kind, table, id) = match x.target.rsplit_once(':') {
            Some(("m:beam", id)) => (Some(Kind::Beam), "beam", id),
            Some(("p:wall", id)) => (Some(Kind::Wall), "wall", id),
            Some((_, id)) => (None, "beam", id),
            None => continue,
        };
        let Ok(id) = id.parse::<i64>() else { continue };
        let ends: Vec<(f64, f64, f64, f64)> = match kind {
            Some(_) => {
                let sql = format!("SELECT ax, ay, bx, by FROM {table} WHERE id={id}");
                sql_rows(m, &sql, |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            }
            None => vec![],
        };
        let lost = |length: Option<f64>| {
            let much = length.map_or("of unknown length".into(), |l| format!("{:.2} t", tonnes((q1 + q2) / 2.0 * l.max(0.0) / 1000.0)));
            format!("stored line load on {} ({much}) finds no beam or wall in this sizing and is NOT carried", x.target)
        };
        let Some(&(ax, ay, bx, by)) = ends.first() else {
            dropped += x2.map_or(0.0, |e| (q1 + q2) / 2.0 * (e - x1).max(0.0) / 1000.0);
            notes.push(lost(x2.map(|e| e - x1)));
            continue;
        };
        let len = (bx - ax).hypot(by - ay).max(1e-9);
        let (from, to) = (x1.min(len), x2.unwrap_or(len).min(len));
        let n = ((to - from) / 0.2).ceil().max(1.0) as usize;
        let step = (to - from) / n as f64;
        let unit = units.iter_mut().find(|u| Some(u.kind) == kind && u.ids.contains(&id));
        let Some(u) = unit else {
            dropped += (q1 + q2) / 2.0 * (to - from).max(0.0) / 1000.0;
            notes.push(lost(Some(to - from)));
            continue;
        };
        for i in 0..n {
            let t = (i as f64 + 0.5) / n as f64;
            let along = from + (to - from) * t;
            let p = (ax + (bx - ax) / len * along, ay + (by - ay) / len * along, 0.0);
            let kn = (q1 + (q2 - q1) * t) * step / 1000.0;
            let s = u.foot(p).1;
            u.spread += kn;
            u.line.push((s, kn, step));
            laid += kn;
        }
    }
    if laid != 0.0 {
        notes.push(format!("stored line loads on beams and walls: {:.2} t, taken as given", tonnes(laid)));
    }
    if !g.unread.is_empty() {
        notes.push(format!("{} stored loads (point, filter or not vertical) are NOT in this sizing", g.unread.len()));
    }
    (laid, dropped)
}

fn decks_of(m: &Model, l: &Loads, g: &Gravity, notes: &mut Vec<String>) -> Vec<Deck> {
    let z: HashMap<i64, f64> = m.level_list().unwrap_or_default().into_iter().map(|l| (l.0, l.2)).collect();
    let layers = layers_of(m, "slab_type_layer", "stype");
    let of = |t: i64| {
        let mine = layers.iter().filter(|l| l.0 == t);
        mine.fold((0.0, 0.0), |a, l| (a.0 + l.2, a.1 + l.2 * weight(&l.1)))
    };
    let mut out = vec![];
    let mut said: Vec<(String, Vec<i64>)> = vec![];
    // with load cases the slab weighs what the frame calculation takes: layer densities
    let measured = !m.load_cases().unwrap_or_default().is_empty();
    let mut by_name = vec![];
    let slabs: Vec<(i64, i64, i64, f64)> =
        sql_rows(m, "SELECT id, level, stype, offset FROM slab ORDER BY id", |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)));
    for (id, level, t, off) in slabs {
        let rings = m.slab_rings(id).unwrap_or_default();
        if rings.is_empty() {
            continue;
        }
        let (thick, own) = of(t);
        let own = match m.slab_weight(id) {
            Ok(w) if measured && w.no_density.is_empty() && w.kg_m2 > 0.0 => w.kg_m2 * 9.80665 / 1000.0,
            _ => {
                if measured {
                    by_name.push(format!("slab:{id}"));
                }
                own
            }
        };
        // each kind stands on its own: what is not stored stays assumed, snow comes on top
        let [g_stored, q_stored, snow] =
            [GravityPart::Permanent, GravityPart::Imposed, GravityPart::Snow].map(|p| stored_area(g, id, p));
        // a value the request gave is a what-if and stands in for the stored one
        let pick = |stored: Option<f64>, given: u8, value: f64, word: &str| match stored {
            Some(v) if l.given & given == 0 => (v, format!("{v:.2} kN/m2 {word} (stored)")),
            Some(_) => (value, format!("{value:.2} kN/m2 {word} (what-if of this request in place of the stored one)")),
            None => (value, format!("{value:.2} kN/m2 {word} (assumed)")),
        };
        let (dead, dead_said) = pick(g_stored, 1, l.dead, "permanent");
        let (live, live_said) = pick(q_stored, 2, l.live, "imposed");
        let snow_said = snow.map_or(String::new(), |v| format!(" + {v:.2} kN/m2 snow (stored)"));
        if g_stored.or(q_stored).or(snow).is_some() {
            let what = format!("own weight + {dead_said} + {live_said}{snow_said}");
            match said.iter_mut().find(|x| x.0 == what) {
                Some(x) => x.1.push(id),
                None => said.push((what, vec![id])),
            }
        }
        let snow = snow.unwrap_or(0.0);
        out.push(Deck {
            name: format!("slab:{id}"),
            slab: Some(id),
            rings,
            top: z.get(&level).copied().unwrap_or(0.0) + off,
            thick,
            load: own + dead + live + snow,
            span: 0.0,
            by: vec![],
            shares: vec![],
        });
    }
    notes.extend(said_of(&said));
    if !by_name.is_empty() {
        notes.push(format!("a layer has no density, own weight taken by the material's name: {}", by_name.join(", ")));
    }
    let roofs: Vec<RoofRow> =
        sql_rows(m, "SELECT id, level, stype, kind, offset, ax, ay, bx, by, depth FROM roof ORDER BY id", |r| {
            Ok(RoofRow {
                id: r.get(0)?,
                level: r.get(1)?,
                stype: r.get(2)?,
                kind: r.get(3)?,
                offset: r.get(4)?,
                line: [r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?],
            })
        });
    for f in roofs {
        let ring: Vec<(f64, f64)> = match f.line {
            [Some(ax), Some(ay), Some(bx), Some(by), Some(d)] if f.kind == "extrusion" => {
                let len = (bx - ax).hypot(by - ay).max(1e-9);
                let n = (-(by - ay) / len * d, (bx - ax) / len * d);
                vec![(ax, ay), (bx, by), (bx + n.0, by + n.1), (ax + n.0, ay + n.1)]
            }
            _ => {
                let sql = format!("SELECT x, y FROM roof_vertex WHERE roof={} ORDER BY idx", f.id);
                sql_rows(m, &sql, |r| Ok((r.get(0)?, r.get(1)?)))
            }
        };
        if ring.len() < 3 {
            continue;
        }
        let (thick, own) = of(f.stype);
        out.push(Deck {
            name: format!("roof:{}", f.id),
            slab: None,
            rings: vec![ring],
            top: z.get(&f.level).copied().unwrap_or(0.0) + f.offset,
            thick,
            load: own + l.roof,
            span: 0.0,
            by: vec![],
            shares: vec![],
        });
    }
    out
}

/// Units under a floor; girders that three or more others hand their load to are left out.
fn carriers(units: &[Unit], d: &Deck) -> Vec<usize> {
    let roof = d.slab.is_none();
    let near = |u: &Unit, p: P| at_plan(&d.rings, (p.0, p.1), reach_of(u));
    let (lo, hi) = (d.top - d.thick, d.top);
    let under: Vec<usize> = (0..units.len())
        .filter(|i| {
            let u = &units[*i];
            if !matches!(u.kind, Kind::Beam | Kind::Truss) {
                return false;
            }
            let z = bears_at(u);
            let fits = if roof {
                z > lo - 1.0 && u.roof_level(units)
            } else {
                z > lo - 1.2 && z < hi + 0.15
            };
            fits && near(u, u.middle())
        })
        .collect();
    let mut v = first_line(units, &under);
    let touched: Vec<usize> = v.iter().flat_map(|i| units[*i].on.iter().map(|o| o.1)).collect();
    for (i, u) in units.iter().enumerate() {
        let z = bears_at(u);
        let top = z > lo - 0.6 && (z < hi + 0.1 || roof);
        let through = z > hi;
        let post = match u.kind {
            Kind::Column => !touched.contains(&i) && near(u, u.pts[1]),
            Kind::Wall => u.b >= BEARING && (near(u, u.middle()) || along(d, u) >= 0.6),
            _ => false,
        };
        if post && (top || through) && u.pts[0].2 < lo - 0.5 {
            v.push(i);
        }
    }
    v
}

/// The length of a wall that is under a deck, m, by points 0.25 m apart at most. A wall that only
/// ends at an edge has less than 0.6 m.
fn along(d: &Deck, u: &Unit) -> f64 {
    let n = (u.len() / 0.25).ceil().max(1.0) as usize;
    let step = u.len() / n as f64;
    let under = (0..n).filter(|k| {
        let p = u.at(step * (*k as f64 + 0.5));
        at_plan(&d.rings, (p.0, p.1), reach_of(u))
    });
    under.count() as f64 * step
}

/// The members of `group` a deck lies on: those that carry three or more others of it are fed
/// by them.
fn first_line(units: &[Unit], group: &[usize]) -> Vec<usize> {
    let fed = |j: usize| group.iter().filter(|i| units[**i].on.iter().any(|o| o.1 == j)).count();
    let v: Vec<usize> = group.iter().copied().filter(|j| fed(*j) < 3).collect();
    if v.is_empty() {
        group.to_vec()
    } else {
        v
    }
}

/// Spreads a deck over its carriers by the nearest one to every cell.
fn spread(units: &mut [Unit], d: &mut Deck) {
    let Some(o) = d.rings.first() else { return };
    let (x0, x1) = o.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| (a.0.min(p.0), a.1.max(p.0)));
    let (y0, y1) = o.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| (a.0.min(p.1), a.1.max(p.1)));
    let step = (((x1 - x0) * (y1 - y0)).max(0.0) / 20_000.0).sqrt().clamp(0.2, 1.0);
    let (nx, ny) = (((x1 - x0) / step).ceil().max(1.0) as usize, ((y1 - y0) / step).ceil().max(1.0) as usize);
    let (dx, dy) = ((x1 - x0) / nx as f64, (y1 - y0) / ny as f64);
    let holes: f64 = d.rings[1..].iter().map(|r| ring_area(r)).sum();
    let area = (ring_area(o) - holes).max(0.0);
    // cells of each carrier by their place along it, mm
    let (mut hits, mut cells, mut far) = (vec![BTreeMap::<i64, f64>::new(); d.by.len()], 0usize, 0.0f64);
    // a cell that more than one carrier may hold is cut into CUT by CUT pieces, each going to the
    // nearest one, equally near carriers sharing it
    const CUT: usize = 8;
    let diagonal = dx.hypot(dy);
    let (mut offs, mut near, mut gaps, mut parts) = (vec![], vec![], vec![], vec![]);
    for i in 0..nx {
        for j in 0..ny {
            let p = (x0 + dx * (i as f64 + 0.5), y0 + dy * (j as f64 + 0.5));
            if !inside(&d.rings, p) {
                continue;
            }
            cells += 1;
            offs.clear();
            offs.extend(d.by.iter().map(|u| {
                let f = units[*u].foot((p.0, p.1, 0.0));
                (f.0, f.1)
            }));
            let best = offs.iter().fold(f64::INFINITY, |a, o| a.min(o.0));
            if !best.is_finite() {
                continue;
            }
            far = far.max(best);
            near.clear();
            near.extend((0..offs.len()).filter(|k| offs[*k].0 <= best + diagonal));
            parts.clear();
            parts.resize(near.len(), if near.len() == 1 { 1.0 } else { 0.0 });
            if near.len() > 1 {
                for a in 0..CUT * CUT {
                    let at = |n: usize| (n as f64 + 0.5) / CUT as f64 - 0.5;
                    let q = (p.0 + dx * at(a / CUT), p.1 + dy * at(a % CUT), 0.0);
                    gaps.clear();
                    gaps.extend(near.iter().map(|k| units[d.by[*k]].foot(q).0));
                    let low = gaps.iter().fold(f64::INFINITY, |a: f64, g: &f64| a.min(*g));
                    let sharing = gaps.iter().filter(|g| **g < low + 1e-6).count();
                    for (part, gap) in parts.iter_mut().zip(&gaps) {
                        if *gap < low + 1e-6 {
                            *part += 1.0 / (sharing * CUT * CUT) as f64;
                        }
                    }
                }
            }
            for (&k, &part) in near.iter().zip(&parts) {
                if part > 0.0 {
                    *hits[k].entry((offs[k].1 * 1000.0).round() as i64).or_default() += part;
                }
            }
        }
    }
    let each = d.load * area / cells.max(1) as f64;
    for (k, u) in d.by.iter().enumerate() {
        let dir = units[*u].dir();
        let width = dx * dir.0.abs() + dy * dir.1.abs();
        for (at, n) in &hits[k] {
            units[*u].spread += each * n;
            units[*u].line.push((*at as f64 / 1000.0, each * n, width));
        }
    }
    d.shares = hits
        .iter()
        .map(|h| each * h.values().sum::<f64>())
        .collect();
    d.span = 2.0 * far;
}

/// Beams without a slab or roof over them: the top ones carry light roofing, the others an
/// assumed floor, over the convex outline of their storey.
fn bare_frames(units: &mut [Unit], decks: &mut Vec<Deck>, l: &Loads, notes: &mut Vec<String>) {
    let taken: Vec<usize> = decks.iter().flat_map(|d| d.by.iter().copied()).collect();
    let fed: Vec<usize> = taken.iter().flat_map(|i| units[*i].on.iter().map(|o| o.1)).collect();
    let mut bare: Vec<usize> = (0..units.len())
        .filter(|i| matches!(units[*i].kind, Kind::Beam | Kind::Truss) && !units[*i].on.is_empty())
        .filter(|i| !taken.contains(i) && !fed.contains(i))
        .collect();
    bare.sort_by(|a, b| bears_at(&units[*a]).total_cmp(&bears_at(&units[*b])));
    let mut groups: Vec<Vec<usize>> = vec![];
    for i in bare {
        let z = bears_at(&units[i]);
        match groups.last_mut() {
            Some(g) if z - bears_at(&units[g[g.len() - 1]]) < 1.6 => g.push(i),
            _ => groups.push(vec![i]),
        }
    }
    let n = groups.len();
    for (k, g) in groups.into_iter().enumerate() {
        let pts: Vec<(f64, f64)> = g.iter().flat_map(|i| units[*i].pts.iter().map(|p| (p.0, p.1))).collect();
        let ring = hull(&pts);
        if ring.len() < 3 || ring_area(&ring) < 4.0 || g.len() < 3 {
            continue;
        }
        let z = g.iter().map(|i| bears_at(&units[*i])).fold(f64::NEG_INFINITY, f64::max);
        let roof = k + 1 == n && !decks.iter().any(|d| d.top > z + 1.0);
        let load = if roof { l.roof } else { 3.5 + l.dead + l.live };
        let mut d = Deck {
            name: if roof { "light roof".into() } else { "assumed floor".into() },
            slab: None,
            rings: vec![ring],
            top: z,
            thick: 0.0,
            load,
            span: 0.0,
            by: first_line(units, &g),
            shares: vec![],
        };
        spread(units, &mut d);
        if roof {
            for i in &g {
                units[*i].roof = true;
            }
            notes.push(format!("{:.1} kN/m2 of light roofing with snow or maintenance load lies on the {} top members", l.roof, g.len()));
        } else {
            notes.push(format!("no slab is drawn over the {} beams near {z:.1} m: a floor of {load:.1} kN/m2 was assumed there", g.len()));
        }
        decks.push(d);
    }
}

/// Columns and walls that start on a slab hand their load to its nearest carrier.
fn plant(units: &mut [Unit], decks: &[Deck]) {
    for i in 0..units.len() {
        if !matches!(units[i].kind, Kind::Column | Kind::Wall) || !units[i].on.is_empty() {
            continue;
        }
        let p = if units[i].kind == Kind::Wall {
            units[i].middle()
        } else {
            units[i].pts[0]
        };
        let fits = decks.iter().filter(|d| {
            d.slab.is_some()
                && d.by.iter().any(|u| *u != i)
                && p.2 > d.top - d.thick - 0.1
                && p.2 - d.top <= 0.6
                && at_plan(&d.rings, (p.0, p.1), reach_of(&units[i]))
        });
        // the floor it stands in goes before one that only comes near it
        let deck = fits.min_by_key(|d| !inside(&d.rings, (p.0, p.1)));
        let Some(d) = deck else { continue };
        let near = d.by.iter().copied().filter(|u| *u != i).map(|u| (units[u].foot(p), u));
        if let Some((f, u)) = near.min_by(|x, y| x.0 .0.total_cmp(&y.0 .0)) {
            let t = if units[u].kind == Kind::Column { units[u].len() } else { f.1 };
            units[i].on.push((0.0, u, t));
        }
    }
}

/// Every unit, each after all that rest on it, hands its load down.
fn hand_down(units: &mut [Unit], notes: &mut Vec<String>) {
    let n = units.len();
    let mut wait = vec![0usize; n];
    for u in units.iter() {
        for o in &u.on {
            wait[o.1] += 1;
        }
    }
    let mut done = vec![false; n];
    let mut lost = 0usize;
    for _ in 0..n {
        let next = (0..n).filter(|i| !done[*i]).min_by(|a, b| {
            wait[*a].cmp(&wait[*b]).then(units[*b].z().1.total_cmp(&units[*a].z().1)).then(a.cmp(b))
        });
        let Some(i) = next else { break };
        done[i] = true;
        let on = units[i].on.clone();
        for o in &on {
            wait[o.1] = wait[o.1].saturating_sub(1);
        }
        if on.is_empty() {
            lost += usize::from(matches!(units[i].kind, Kind::Beam | Kind::Truss));
            continue;
        }
        for (k, (r, extra)) in reactions(&units[i]).into_iter().enumerate() {
            let (mut to, mut at) = (on[k].1, on[k].2);
            // a unit already done (two that carry each other) passes it on to what holds it
            for _ in 0..8 {
                if !done[to] {
                    break;
                }
                let near = units[to].on.iter().min_by(|a, b| (a.0 - at).abs().total_cmp(&(b.0 - at).abs()));
                let Some(x) = near else { break };
                (to, at) = (x.1, x.2);
            }
            units[to].points.push((at, r));
            if extra != 0.0 {
                units[to].raised.push((at, extra));
            }
        }
    }
    if lost > 0 {
        notes.push(format!("{lost} beams rest on nothing: their load is in no column or foundation"));
    }
}

/// The load of a unit at each of its supports, in the order of `on`: the real one, and what
/// continuity may add to it, never less than nothing. A support the beam continues over takes
/// the support moment over the length of the other span besides (exact for two spans); what
/// came down as an addition is passed on and not raised again.
fn reactions(u: &Unit) -> Vec<(f64, f64)> {
    let mut out = vec![0.0; u.on.len()];
    let extra: f64 = u.raised.iter().map(|p| p.1).sum();
    if u.on.len() == 1 || matches!(u.kind, Kind::Column | Kind::Wall) {
        let n = u.on.len().max(1) as f64;
        return vec![(u.total() / n, extra / n); u.on.len()];
    }
    let mut added = vec![0.0; u.on.len()];
    let mut order: Vec<usize> = (0..u.on.len()).collect();
    order.sort_by(|a, b| u.on[*a].0.total_cmp(&u.on[*b].0));
    let n = order.len();
    let at = |k: usize| u.on[order[k]].0;
    let put = |out: &mut Vec<f64>, x: f64, p: f64| {
        // a load beyond the end supports levers on the end span: more than itself on the near one
        let pair = match order.iter().position(|o| u.on[*o].0 >= x) {
            Some(0) => (1..n).find(|k| at(*k) - at(0) > REACH).map(|k| (0, k)),
            None => (0..n - 1).rev().find(|k| at(n - 1) - at(*k) > REACH).map(|k| (k, n - 1)),
            Some(k) => Some((k - 1, k)),
        };
        let Some((i, j)) = pair else {
            out[order[if x < at(0) { 0 } else { n - 1 }]] += p;
            return;
        };
        let (a, b) = (at(i), at(j));
        let t = if b - a < 1e-9 { 0.5 } else { (x - a) / (b - a) };
        out[order[i]] += p * (1.0 - t);
        out[order[j]] += p * t;
    };
    const N: usize = 60;
    let w = u.own / N as f64;
    for k in 0..N {
        put(&mut out, u.len() * (k as f64 + 0.5) / N as f64, w);
    }
    for (x, p, _) in &u.line {
        put(&mut out, *x, *p);
    }
    for (x, p) in &u.points {
        put(&mut out, *x, *p);
    }
    for (x, p) in &u.raised {
        put(&mut added, *x, *p);
    }
    for t in &u.over {
        if let Some(k) = order.iter().find(|k| (u.on[**k].0 - t.at).abs() < REACH) {
            added[*k] += u.propped(t) / t.other.max(1e-6);
        }
    }
    out.into_iter().zip(added.into_iter().map(|a| a.max(0.0))).collect()
}

/// Opens the note of a load that no support was found for; the reply says these first.
pub(super) const NOT_CARRIED: &str = "LOAD NOT CARRIED";

fn listed(mut ids: Vec<String>) -> String {
    if ids.len() > 12 {
        let more = ids.len() - 12;
        ids.truncate(12);
        ids.push(format!("{more} more"));
    }
    ids.join(", ")
}

/// Why the model says that a floor without supports lies on the soil: the terrain reaches all of
/// it, or a foundation slab is under it. Over a lower storey (`low` false) terrain far above the
/// floor proves nothing: it may not be excavated in the model.
fn on_soil(m: &Model, d: &Deck, z: &HashMap<i64, f64>, low: bool) -> Option<&'static str> {
    let ring = d.rings.first()?;
    d.slab?;
    let n = ring.len() as f64;
    let mid = ring
        .iter()
        .fold((0.0, 0.0), |a, p| (a.0 + p.0 / n, a.1 + p.1 / n));
    let under = d.top - d.thick;
    let points: Vec<(f64, f64)> = ring.iter().copied().chain([mid]).collect();
    let touches = |g: f64| under <= g + 0.6 && (low || under >= g - 0.6);
    if points.iter().all(|p| ground(m, *p).is_some_and(touches)) {
        return Some("the terrain reaches it");
    }
    let rafts = sql_rows(m, "SELECT id FROM raft", |r| r.get::<_, i64>(0));
    let rests = rafts.into_iter().filter_map(|id| m.raft(id).ok()).any(|r| {
        let top = z.get(&r.level).copied().unwrap_or(0.0) + r.top_offset;
        let on = |p: &(f64, f64)| at_plan(std::slice::from_ref(&r.ring), *p, 0.3);
        (-0.6..=0.6).contains(&(under - top)) && points.iter().all(on)
    });
    rests.then_some("it lies on a foundation slab")
}

/// Floors and roofs that found no support, one note each. Their load goes nowhere (no support is
/// invented), so what stands under them is named as not verified.
fn lost_decks(m: &Model, units: &[Unit], decks: &[Deck]) -> (Vec<String>, f64, f64) {
    let posts = units
        .iter()
        .filter(|u| matches!(u.kind, Kind::Column | Kind::Wall));
    let mut foot = posts.map(|u| u.pts[0].2).fold(f64::INFINITY, f64::min);
    let levels: HashMap<i64, f64> = m
        .level_list()
        .unwrap_or_default()
        .into_iter()
        .map(|l| (l.0, l.2))
        .collect();
    let lowest = levels.values().copied().fold(f64::INFINITY, f64::min);
    if !foot.is_finite() {
        foot = lowest;
    }
    let mut out = vec![];
    let (mut ground, mut lost) = (0.0, 0.0);
    for d in decks.iter().filter(|d| d.by.is_empty()) {
        let Some(ring) = d.rings.first() else {
            continue;
        };
        let holes: f64 = d.rings[1..].iter().map(|r| ring_area(r)).sum();
        let kn = d.load * (ring_area(ring) - holes).max(0.0);
        // no storey under it: a level 2 m down or more would be one, with or without members
        let low = lowest > d.top - 2.0;
        // a slab at the foot of the building lies on the ground
        if low && d.top <= foot + 0.6 {
            ground += kn;
            continue;
        }
        let why = on_soil(m, d, &levels, low)
            .or((low && d.top <= foot + 1.5).then_some("no storey is under it"));
        if let Some(why) = why {
            ground += kn;
            out.push(format!("{} rests on the ground ({why}): its {kn:.0} kN go into no column, wall or footing.", d.name));
            continue;
        }
        lost += kn;
        let (mut under, mut thin) = (vec![], vec![]);
        for u in units {
            let post = matches!(u.kind, Kind::Column | Kind::Wall);
            let p = if u.kind == Kind::Column {
                u.pts[0]
            } else {
                u.middle()
            };
            let low = if post {
                u.pts[0].2 < d.top - 0.5
            } else {
                bears_at(u) < d.top + 0.1
            };
            if !low || !at_plan(&d.rings, (p.0, p.1), reach_of(u)) {
                continue;
            }
            let kind = match u.kind {
                Kind::Column => "column",
                Kind::Wall => "wall",
                _ => "beam",
            };
            let names = u.ids.iter().map(|id| format!("{kind}:{id}"));
            if u.kind == Kind::Wall && u.b < BEARING {
                thin.extend(names);
            } else {
                under.extend(names);
            }
        }
        let mut note = format!(
            "{NOT_CARRIED}: {}, {kn:.0} kN, is in no column, wall or foundation: no support was found under it.",
            d.name
        );
        if !under.is_empty() {
            note += &format!(
                " Check, not ok: {} and what is under them are sized without this load.",
                listed(under)
            );
        }
        if !thin.is_empty() {
            note += &format!(
                " Not counted as bearing: {}, thinner than {:.0} mm, taken as partitions.",
                listed(thin),
                BEARING * 1000.0
            );
        }
        out.push(note);
    }
    (out, ground, lost)
}

/// The load take-down of the whole model.
pub(super) fn take_down(m: &Model, l: &Loads) -> TakeDown {
    take_down_with(m, l, &Heavier::new())
}

pub(super) fn take_down_with(m: &Model, l: &Loads, heavier: &Heavier) -> TakeDown {
    let mut units = units_of(m, heavier);
    join_chains(&mut units);
    rest(&mut units);
    let mut notes = vec![];
    let g = if l.own_only { Gravity::default() } else { m.gravity_loads().unwrap_or_default() };
    let mut decks = decks_of(m, l, &g, &mut notes);
    for d in &mut decks {
        d.by = carriers(&units, d);
        if !d.by.is_empty() {
            spread(&mut units, d);
        } else if let Some(id) = d.slab {
            let parts = [GravityPart::Permanent, GravityPart::Imposed, GravityPart::Snow];
            let q: f64 = parts.iter().filter_map(|p| stored_area(&g, id, *p)).sum();
            let o = d.rings.first().map_or(0.0, |r| ring_area(r));
            let holes: f64 = d.rings.iter().skip(1).map(|r| ring_area(r)).sum();
            if q != 0.0 {
                notes.push(format!("slab:{id}: {:.2} t of stored load finds no support and is NOT carried", tonnes(q * (o - holes))));
            }
        }
    }
    let (laid, dropped) = stored_lines(m, &mut units, &g, &mut notes);
    if !g.loads.is_empty() {
        notes.extend(m.group_load_differences().unwrap_or_default().into_iter().take(3));
    }
    bare_frames(&mut units, &mut decks, l, &mut notes);
    plant(&mut units, &decks);
    hand_down(&mut units, &mut notes);
    // what the span of the neighbouring element brings to a support they share
    for i in 0..units.len() {
        for k in 0..units[i].over.len() {
            if let Some((j, at, far)) = units[i].over[k].peer {
                let tie = Tie { at, far, other: 0.0, peer: None, beside: 0.0 };
                units[i].over[k].beside = units[j].propped(&tie);
            }
        }
    }
    let (mut said, ground, lost) = lost_decks(m, &units, &decks);
    let floor = |d: &Deck| {
        let holes: f64 = d.rings.iter().skip(1).map(|r| ring_area(r)).sum();
        d.load * (d.rings.first().map_or(0.0, |r| ring_area(r)) - holes).max(0.0)
    };
    let mut balance = Balance {
        applied: units.iter().map(|u| u.own).sum::<f64>()
            + decks.iter().map(floor).sum::<f64>()
            + laid
            + dropped,
        ground,
        lost: lost + dropped,
        ..Balance::default()
    };
    for u in units.iter().filter(|u| u.on.is_empty()) {
        match u.kind {
            Kind::Column => balance.feet += u.total(),
            Kind::Wall if u.b >= BEARING => balance.feet += u.total(),
            Kind::Wall => balance.partitions += u.total(),
            Kind::Beam | Kind::Truss => balance.lost += u.total(),
        }
    }
    said.append(&mut notes);
    TakeDown {
        units,
        decks,
        notes: said,
        balance,
    }
}

impl TakeDown {
    /// Columns and walls that nothing below carries, with the load at their foot.
    pub(super) fn bases(&self) -> Vec<&Unit> {
        let carries = |u: &&Unit| u.kind == Kind::Column || (u.kind == Kind::Wall && u.b >= BEARING);
        self.units.iter().filter(|u| u.on.is_empty()).filter(carries).collect()
    }

    /// The unit a member belongs to.
    pub(super) fn of(&self, kind: Kind, id: i64) -> Option<&Unit> {
        self.units.iter().find(|u| u.kind == kind && u.ids.contains(&id))
    }

    /// A clear-span roof line: rafters from column to column with nothing between, longer than
    /// 9 m. Its knees are taken stiff, so the frame resists sideways by itself.
    pub(super) fn portal(&self, u: &Unit) -> bool {
        u.kind == Kind::Beam
            && u.roof
            && u.len() > 9.0
            && u.supports().len() == 2
            && u.on.iter().all(|o| self.units[o.1].kind == Kind::Column)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::{BeamJoin, BeamSpec, ColumnSpec, LayerSpec, Load, LoadCase, SlabSpec};

    fn model() -> (Model, i64, i64, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("A", 0.0).unwrap();
        let l1 = m.add_level("B", 3.5).unwrap();
        let t = m.add_member_type("C 400", &MemberShape::Rect { b: 0.4, h: 0.4 }, "Concrete").unwrap();
        (m, l0, l1, t)
    }

    fn col(m: &mut Model, l: i64, t: i64, at: (f64, f64), h: f64) {
        let s = ColumnSpec {
            level: l,
            top_level: None,
            member_type: t,
            structural: true,
            at,
            base_offset: 0.0,
            top_offset: h,
            rotation: 0.0,
            top_at: None,
        };
        m.add_column(&s).unwrap();
    }

    fn beam(m: &mut Model, l: i64, t: i64, a: P, b: P) {
        let s = BeamSpec {
            level: l,
            member_type: t,
            a,
            b,
            bulge: 0.0,
            yjust: Default::default(),
            zjust: Default::default(),
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::None,
            join_end: BeamJoin::None,
            top_level: None,
        };
        m.add_beam(&s).unwrap();
    }

    /// A 6 x 6 m slab of 9.5 kN/m2 (342 kN) on two walls of `t`, none for `t` = 0.
    fn walled(t: f64) -> (Model, i64, i64) {
        let (mut m, l0, l1, c) = model();
        if t > 0.0 {
            let layer = LayerSpec {
                material: "Concrete".into(),
                thickness: t,
            };
            let wall_type = m.add_wall_type("W", &[layer]).unwrap();
            for y in [0.0, 6.0] {
                m.add_wall(&ddc_model::WallSpec {
                    a: (0.0, y),
                    b: (6.0, y),
                    level: l0,
                    base_offset: 0.0,
                    height: 3.5,
                    wall_type,
                    offset0: None,
                })
                .unwrap();
            }
        }
        let layer = LayerSpec {
            material: "Concrete".into(),
            thickness: 0.2,
        };
        let st = m.add_slab_type("S 200", &[layer]).unwrap();
        let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
        m.add_slab(&SlabSpec {
            level: l1,
            slab_type: st,
            offset: 0.0,
            outer,
            holes: vec![],
        })
        .unwrap();
        (m, l0, c)
    }

    #[test]
    fn a_slab_that_finds_no_support_is_named_with_its_load() {
        // thin walls only, and a column that ends 1.5 m below the slab
        let (mut m, l0, c) = walled(0.1);
        col(&mut m, l0, c, (3.0, 3.0), 2.0);
        let note = take_down(&m, &Loads::default()).notes.remove(0);
        assert!(note.starts_with("LOAD NOT CARRIED: slab:"), "{note}");
        assert!(note.contains(", 342 kN,"), "{note}");
        assert!(note.contains("Check, not ok: column:"), "{note}");
        assert!(note.contains("thinner than 140 mm"), "{note}");
        // nothing under it at all
        let note = take_down(&walled(0.0).0, &Loads::default()).notes.remove(0);
        assert!(note.contains(", 342 kN,"), "{note}");
        assert!(!note.contains("Check, not ok"), "{note}");
        // on bearing walls nothing is said and the walls take all of it
        let td = take_down(&walled(0.2).0, &Loads::default());
        assert!(!td.notes.iter().any(|n| n.starts_with("LOAD NOT CARRIED")));
        let spread: f64 = td.units.iter().map(|u| u.spread).sum();
        assert!((spread - 342.0).abs() < 1.0, "{spread}");
    }

    #[test]
    fn a_flat_slab_hands_its_whole_load_to_the_columns() {
        let (mut m, l0, l1, t) = model();
        for x in [0.0, 6.0, 12.0] {
            for y in [0.0, 6.0] {
                col(&mut m, l0, t, (x, y), 3.3);
            }
        }
        let st = m.add_slab_type("S 200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
        let outer = vec![(0.0, 0.0), (12.0, 0.0), (12.0, 6.0), (0.0, 6.0)];
        m.add_slab(&SlabSpec { level: l1, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
        let td = take_down(&m, &Loads::default());
        let bases = td.bases();
        assert_eq!(bases.len(), 6);
        let own = 6.0 * 0.16 * 25.0 * 3.3;
        let sum: f64 = bases.iter().map(|u| u.total()).sum();
        assert!((sum - (72.0 * 9.5 + own)).abs() < 0.02 * sum, "{sum}");
        let mid = td.units.iter().find(|u| u.pts[0].0 == 6.0).unwrap();
        assert!((mid.spread - 18.0 * 9.5).abs() < 9.0, "half of both bays: {}", mid.spread);
    }

    #[test]
    fn rafters_make_one_frame_and_purlins_rest_on_it() {
        let (mut m, l0, _, t) = model();
        for x in [0.0, 6.0, 12.0] {
            col(&mut m, l0, t, (x, 0.0), 6.0);
            col(&mut m, l0, t, (x, 20.0), 6.0);
            beam(&mut m, l0, t, (x, 0.0, 6.0), (x, 10.0, 7.0));
            beam(&mut m, l0, t, (x, 10.0, 7.0), (x, 20.0, 6.0));
        }
        for (y, z) in [(0.0, 6.0), (5.0, 6.5), (10.0, 7.0), (15.0, 6.5), (20.0, 6.0)] {
            for x in [0.0, 6.0] {
                beam(&mut m, l0, t, (x, y, z), (x + 6.0, y, z));
            }
        }
        let td = take_down(&m, &Loads { roof: 1.0, ..Loads::default() });
        let frames: Vec<&Unit> = td.units.iter().filter(|u| td.portal(u)).collect();
        assert_eq!(frames.len(), 3, "each pair of rafters is one line");
        assert!(frames.iter().all(|u| u.ids.len() == 2 && (u.len() - 20.0).abs() < 1e-6));
        let load: f64 = td.units.iter().map(|u| u.spread).sum();
        assert!((load - 240.0).abs() < 1.0, "{load}");
        let base: f64 = td.bases().iter().map(|u| u.total()).sum();
        let own: f64 = td.units.iter().map(|u| u.own).sum();
        assert!((base - load - own).abs() < 0.01 * base, "nothing is lost: {base} of {}", load + own);
    }

    #[test]
    fn spans_follow_the_simple_beam() {
        let (mut m, l0, _, t) = model();
        col(&mut m, l0, t, (0.0, 0.0), 3.0);
        col(&mut m, l0, t, (8.0, 0.0), 3.0);
        beam(&mut m, l0, t, (0.0, 0.0, 3.0), (10.0, 0.0, 3.0));
        let td = take_down(&m, &Loads::default());
        let u = td.units.iter().find(|u| u.kind == Kind::Beam).unwrap();
        let s = u.spans();
        assert_eq!(s.len(), 2, "{s:?}");
        let main = s.iter().find(|s| !s.cantilever).unwrap();
        assert!((main.m - 4.0 * 64.0 / 8.0).abs() < 0.1, "{main:?}");
        assert!(s.iter().any(|s| s.cantilever && (s.l - 2.0).abs() < 0.05));
    }

    /// Beams 250 x 400 on columns at the corners of bays `xs` x `y`, a 200 mm slab to the axes.
    fn bay(x: f64, y: f64, along_y: bool) -> TakeDown {
        let (mut m, l0, l1, t) = model();
        let b = m.add_member_type("B 250x400", &MemberShape::Rect { b: 0.25, h: 0.4 }, "Concrete").unwrap();
        for p in [(0.0, 0.0), (x, 0.0), (0.0, y), (x, y)] {
            col(&mut m, l0, t, p, 3.5);
        }
        for yy in [0.0, y] {
            beam(&mut m, l1, b, (0.0, yy, 0.0), (x, yy, 0.0));
        }
        if along_y {
            for xx in [0.0, x] {
                beam(&mut m, l1, b, (xx, 0.0, 0.0), (xx, y, 0.0));
            }
        }
        let st = m.add_slab_type("S 200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
        let outer = vec![(0.0, 0.0), (x, 0.0), (x, y), (0.0, y)];
        m.add_slab(&SlabSpec { level: l1, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
        take_down(&m, &Loads::default())
    }

    fn loaded_bay(cases: bool) -> (Model, TakeDown) {
        let (mut m, l0, l1, t) = model();
        let b = m.add_member_type("B 250x400", &MemberShape::Rect { b: 0.25, h: 0.4 }, "Concrete").unwrap();
        for p in [(0.0, 0.0), (6.0, 0.0), (0.0, 6.0), (6.0, 6.0)] {
            col(&mut m, l0, t, p, 3.5);
        }
        for (a, z) in [((0.0, 0.0), (6.0, 0.0)), ((0.0, 6.0), (6.0, 6.0)), ((0.0, 0.0), (0.0, 6.0)), ((6.0, 0.0), (6.0, 6.0))] {
            beam(&mut m, l1, b, (a.0, a.1, 0.0), (z.0, z.1, 0.0));
        }
        let st = m.add_slab_type("S 200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
        let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
        let slab = m.add_slab(&SlabSpec { level: l1, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
        let one: i64 = sql_rows(&m, "SELECT min(id) FROM beam", |r| r.get(0))[0];
        if cases {
            let mut case = |name: &str, category: &str| {
                let c = LoadCase { id: 0, name: name.into(), category: category.into(), self_weight: false, note: String::new(), locked: false, src: "manual".into() };
                m.add_load_case(&c).unwrap()
            };
            let (g, q) = (case("G", "permanent"), case("Q", "imposed_office"));
            let rows = [
                (g, "area", format!("p:slab:{slab}"), serde_json::json!({"p": 2000.0})),
                (q, "area", format!("p:slab:{slab}"), serde_json::json!({"p": 5000.0})),
                (g, "line", format!("m:beam:{one}"), serde_json::json!({"q1": 4000.0})),
            ];
            for (lcase, kind, target, value) in rows {
                let l = Load { id: 0, lcase, kind: kind.into(), target, frame: "global".into(), dir: "-z".into(), value, grp: None, locked: false, src: "manual".into(), why: None };
                m.add_load(&l).unwrap();
            }
        }
        let td = take_down(&m, &Loads::default());
        (m, td)
    }

    /// kN/m2 of the test slab once the model has load cases.
    fn own_of(m: &Model) -> f64 {
        let slab: i64 = sql_rows(m, "SELECT id FROM slab", |r| r.get(0))[0];
        let w = m.slab_weight(slab).unwrap();
        if w.no_density.is_empty() && w.kg_m2 > 0.0 {
            w.kg_m2 * 9.80665 / 1000.0
        } else {
            5.0
        }
    }

    #[test]
    fn snow_alone_keeps_the_assumed_imposed_load() {
        let (mut m, _) = loaded_bay(false);
        let slab: i64 = sql_rows(&m, "SELECT id FROM slab", |r| r.get(0))[0];
        let c = LoadCase { id: 0, name: "S".into(), category: "snow".into(), self_weight: false, note: String::new(), locked: false, src: "manual".into() };
        let lcase = m.add_load_case(&c).unwrap();
        let l = Load { id: 0, lcase, kind: "area".into(), target: format!("p:slab:{slab}"), frame: "global".into(), dir: "-z".into(), value: serde_json::json!({"p": 1000.0}), grp: None, locked: false, src: "manual".into(), why: None };
        m.add_load(&l).unwrap();
        let td = take_down(&m, &Loads::default());
        // 36 m2 x (own + 1.5 + 3.0 + 1.0)
        let floor: f64 = td.units.iter().map(|u| u.spread).sum();
        assert!((floor - 36.0 * (own_of(&m) + 5.5)).abs() < 0.1, "{floor}");
        assert_eq!(covered(&m), 0);
        let said = td.notes.iter().find(|n| n.starts_with("stored slab loads on 1 slabs")).unwrap();
        assert!(said.contains("3.00 kN/m2 imposed (assumed)") && said.contains("1.00 kN/m2 snow (stored)"), "{said}");
    }

    #[test]
    fn a_bay_takes_its_stored_loads_and_without_them_keeps_its_numbers() {
        let base = |td: &TakeDown| td.bases().iter().map(|u| u.total()).sum::<f64>();
        let floor = |td: &TakeDown| td.units.iter().map(|u| u.spread).sum::<f64>();
        // 36 m2 x (5.0 own + 1.5 + 3.0) = 342 kN, assumed as before
        let (m, plain) = loaded_bay(false);
        assert!((floor(&plain) - 342.0).abs() < 0.1, "{}", floor(&plain));
        assert_eq!(covered(&m), 0);
        assert!(!plain.notes.iter().any(|n| n.contains("stored")), "{:?}", plain.notes);
        // 36 m2 x (own + 2.0 + 5.0) on the slab and 6 m x 4 kN/m = 24 kN on one beam
        let (m, td) = loaded_bay(true);
        let own = own_of(&m);
        let want = 36.0 * (own + 7.0) + 24.0;
        assert!((floor(&td) - want).abs() < 0.1, "{}", floor(&td));
        assert!((base(&td) - base(&plain) - (want - 342.0)).abs() < 0.5);
        assert_eq!(covered(&m), 3);
        // what only holds a lift down carries no stored load
        let bare = Loads { dead: 0.0, live: 0.0, roof: 0.0, own_only: true, ..Loads::default() };
        assert!((floor(&take_down(&m, &bare)) - 36.0 * own).abs() < 0.1);
        // a value in the request is a what-if and is said
        let what = take_down(&m, &Loads { live: 1.0, given: 2, ..Loads::default() });
        assert!((floor(&what) - (36.0 * (own + 3.0) + 24.0)).abs() < 0.1, "{}", floor(&what));
        assert!(what.notes.iter().any(|n| n.contains("what-if")), "{:?}", what.notes);
    }

    #[test]
    fn a_filter_load_counts_once_and_a_filter_that_hits_nothing_stops() {
        let (mut m, _) = loaded_bay(false);
        let slab: i64 = sql_rows(&m, "SELECT id FROM slab", |r| r.get(0))[0];
        let c = LoadCase { id: 0, name: "G".into(), category: "permanent".into(), self_weight: false, note: String::new(), locked: false, src: "manual".into() };
        let lcase = m.add_load_case(&c).unwrap();
        let l = Load { id: 0, lcase, kind: "area".into(), target: "filter:category=floor".into(), frame: "global".into(), dir: "-z".into(), value: serde_json::json!({"p": 2000.0}), grp: None, locked: false, src: "manual".into(), why: None };
        m.add_load(&l).unwrap();
        assert!(m.filter_load_failure().unwrap().contains("cannot be resolved"));
        m.set_load_filters(vec![("category=floor".into(), Ok(vec![]))]);
        assert!(m.filter_load_failure().unwrap().contains("hits no element"));
        let key = format!("p:slab:{slab}");
        m.set_load_filters(vec![("category=floor".into(), Ok(vec![key.clone(), key.clone()]))]);
        assert_eq!((m.filter_load_failure(), m.filter_loads_acting()), (None, 1));
        let floor = |m: &Model| take_down(m, &Loads::default()).units.iter().map(|u| u.spread).sum::<f64>();
        // 36 m2 x (own + 2.0 from the filter + 3.0 assumed imposed), the slab named twice counts once
        let want = 36.0 * (own_of(&m) + 5.0);
        assert!((floor(&m) - want).abs() < 0.1, "{} {want}", floor(&m));
        // a direct load on the same slab adds, it does not replace
        m.add_load(&Load { target: key, value: serde_json::json!({"p": 1000.0}), ..l }).unwrap();
        assert!((floor(&m) - want - 36.0).abs() < 0.1, "{}", floor(&m));
    }

    #[test]
    fn a_filter_line_load_on_columns_is_named_as_lost_and_does_not_stop() {
        let (mut m, _) = loaded_bay(false);
        let col: i64 = sql_rows(&m, "SELECT id FROM col", |r| r.get(0))[0];
        let c = LoadCase { id: 0, name: "G".into(), category: "permanent".into(), self_weight: false, note: String::new(), locked: false, src: "manual".into() };
        let lcase = m.add_load_case(&c).unwrap();
        let l = Load { id: 0, lcase, kind: "line".into(), target: "filter:category=column".into(), frame: "global".into(), dir: "-z".into(), value: serde_json::json!({"q1": 1000.0}), grp: None, locked: false, src: "manual".into(), why: None };
        m.add_load(&l).unwrap();
        m.set_load_filters(vec![("category=column".into(), Ok(vec![format!("m:column:{col}")]))]);
        assert_eq!(m.filter_load_failure(), None);
        let td = take_down(&m, &Loads::default());
        assert!(td.notes.iter().any(|n| n.contains("NOT carried")), "{:?}", td.notes);
    }

    fn spans_of(td: &TakeDown, l: f64) -> Vec<Span> {
        let mine = td.units.iter().filter(|u| u.kind == Kind::Beam && (u.len() - l).abs() < 1e-6);
        mine.map(|u| u.spans()[0]).collect()
    }

    fn near(got: f64, want: f64) -> bool {
        (got - want).abs() < 0.015 * want
    }

    // floor 5.0 + 1.5 + 3.0 = 9.5 kN/m2, beam own weight 2.5 kN/m

    #[test]
    fn a_square_two_way_bay_loads_its_beams_in_triangles() {
        let spans = spans_of(&bay(6.0, 6.0, true), 6.0);
        assert_eq!(spans.len(), 4);
        for s in spans {
            // W = 9 m2 x 9.5 = 85.5: W L / 6 + 2.5 x 36 / 8; deflection W L3 / 60
            assert!(near(s.m, 85.5 + 11.25), "{s:?}");
            assert!(near(s.v, (85.5 + 15.0) / 2.0), "{s:?}");
            assert!(near(s.d, 0.16 * 85.5 * 6.0 + 11.25), "{s:?}");
        }
    }

    #[test]
    fn a_two_way_bay_loads_its_long_beams_in_trapezoids() {
        let td = bay(9.0, 6.0, true);
        // peak 28.5 kN/m, ramps 3 m: w (3 L2 - 4 a2) / 24
        let long = 28.5 * (3.0 * 81.0 - 36.0) / 24.0 + 2.5 * 81.0 / 8.0;
        assert!(spans_of(&td, 9.0).iter().all(|s| near(s.m, long)), "{:?} {long}", spans_of(&td, 9.0));
        assert!(spans_of(&td, 6.0).iter().all(|s| near(s.m, 96.75)), "{:?}", spans_of(&td, 6.0));
    }

    #[test]
    fn a_long_bay_and_two_beams_span_one_way() {
        // 4 x 12 m: the long beams take 19 kN/m over the whole length
        let long = spans_of(&bay(12.0, 4.0, true), 12.0);
        assert!(long.iter().all(|s| near(s.m, (19.0 + 2.5) * 144.0 / 8.0)), "{long:?}");
        let two = spans_of(&bay(6.0, 4.0, false), 6.0);
        assert!(two.iter().all(|s| near(s.m, 21.5 * 36.0 / 8.0)), "{two:?}");
    }

    #[test]
    fn point_loads_and_held_ends_follow_mechanics() {
        let close = |a: f64, b: f64| (a - b).abs() < 0.01 * b;
        // P = 30 at 2 m of 6: P a b / L; largest sag P b (L2 - b2)^1.5 / (9 root 3 L)
        let s = simple(6.0, 0.0, &[(2.0, 30.0)]);
        assert!(close(s.m, 40.0) && close(s.v, 20.0), "{s:?}");
        assert!(close(s.d, 30.0 * 2.0 * 32f64.powf(1.5) / (9.0 * 3f64.sqrt() * 6.0) * 9.6 / 36.0), "{s:?}");
        // in the middle: P L / 4, held ends P L / 8, sag P L3 / 48
        let s = simple(6.0, 0.0, &[(3.0, 30.0)]);
        assert!(close(s.m, 45.0) && close(s.fixed, 22.5) && close(s.d, 36.0), "{s:?}");
        let s = simple(6.0, 10.0, &[]);
        assert!(close(s.m, 45.0) && close(s.fixed, 30.0) && close(s.d, 45.0) && close(s.v, 30.0), "{s:?}");
    }

    /// Real and design load on top of the columns' own 12 kN under 4 kN/m beams, `ends` in x.
    fn feet(at: &[f64], ends: &[(f64, f64)], steel: bool, storeys: usize) -> Vec<(f64, f64)> {
        let (mut m, l0, l1, t) = model();
        let mat = if steel { "Steel" } else { "Concrete" };
        let b = m.add_member_type("B", &MemberShape::Rect { b: 0.4, h: 0.4 }, mat).unwrap();
        for l in [l0, l1].into_iter().take(storeys) {
            for x in at {
                col(&mut m, l, t, (*x, 0.0), 3.0);
            }
            for (from, to) in ends {
                beam(&mut m, l, b, (*from, 0.0, 3.0), (*to, 0.0, 3.0));
            }
        }
        let td = take_down(&m, &Loads::default());
        let own = 12.0 * storeys as f64;
        let mut v: Vec<(f64, f64, f64)> = td.bases().iter().map(|u| (u.pts[0].0, u.total() - own, u.design() - own)).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v.into_iter().map(|x| (x.1, x.2)).collect()
    }

    // a 400 x 400 steel beam weighs 0.16 x 78.5 kN/m
    const STEEL: f64 = 0.16 * 78.5;

    #[test]
    fn a_cantilever_levers_on_the_support_beside_it() {
        // 8 m and 2 m beyond: 40 kN at 5 m from the left support; shear there 4 x 8 - 15
        let r = feet(&[0.0, 8.0], &[(0.0, 10.0)], false, 1);
        assert!(near(r[0].0, 15.0) && near(r[1].0, 25.0), "{r:?}");
        let (mut m, l0, _, t) = model();
        col(&mut m, l0, t, (0.0, 0.0), 3.0);
        col(&mut m, l0, t, (8.0, 0.0), 3.0);
        beam(&mut m, l0, t, (0.0, 0.0, 3.0), (10.0, 0.0, 3.0));
        let td = take_down(&m, &Loads::default());
        let u = td.units.iter().find(|u| u.kind == Kind::Beam).unwrap();
        let main = u.spans().into_iter().find(|s| !s.cantilever).unwrap();
        assert!(near(main.v, 17.0), "{main:?}");
    }

    #[test]
    fn a_support_a_beam_continues_over_takes_a_quarter_more() {
        // two spans of 6 m, as one element and as two cast as one: 12, 24 (30), 12
        for ends in [&[(0.0, 12.0)][..], &[(0.0, 6.0), (6.0, 12.0)][..]] {
            let r = feet(&[0.0, 6.0, 12.0], ends, false, 1);
            assert!(near(r[1].0, 24.0) && near(r[1].1, 30.0), "{r:?}");
            assert!(near(r[0].1, 12.0) && near(r[2].1, 12.0), "{r:?}");
            assert!(near(r.iter().map(|x| x.0).sum(), 48.0), "the real load is in balance: {r:?}");
        }
        // two steel beams that end on a column are simple spans
        let r = feet(&[0.0, 6.0, 12.0], &[(0.0, 6.0), (6.0, 12.0)], true, 1);
        assert!(near(r[1].1, 12.0 * STEEL / 2.0), "{r:?}");
        // two storeys: the addition of each floor once, none raised again
        let r = feet(&[0.0, 6.0, 12.0], &[(0.0, 6.0), (6.0, 12.0)], false, 2);
        assert!(near(r[1].0, 48.0) && near(r[1].1, 60.0), "{r:?}");
    }

    #[test]
    fn two_equal_spans_take_a_quarter_more_on_the_middle() {
        let r = feet(&[0.0, 6.0, 12.0], &[(0.0, 6.0), (6.0, 12.0)], false, 1);
        assert!(near(r[1].0, 24.0) && near(r[1].1, 30.0), "{r:?}");
    }

    #[test]
    fn unequal_spans_take_what_statics_gives() {
        // spans 8 and 4 m: moment over the middle w (8^3 + 4^3) / (8 x 12) = 24, so 24 + 24 / 8 +
        // 24 / 4 = 33 on the middle column; shear beside it in the short span 8 + 24 / 4 = 14
        for ends in [&[(0.0, 12.0)][..], &[(0.0, 8.0), (8.0, 12.0)][..]] {
            let r = feet(&[0.0, 8.0, 12.0], ends, false, 1);
            assert!(near(r[1].0, 24.0) && near(r[1].1, 33.0), "{r:?}");
            assert!(r.iter().all(|x| x.1 >= x.0), "{r:?}");
        }
        let (mut m, l0, _, t) = model();
        for x in [0.0, 8.0, 12.0] {
            col(&mut m, l0, t, (x, 0.0), 3.0);
        }
        beam(&mut m, l0, t, (0.0, 0.0, 3.0), (8.0, 0.0, 3.0));
        beam(&mut m, l0, t, (8.0, 0.0, 3.0), (12.0, 0.0, 3.0));
        let td = take_down(&m, &Loads::default());
        let short = td.units.iter().find(|u| u.kind == Kind::Beam && (u.len() - 4.0).abs() < 1e-6).unwrap();
        assert!(short.spans()[0].v >= 14.0, "{:?}", short.spans());
        assert!(near(short.support_moment(), 32.0), "{}", short.support_moment());
    }

    #[test]
    fn a_shared_support_takes_the_moment_of_the_heavier_neighbour() {
        let (mut m, l0, _, c) = model();
        for x in [0.0, 6.0, 12.0] {
            col(&mut m, l0, c, (x, 0.0), 3.0);
        }
        let thin = m.add_member_type("B 30", &MemberShape::Rect { b: 0.3, h: 0.5 }, "Concrete").unwrap();
        let wide = m.add_member_type("B 100", &MemberShape::Rect { b: 1.0, h: 0.5 }, "Concrete").unwrap();
        beam(&mut m, l0, thin, (0.0, 0.0, 3.0), (6.0, 0.0, 3.0));
        beam(&mut m, l0, wide, (6.0, 0.0, 3.0), (12.0, 0.0, 3.0));
        let td = take_down(&m, &Loads::default());
        let b = td.units.iter().filter(|u| u.kind == Kind::Beam).min_by(|a, b| a.b.total_cmp(&b.b)).unwrap();
        // its own w L2 / 8 is 0.3 x 0.5 x 25 x 36 / 8 = 16.9 kNm, the wide one brings 56.25
        assert!(near(b.support_moment(), 56.25), "{}", b.support_moment());
    }

    #[test]
    fn an_addition_never_lightens_a_support() {
        let (mut m, l0, _, t) = model();
        col(&mut m, l0, t, (0.0, 0.0), 3.0);
        col(&mut m, l0, t, (8.0, 0.0), 3.0);
        beam(&mut m, l0, t, (0.0, 0.0, 3.0), (10.0, 0.0, 3.0));
        let td = take_down(&m, &Loads::default());
        let mut u = td.units.iter().find(|u| u.kind == Kind::Beam).unwrap().clone();
        // 8 kN added 2 m beyond the right support levers 10 on it and -2 on the left one
        u.raised = vec![(10.0, 8.0)];
        let mut added: Vec<f64> = reactions(&u).iter().map(|r| r.1).collect();
        added.sort_by(f64::total_cmp);
        assert!(added[0] == 0.0 && near(added[1], 10.0), "{added:?}");
    }

    #[test]
    fn outlines() {
        let h = hull(&[(0.0, 0.0), (4.0, 0.0), (2.0, 1.0), (4.0, 3.0), (0.0, 3.0)]);
        assert_eq!(h.len(), 4);
        assert!((ring_area(&h) - 12.0).abs() < 1e-9);
        assert!(inside(&[h], (2.0, 1.5)));
    }

    fn balanced(td: &TakeDown, applied: f64) -> Balance {
        let b = td.balance;
        assert!(
            (b.applied - applied).abs() < 0.001 * applied,
            "{b:?}, {applied}"
        );
        assert!(b.open().abs() < 0.001 * applied, "{b:?}");
        assert!(b.said().ends_with(": in equilibrium"), "{}", b.said());
        let feet: f64 = td.bases().iter().map(|u| u.total()).sum();
        assert!((b.feet - feet).abs() < 1e-6, "{b:?}, {feet}");
        b
    }

    #[test]
    fn the_loads_on_a_building_reach_its_column_feet_or_are_named() {
        // 9.5 kN/m2 on 36 m2 and four columns of 0.4 x 0.4 x 3.5 m x 25 = 14 kN
        let r = [(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
        let (td, _) = plate(&r, &[], r.to_vec(), vec![]);
        let b = balanced(&td, 342.0 + 56.0);
        assert!((b.feet - 398.0).abs() < 0.4, "{b:?}");
        // four bearing walls of 6 x 3.5 x 0.2 m x 25 = 105 kN instead
        let walls = [[r[0], r[1]], [r[1], r[2]], [r[3], r[2]], [r[0], r[3]]];
        let (td, _) = plate(&[], &walls, r.to_vec(), vec![]);
        let b = balanced(&td, 342.0 + 420.0);
        assert!((b.feet - 762.0).abs() < 0.8, "{b:?}");
        // no support under the slab: all of it is named
        let (td, _) = plate(&[], &[], r.to_vec(), vec![]);
        let (ground, lost) = (td.balance.ground, td.balance.lost);
        assert!((ground + lost - 342.0).abs() < 0.4, "{:?}", td.balance);
        balanced(&td, 342.0);
    }

    #[test]
    fn punching_takes_the_columns_share_over_the_users_perimeter() {
        let (mut m, l0, l1, c) = model();
        let r = [(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
        for p in r {
            col(&mut m, l0, c, p, 3.5);
        }
        let layer = LayerSpec {
            material: "Concrete".into(),
            thickness: 0.2,
        };
        let st = m.add_slab_type("S 200", &[layer]).unwrap();
        m.add_slab(&SlabSpec {
            level: l1,
            slab_type: st,
            offset: 0.0,
            outer: r.to_vec(),
            holes: vec![],
        })
        .unwrap();
        let td = take_down(&m, &Loads::default());
        let said = |punch| crate::ai::struct_punch::said(&m, &td, 1.4, punch);
        assert!(said(Punch::default())[0].contains("NOT checked"));
        // a corner column: 342 / 4 x 1.4 = 119.7 kN; u = a quarter of 1.6 + 0.6 pi = 0.871 m;
        // v = 119.7 / (0.871 x 0.2) = 0.687 MPa
        let punch = |stress| Punch {
            depth: Some(0.2),
            at: Some(1.5),
            stress: Some(stress),
        };
        let lines = said(punch(0.5));
        assert_eq!(lines.len(), 5, "{lines:?}");
        assert!(
            lines[0].contains("V = 120 kN (design), u = 0.87 m"),
            "{}",
            lines[0]
        );
        assert!(
            lines[0].ends_with("0.69 MPa; your resistance 0.50 MPa: OVER"),
            "{}",
            lines[0]
        );
        assert!(lines[4].contains("at 4 columns, 4 over"), "{}", lines[4]);
        assert!(said(punch(1.0))[0].ends_with("within"));
    }

    /// A slab on columns at `at` and walls along `walls`: the take-down and the kN on the slab.
    fn plate(
        at: &[(f64, f64)],
        walls: &[[(f64, f64); 2]],
        outer: Vec<(f64, f64)>,
        holes: Vec<Vec<(f64, f64)>>,
    ) -> (TakeDown, f64) {
        let (mut m, l0, l1, c) = model();
        for &p in at {
            col(&mut m, l0, c, p, 3.5);
        }
        for w in walls {
            let layer = LayerSpec {
                material: "Concrete".into(),
                thickness: 0.2,
            };
            let wall_type = m.add_wall_type("W", &[layer]).unwrap();
            let s = ddc_model::WallSpec {
                a: w[0],
                b: w[1],
                level: l0,
                base_offset: 0.0,
                height: 3.5,
                wall_type,
                offset0: None,
            };
            m.add_wall(&s).unwrap();
        }
        let layer = LayerSpec {
            material: "Concrete".into(),
            thickness: 0.2,
        };
        let st = m.add_slab_type("S 200", &[layer]).unwrap();
        let area = ring_area(&outer) - holes.iter().map(|h| ring_area(h)).sum::<f64>();
        m.add_slab(&SlabSpec {
            level: l1,
            slab_type: st,
            offset: 0.0,
            outer,
            holes,
        })
        .unwrap();
        // 5 of its own, 1.5 of finishes, 3 live
        (take_down(&m, &Loads::default()), 9.5 * area)
    }

    /// The load of the slab on the column standing at `p`.
    fn on_column(td: &TakeDown, p: (f64, f64)) -> f64 {
        let at = |u: &&Unit| {
            u.kind == Kind::Column && (u.pts[0].0 - p.0).hypot(u.pts[0].1 - p.1) < 0.001
        };
        td.units.iter().find(at).unwrap().spread
    }

    fn all_of_it(td: &TakeDown, kn: f64) {
        let carried: f64 = td.units.iter().map(|u| u.spread).sum();
        assert!((carried - kn).abs() < 0.001 * kn, "{carried} of {kn}");
    }

    #[test]
    fn a_column_on_any_edge_or_corner_of_a_slab_carries_it() {
        let corners = [(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
        let edges = [(3.0, 0.0), (6.0, 3.0), (3.0, 6.0), (0.0, 3.0)];
        let both: Vec<(f64, f64)> = corners.into_iter().chain(edges).collect();
        // the outline on the axes, 1 cm short of them and 1 cm past them; the plan as drawn and turned
        for out in [0.0, -0.01, 0.01] {
            for turn in [0.0, 30.0_f64.to_radians()] {
                let (sin, cos) = turn.sin_cos();
                let rot = |p: (f64, f64)| {
                    (
                        3.0 + (p.0 - 3.0) * cos - (p.1 - 3.0) * sin,
                        3.0 + (p.0 - 3.0) * sin + (p.1 - 3.0) * cos,
                    )
                };
                let ring = [
                    (-out, -out),
                    (6.0 + out, -out),
                    (6.0 + out, 6.0 + out),
                    (-out, 6.0 + out),
                ];
                for posts in [&corners[..], &both[..]] {
                    let at: Vec<(f64, f64)> = posts.iter().map(|p| rot(*p)).collect();
                    let (td, kn) = plate(&at, &[], ring.iter().map(|p| rot(*p)).collect(), vec![]);
                    all_of_it(&td, kn);
                    for group in at.chunks(4) {
                        let first = on_column(&td, group[0]);
                        assert!(first > 0.02 * kn, "{out} {turn}: {first} of {kn}");
                        for p in group {
                            let got = on_column(&td, *p);
                            assert!(
                                (got - first).abs() < 0.001 * first,
                                "{out} {turn}: {p:?} {got} {first}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn an_l_shaped_slab_and_an_opening_at_a_column_lose_no_column() {
        let ring = vec![
            (0.0, 0.0),
            (12.0, 0.0),
            (12.0, 6.0),
            (6.0, 6.0),
            (6.0, 12.0),
            (0.0, 12.0),
        ];
        let (td, kn) = plate(&ring, &[], ring.clone(), vec![]);
        all_of_it(&td, kn);
        for (p, mirrored) in [((12.0, 0.0), (0.0, 12.0)), ((12.0, 6.0), (6.0, 12.0))] {
            let (a, b) = (on_column(&td, p), on_column(&td, mirrored));
            assert!(a > 1.0 && (a - b).abs() < 0.001 * a, "{p:?}: {a} {b}");
        }
        let at = [(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0), (3.0, 3.0)];
        let hole = vec![(2.7, 2.7), (3.3, 2.7), (3.3, 3.3), (2.7, 3.3)];
        let (td, kn) = plate(&at, &[], at[..4].to_vec(), vec![hole]);
        all_of_it(&td, kn);
        assert!(on_column(&td, (3.0, 3.0)) > 0.1 * kn);
    }

    #[test]
    fn walls_on_the_four_edges_of_a_slab_take_a_quarter_each() {
        let r = [(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
        let walls = [[r[0], r[1]], [r[1], r[2]], [r[3], r[2]], [r[0], r[3]]];
        for out in [0.0, -0.01, 0.01] {
            let ring = vec![
                (-out, -out),
                (6.0 + out, -out),
                (6.0 + out, 6.0 + out),
                (-out, 6.0 + out),
            ];
            let (td, kn) = plate(&[], &walls, ring, vec![]);
            all_of_it(&td, kn);
            for u in td.units.iter().filter(|u| u.kind == Kind::Wall) {
                assert!(
                    (u.spread - kn / 4.0).abs() < 0.001 * kn,
                    "{out}: {} of {kn}",
                    u.spread
                );
            }
        }
    }

    #[test]
    fn a_column_planted_on_an_edge_of_a_slab_rests_on_it() {
        let (mut m, l0, l1, c) = model();
        for p in [(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)] {
            col(&mut m, l0, c, p, 3.5);
        }
        col(&mut m, l1, c, (6.0, 3.0), 3.0);
        let layer = LayerSpec {
            material: "Concrete".into(),
            thickness: 0.2,
        };
        let st = m.add_slab_type("S 200", &[layer]).unwrap();
        let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
        m.add_slab(&SlabSpec {
            level: l1,
            slab_type: st,
            offset: 0.0,
            outer,
            holes: vec![],
        })
        .unwrap();
        let td = take_down(&m, &Loads::default());
        assert_eq!(td.bases().len(), 4);
    }

    /// The most a column of an `nx` by `ny` grid gets below and above its share of the floor, %.
    fn off_share(bay: f64, nx: usize, ny: usize) -> (f64, f64) {
        let at: Vec<(f64, f64)> = (0..=nx).flat_map(|i| (0..=ny).map(move |j| (bay * i as f64, bay * j as f64))).collect();
        let (w, h) = (bay * nx as f64, bay * ny as f64);
        let (td, kn) = plate(&at, &[], vec![(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)], vec![]);
        all_of_it(&td, kn);
        // half a bay at an outer column, a whole one inside
        let side = |v: f64, end: f64| if v < 0.1 || v > end - 0.1 { bay / 2.0 } else { bay };
        let (mut low, mut high) = (0.0_f64, 0.0_f64);
        for p in at {
            let want = kn * side(p.0, w) * side(p.1, h) / (w * h);
            let off = 100.0 * (on_column(&td, p) / want - 1.0);
            (low, high) = (low.min(off), high.max(off));
        }
        (low, high)
    }

    #[test]
    fn each_column_of_a_regular_grid_takes_its_own_share_of_the_floor() {
        for (bay, nx, ny) in [(6.0, 10, 5), (7.0, 9, 5)] {
            let (low, high) = off_share(bay, nx, ny);
            assert!(low > -1.5 && high < 1.5, "{bay} m bays: columns off their share by {low:.1} to {high:.1} %");
        }
    }

    /// Bays in steps of 0.1 m; the worst figures go to the log, also when it passes. 5 to 9 m are
    /// cut into several tests to keep each short.
    fn sweep(nx: usize, ny: usize, tenths: std::ops::RangeInclusive<i32>) {
        use std::io::Write;
        let (mut low, mut high) = ((0.0_f64, 0.0_f64), (0.0_f64, 0.0_f64));
        let (from, to) = (*tenths.start() as f64 / 10.0, *tenths.end() as f64 / 10.0);
        for k in tenths {
            let bay = k as f64 / 10.0;
            let (l, h) = off_share(bay, nx, ny);
            if l < low.0 {
                low = (l, bay);
            }
            if h > high.0 {
                high = (h, bay);
            }
        }
        let said = format!(
            "column shares, {nx} by {ny} bays of {from} to {to} m: {:.1} % at {} m, +{:.1} % at {} m",
            low.0, low.1, high.0, high.1
        );
        // written past the capture of the test runner
        let _ = writeln!(std::io::stderr(), "{said}");
        assert!(low.0 > -1.5 && high.0 < 1.5, "{said}");
    }

    #[test]
    fn the_shares_of_a_10_by_5_grid_hold_over_bays_of_50_to_57_dm() {
        sweep(10, 5, 50..=57);
    }

    #[test]
    fn the_shares_of_a_10_by_5_grid_hold_over_bays_of_58_to_65_dm() {
        sweep(10, 5, 58..=65);
    }

    #[test]
    fn the_shares_of_a_10_by_5_grid_hold_over_bays_of_66_to_73_dm() {
        sweep(10, 5, 66..=73);
    }

    #[test]
    fn the_shares_of_a_10_by_5_grid_hold_over_bays_of_74_to_81_dm() {
        sweep(10, 5, 74..=81);
    }

    #[test]
    fn the_shares_of_a_10_by_5_grid_hold_over_bays_of_82_to_90_dm() {
        sweep(10, 5, 82..=90);
    }

    #[test]
    fn the_shares_of_a_9_by_5_grid_hold_over_bays_of_50_to_57_dm() {
        sweep(9, 5, 50..=57);
    }

    #[test]
    fn the_shares_of_a_9_by_5_grid_hold_over_bays_of_58_to_65_dm() {
        sweep(9, 5, 58..=65);
    }

    #[test]
    fn the_shares_of_a_9_by_5_grid_hold_over_bays_of_66_to_73_dm() {
        sweep(9, 5, 66..=73);
    }

    #[test]
    fn the_shares_of_a_9_by_5_grid_hold_over_bays_of_74_to_81_dm() {
        sweep(9, 5, 74..=81);
    }

    #[test]
    fn the_shares_of_a_9_by_5_grid_hold_over_bays_of_82_to_90_dm() {
        sweep(9, 5, 82..=90);
    }

    fn floor(m: &mut Model, level: i64, x: [f64; 2], y: [f64; 2]) {
        let layer = LayerSpec {
            material: "Concrete".into(),
            thickness: 0.2,
        };
        let st = m.add_slab_type("S 200", &[layer]).unwrap();
        let outer = vec![(x[0], y[0]), (x[1], y[0]), (x[1], y[1]), (x[0], y[1])];
        m.add_slab(&SlabSpec {
            level,
            slab_type: st,
            offset: 0.0,
            outer,
            holes: vec![],
        })
        .unwrap();
    }

    fn said(td: &TakeDown, what: &str) -> bool {
        td.notes.iter().any(|n| n.contains(what))
    }

    #[test]
    fn each_floor_on_a_long_wall_gets_the_piece_that_lies_on_it() {
        let (mut m, l0, l1, _) = model();
        let layer = LayerSpec {
            material: "Concrete".into(),
            thickness: 0.2,
        };
        let wall_type = m.add_wall_type("W", &[layer]).unwrap();
        for y in [0.0, 6.0] {
            let w = ddc_model::WallSpec {
                a: (0.0, y),
                b: (16.0, y),
                level: l0,
                base_offset: 0.0,
                height: 3.5,
                wall_type,
                offset0: None,
            };
            m.add_wall(&w).unwrap();
        }
        // the middle of the walls is under the first floor only
        floor(&mut m, l1, [0.0, 10.0], [0.0, 6.0]);
        floor(&mut m, l1, [10.0, 16.0], [0.0, 6.0]);
        let td = take_down(&m, &Loads::default());
        assert!(!said(&td, NOT_CARRIED), "{:?}", td.notes);
        all_of_it(&td, 9.5 * 96.0);
    }

    #[test]
    fn a_floor_over_an_empty_lowest_storey_is_not_taken_as_ground() {
        let (mut m, _, l1, c) = model();
        for at in [(0.0, 0.0), (6.0, 0.0), (0.0, 6.0), (6.0, 6.0)] {
            col(&mut m, l1, c, at, 3.5);
        }
        floor(&mut m, l1, [0.0, 6.0], [0.0, 6.0]);
        let td = take_down(&m, &Loads::default());
        assert!(said(&td, "LOAD NOT CARRIED: slab:"), "{:?}", td.notes);
        assert!(said(&td, ", 342 kN,"), "{:?}", td.notes);
    }

    #[test]
    fn a_terrace_on_the_terrain_above_the_lowest_column_rests_on_the_ground() {
        let (mut m, l0, l1, c) = model();
        col(&mut m, l0, c, (-10.0, 0.0), 3.5);
        floor(&mut m, l1, [0.0, 6.0], [0.0, 6.0]);
        assert!(said(
            &take_down(&m, &Loads::default()),
            "LOAD NOT CARRIED: slab:"
        ));
        let points = [(-1.0, -1.0), (7.0, -1.0), (7.0, 7.0), (-1.0, 7.0)].map(|p| (p.0, p.1, 3.3));
        let hill = ddc_model::TopoSpec {
            name: "hill".into(),
            thickness: 1.0,
            material: "Soil".into(),
            points: points.to_vec(),
            breaklines: vec![],
            boundary: vec![],
        };
        m.add_toposolid(&hill).unwrap();
        let td = take_down(&m, &Loads::default());
        assert!(!said(&td, NOT_CARRIED), "{:?}", td.notes);
        assert!(
            said(
                &td,
                "rests on the ground (the terrain reaches it): its 342 kN"
            ),
            "{:?}",
            td.notes
        );
    }

    #[test]
    fn a_floor_on_a_foundation_slab_rests_on_the_ground() {
        let (mut m, l0, l1, c) = model();
        col(&mut m, l0, c, (-10.0, 0.0), 3.5);
        floor(&mut m, l1, [0.0, 6.0], [0.0, 6.0]);
        let under = ddc_model::RaftSpec {
            level: l1,
            ring: vec![(-0.5, -0.5), (6.5, -0.5), (6.5, 6.5), (-0.5, 6.5)],
            thickness: 0.4,
            edge_width: 0.4,
            edge_depth: 0.2,
            top_offset: -0.2,
            material: "Concrete".into(),
        };
        m.add_raft(&under).unwrap();
        let td = take_down(&m, &Loads::default());
        assert!(!said(&td, NOT_CARRIED), "{:?}", td.notes);
        assert!(
            said(&td, "rests on the ground (it lies on a foundation slab)"),
            "{:?}",
            td.notes
        );
    }

    #[test]
    fn bracing_a_frame_names_a_floor_that_finds_no_support() {
        let (mut m, l0, l1, c) = model();
        for x in [0.0, 6.0] {
            for y in [0.0, 6.0] {
                col(&mut m, l0, c, (x, y), 3.5);
            }
            beam(&mut m, l1, c, (x, 0.0, 0.0), (x, 6.0, 0.0));
        }
        for y in [0.0, 6.0] {
            beam(&mut m, l1, c, (0.0, y, 0.0), (6.0, y, 0.0));
        }
        floor(&mut m, l1, [20.0, 26.0], [0.0, 6.0]);
        let said = match crate::ai::struct_tools::brace_frame_of(&m, "x", None, None) {
            Ok((_, report)) => format!("{:?}", report.notes),
            Err(why) => why,
        };
        assert!(said.contains("LOAD NOT CARRIED: slab:"), "{said}");
    }

    #[test]
    fn terrain_high_above_a_floor_over_a_basement_does_not_ground_it() {
        let (mut m, l0, _, c) = model();
        m.add_level("Basement", -3.0).unwrap();
        col(&mut m, l0, c, (-10.0, 0.0), 3.5);
        floor(&mut m, l0, [0.0, 6.0], [0.0, 6.0]);
        // terrain not excavated, 1.7 m above the underside
        let points = [(-1.0, -1.0), (7.0, -1.0), (7.0, 7.0), (-1.0, 7.0)].map(|p| (p.0, p.1, 1.5));
        let hill = ddc_model::TopoSpec {
            name: "hill".into(),
            thickness: 1.0,
            material: "Soil".into(),
            points: points.to_vec(),
            breaklines: vec![],
            boundary: vec![],
        };
        m.add_toposolid(&hill).unwrap();
        let td = take_down(&m, &Loads::default());
        assert!(said(&td, "LOAD NOT CARRIED: slab:"), "{:?}", td.notes);
    }
}
