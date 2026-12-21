// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Auto-routing of networks on a 3D lattice. A* over axis-aligned moves: a turn costs extra and
//! needs a straight long enough for two elbows (one next to a port), walls are crossed at a cost
//! (the caller cuts a sleeve), slabs only vertically, hard obstacles never; horizontal metres
//! outside the preferred band cost more, metres along attractive lines (grid axes) less.
//! A tree for many targets grows nearest-first: each new path ends perpendicular on a straight
//! part of the tree, far enough from bends and other joins for a tee. Pure geometry: the model
//! supplies obstacles and terminals and turns the branches into runs.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::hash::{BuildHasherDefault, Hasher};

use crate::math::{v2, v3, V2, V3};
use crate::predicates::point_in_ring;

mod search;

use search::{risen, Lattice, Search, FULL_SEARCHES};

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
    /// The section is wider than high and stays flat: out of a level straight it may rise and go
    /// on along the same axis only.
    pub lie_flat: bool,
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
    /// The free end at the foot of the lowest riser: plant joins there.
    pub foot: Option<V3>,
    /// Cables leave a tray or a conduit anywhere: a branch needs no straight for a fitting, only
    /// to stay off the bends and off the next branch.
    pub free_tees: bool,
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
    /// Half the run the source lines are, what others keep clear of; 0 where they stand already.
    pub riser: f64,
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
            lie_flat: false,
            axes: (vec![], vec![]),
            axis_gain: 1.0,
            far_first: false,
            level_tees: false,
            layers,
            bounds,
            stoppable: false,
            max_states: 400_000,
            open_end: None,
            foot: None,
            free_tees: false,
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

/// Why a target stayed without a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Why {
    /// No straight of the tree has the length for one more tee.
    NoTee,
    /// No run of the tree, nor its source, has the room for its load.
    NoRoom,
    /// Obstacles and other runs, at the clearance of its size, close it in.
    CutOff,
    /// There is a way, but not with the straights its turns and tees need.
    Turns,
    /// The search used up its states.
    Limit,
    /// The main that should feed it found no way.
    Main,
}

/// What closes in a target no path reached: the places its own run gets to, then the ways out of
/// them that are barred, by what bars them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shut {
    pub at: V3,
    pub places: usize,
    pub structure: usize,
    pub others: usize,
    pub tree: usize,
    /// Straights kept for ports of the system still to be joined.
    pub kept: usize,
    /// What bars the six ways from the start itself, +x -x +y -y +z -z: 0 nothing, the tag of an
    /// obstacle, -1 another run, -2 the tree, -3 a way kept free, -4 the edge of the plan.
    pub by: [i64; 6],
    /// The run nearest to the start: its ends and half size.
    pub run: Option<(V3, V3, f64)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree {
    /// For each target in `failed`.
    pub shut: Vec<Shut>,
    /// Places looked at and searches given up: what the tree cost.
    pub tried: (usize, usize),
    pub branches: Vec<Branch>,
    /// Targets no path reached.
    pub failed: Vec<usize>,
    /// Why, for each target in `failed`.
    pub why: Vec<Why>,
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
    let moved = reachable_layers(rules, &ports_of(rules, source, targets));
    let rules = moved.as_ref().unwrap_or(rules);
    let end_of = |i: usize| rules.ends.get(i).copied().flatten();
    let (s, single, least) = search_for(ix, rules, source, targets, std::mem::take(others), sizing);
    // a tee keeps a leg from either end of the straight it is on and from the next tee: the
    // branch's own straight (`tee_leg`) is off the main, so two tees need not hold two of it;
    // a grid of that cell answers "any close?" in O(1)
    let gap = if rules.free_tees { 2.0 * least.0 } else { rules.min_leg.max(rules.tee_leg) };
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
    let mut g = Grow { s, rules, source, targets, port_runs, sizing, single, gap, joined: PointGrid::new(gap), near, segs: vec![], splits: vec![], held: vec![], why: vec![Why::Main; targets.len()], tree: Tree::default() };
    match source {
        Source::Lines(l) => {
            for &(a, b) in l {
                g.add(a, b, None);
            }
            for (p, n) in g.free_ends() {
                for i in 0..g.segs.len() {
                    let part = &g.segs[i];
                    if let Some(k) = part.axis.filter(|_| part.ends_at(p)) {
                        g.s.seed(n, k as u8);
                    }
                }
            }
        }
        Source::Terminal(st) => {
            let (e, dir, _) = escape(st, rules, None);
            if std::env::var_os("DDC_LAYOUT_TRACE").is_some() {
                let n = g.s.lat.node(e);
                let open = n.map(|n| g.s.lat.open(n));
                eprintln!("MEP-SOURCE port {:.2?} dir {:.2?} escape {e:.2?} node {n:?} open {open:?} layers {:.2?}", st.at, st.dir, rules.layers);
            }
            if let Some(n) = g.s.lat.node(e) {
                g.s.seed_port(n, dir.map(|d| d ^ 1));
            }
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
            g.drop_cut_off(&mut left);
        }
    }
    g.tree.shut = (0..g.tree.failed.len()).map(|k| g.shut(g.tree.failed[k])).collect();
    let Grow { mut tree, s, why, .. } = g;
    tree.tried = s.tried;
    tree.why = tree.failed.iter().map(|i| why[*i]).collect();
    *others = s.into_others();
    tree
}

/// Every port of a tree with its own straight: the targets', then the source's.
fn ports_of(rules: &Rules, source: &Source, targets: &[Terminal]) -> Vec<(Terminal, Option<EndRun>)> {
    let mut ports: Vec<(Terminal, Option<EndRun>)> = targets
        .iter()
        .enumerate()
        .map(|(i, t)| (*t, rules.ends.get(i).copied().flatten()))
        .collect();
    if let Source::Terminal(t) = source {
        ports.push((*t, None));
    }
    ports
}

/// The search a tree grows in: its lattice, the ports' straights kept for their own runs, the
/// size of each target's run and the least of all sizes.
fn search_for<'a>(
    ix: &'a Index,
    rules: &'a Rules,
    source: &Source,
    targets: &[Terminal],
    others: RoutedIndex,
    sizing: Option<&Sizing<'_>>,
) -> (Search<'a>, Vec<Lane>, (f64, f64)) {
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
    let mut s = Search::new(ix, rules, &extra, others);
    s.routed = vec![false; targets.len()];
    if let Source::Lines(l) = source {
        s.touch(l);
        for &(a, b) in l.iter().filter(|_| sizing.is_some_and(|z| z.riser > 0.0)) {
            s.keep_clear(Routed::new(a, b, sizing.map_or(0.0, |z| z.riser)));
        }
    }
    for (i, t) in targets.iter().enumerate().filter(|(_, t)| t.dir.is_some()) {
        let clearance = end_of(i).map_or(rules.clearance, |e| e.clearance);
        s.reserve(i, Routed { a: t.at, b: escape(t, rules, end_of(i)).0, clearance, lift: clearance });
    }
    let single: Vec<Lane> = (0..targets.len())
        .map(|i| sizing.map_or_else(|| rules.lane(), |z| (z.lane)(&[i])))
        .collect();
    let least = rules.ends.iter().flatten().fold(rules.clearance, |a, e| a.min(e.clearance));
    let least = single.iter().fold((least, least), |a, l| (a.0.min(l.clearance), a.1.min(l.lift)));
    s.smallest(least.0, least.1);
    (s, single, least)
}

/// For each target, what closes it in where `route_tree_sized` with the same arguments could
/// never get a run out of its port; None where one gets out. The tree's own search and test.
pub fn ways_out(
    ix: &Index,
    rules: &Rules,
    source: &Source,
    targets: &[Terminal],
    others: RoutedIndex,
    sizing: Option<&Sizing<'_>>,
) -> Vec<Option<Shut>> {
    let moved = reachable_layers(rules, &ports_of(rules, source, targets));
    let rules = moved.as_ref().unwrap_or(rules);
    let (mut s, single, _) = search_for(ix, rules, source, targets, others, sizing);
    (0..targets.len())
        .map(|i| {
            let end = rules.ends.get(i).copied().flatten();
            let (e, dir, _) = escape(&targets[i], rules, end);
            s.take(single[i]);
            s.begin();
            let was = std::mem::replace(&mut s.routed[i], true);
            let out = match s.opens(e, dir, end) {
                true => None,
                false => {
                    let c = end.map_or(single[i].clearance, |x| x.clearance.min(single[i].clearance));
                    Some(Shut { at: targets[i].at, ..s.shut(e, dir, c) })
                }
            };
            s.routed[i] = was;
            out
        })
        .collect()
}

/// Tells the listener of this thread that a target is done with.
pub fn tick() {
    TICK.with(|c| c.borrow().iter().for_each(|f| f()));
}

/// A straight part of a tree.
struct Part {
    a: V3,
    b: V3,
    /// Branch, or None for the source.
    owner: Option<usize>,
    /// What a tee keeps from a and b, and from the next tee.
    margin: (f64, f64),
    gap: f64,
    /// Where a tee may sit: the axis, and the lattice lines across it with the room for one.
    axis: Option<usize>,
    open: Vec<u32>,
}

impl Part {
    fn ends_at(&self, p: V3) -> bool {
        (p - self.a).len() < 1e-9 || (p - self.b).len() < 1e-9
    }

    /// The lowest and highest coordinate a tee may sit at.
    fn middle(&self, k: usize) -> Option<(f64, f64)> {
        let dir = (self.b - self.a).normalized();
        if (self.b - self.a).len() < self.margin.0 + self.margin.1 {
            return None;
        }
        let (u0, u1) = (comp(self.a + dir * self.margin.0, k), comp(self.b - dir * self.margin.1, k));
        Some((u0.min(u1), u0.max(u1)))
    }
}

/// The way from a port up or down to the height of the mains, as wide as the target alone needs:
/// the wider run starts at its end, on the go along `dir`.
struct Descent {
    points: Vec<V3>,
    dir: u8,
    lane: Lane,
}

/// A branch of a sized tree: what it was searched for and the targets it carries.
struct Held {
    lane: Lane,
    down: Vec<usize>,
    /// Whether it has room for one more target, by the size that target needs alone.
    room: Vec<(Lane, bool)>,
}

/// A tree while it grows.
struct Grow<'a> {
    s: Search<'a>,
    rules: &'a Rules,
    source: &'a Source,
    targets: &'a [Terminal],
    port_runs: Vec<(V3, f64)>,
    sizing: Option<&'a Sizing<'a>>,
    /// The size each target needs alone.
    single: Vec<Lane>,
    /// Straight between two tees of the trunk.
    gap: f64,
    joined: PointGrid,
    /// Distance of each target to the tree.
    near: Vec<f64>,
    segs: Vec<Part>,
    /// Tees inside straight parts.
    splits: Vec<V3>,
    held: Vec<Held>,
    /// Why each target was refused last.
    why: Vec<Why>,
    tree: Tree,
}

/// Targets tried for the trunk of a sized tree before narrower ones are.
const TRUNK_TRIES: usize = 4;

/// Lattice lines added for one target at once.
const NEW_LINES: usize = 3;

impl Grow<'_> {
    /// The free ends of the source lines and their nodes.
    fn free_ends(&self) -> Vec<(V3, u32)> {
        let ends = [self.rules.open_end, self.rules.foot];
        ends.into_iter().flatten().filter_map(|p| Some((p, self.s.lat.node(p)?))).collect()
    }

    /// No run has taken this free end, nor the straight up to it; the other end is far enough.
    fn untaken(&self, p: V3, gap: f64) -> bool {
        let ends = [self.rules.open_end, self.rules.foot];
        let other = |j: V3| ends.iter().flatten().any(|e| (*e - j).len() < 1e-6 && (*e - p).len() > 1e-6);
        self.tree.branches.iter().all(|b| (b.join - p).len() >= gap - 1e-6 || other(b.join))
    }

    fn gap_of(&self, owner: Option<usize>) -> f64 {
        if self.rules.free_tees {
            return self.gap;
        }
        owner.map_or(self.gap, |b| self.held[b].lane.min_leg.max(self.held[b].lane.tee_leg)).min(self.gap)
    }

    fn add(&mut self, a: V3, b: V3, owner: Option<usize>) {
        let gap = self.gap_of(owner);
        let off = match self.rules.free_tees {
            // the fitting of a tee takes its leg of the straight too, or the elbow next to it loses its corner
            true => owner.map_or(self.rules.tangent + self.sizing.map_or(0.0, |z| z.source), |b| {
                let l = self.held[b].lane;
                l.tangent + l.main.max(0.0)
            }),
            false => gap,
        };
        let margin = |p: V3| {
            // a straight split at a tee goes on there: it is no bend
            let off = if self.splits.iter().any(|q| (p - *q).len() < 1e-9) { gap } else { off };
            self.port_runs.iter().filter(|(q, _)| (p - *q).len() < 1e-9).fold(off, |m, &(_, l)| m.max(l))
        };
        let axis = axis_of(b - a).map(|d| (d / 2) as usize).filter(|k| !(self.rules.level_tees && *k == 2));
        let mut part = Part { a, b, owner, margin: (margin(a), margin(b)), gap, axis, open: vec![] };
        if let Some((k, (lo, hi))) = axis.and_then(|k| Some((k, part.middle(k)?))) {
            let line = self.s.lat.line(k);
            let i = line.partition_point(|c| *c < lo - 1e-6);
            let j = line.partition_point(|c| *c <= hi + 1e-6);
            let free = |i: &usize| !self.joined.any_within(with(a, k, line[*i]), gap - 1e-6);
            part.open = (i..j).filter(free).map(|i| i as u32).collect();
        }
        for n in self.nodes(&part) {
            self.s.seed(n, axis.unwrap_or(0) as u8);
        }
        self.segs.push(part);
    }

    /// The lattice nodes a tee on this part may sit at.
    fn nodes(&self, p: &Part) -> Vec<u32> {
        let lat = &self.s.lat;
        let Some(k) = p.axis.filter(|_| !p.open.is_empty()) else { return vec![] };
        let mut at = [0usize; 3];
        for i in (0..3).filter(|i| *i != k) {
            let Some(l) = Lattice::find(lat.line(i), comp(p.a, i)) else { return vec![] };
            at[i] = l;
        }
        p.open
            .iter()
            .map(|o| {
                at[k] = *o as usize;
                lat.index(at)
            })
            .collect()
    }

    /// Adds lattice lines (axis, coordinate) and the tees they make room for.
    fn add_lines(&mut self, lines: &[(usize, f64)]) {
        let Some(to) = self.s.add_lines(lines) else { return };
        for i in 0..self.segs.len() {
            let p = &mut self.segs[i];
            let Some(k) = p.axis else { continue };
            p.open.iter_mut().for_each(|o| *o = to[k][*o as usize]);
            let Some((lo, hi)) = p.middle(k) else { continue };
            let mut fresh = vec![];
            for &(_, c) in lines.iter().filter(|l| l.0 == k && l.1 >= lo - 1e-6 && l.1 <= hi + 1e-6) {
                let Some(o) = Lattice::find(self.s.lat.line(k), c).map(|o| o as u32) else { continue };
                if !p.open.contains(&o) && !self.joined.any_within(with(p.a, k, c), p.gap - 1e-6) {
                    p.open.push(o);
                    fresh.push(o);
                }
            }
            if !fresh.is_empty() {
                let only = Part { open: fresh, ..*p };
                for n in self.nodes(&only) {
                    self.s.seed(n, k as u8);
                }
            }
        }
    }

    /// While the tree is empty: the targets its source cannot be reached from fail at once.
    fn drop_cut_off(&mut self, left: &mut Vec<usize>) {
        if !self.tree.branches.is_empty() {
            return;
        }
        let (lost, kept) = left.iter().partition(|i| self.lost(**i));
        self.tree.failed.extend::<Vec<usize>>(lost);
        *left = kept;
    }

    /// No search can join this target to the tree.
    fn lost(&self, ti: usize) -> bool {
        let end = self.rules.ends.get(ti).copied().flatten();
        let (e, dir, _) = escape(&self.targets[ti], self.rules, end);
        self.s.cut_off(e, dir)
    }

    fn shut(&mut self, ti: usize) -> Shut {
        let end = self.rules.ends.get(ti).copied().flatten();
        let (t, lane) = (self.targets[ti], self.single[ti]);
        let (e, dir, _) = escape(&t, self.rules, end);
        self.s.take(lane);
        self.s.begin();
        let was = std::mem::replace(&mut self.s.routed[ti], true);
        let c = end.map_or(lane.clearance, |x| x.clearance.min(lane.clearance));
        let out = self.s.shut(e, dir, c);
        self.s.routed[ti] = was;
        Shut { at: t.at, ..out }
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

    /// Whether branch `b` has the room for target `ti` too.
    fn fits(&self, b: usize, ti: usize) -> bool {
        let Some(z) = self.sizing else { return true };
        let h = &self.held[b];
        let mut down = h.down.clone();
        down.push(ti);
        let l = (z.lane)(&down);
        l.clearance <= h.lane.clearance + 1e-9 && l.lift <= h.lane.lift + 1e-9
    }

    /// Whether every run from the source to branch `b` has.
    fn carries(&self, b: usize, ti: usize) -> bool {
        let mut at = Some(b);
        while let Some(i) = at {
            if !self.fits(i, ti) {
                return false;
            }
            at = self.tree.branches[i].parent;
        }
        true
    }

    /// `carries` for every branch. Unless `exact`, targets of one size count as one load.
    fn carriers(&mut self, ti: usize, exact: bool) -> Vec<bool> {
        let mut out: Vec<bool> = Vec::with_capacity(self.held.len());
        for b in 0..self.held.len() {
            let fits = self.tree.branches[b].parent.is_none_or(|p| out[p])
                && (self.sizing.is_none() || {
                    let own = self.single[ti];
                    let known = self.held[b].room.iter().find(|r| !exact && r.0 == own).map(|r| r.1);
                    known.unwrap_or_else(|| {
                        let f = self.fits(b, ti);
                        self.held[b].room.retain(|r| r.0 != own);
                        self.held[b].room.push((own, f));
                        f
                    })
                });
            out.push(fits);
        }
        out
    }

    /// Grows the tree with lanes as wide as what they carry: the trunk first, wide enough for
    /// all, then each target with the widest lane that finds a way.
    fn sized(&mut self, left: &mut Vec<usize>) {
        let Some(z) = self.sizing else { return };
        let mut again: Vec<usize> = vec![];
        let mut second = false;
        // what a main for all could not be found for waits until the part nearest to the source
        // is served: it may get a main of its own
        let mut later: Vec<usize> = vec![];
        let mut mains = 0;
        let mut main_due = true;
        // per width tried: searches that failed more often than they served are left out
        let mut lost = [0usize; 3];
        while !left.is_empty() || !later.is_empty() {
            if left.is_empty() {
                lost = [0; 3];
                left.append(&mut later);
                main_due = true;
            }
            if self.rules.stoppable && crate::cancel::requested() {
                return;
            }
            if left.len() + again.len() < self.targets.len() && !second {
                tick();
            }
            if main_due {
                // the main of the storey: for all but a unit, pump or board that weighs as much
                // as the rest. With two free ends on the riser the main takes one and leaves the
                // other to it, else the main comes after it
                let all = (z.lane)(left).clearance;
                let heavy = |i: usize| self.single[i].clearance >= 0.8 * all;
                let light: Vec<usize> = left.iter().copied().filter(|i| !heavy(*i)).collect();
                let apart = !light.is_empty() && light.len() < left.len();
                let mut pool = if apart && self.rules.foot.is_some() { light } else { left.clone() };
                let trunk = (z.lane)(&pool);
                let plant: Vec<usize> = left.iter().copied().filter(|i| apart && heavy(*i)).collect();
                // the farthest target first: the others tee into its run
                let mut first = pool.clone();
                first.sort_by(|a, b| {
                    plant.contains(b).cmp(&plant.contains(a)).then(self.near[*b].total_cmp(&self.near[*a])).then(a.cmp(b))
                });
                if first.len() > TRUNK_TRIES {
                    let n = first.len();
                    first = vec![first[0], first[1], first[n / 2], first[n - 1]];
                }
                let begun = !self.tree.branches.is_empty();
                if let Some(ti) = first.into_iter().find(|ti| self.reach(*ti, trunk) || self.reach_over(*ti, trunk)) {
                    left.retain(|i| *i != ti);
                    main_due = plant.contains(&ti);
                    continue;
                }
                if begun {
                    main_due = false;
                    continue;
                }
                let n = left.len();
                self.drop_cut_off(left);
                if left.len() < n {
                    continue;
                }
                // no way for all: the part nearest to the source is served
                pool.sort_by(|a, b| self.near[*a].total_cmp(&self.near[*b]).then(a.cmp(b)));
                // a narrower main is another search: it gets all the states once more
                self.s.given_up = self.s.given_up.min(FULL_SEARCHES - 1);
                let cut = pool.split_off(pool.len() / 2);
                left.retain(|i| !cut.contains(i));
                if pool.is_empty() {
                    self.tree.failed.extend(cut);
                    mains += 1;
                    if mains == TRUNK_TRIES {
                        self.tree.failed.append(&mut later);
                    }
                } else {
                    later.extend(cut);
                }
                continue;
            }
            let all = (z.lane)(left).clearance;
            let heavy = left.iter().position(|i| left.len() > 1 && self.single[*i].clearance >= 0.8 * all);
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
                ok = self.reach(ti, lane) || (k < 2 && self.reach_over(ti, lane));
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
            if left.is_empty() && later.is_empty() && !second && again.len() < self.targets.len() {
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
        let ok = self.join(ti, lane, false, None);
        self.why[ti] = self.s.why;
        // in a sized tree its turn comes again: the straight at its port stays free
        self.s.routed[ti] = ok || self.sizing.is_none();
        ok
    }

    /// `reach` with a run that gets its size at the height of the mains: the turns of a wide one
    /// may not fit between there and the port.
    fn reach_over(&mut self, ti: usize, lane: Lane) -> bool {
        self.s.routed[ti] = true;
        let ok = self.drop_of(ti).is_some_and(|d| self.join(ti, lane, false, Some(&d)));
        self.s.routed[ti] = ok;
        ok
    }

    fn drop_of(&mut self, ti: usize) -> Option<Descent> {
        let (rules, t, lane) = (self.rules, self.targets[ti], self.single[ti]);
        let end = rules.ends.get(ti).copied().flatten();
        let (e, dir, _) = escape(&t, rules, end);
        let level = |z: f64| z >= rules.zone.0 - 1e-4 && z <= rules.zone.1 + 1e-4;
        if level(e.z) {
            return None;
        }
        let up = if rules.zone.0 > e.z { 4 } else { 5 };
        let (dir, port) = match dir {
            Some(d) if d >= 4 => (d, true),
            _ => (up, false),
        };
        let c = end.map_or(lane.clearance, |x| x.clearance.min(lane.clearance));
        self.s.take(lane);
        self.s.begin();
        let mut n = self.s.lat.node(e)?;
        while !level(self.s.lat.at(n).z) {
            if !self.s.fits(n, dir, c) {
                return None;
            }
            n = self.s.lat.step(n, dir)?;
        }
        let at = self.s.lat.at(n);
        // off a port that looks aside it turns twice
        if !port && (at - e).len() < lane.min_leg - 1e-9 {
            return None;
        }
        Some(Descent { points: vec![t.at, e, at], dir, lane })
    }

    /// `exact`: the room of every branch is asked for this very target.
    fn join(&mut self, ti: usize, lane: Lane, exact: bool, drop: Option<&Descent>) -> bool {
        let (rules, source, targets) = (self.rules, self.source, self.targets);
        let end = rules.ends.get(ti).copied().flatten().filter(|_| drop.is_none());
        self.s.take(lane);
        let t = targets[ti];
        let (e, edir, eacc) = match drop {
            Some(d) => {
                let out = axis_of(d.points[1] - d.points[0]).filter(|k| rules.lie_flat && *k < 4);
                (d.points[2], Some(out.map_or(d.dir, |k| risen(d.dir, k / 2))), lane.tangent.max(lane.min_leg))
            }
            None => escape(&t, rules, end),
        };
        // what a tee on each branch needs; None where it has no room for this target
        let legs: Vec<Option<f64>> = self
            .carriers(ti, exact)
            .iter()
            .zip(&self.held)
            .map(|(c, h)| c.then(|| lane.tee_leg.max(h.lane.main + lane.tangent)))
            .collect();
        let from = self.sizing.map_or(lane.tee_leg, |z| lane.tee_leg.max(z.source + lane.tangent));
        let leg_of = |owner: Option<usize>| owner.map_or(Some(from), |b| legs[b]);
        // at a free end of a source line the run turns into it: no tee, two elbows on one straight
        let turns = 2.0 * lane.tangent + 0.01;
        // a straight long enough for a tee whose middle holds no lattice line gets one, at the
        // point of the middle nearest the target: the regular lines fall where the bounds put
        // them. Only where no straight with room for a tee is as near: every line more makes every
        // later search dearer. The others wait until nothing else is left.
        let (mut near, mut far) = (vec![], vec![]);
        let reach = self
            .segs
            .iter()
            .filter(|p| !p.open.is_empty() && leg_of(p.owner).is_some())
            .map(|p| seg_seg_dist(e, e, p.a, p.b))
            .fold(f64::INFINITY, f64::min);
        for p in self.segs.iter().filter(|p| p.open.is_empty() && leg_of(p.owner).is_some()) {
            let Some((k, (lo, hi))) = p.axis.and_then(|k| Some((k, p.middle(k)?))) else { continue };
            let c = comp(e, k).clamp(lo, hi);
            let at = with(p.a, k, c);
            if !self.joined.any_within(at, p.gap - 1e-6) {
                let dist = (at - e).len();
                let list = if dist < reach { &mut near } else { &mut far };
                list.push((dist, k, c));
            }
        }
        // the nearest few do for now
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.total_cmp(&b.2)));
        far.extend(near.split_off(near.len().min(NEW_LINES)));
        let lines = |l: &[(f64, usize, f64)]| l.iter().map(|l| (l.1, l.2)).collect::<Vec<_>>();
        self.add_lines(&lines(&near));
        let port = match source {
            Source::Terminal(st) if self.segs.is_empty() => Some(*st),
            _ => None,
        };
        let goal = match port {
            Some(st) => {
                let (se, sdir, _) = escape(&st, rules, None);
                let Some(n) = self.s.lat.node(se) else { return false };
                self.s.begin();
                Some((n, sdir.map(|d| d ^ 1)))
            }
            None => {
                self.offer(&leg_of, turns);
                if self.s.offered() == 0 && !far.is_empty() {
                    self.add_lines(&lines(&far));
                    far.clear();
                    self.offer(&leg_of, turns);
                }
                if self.s.offered() == 0 {
                    let room = self.segs.iter().any(|p| leg_of(p.owner).is_some());
                    self.s.why = if room { Why::NoTee } else { Why::NoRoom };
                    return false;
                }
                None
            }
        };
        let mut way = self.s.path(e, edir, eacc, goal, end);
        if way.is_none() && !far.is_empty() && !self.s.sealed {
            // what has room for a tee is out of reach: perhaps not what gets some now
            far.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.total_cmp(&b.2)));
            far.truncate(4 * NEW_LINES);
            self.add_lines(&lines(&far));
            self.offer(&leg_of, turns);
            way = self.s.path(e, edir, eacc, goal, end);
        }
        let Some(mut pts) = way else { return false };
        let end = *pts.last().expect("a path has points");
        let mut full = match drop {
            Some(_) => vec![],
            None => vec![t.at],
        };
        full.append(&mut pts);
        let tee = goal.is_none();
        let (parent, join) = match port {
            Some(st) => {
                full.push(st.at);
                (None, st.at)
            }
            None => {
                let part = self.s.lat.node(end).and_then(|n| self.s.part_at(n));
                (part.and_then(|p| self.segs[p].owner), end)
            }
        };
        if !exact && parent.is_some_and(|p| !self.carries(p, ti)) {
            return self.join(ti, lane, true, drop);
        }
        if port.is_some() {
            // the port is taken: from now on paths join the tree
            self.s.unseed();
        }
        let full = clean(&full);
        self.joined.add(join);
        for p in self.segs.iter_mut() {
            if let Some(k) = p.axis {
                let line = self.s.lat.line(k);
                p.open.retain(|o| (with(p.a, k, line[*o as usize]) - join).len() >= p.gap - 1e-6);
            }
        }
        let bi = self.tree.branches.len();
        self.held.push(Held { lane, down: vec![], room: vec![] });
        // no tee lands on the part that has only its own target's size
        let thin = drop.map_or(vec![], |d| clean(&d.points));
        for (i, w) in thin.windows(2).chain(full.windows(2)).enumerate() {
            let own = drop.filter(|_| i + 1 < thin.len());
            let lane = own.map_or(lane, |d| d.lane);
            match own {
                Some(_) => self.segs.push(Part { a: w[0], b: w[1], owner: Some(bi), margin: (0.0, 0.0), gap: self.gap, axis: None, open: vec![] }),
                None => self.add(w[0], w[1], Some(bi)),
            }
            for (near, t) in self.near.iter_mut().zip(targets) {
                *near = near.min(seg_seg_dist(t.at, t.at, w[0], w[1]));
            }
            let level = (w[0].z - w[1].z).abs() < 1e-9;
            self.s.lay(Routed {
                a: w[0],
                b: w[1],
                clearance: lane.clearance,
                lift: if level { lane.lift } else { lane.clearance },
            });
        }
        let full = if thin.is_empty() { full } else { clean(&[thin, full].concat()) };
        // the joined part stays a straight part of the tree, split at the join
        if let Some(i) = self.segs.iter().position(|x| {
            seg_seg_dist(join, join, x.a, x.b) < 1e-6
                && (join - x.a).len() > 1e-6
                && (join - x.b).len() > 1e-6
                && x.owner != Some(bi)
        }) {
            let Part { a, b, owner, .. } = self.segs.remove(i);
            self.splits.push(join);
            self.add(a, join, owner);
            self.add(join, b, owner);
        }
        self.tree.branches.push(Branch { target: ti, points: full, parent, join, tee });
        let mut at = Some(bi);
        while let Some(i) = at {
            self.held[i].down.push(ti);
            self.held[i].room.clear();
            at = self.tree.branches[i].parent;
        }
        true
    }

    /// Offers the path every place on the tree it may join at.
    fn offer(&mut self, leg_of: &dyn Fn(Option<usize>) -> Option<f64>, turns: f64) {
        self.s.begin();
        let ends = self.free_ends();
        for i in 0..self.segs.len() {
            let p = &self.segs[i];
            let Some(leg) = leg_of(p.owner) else { continue };
            let Some(axis) = p.axis else { continue };
            let nodes = self.nodes(p);
            let mine = |(t, _): &(V3, u32)| p.owner.is_none() && p.ends_at(*t) && self.untaken(*t, p.gap);
            let tips: Vec<u32> = ends.iter().filter(|e| mine(e)).map(|e| e.1).collect();
            for n in nodes {
                self.s.offer(n, axis as u8, leg, i);
            }
            for n in tips {
                self.s.offer(n, axis as u8, leg.max(turns), i);
            }
        }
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
