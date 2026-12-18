// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Auto-routing of networks on a 3D lattice. A* over axis-aligned moves: a turn costs extra and
//! needs a straight long enough for two elbows (one next to a port), walls are crossed at a cost
//! (the caller cuts a sleeve), slabs only vertically, hard obstacles never; horizontal metres
//! outside the preferred band cost more, metres along attractive lines (grid axes) less.
//! A tree for many targets grows nearest-first: each new path ends perpendicular on a straight
//! part of the tree, far enough from bends and other joins for a tee. Pure geometry: the model
//! supplies obstacles and terminals and turns the branches into runs.

use std::cmp::Ordering;
use std::cell::RefCell;
use std::collections::BinaryHeap;
use std::hash::{BuildHasherDefault, Hasher};

use crate::math::{v2, v3, V2, V3};
use crate::predicates::point_in_ring;

const EPS: f64 = 1e-6;
/// Spatial hash cell, m.
const CELL: f64 = 2.0;
const NONE: u8 = 6;
const DIRS: [V3; 6] = [
    v3(1.0, 0.0, 0.0),
    v3(-1.0, 0.0, 0.0),
    v3(0.0, 1.0, 0.0),
    v3(0.0, -1.0, 0.0),
    v3(0.0, 0.0, 1.0),
    v3(0.0, 0.0, -1.0),
];

/// How an obstacle may be crossed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    /// Never: columns, beams, doors, windows, other networks.
    Block,
    /// In any direction at a cost (a sleeve or a chase): walls.
    Wall,
    /// Only vertically, at a cost (a sleeve): slabs.
    Slab,
}

/// A convex prism: footprint ring (either orientation), bottom and top.
#[derive(Clone, Debug)]
pub struct Obstacle {
    pub ring: Vec<V2>,
    pub z0: f64,
    pub z1: f64,
    pub pass: Pass,
    /// The caller's tag (wall or slab id), reported with crossings.
    pub tag: i64,
}

impl Obstacle {
    pub fn aabb(lo: V3, hi: V3, pass: Pass, tag: i64) -> Self {
        Obstacle {
            ring: vec![v2(lo.x, lo.y), v2(hi.x, lo.y), v2(hi.x, hi.y), v2(lo.x, hi.y)],
            z0: lo.z,
            z1: hi.z,
            pass,
            tag,
        }
    }
    /// A segment of radius `rad` enters the prism.
    pub fn hit(&self, a: V3, b: V3, rad: f64) -> bool {
        a.z.max(b.z) > self.z0 - rad
            && a.z.min(b.z) < self.z1 + rad
            && seg_ring_dist(&self.ring, v2(a.x, a.y), v2(b.x, b.y)) < rad - 1e-6
    }
    fn bbox(&self) -> (V2, V2) {
        let mut lo = v2(f64::INFINITY, f64::INFINITY);
        let mut hi = v2(f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in &self.ring {
            lo = v2(lo.x.min(p.x), lo.y.min(p.y));
            hi = v2(hi.x.max(p.x), hi.y.max(p.y));
        }
        (lo, hi)
    }
}

/// Multiplicative hash for the small integer keys of the search, which no outsider picks.
#[derive(Clone, Copy, Default)]
struct Mix(u64);
impl Hasher for Mix {
    fn finish(&self) -> u64 {
        self.0.rotate_left(26)
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u64(*b as u64);
        }
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_i64(&mut self, v: i64) {
        self.write_u64(v as u64);
    }
    fn write_u32(&mut self, v: u32) {
        self.write_u64(v as u64);
    }
    fn write_u8(&mut self, v: u8) {
        self.write_u64(v as u64);
    }
    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64);
    }
}
type HashMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<Mix>>;

type Tick = Box<dyn Fn()>;
thread_local! {
    static TICK: RefCell<Option<Tick>> = const { RefCell::new(None) };
}

/// Runs `body`; `tick` hears every target a tree of this thread is done with, reached or not.
pub fn with_ticks<R>(tick: Tick, body: impl FnOnce() -> R) -> R {
    struct Restore(Option<Tick>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let old = self.0.take();
            TICK.with(|c| *c.borrow_mut() = old);
        }
    }
    let _restore = Restore(TICK.with(|c| c.replace(Some(tick))));
    body()
}

/// Obstacles with a spatial hash in plan.
#[derive(Clone, Debug, Default)]
pub struct Index {
    pub obstacles: Vec<Obstacle>,
    cells: HashMap<(i64, i64), Vec<u32>>,
}

impl Index {
    pub fn new(obstacles: Vec<Obstacle>) -> Self {
        let mut ix = Index {
            obstacles: vec![],
            cells: HashMap::default(),
        };
        for o in obstacles {
            ix.push(o);
        }
        ix
    }
    pub fn push(&mut self, o: Obstacle) {
        let id = self.obstacles.len() as u32;
        let (lo, hi) = o.bbox();
        for c in cells_of(lo, hi, 0.5) {
            self.cells.entry(c).or_default().push(id);
        }
        self.obstacles.push(o);
    }
    /// Obstacles whose plan box comes within `c` of the box lo..hi.
    fn near(&self, lo: V2, hi: V2, c: f64, out: &mut Vec<u32>) {
        out.clear();
        for k in cells_of(lo, hi, c) {
            if let Some(v) = self.cells.get(&k) {
                out.extend_from_slice(v);
            }
        }
        out.sort_unstable();
        out.dedup();
    }
}

fn cells_of(lo: V2, hi: V2, pad: f64) -> impl Iterator<Item = (i64, i64)> {
    let f = |v: f64| (v / CELL).floor() as i64;
    let (x0, x1, y0, y1) = (f(lo.x - pad), f(hi.x + pad), f(lo.y - pad), f(hi.y + pad));
    (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
}

fn seg_point(a: V2, b: V2, p: V2) -> f64 {
    let d = b - a;
    let dd = d.dot(d);
    let t = if dd > 1e-18 {
        ((p - a).dot(d) / dd).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a + d * t - p).len()
}

fn segs_cross(a: V2, b: V2, c: V2, d: V2) -> bool {
    let o = |p: V2, q: V2, r: V2| (q - p).cross(r - p);
    let (d1, d2, d3, d4) = (o(c, d, a), o(c, d, b), o(a, b, c), o(a, b, d));
    ((d1 > 0.0) != (d2 > 0.0)) && ((d3 > 0.0) != (d4 > 0.0))
}

/// Distance in plan between the segment a..b and a convex ring (0 when they overlap).
pub fn seg_ring_dist(ring: &[V2], a: V2, b: V2) -> f64 {
    let inside = |p: V2| crate::predicates::point_in_ring(p, ring) >= 0;
    if inside(a) || inside(b) {
        return 0.0;
    }
    let n = ring.len();
    let mut d = f64::INFINITY;
    for i in 0..n {
        let (p, q) = (ring[i], ring[(i + 1) % n]);
        if segs_cross(a, b, p, q) {
            return 0.0;
        }
        d = d.min(seg_point(a, b, p)).min(seg_point(p, q, a)).min(seg_point(p, q, b));
    }
    d
}

/// Distance between two 3D segments (closest points, clamped).
pub fn seg_seg_dist(p1: V3, q1: V3, p2: V3, q2: V3) -> f64 {
    let (d1, d2, r) = (q1 - p1, q2 - p2, p1 - p2);
    let (a, e, f) = (d1.dot(d1), d2.dot(d2), d2.dot(r));
    let (s, t);
    if a <= 1e-18 && e <= 1e-18 {
        return r.len();
    }
    if a <= 1e-18 {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = d1.dot(r);
        if e <= 1e-18 {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = d1.dot(d2);
            let den = a * e - b * b;
            let mut s0 = if den > 1e-18 {
                ((b * f - c * e) / den).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut t0 = (b * s0 + f) / e;
            if t0 < 0.0 {
                t0 = 0.0;
                s0 = (-c / a).clamp(0.0, 1.0);
            } else if t0 > 1.0 {
                t0 = 1.0;
                s0 = ((b - c) / a).clamp(0.0, 1.0);
            }
            s = s0;
            t = t0;
        }
    }
    ((p1 + d1 * s) - (p2 + d2 * t)).len()
}

/// A route end: a point and the outward direction a run must leave it along.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Terminal {
    pub at: V3,
    pub dir: Option<V3>,
}

/// Where a tree starts.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// A port: the first path enters it against its direction.
    Terminal(Terminal),
    /// Straight lines already there (a riser, a main): paths join them perpendicular.
    Lines(Vec<(V3, V3)>),
}

/// Weights and limits of one search.
#[derive(Clone, Debug)]
pub struct Rules {
    /// Half the run envelope plus the gap kept to everything, m.
    pub clearance: f64,
    /// Lattice step, m.
    pub step: f64,
    /// Shortest straight between two elbows, m.
    pub min_leg: f64,
    /// Shortest straight next to a port before an elbow, m.
    pub tangent: f64,
    /// Shortest straight before a tee on the tree, m.
    pub tee_leg: f64,
    /// Equivalent metres of one elbow.
    pub bend_cost: f64,
    /// Equivalent metres of one wall crossing.
    pub wall_cost: f64,
    /// Factor on metres run inside a wall (a chase).
    pub in_wall: f64,
    /// Equivalent metres of one slab crossing.
    pub slab_cost: f64,
    /// Preferred z band of horizontal runs.
    pub zone: (f64, f64),
    /// Factor on horizontal metres outside the band.
    pub off_zone: f64,
    /// Outlines of the house: metres outside all of them cost `shun` times. Empty: no rule.
    pub house: Vec<Vec<V2>>,
    /// Regions and the lowest z of a level run in them; the first region holding a point counts.
    pub heads: Vec<(Vec<V2>, f64)>,
    /// The lowest z of a level run outside every region of `heads`.
    pub head: f64,
    /// Factor on metres outside the house and on level metres too low.
    pub shun: f64,
    /// Regions level runs keep to where they can (corridors); empty: no rule.
    pub prefer: Vec<Vec<V2>>,
    /// Factor (>= 1) on level metres outside every region of `prefer`.
    pub stray: f64,
    /// Attractive x lines and y lines (grid axes).
    pub axes: (Vec<f64>, Vec<f64>),
    /// Factor (<= 1) on metres along an attractive line.
    pub axis_gain: f64,
    /// The first branch goes to the farthest target, so a header runs past the nearer ones.
    pub far_first: bool,
    /// Tees only on level runs: a branch joining a drop could not fall to it.
    pub level_tees: bool,
    /// z of horizontal travel.
    pub layers: Vec<f64>,
    /// Plan bounds of the lattice.
    pub bounds: (V2, V2),
    /// A cancelled job stops the search: the targets left count as failed, and the caller checks
    /// `cancel::requested` right after.
    pub stoppable: bool,
    /// Expanded states per path before giving up.
    pub max_states: usize,
    /// The free end of a source line: one branch may leave there, turning or going on as a tee.
    pub open_end: Option<V3>,
    /// Per target (by index): the run of its own size on the straight leaving its port, where
    /// it is not the trunk's. Empty or None: the trunk's clearance and tangent.
    pub ends: Vec<Option<EndRun>>,
}

/// The run at a target's port: the target's own size, not the trunk's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EndRun {
    /// Half its envelope plus the gap, m.
    pub clearance: f64,
    /// Shortest straight next to the port before an elbow, m.
    pub tangent: f64,
}

/// What a run of one size needs around it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lane {
    /// Half the envelope plus the gap kept to everything, m.
    pub clearance: f64,
    /// The same up and down from a level run: flat ducts need less height than width.
    pub lift: f64,
    /// Shortest straight between two elbows, m.
    pub min_leg: f64,
    /// Straight an elbow of it takes, m.
    pub tangent: f64,
    /// Shortest straight before it tees into a run of its own size, m.
    pub tee_leg: f64,
    /// From the axis of it as a main to where a branch may begin to turn, m.
    pub main: f64,
}

/// The sizes of a tree whose runs get narrower with what they carry.
pub struct Sizing<'a> {
    /// The lane of a run that serves these targets.
    pub lane: &'a dyn Fn(&[usize]) -> Lane,
    /// `Lane::main` of the source lines.
    pub source: f64,
}

impl Rules {
    /// The one size of a tree without `Sizing`.
    fn lane(&self) -> Lane {
        Lane {
            clearance: self.clearance,
            lift: self.clearance,
            min_leg: self.min_leg,
            tangent: self.tangent,
            tee_leg: self.tee_leg,
            main: f64::NEG_INFINITY,
        }
    }

    /// The lowest z of a level run at a plan point.
    pub fn head_at(&self, p: V2) -> f64 {
        let own = self.heads.iter().find(|(r, _)| point_in_ring(p, r) >= 0);
        own.map_or(self.head, |h| h.1)
    }

    /// The plan point lies outside the house.
    pub fn outdoors(&self, p: V2) -> bool {
        !self.house.is_empty() && self.house.iter().all(|r| point_in_ring(p, r) < 0)
    }

    pub fn new(clearance: f64, min_leg: f64, layers: Vec<f64>, bounds: (V2, V2)) -> Self {
        let zone = layers.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, &z| {
            (a.0.min(z), a.1.max(z))
        });
        Rules {
            clearance,
            step: min_leg.max(0.4),
            min_leg,
            tangent: min_leg * 0.5,
            tee_leg: min_leg * 0.5,
            bend_cost: 1.0,
            wall_cost: 2.0,
            in_wall: 3.0,
            slab_cost: 1.0,
            zone,
            off_zone: 4.0,
            house: vec![],
            heads: vec![],
            head: f64::NEG_INFINITY,
            shun: 20.0,
            prefer: vec![],
            stray: 1.0,
            axes: (vec![], vec![]),
            axis_gain: 1.0,
            far_first: false,
            level_tees: false,
            layers,
            bounds,
            stoppable: false,
            max_states: 400_000,
            open_end: None,
            ends: vec![],
        }
    }
}

/// A crossing of a wall or slab by a path: the caller's tag and the crossing segment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crossing {
    pub tag: i64,
    pub pass: Pass,
    pub a: V3,
    pub b: V3,
}

/// One routed branch: points from its target to the join on the tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Branch {
    pub target: usize,
    pub points: Vec<V3>,
    /// The branch it joins (None: the source) and where.
    pub parent: Option<usize>,
    pub join: V3,
    /// Ends on the tree (a tee), not on the source port.
    pub tee: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree {
    /// Places looked at and searches given up: what the tree cost.
    pub tried: (usize, usize),
    pub branches: Vec<Branch>,
    /// Targets no path reached.
    pub failed: Vec<usize>,
}

impl Tree {
    pub fn length(&self) -> f64 {
        self.branches.iter().map(|b| poly_len(&b.points)).sum()
    }
    /// Elbows (turns inside branches) and tees (joins on a branch or a line).
    pub fn fittings(&self) -> (usize, usize) {
        let bends = self.branches.iter().map(|b| turns(&b.points)).sum();
        (bends, self.branches.iter().filter(|b| b.tee).count())
    }
}

pub fn poly_len(p: &[V3]) -> f64 {
    p.windows(2).map(|w| (w[1] - w[0]).len()).sum()
}

fn turns(p: &[V3]) -> usize {
    p.windows(3)
        .filter(|w| {
            let (a, b) = ((w[1] - w[0]).normalized(), (w[2] - w[1]).normalized());
            a.cross(b).len() > 1e-6
        })
        .count()
}

/// Drops collinear and repeated points.
pub fn clean(p: &[V3]) -> Vec<V3> {
    let mut out: Vec<V3> = vec![];
    for &q in p {
        if out.last().is_some_and(|l| (q - *l).len() < 1e-9) {
            continue;
        }
        while out.len() >= 2 {
            let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
            let (d1, d2) = ((b - a).normalized(), (q - b).normalized());
            if d1.cross(d2).len() < 1e-9 && d1.dot(d2) > 0.0 {
                out.pop();
            } else {
                break;
            }
        }
        out.push(q);
    }
    out
}

fn axis_of(d: V3) -> Option<u8> {
    let d = d.normalized();
    (0..6u8).find(|&k| (DIRS[k as usize] - d).len() < 1e-6)
}

/// Sorted unique coordinates.
fn uniq(mut v: Vec<f64>) -> Vec<f64> {
    v.retain(|x| x.is_finite());
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    let mut out: Vec<f64> = vec![];
    for x in v {
        if out.last().is_none_or(|l| x - *l > 1e-4) {
            out.push(x);
        }
    }
    out
}

struct Lattice {
    xs: Vec<f64>,
    ys: Vec<f64>,
    zs: Vec<f64>,
}

impl Lattice {
    /// Coordinates of the lines along axis `k` (0 x, 1 y, 2 z).
    fn line(&self, k: usize) -> &[f64] {
        match k {
            0 => &self.xs,
            1 => &self.ys,
            _ => &self.zs,
        }
    }
    fn find(v: &[f64], x: f64) -> Option<usize> {
        let i = v.partition_point(|a| *a < x - 1e-4);
        (i < v.len() && (v[i] - x).abs() <= 1e-4).then_some(i)
    }
    fn node(&self, p: V3) -> Option<u32> {
        let (i, j, k) = (
            Self::find(&self.xs, p.x)?,
            Self::find(&self.ys, p.y)?,
            Self::find(&self.zs, p.z)?,
        );
        Some(((k * self.ys.len() + j) * self.xs.len() + i) as u32)
    }
    fn ijk(&self, n: u32) -> (usize, usize, usize) {
        let n = n as usize;
        let (nx, ny) = (self.xs.len(), self.ys.len());
        (n % nx, (n / nx) % ny, n / (nx * ny))
    }
    fn at(&self, n: u32) -> V3 {
        let (i, j, k) = self.ijk(n);
        v3(self.xs[i], self.ys[j], self.zs[k])
    }
    fn step(&self, n: u32, d: u8) -> Option<u32> {
        let (i, j, k) = self.ijk(n);
        let (nx, ny, nz) = (self.xs.len(), self.ys.len(), self.zs.len());
        let (i, j, k) = match d {
            0 if i + 1 < nx => (i + 1, j, k),
            1 if i > 0 => (i - 1, j, k),
            2 if j + 1 < ny => (i, j + 1, k),
            3 if j > 0 => (i, j - 1, k),
            4 if k + 1 < nz => (i, j, k + 1),
            5 if k > 0 => (i, j, k - 1),
            _ => return None,
        };
        Some(((k * ny + j) * nx + i) as u32)
    }
}

/// What an edge costs and crosses; None when blocked.
#[derive(Clone, Debug)]
struct EdgeInfo {
    walls: Vec<i64>,
    slabs: Vec<i64>,
}

/// A routed segment others keep clear of: ends and its clearance.
#[derive(Clone, Copy, Debug)]
pub struct Routed {
    pub a: V3,
    pub b: V3,
    pub clearance: f64,
    /// The same up and down; less than `clearance` for a level flat duct.
    pub lift: f64,
}

impl Routed {
    /// A round run: as much kept free up and down as beside it.
    pub fn new(a: V3, b: V3, clearance: f64) -> Self {
        Routed { a, b, clearance, lift: clearance }
    }
}

/// Routed segments with a spatial hash in plan.
#[derive(Clone, Debug, Default)]
pub struct RoutedIndex {
    pub segs: Vec<Routed>,
    cells: HashMap<(i64, i64), Vec<u32>>,
    /// Largest clearance stored: the query pad.
    pad: f64,
}

impl RoutedIndex {
    pub fn new(segs: Vec<Routed>) -> Self {
        let mut ix = RoutedIndex::default();
        for s in segs {
            ix.push(s);
        }
        ix
    }
    pub fn push(&mut self, s: Routed) {
        let id = self.segs.len() as u32;
        let lo = v2(s.a.x.min(s.b.x), s.a.y.min(s.b.y));
        let hi = v2(s.a.x.max(s.b.x), s.a.y.max(s.b.y));
        for c in cells_of(lo, hi, s.clearance) {
            self.cells.entry(c).or_default().push(id);
        }
        self.pad = self.pad.max(s.clearance);
        self.segs.push(s);
    }
    /// The segment a..b keeps `c` plus each stored clearance; segments through `touch` are
    /// ignored (a join arrives on them).
    pub fn clear(&self, a: V3, b: V3, c: f64, touch: Option<V3>) -> bool {
        self.clear_but(a, b, (c, c), touch, |_| false)
    }

    /// `clear` without the segments `skip` names.
    fn clear_but(&self, a: V3, b: V3, (c, lift): (f64, f64), touch: Option<V3>, skip: impl Fn(u32) -> bool) -> bool {
        let lo = v2(a.x.min(b.x), a.y.min(b.y));
        let hi = v2(a.x.max(b.x), a.y.max(b.y));
        let apart = |a0: f64, a1: f64, b0: f64, b1: f64| (b0.min(b1) - a0.max(a1)).max(a0.min(a1) - b0.max(b1));
        for k in cells_of(lo, hi, c + self.pad) {
            for &id in self.cells.get(&k).into_iter().flatten() {
                let r = &self.segs[id as usize];
                let reach = c + r.clearance - EPS;
                let flat = lift < c || r.lift < r.clearance;
                let far = apart(a.z, b.z, r.a.z, r.b.z) >= lift + r.lift - EPS
                    || apart(a.x, b.x, r.a.x, r.b.x) >= reach
                    || apart(a.y, b.y, r.a.y, r.b.y) >= reach;
                if far || skip(id) {
                    continue;
                }
                if touch.is_some_and(|m| seg_seg_dist(m, m, r.a, r.b) < 1e-6) {
                    continue;
                }
                let d = match flat {
                    true => {
                        let plan = |p: V3| v3(p.x, p.y, 0.0);
                        seg_seg_dist(plan(a), plan(b), plan(r.a), plan(r.b))
                    }
                    false => seg_seg_dist(a, b, r.a, r.b),
                };
                if d < reach {
                    return false;
                }
            }
        }
        true
    }
}

/// The search state of one tree.
struct Search<'a> {
    /// Queue entries skipped as out of date.
    stale: usize,
    ix: &'a Index,
    rules: &'a Rules,
    lat: Lattice,
    /// Lasting numbers of the lattice lines per axis: node numbers change with every line added,
    /// these do not, so what is known of the others stays known.
    ids: [Vec<u32>; 3],
    next: u32,
    /// By (place and axis of the edge, clearance bits).
    edges: HashMap<(u64, u64), Option<EdgeInfo>>,
    inside: HashMap<u64, Vec<i64>>,
    plan: HashMap<(u32, u32), (bool, f64, bool)>,
    near: Vec<u32>,
    others: RoutedIndex,
    /// Port straights of the targets not routed yet: an earlier branch keeps clear of them.
    pending: RoutedIndex,
    /// The target of each of them, and whether its own turn has come.
    pending_of: Vec<usize>,
    routed: Vec<bool>,
    /// Searches given up at the limit of states, less those that found a way since.
    given_up: usize,
    /// The size searched for.
    lane: Lane,
    tried: (usize, usize),
}

/// Searches of one tree that may use every state; the next ones get a tenth of them, so a main
/// closed in by walls does not cost the full limit for every target.
const FULL_SEARCHES: usize = 3;

#[derive(PartialEq)]
struct Open(f64, u64);
impl Eq for Open {}
impl PartialOrd for Open {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Open {
    fn cmp(&self, o: &Self) -> Ordering {
        o.0.partial_cmp(&self.0)
            .unwrap_or(Ordering::Equal)
            .then_with(|| o.1.cmp(&self.1))
    }
}

/// State key: node, incoming direction, accumulated straight in quarters of `min_leg`
/// (a lower bound, capped at 4), and whether no turn was made yet.
fn key(n: u32, d: u8, q: u8, first: bool) -> u64 {
    ((n as u64) << 16) | ((d as u64) << 8) | ((q as u64) << 1) | first as u64
}
fn unkey(k: u64) -> (u32, u8, u8, bool) {
    ((k >> 16) as u32, (k >> 8) as u8, ((k >> 1) & 0x7f) as u8, k & 1 == 1)
}

/// Joinable lattice nodes of the tree: node -> axis of the straight part it lies on and the
/// straight a tee there needs.
type Joins = HashMap<u32, (u8, f64)>;

impl<'a> Search<'a> {
    fn new(ix: &'a Index, rules: &'a Rules, extra: &[V3], others: RoutedIndex) -> Self {
        let (lo, hi) = rules.bounds;
        let s = rules.step.max(0.05);
        let regular = |a: f64, b: f64| -> Vec<f64> {
            let n = ((b - a) / s).floor().max(0.0) as usize;
            (0..=n).map(|k| a + k as f64 * s).collect()
        };
        let mut xs = regular(lo.x, hi.x);
        let mut ys = regular(lo.y, hi.y);
        let mut zs = rules.layers.clone();
        xs.extend(rules.axes.0.iter().filter(|x| (lo.x..=hi.x).contains(*x)));
        ys.extend(rules.axes.1.iter().filter(|y| (lo.y..=hi.y).contains(*y)));
        for p in extra {
            xs.push(p.x);
            ys.push(p.y);
            zs.push(p.z);
        }
        // lines closer than a short leg to a regular line would only make jogs
        let leg = rules.min_leg.min(rules.step);
        let thin = |v: Vec<f64>, keep: &[f64]| -> Vec<f64> {
            let v = uniq(v);
            let mut out: Vec<f64> = vec![];
            for x in v {
                let must = keep.iter().any(|k| (k - x).abs() <= 1e-4);
                if let Some(l) = out.last_mut() {
                    if x - *l < leg * 0.5 && !must {
                        continue;
                    }
                    if x - *l < leg * 0.5 && must {
                        let lk = keep.iter().any(|k| (k - *l).abs() <= 1e-4);
                        if !lk {
                            *l = x;
                            continue;
                        }
                    }
                }
                out.push(x);
            }
            out
        };
        let kx: Vec<f64> = extra.iter().map(|p| p.x).collect();
        let ky: Vec<f64> = extra.iter().map(|p| p.y).collect();
        let kz: Vec<f64> = extra.iter().map(|p| p.z).chain(rules.layers.clone()).collect();
        let lat = Lattice {
            xs: thin(xs, &kx),
            ys: thin(ys, &ky),
            zs: uniq(zs.into_iter().chain(kz).collect()),
        };
        let ids = [0, 1, 2].map(|k| (0..lat.line(k).len() as u32).collect::<Vec<u32>>());
        Search {
            lane: rules.lane(),
            tried: (0, 0),
            given_up: 0,
            ix,
            rules,
            next: ids.iter().map(|v| v.len() as u32).max().unwrap_or(0),
            ids,
            lat,
            edges: HashMap::default(),
            inside: HashMap::default(),
            plan: HashMap::default(),
            near: vec![],
            others,
            pending: RoutedIndex::default(),
            pending_of: vec![],
            routed: vec![],
            stale: 0,
        }
    }

    /// Adds a line along axis `k` at `c`; it splits the edges from the line before it, so that
    /// line gets a new number and what was known from it is asked again.
    fn add_line(&mut self, k: usize, c: f64) {
        let v = match k {
            0 => &mut self.lat.xs,
            1 => &mut self.lat.ys,
            _ => &mut self.lat.zs,
        };
        if Lattice::find(v, c).is_some() {
            return;
        }
        let i = v.partition_point(|a| *a < c);
        v.insert(i, c);
        let ids = &mut self.ids[k];
        if i > 0 {
            ids[i - 1] = self.next;
        }
        ids.insert(i, self.next + 1);
        self.next += 2;
    }

    /// Lasting key of a node; 20 bits a line, the top two stay free for an axis.
    fn place(&self, n: u32) -> u64 {
        let (i, j, k) = self.lat.ijk(n);
        self.ids[0][i] as u64 | (self.ids[1][j] as u64) << 20 | (self.ids[2][k] as u64) << 40
    }

    /// (outdoors, lowest z of a level run, off the preferred regions) at a node.
    fn plan_at(&mut self, n: u32) -> (bool, f64, bool) {
        let (i, j, _) = self.lat.ijk(n);
        let (lat, r) = (&self.lat, self.rules);
        *self.plan.entry((self.ids[0][i], self.ids[1][j])).or_insert_with(|| {
            let p = v2(lat.xs[i], lat.ys[j]);
            let stray = !r.prefer.is_empty() && r.prefer.iter().all(|g| point_in_ring(p, g) < 0);
            (r.outdoors(p), r.head_at(p), stray)
        })
    }

    fn hits(&mut self, a: V3, b: V3, c: f64, lift: f64) -> Vec<(u32, f64)> {
        let (lo, hi) = (v2(a.x.min(b.x), a.y.min(b.y)), v2(a.x.max(b.x), a.y.max(b.y)));
        let mut near = std::mem::take(&mut self.near);
        self.ix.near(lo, hi, c, &mut near);
        let mut out = vec![];
        for &id in &near {
            let o = &self.ix.obstacles[id as usize];
            if a.z.max(b.z) <= o.z0 - lift + EPS || a.z.min(b.z) >= o.z1 + lift - EPS {
                continue;
            }
            let d = seg_ring_dist(&o.ring, v2(a.x, a.y), v2(b.x, b.y));
            if d < c - EPS {
                out.push((id, d));
            }
        }
        self.near = near;
        out
    }

    fn inside_walls(&mut self, n: u32) -> Vec<i64> {
        let at = self.place(n);
        if let Some(v) = self.inside.get(&at) {
            return v.clone();
        }
        let p = self.lat.at(n);
        let v: Vec<i64> = self
            .hits(p, p, self.lane.clearance, self.lane.clearance)
            .into_iter()
            .map(|(id, _)| &self.ix.obstacles[id as usize])
            .filter(|o| o.pass == Pass::Wall)
            .map(|o| o.tag)
            .collect();
        self.inside.insert(at, v.clone());
        v
    }

    /// Half the height kept free along an edge of clearance `c`.
    fn lift(&self, c: f64, d: u8) -> f64 {
        if d < 4 && c == self.lane.clearance { self.lane.lift } else { c }
    }

    /// Searches for runs of this size from now on.
    fn take(&mut self, lane: Lane) {
        if lane.clearance != self.lane.clearance {
            self.inside.clear();
        }
        self.lane = lane;
    }

    fn edge(&mut self, n: u32, d: u8, c: f64) -> Option<EdgeInfo> {
        let lift = self.lift(c, d);
        let size = c.to_bits() ^ lift.to_bits().rotate_left(23);
        let k = (self.place(n.min(self.lat.step(n, d)?)) | ((d / 2) as u64) << 62, size);
        if let Some(e) = self.edges.get(&k) {
            return e.clone();
        }
        let (a, b) = (self.lat.at(n), self.lat.at(self.lat.step(n, d)?));
        let vertical = d >= 4;
        let mut info = Some(EdgeInfo {
            walls: vec![],
            slabs: vec![],
        });
        for (id, _) in self.hits(a, b, c, lift) {
            let o = &self.ix.obstacles[id as usize];
            match (o.pass, &mut info) {
                (_, None) => break,
                (Pass::Block, _) => info = None,
                (Pass::Slab, Some(_)) if !vertical => info = None,
                (Pass::Slab, Some(i)) => i.slabs.push(o.tag),
                (Pass::Wall, Some(i)) => i.walls.push(o.tag),
            }
        }
        self.edges.insert(k, info.clone());
        info
    }

    /// The join this straight runs into within reach of the main's envelope: a branch teeing
    /// square into a main comes that close to it on its last edges, not only on the one into it.
    fn join_ahead(&self, goal: &Goal<'_>, m: u32, nd: u8, c: f64) -> Option<V3> {
        let b = self.lat.at(m);
        let reach = c + self.others.pad;
        let mut p = m;
        loop {
            if let Some(ax) = goal.joins.get(&p) {
                return (ax.0 != nd / 2).then(|| self.lat.at(p));
            }
            let q = self.lat.step(p, nd)?;
            if (self.lat.at(q) - b).len() > reach + EPS {
                return None;
            }
            p = q;
        }
    }

    /// `touch`: a join point the edge may end on (it arrives perpendicular there).
    fn free_of_others(&self, a: V3, b: V3, touch: Option<V3>, c: (f64, f64)) -> bool {
        self.others.clear_but(a, b, c, touch, |_| false)
            && self.pending.clear_but(a, b, c, None, |id| self.routed[self.pending_of[id as usize]])
    }

    fn cost(&mut self, n: u32, d: u8, info: &EdgeInfo) -> f64 {
        let (a, b) = (self.lat.at(n), self.lat.at(self.lat.step(n, d).unwrap_or(n)));
        let r = self.rules;
        let l = (b - a).len();
        let mut f = 1.0;
        let (pa, pb) = (self.plan_at(n), self.plan_at(self.lat.step(n, d).unwrap_or(n)));
        // a run in its preferred band is never too low: there is no better height for it
        let low = d < 4 && a.z < pa.1.max(pb.1).min(r.zone.0) - 1e-4;
        if low || pa.0 || pb.0 {
            f *= r.shun;
        }
        if d < 4 && (pa.2 || pb.2) {
            f *= r.stray.max(1.0);
        }
        if d < 4 {
            if a.z < r.zone.0 - 1e-4 || a.z > r.zone.1 + 1e-4 {
                f *= r.off_zone;
            }
            let on_axis = if d < 2 {
                r.axes.1.iter().any(|y| (y - a.y).abs() < 1e-4)
            } else {
                r.axes.0.iter().any(|x| (x - a.x).abs() < 1e-4)
            };
            if on_axis {
                f *= r.axis_gain;
            }
        }
        let mut c = l * f;
        if !info.walls.is_empty() {
            let from = self.inside_walls(n);
            let to = self.inside_walls(self.lat.step(n, d).unwrap_or(n));
            for w in &info.walls {
                if from.contains(w) && to.contains(w) {
                    c += l * r.in_wall;
                } else if !from.contains(w) {
                    c += r.wall_cost;
                }
            }
        }
        c + info.slabs.len() as f64 * r.slab_cost
    }

    /// A* from `start` (leaving along `start_dir` when it is an axis) to the goal; returns the
    /// lattice points of the path. `end`: the straight leaving the port is the target's own run.
    fn path(
        &mut self,
        start: V3,
        start_dir: Option<u8>,
        start_acc: f64,
        goal: &Goal<'_>,
        end: Option<EndRun>,
    ) -> Option<Vec<V3>> {
        let r = self.rules;
        let n0 = self.lat.node(start)?;
        let lane = self.lane;
        // a main wider than the branch asks for a longer straight at the tee than between elbows
        let span = goal.joins.values().fold(lane.min_leg, |a, j| a.max(j.1));
        let quarter = (span / 4.0).max(1e-6);
        let full = ((lane.min_leg / quarter) - 1e-6).ceil() as u8;
        let qof = |acc: f64| ((acc / quarter + 1e-6).floor() as u8).min(4);
        // an own-size port straight already made by the escape needs nothing more; quarters of
        // the trunk's leg would round it away
        let tq = match end {
            Some(e) if start_acc + 1e-9 >= e.tangent => 0,
            Some(e) => ((e.tangent / quarter) - 1e-6).ceil().max(0.0) as u8,
            None if start_acc + 1e-9 >= lane.tangent => 0,
            None => ((lane.tangent / quarter) - 1e-6).ceil().max(0.0) as u8,
        };
        let h = |p: V3| -> f64 {
            let (lo, hi) = goal.bbox;
            let dx = (lo.x - p.x).max(p.x - hi.x).max(0.0);
            let dy = (lo.y - p.y).max(p.y - hi.y).max(0.0);
            let dz = (lo.z - p.z).max(p.z - hi.z).max(0.0);
            (dx + dy + dz) * r.axis_gain.min(1.0)
        };
        let mut g: HashMap<u64, f64> = HashMap::default();
        let mut parent: HashMap<u64, u64> = HashMap::default();
        // exact length of the current straight on the cheapest path to each state: summing
        // floored quarters edge by edge would lose up to a quarter per lattice line crossed
        let mut leg: HashMap<u64, f64> = HashMap::default();
        let mut open = BinaryHeap::new();
        let k0 = key(n0, start_dir.unwrap_or(NONE), qof(start_acc), true);
        g.insert(k0, 0.0);
        leg.insert(k0, start_acc);
        open.push(Open(h(start), k0));
        let mut expanded = 0usize;
        // searches that keep failing cost all they are given: each few get less
        let most = match self.given_up / FULL_SEARCHES {
            0 => r.max_states,
            1 => r.max_states / 10,
            _ => r.max_states / 50,
        };
        while let Some(Open(f, k)) = open.pop() {
            let (n, d, q, first) = unkey(k);
            let gk = g[&k];
            let lk = leg[&k];
            // an entry pushed before a cheaper way to this state was found
            if stale(f, gk, h(self.lat.at(n))) {
                self.stale += 1;
                continue;
            }
            if goal.reached(n, d, q, (quarter, full)) {
                let mut pts = vec![self.lat.at(n)];
                let mut c = k;
                while let Some(&p) = parent.get(&c) {
                    pts.push(self.lat.at(unkey(p).0));
                    c = p;
                }
                pts.reverse();
                self.tried.0 += expanded;
                self.given_up = self.given_up.saturating_sub(1);
                return Some(pts);
            }
            expanded += 1;
            if r.stoppable && expanded % 4096 == 0 && crate::cancel::requested() {
                return None;
            }
            if expanded > most {
                self.given_up += 1;
                self.tried.0 += expanded;
                self.tried.1 += 1;
                return None;
            }
            // whether a turn may be made here, asked at the first turn
            let mut may_turn: Option<bool> = None;
            for nd in 0..6u8 {
                if d != NONE && nd == (d ^ 1) {
                    continue;
                }
                let turn = d != NONE && nd != d;
                if turn && q < if first { tq } else { full } {
                    continue;
                }
                let Some(m) = self.lat.step(n, nd) else {
                    continue;
                };
                let nfirst = if turn || d == NONE { first && d == NONE } else { first };
                let cl = match end {
                    Some(e) if nfirst => e.clearance.min(lane.clearance),
                    _ => lane.clearance,
                };
                let lift = self.lift(cl, nd);
                let Some(info) = self.edge(n, nd, cl) else {
                    continue;
                };
                let (a, b) = (self.lat.at(n), self.lat.at(m));
                // a node let inside a main's envelope by `join_ahead` may only go on into the join
                if turn && !*may_turn.get_or_insert_with(|| self.free_of_others(a, a, None, (cl, lift))) {
                    continue;
                }
                let touch = self.join_ahead(goal, m, nd, cl);
                if !self.free_of_others(a, b, touch, (cl, lift)) {
                    continue;
                }
                let l = (b - a).len();
                let nl = if turn || d == NONE { l } else { lk + l };
                let nq = qof(nl);
                let mut c = self.cost(n, nd, &info);
                if turn {
                    c += r.bend_cost;
                }
                let nk = key(m, nd, nq, nfirst);
                let ng = gk + c;
                if g.get(&nk).is_none_or(|&o| ng < o - 1e-12) {
                    g.insert(nk, ng);
                    leg.insert(nk, nl);
                    parent.insert(nk, k);
                    open.push(Open(ng + h(b), nk));
                }
            }
        }
        self.tried.0 += expanded;
        None
    }
}

/// A queue entry of priority `f` for a state now known at cost `g` with estimate `h`.
fn stale(f: f64, g: f64, h: f64) -> bool {
    f > g + h + 1e-9
}

/// Points in a uniform grid: is any point within a distance without scanning them all.
struct PointGrid {
    cell: f64,
    cells: HashMap<(i64, i64, i64), Vec<V3>>,
}

impl PointGrid {
    fn new(cell: f64) -> Self {
        PointGrid {
            cell: cell.max(1e-6),
            cells: HashMap::default(),
        }
    }
    fn key(&self, p: V3) -> (i64, i64, i64) {
        let k = |v: f64| (v / self.cell).floor() as i64;
        (k(p.x), k(p.y), k(p.z))
    }
    fn add(&mut self, p: V3) {
        let k = self.key(p);
        self.cells.entry(k).or_default().push(p);
    }
    /// Any point closer than `r` (at most one cell) to `p`.
    fn any_within(&self, p: V3, r: f64) -> bool {
        debug_assert!(r <= self.cell + 1e-9);
        let (x, y, z) = self.key(p);
        (-1..=1).any(|dx| {
            (-1..=1).any(|dy| {
                (-1..=1).any(|dz| {
                    self.cells
                        .get(&(x + dx, y + dy, z + dz))
                        .is_some_and(|v| v.iter().any(|q| (*q - p).len() < r))
                })
            })
        })
    }
}

/// What a path must reach.
struct Goal<'a> {
    /// A terminal node and the direction to arrive moving in (None: any).
    node: Option<(u32, Option<u8>)>,
    joins: &'a Joins,
    bbox: (V3, V3),
}

impl Goal<'_> {
    /// `quarter`: what a step of `q` stands for; `full`: steps of the shortest leg.
    fn reached(&self, n: u32, d: u8, q: u8, (quarter, full): (f64, u8)) -> bool {
        if let Some((t, arrive)) = self.node {
            // on the port's axis, or turning there off a full leg: the escape is the port's straight
            return n == t
                && match arrive {
                    Some(a) => d == a || (d != NONE && d != (a ^ 1) && q >= full),
                    None => q >= 2,
                };
        }
        match self.joins.get(&n) {
            Some(&(axis, leg)) => {
                d != NONE && d / 2 != axis && q >= ((leg / quarter) - 1e-6).ceil().max(0.0) as u8
            }
            None => false,
        }
    }
}

/// The values of a sorted line from `lo` to `hi`.
fn within(line: &[f64], lo: f64, hi: f64) -> &[f64] {
    let i = line.partition_point(|c| *c < lo);
    &line[i..i + line[i..].partition_point(|c| *c <= hi)]
}

/// Coordinate `k` (0 x, 1 y, 2 z) of a point.
fn comp(p: V3, k: usize) -> f64 {
    match k {
        0 => p.x,
        1 => p.y,
        _ => p.z,
    }
}

/// The point with coordinate `k` set to `c`.
fn with(p: V3, k: usize, c: f64) -> V3 {
    match k {
        0 => v3(c, p.y, p.z),
        1 => v3(p.x, c, p.z),
        _ => v3(p.x, p.y, c),
    }
}

/// Escape point of a terminal: along its direction by the tangent (or itself).
fn escape(t: &Terminal, r: &Rules, end: Option<EndRun>) -> (V3, Option<u8>, f64) {
    match t.dir {
        Some(d) if d.len() > 1e-9 => {
            let d = d.normalized();
            let l = end.map_or(r.tangent, |e| e.tangent) * 1.05;
            (t.at + d * l, axis_of(d), l)
        }
        _ => (t.at, None, r.min_leg),
    }
}

/// The layers moved where vertical ports can turn onto them: a port whose own straight ends past a
/// layer by less than a leg can never come back to it, so the layer goes to the farthest such end.
fn reachable_layers(rules: &Rules, ports: &[(Terminal, Option<EndRun>)]) -> Option<Rules> {
    let mut out = rules.clone();
    let mut moved = false;
    for l in out.layers.iter_mut() {
        for s in [1.0, -1.0] {
            let past = ports
                .iter()
                .filter_map(|(t, end)| {
                    let d = t.dir?.normalized();
                    if (d.z - s).abs() > 1e-6 || s * (*l - t.at.z) < -1e-6 {
                        return None;
                    }
                    let ze = escape(t, rules, *end).0.z;
                    let over = s * (ze - *l);
                    (over > 1e-6 && over < rules.min_leg - 1e-6).then_some(ze)
                })
                .max_by(|a, b| (s * a).total_cmp(&(s * b)));
            if let Some(z) = past {
                let dz = z - *l;
                if (out.zone.0 - 1e-6..=out.zone.1 + 1e-6).contains(l) {
                    out.zone = (out.zone.0 + dz, out.zone.1 + dz);
                }
                *l = z;
                moved = true;
                break;
            }
        }
    }
    moved.then_some(out)
}

/// Grows a tree from the source to every target; `others` are runs already placed (other
/// systems), and the tree's own segments are added to it as they are routed.
pub fn route_tree(
    ix: &Index,
    rules: &Rules,
    source: &Source,
    targets: &[Terminal],
    others: &mut RoutedIndex,
) -> Tree {
    route_tree_sized(ix, rules, source, targets, others, None)
}

/// `route_tree` with every run as wide as what it carries: `rules` hold the sizes of the trunk,
/// a branch joins a run only where that run and all before it have the room for its load.
pub fn route_tree_sized(
    ix: &Index,
    rules: &Rules,
    source: &Source,
    targets: &[Terminal],
    others: &mut RoutedIndex,
    sizing: Option<&Sizing<'_>>,
) -> Tree {
    let mut ports: Vec<(Terminal, Option<EndRun>)> = targets
        .iter()
        .enumerate()
        .map(|(i, t)| (*t, rules.ends.get(i).copied().flatten()))
        .collect();
    if let Source::Terminal(t) = source {
        ports.push((*t, None));
    }
    let moved = reachable_layers(rules, &ports);
    let rules = moved.as_ref().unwrap_or(rules);
    let end_of = |i: usize| rules.ends.get(i).copied().flatten();
    let mut extra: Vec<V3> = vec![];
    for (i, t) in targets.iter().enumerate() {
        extra.push(t.at);
        extra.push(escape(t, rules, end_of(i)).0);
    }
    match source {
        Source::Terminal(t) => {
            extra.push(t.at);
            extra.push(escape(t, rules, None).0);
        }
        Source::Lines(l) => {
            for (a, b) in l {
                extra.push(*a);
                extra.push(*b);
                for z in &rules.layers {
                    if (a.z.min(b.z)..=a.z.max(b.z)).contains(z) {
                        extra.push(v3(a.x, a.y, *z));
                    }
                }
            }
        }
    }
    let mut s = Search::new(ix, rules, &extra, std::mem::take(others));
    s.routed = vec![false; targets.len()];
    for (i, t) in targets.iter().enumerate().filter(|(_, t)| t.dir.is_some()) {
        let clearance = end_of(i).map_or(rules.clearance, |e| e.clearance);
        s.pending.push(Routed { a: t.at, b: escape(t, rules, end_of(i)).0, clearance, lift: clearance });
        s.pending_of.push(i);
    }
    // a tee keeps a leg from either end of the straight it is on and from the next tee: the
    // branch's own straight (`tee_leg`) is off the main, so two tees need not hold two of it;
    // a grid of that cell answers "any close?" in O(1)
    let gap = rules.min_leg.max(rules.tee_leg);
    // a port's straight (its escape) carries what sits on the port: no tee lands on it
    let mut port_runs: Vec<(V3, f64)> = targets
        .iter()
        .enumerate()
        .filter(|(_, t)| t.dir.is_some())
        .map(|(i, t)| (t.at, escape(t, rules, end_of(i)).2))
        .collect();
    if let Source::Terminal(st) = source {
        if st.dir.is_some() {
            port_runs.push((st.at, escape(st, rules, None).2));
        }
    }
    let mut left: Vec<usize> = (0..targets.len()).collect();
    // distance of each target to the tree, kept up to date as segments are added: the tree only
    // grows, so a target never needs the whole tree measured again
    let near: Vec<f64> = targets
        .iter()
        .map(|t| match source {
            Source::Terminal(st) => (t.at - st.at).len(),
            Source::Lines(l) => l
                .iter()
                .map(|(a, b)| seg_seg_dist(t.at, t.at, *a, *b))
                .fold(f64::INFINITY, f64::min),
        })
        .collect();
    let mut g = Grow { s, rules, source, targets, port_runs, sizing, gap, joined: PointGrid::new(gap), near, segs: vec![], held: vec![], tree: Tree::default() };
    if let Source::Lines(l) = source {
        for &(a, b) in l {
            g.add(a, b, None);
        }
    }
    if sizing.is_some() {
        g.sized(&mut left);
    }
    while !left.is_empty() {
        if rules.stoppable && crate::cancel::requested() {
            g.tree.failed.append(&mut left);
            break;
        }
        if left.len() < targets.len() {
            tick();
        }
        // nothing is joined yet and every search was given up: the source itself is closed in
        if g.tree.branches.is_empty() && g.s.given_up >= FULL_SEARCHES {
            g.tree.failed.append(&mut left);
            break;
        }
        // nearest target to the tree first (to the source while the tree is empty)
        let far = rules.far_first && left.len() == targets.len();
        let ti = g.next(&mut left, far);
        if !g.reach(ti, rules.lane()) {
            g.tree.failed.push(ti);
        }
    }
    let Grow { mut tree, s, .. } = g;
    tree.tried = s.tried;
    *others = s.others;
    tree
}

fn tick() {
    TICK.with(|c| c.borrow().iter().for_each(|f| f()));
}

/// Straight part of a tree: a, b, branch or None for the source, what a tee keeps from a and b.
type Part = (V3, V3, Option<usize>, f64, f64);

/// A branch of a sized tree: what it was searched for and the targets it carries.
struct Held {
    lane: Lane,
    down: Vec<usize>,
}

/// A tree while it grows.
struct Grow<'a> {
    s: Search<'a>,
    rules: &'a Rules,
    source: &'a Source,
    targets: &'a [Terminal],
    port_runs: Vec<(V3, f64)>,
    sizing: Option<&'a Sizing<'a>>,
    /// Straight between two tees of the trunk.
    gap: f64,
    joined: PointGrid,
    /// Distance of each target to the tree.
    near: Vec<f64>,
    segs: Vec<Part>,
    held: Vec<Held>,
    tree: Tree,
}

/// Targets tried for the trunk of a sized tree before narrower ones are.
const TRUNK_TRIES: usize = 4;

impl Grow<'_> {
    fn gap_of(&self, owner: Option<usize>) -> f64 {
        owner.map_or(self.gap, |b| self.held[b].lane.min_leg.max(self.held[b].lane.tee_leg)).min(self.gap)
    }

    fn add(&mut self, a: V3, b: V3, owner: Option<usize>) {
        let edge = self.gap_of(owner);
        let margin = |p: V3| {
            self.port_runs.iter().filter(|(q, _)| (p - *q).len() < 1e-9).fold(edge, |m, &(_, l)| m.max(l))
        };
        let part = (a, b, owner, margin(a), margin(b));
        self.segs.push(part);
    }

    /// Takes the target nearest to the tree, or the farthest, out of `left`.
    fn next(&self, left: &mut Vec<usize>, far: bool) -> usize {
        let pos = left
            .iter()
            .enumerate()
            .min_by(|a, b| {
                let o = self.near[*a.1].total_cmp(&self.near[*b.1]);
                if far { o.reverse() } else { o }.then(a.1.cmp(b.1))
            })
            .map_or(0, |(pos, _)| pos);
        left.remove(pos)
    }

    /// Whether every run from the source to branch `b` has the room for target `ti` too.
    fn carries(&self, b: usize, ti: usize) -> bool {
        let Some(z) = self.sizing else { return true };
        let mut at = Some(b);
        while let Some(i) = at {
            let h = &self.held[i];
            let mut down = h.down.clone();
            down.push(ti);
            let l = (z.lane)(&down);
            if l.clearance > h.lane.clearance + 1e-9 || l.lift > h.lane.lift + 1e-9 {
                return false;
            }
            at = self.tree.branches[i].parent;
        }
        true
    }

    /// Grows the tree with lanes as wide as what they carry: the trunk first, wide enough for
    /// all, then each target with the widest lane that finds a way.
    fn sized(&mut self, left: &mut Vec<usize>) {
        let Some(z) = self.sizing else { return };
        let mut again: Vec<usize> = vec![];
        let mut second = false;
        // per width tried: searches that failed more often than they served are left out
        let mut lost = [0usize; 3];
        while !left.is_empty() {
            if self.rules.stoppable && crate::cancel::requested() {
                return;
            }
            if left.len() + again.len() < self.targets.len() && !second {
                tick();
            }
            if self.tree.branches.is_empty() {
                let trunk = (z.lane)(left);
                // what feeds the rest needs the trunk's size of its own, then the farthest
                let mut first: Vec<usize> = left.clone();
                let heavy = |i: usize| (z.lane)(&[i]).clearance >= 0.8 * trunk.clearance;
                first.sort_by(|a, b| {
                    heavy(*b).cmp(&heavy(*a)).then(self.near[*b].total_cmp(&self.near[*a])).then(a.cmp(b))
                });
                if first.len() > TRUNK_TRIES {
                    let n = first.len();
                    first = vec![first[0], first[1], first[n / 2], first[n - 1]];
                }
                let Some(ti) = first.into_iter().find(|ti| self.reach(*ti, trunk)) else {
                    // no way for all: the part nearest to the source is served
                    left.sort_by(|a, b| self.near[*a].total_cmp(&self.near[*b]).then(a.cmp(b)));
                    let cut = left.split_off(left.len() / 2);
                    if left.is_empty() {
                        *left = cut;
                        self.tree.failed.append(left);
                    } else {
                        self.tree.failed.extend(cut);
                    }
                    continue;
                };
                left.retain(|i| *i != ti);
                continue;
            }
            let all = (z.lane)(left).clearance;
            let heavy = left.iter().position(|i| left.len() > 1 && (z.lane)(&[*i]).clearance >= 0.8 * all);
            let ti = match heavy {
                Some(p) if !second => left.remove(p),
                _ => self.next(left, false),
            };
            let mut group: Vec<usize> = left.clone();
            let at = self.targets[ti].at;
            group.sort_by(|a, b| {
                (self.targets[*a].at - at).len().total_cmp(&(self.targets[*b].at - at).len()).then(a.cmp(b))
            });
            let mut last = f64::INFINITY;
            let mut ok = false;
            for (k, n) in [group.len(), group.len() / 4, 0].into_iter().enumerate() {
                let mut of = vec![ti];
                of.extend(&group[..n]);
                let lane = (z.lane)(&of);
                // nearly the same width again finds nothing new
                if (k < 2 && lost[k] > 2) || lane.clearance > last - 0.005 {
                    continue;
                }
                last = lane.clearance;
                ok = self.reach(ti, lane);
                if ok {
                    lost[k] = lost[k].saturating_sub(1);
                    break;
                }
                lost[k] += 1;
            }
            if !ok {
                again.push(ti);
            }
            // a later branch may pass near what an earlier one could not reach
            if left.is_empty() && !second && again.len() < self.targets.len() {
                second = true;
                lost = [3, 3, 0];
                left.append(&mut again);
            }
        }
        self.tree.failed.append(&mut again);
    }

    /// Joins target `ti` to the tree with a run of this size.
    fn reach(&mut self, ti: usize, lane: Lane) -> bool {
        self.s.routed[ti] = true;
        let ok = self.join(ti, lane);
        // in a sized tree its turn comes again: the straight at its port stays free
        self.s.routed[ti] = ok || self.sizing.is_none();
        ok
    }

    fn join(&mut self, ti: usize, lane: Lane) -> bool {
        let (rules, source, targets) = (self.rules, self.source, self.targets);
        let end_of = |i: usize| rules.ends.get(i).copied().flatten();
        self.s.take(lane);
        let t = targets[ti];
        let (e, edir, eacc) = escape(&t, rules, end_of(ti));
        // what a tee on each branch needs; None where it has no room for this target
        let legs: Vec<Option<f64>> = (0..self.held.len())
            .map(|b| self.carries(b, ti).then(|| lane.tee_leg.max(self.held[b].lane.main + lane.tangent)))
            .collect();
        let from = self.sizing.map_or(lane.tee_leg, |z| lane.tee_leg.max(z.source + lane.tangent));
        let leg_of = |owner: Option<usize>| owner.map_or(Some(from), |b| legs[b]);
        // a straight long enough for a tee whose middle holds no lattice line gets one, at the
        // point of the middle nearest the target: the regular lines fall where the bounds put them
        let mut lines: Vec<(usize, f64)> = vec![];
        for &(a, b, owner, m0, m1) in &self.segs {
            let Some(axis) = axis_of(b - a).filter(|_| leg_of(owner).is_some()) else {
                continue;
            };
            let gap = self.gap_of(owner);
            if rules.level_tees && axis / 2 == 2 {
                continue;
            }
            let k = (axis / 2) as usize;
            let len = (b - a).len();
            if len < m0 + m1 {
                continue;
            }
            let dir = (b - a).normalized();
            let (u0, u1) = (comp(a + dir * m0, k), comp(b - dir * m1, k));
            let (lo, hi) = (u0.min(u1), u0.max(u1));
            let open = |c: f64| !self.joined.any_within(with(a, k, c), gap - 1e-6);
            let has = within(self.s.lat.line(k), lo - 1e-6, hi + 1e-6).iter().any(|&c| open(c));
            let c = comp(e, k).clamp(lo, hi);
            if !has && open(c) {
                lines.push((k, c));
            }
        }
        for (k, c) in lines {
            self.s.add_line(k, c);
        }
        let mut joins: Joins = HashMap::default();
        let mut seg_of: HashMap<u32, (V3, V3)> = HashMap::default();
        let mut lo = v3(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let mut hi = v3(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &(a, b, owner, m0, m1) in &self.segs {
            let (Some(axis), Some(leg)) = (axis_of(b - a), leg_of(owner)) else {
                continue;
            };
            let gap = self.gap_of(owner);
            if rules.level_tees && axis / 2 == 2 {
                continue;
            }
            let tip = rules.open_end.filter(|p| {
                owner.is_none() && ((*p - a).len() < 1e-9 || (*p - b).len() < 1e-9) && !self.joined.any_within(*p, gap - 1e-6)
            });
            if let Some((p, n)) = tip.and_then(|p| self.s.lat.node(p).map(|n| (p, n))) {
                joins.insert(n, (axis / 2, leg));
                seg_of.insert(n, (a, b));
                lo = v3(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
                hi = v3(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
            }
            let len = (b - a).len();
            let dir = (b - a).normalized();
            let mut nodes = vec![];
            let along = |p: V3| (p - a).dot(dir);
            // lattice nodes on the segment
            let k = (axis / 2) as usize;
            let (c0, c1) = (comp(a, k).min(comp(b, k)), comp(a, k).max(comp(b, k)));
            for &c in within(self.s.lat.line(k), c0 - 1e-5, c1 + 1e-5) {
                let p = match axis / 2 {
                    0 => v3(c, a.y, a.z),
                    1 => v3(a.x, c, a.z),
                    _ => v3(a.x, a.y, c),
                };
                let u = along(p);
                if u < m0 - 1e-6 || u > len - m1 + 1e-6 {
                    continue;
                }
                if self.joined.any_within(p, gap - 1e-6) {
                    continue;
                }
                if let Some(n) = self.s.lat.node(p) {
                    nodes.push((n, p));
                }
            }
            for (n, p) in nodes {
                joins.insert(n, (axis / 2, leg));
                seg_of.insert(n, (a, b));
                lo = v3(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
                hi = v3(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
            }
        }
        let empty = HashMap::default();
        let goal = match (source, self.segs.is_empty()) {
            (Source::Terminal(st), true) => {
                let (se, sdir, _) = escape(st, rules, None);
                let Some(n) = self.s.lat.node(se) else { return false };
                Goal {
                    node: Some((n, sdir.map(|d| d ^ 1))),
                    joins: &empty,
                    bbox: (se, se),
                }
            }
            _ => Goal {
                node: None,
                joins: &joins,
                bbox: (lo, hi),
            },
        };
        if goal.node.is_none() && joins.is_empty() {
            return false;
        }
        let Some(mut pts) = self.s.path(e, edir, eacc, &goal, end_of(ti)) else { return false };
        let end = *pts.last().expect("a path has points");
        let mut full = vec![t.at];
        full.append(&mut pts);
        let tee = goal.node.is_none();
        let (parent, join) = match (goal.node, source) {
            (Some(_), Source::Terminal(st)) => {
                full.push(st.at);
                (None, st.at)
            }
            _ => {
                let seg = seg_of.get(&self.s.lat.node(end).unwrap_or(u32::MAX)).copied();
                let p = self
                    .segs
                    .iter()
                    .find(|x| {
                        seg.is_some_and(|q| (q.0 - x.0).len() < 1e-9 && (q.1 - x.1).len() < 1e-9)
                    })
                    .and_then(|x| x.2);
                (p, end)
            }
        };
        let full = clean(&full);
        self.joined.add(join);
        let bi = self.tree.branches.len();
        self.held.push(Held { lane, down: vec![] });
        for w in full.windows(2) {
            self.add(w[0], w[1], Some(bi));
            for (near, t) in self.near.iter_mut().zip(targets) {
                *near = near.min(seg_seg_dist(t.at, t.at, w[0], w[1]));
            }
            let level = (w[0].z - w[1].z).abs() < 1e-9;
            self.s.others.push(Routed {
                a: w[0],
                b: w[1],
                clearance: lane.clearance,
                lift: if level { lane.lift } else { lane.clearance },
            });
        }
        // the joined part stays a straight part of the tree, split at the join
        if let Some(i) = self.segs.iter().position(|x| {
            seg_seg_dist(join, join, x.0, x.1) < 1e-6
                && (join - x.0).len() > 1e-6
                && (join - x.1).len() > 1e-6
                && x.2 != Some(bi)
        }) {
            let (a, b, owner, ..) = self.segs.remove(i);
            self.add(a, join, owner);
            self.add(join, b, owner);
        }
        self.tree.branches.push(Branch { target: ti, points: full, parent, join, tee });
        let mut at = Some(bi);
        while let Some(i) = at {
            self.held[i].down.push(ti);
            at = self.tree.branches[i].parent;
        }
        true
    }
}

/// Plan length of a polyline from point `k` to its end.
fn plan_len_from(p: &[V3], k: usize) -> f64 {
    p[k..]
        .windows(2)
        .map(|w| v2(w[1].x - w[0].x, w[1].y - w[0].y).len())
        .sum()
}

/// Gravity fall: every vertex on a layer rises by `pct` % of its plan distance along the tree
/// to the source, so flow runs down to it; vertices off the layers (ports, drops) keep their z.
pub fn apply_fall(tree: &mut Tree, layers: &[f64], pct: f64) {
    let on_layer = |z: f64| layers.iter().any(|l| (l - z).abs() < 1e-4);
    // plan distance of each branch's join to the source
    let n = tree.branches.len();
    let mut dj = vec![f64::NAN; n];
    for _ in 0..n {
        for i in 0..n {
            if !dj[i].is_nan() {
                continue;
            }
            let b = &tree.branches[i];
            match b.parent {
                None => dj[i] = 0.0,
                Some(p) if !dj[p].is_nan() => {
                    let pb = &tree.branches[p];
                    let k = pb
                        .points
                        .windows(2)
                        .position(|w| seg_seg_dist(b.join, b.join, w[0], w[1]) < 1e-6)
                        .unwrap_or(0);
                    let tail = v2(pb.points[k + 1].x - b.join.x, pb.points[k + 1].y - b.join.y)
                        .len()
                        + plan_len_from(&pb.points, k + 1);
                    dj[i] = dj[p] + tail;
                }
                _ => {}
            }
        }
    }
    let rise = pct / 100.0;
    let lifted: Vec<Vec<V3>> = tree
        .branches
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let base = if dj[i].is_nan() { 0.0 } else { dj[i] };
            (0..b.points.len())
                .map(|k| {
                    let p = b.points[k];
                    if on_layer(p.z) {
                        v3(p.x, p.y, p.z + rise * (base + plan_len_from(&b.points, k)))
                    } else {
                        p
                    }
                })
                .collect()
        })
        .collect();
    for (b, pts) in tree.branches.iter_mut().zip(lifted) {
        if on_layer(b.join.z) {
            b.join = *pts.last().unwrap_or(&b.join);
        }
        b.points = pts;
    }
}

#[cfg(test)]
#[path = "route3d_tests.rs"]
mod tests;
