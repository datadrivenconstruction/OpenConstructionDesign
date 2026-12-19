// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The search of one tree. Everything known of the lattice lies in flat arrays by node: what an
//! edge costs for a run of each size, and a field of the least cost from every edge to the tree.
//! The field grows from the tree outwards only as far as the next target and goes on from there,
//! so a path looks at little more than the places it runs through, and a target the field cannot
//! reach fails without a search.

use std::collections::BinaryHeap;

use super::*;

/// The axis-aligned lines runs may follow, and their nodes.
pub(super) struct Lattice {
    pub xs: Vec<f64>,
    pub ys: Vec<f64>,
    pub zs: Vec<f64>,
    ijk: Vec<[u32; 3]>,
    /// Bit d: there is a node beyond in direction d.
    dirs: Vec<u8>,
    delta: [i64; 6],
}

impl Lattice {
    fn new(xs: Vec<f64>, ys: Vec<f64>, zs: Vec<f64>) -> Self {
        let (nx, ny, nz) = (xs.len(), ys.len(), zs.len());
        let mut ijk = Vec::with_capacity(nx * ny * nz);
        let mut dirs = Vec::with_capacity(nx * ny * nz);
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    ijk.push([i as u32, j as u32, k as u32]);
                    let on = [i + 1 < nx, i > 0, j + 1 < ny, j > 0, k + 1 < nz, k > 0];
                    dirs.push(on.iter().enumerate().fold(0u8, |m, (d, o)| m | ((*o as u8) << d)));
                }
            }
        }
        let (sy, sz) = (nx as i64, (nx * ny) as i64);
        Lattice { xs, ys, zs, ijk, dirs, delta: [1, -1, sy, -sy, sz, -sz] }
    }
    /// Coordinates of the lines along axis `k` (0 x, 1 y, 2 z).
    pub fn line(&self, k: usize) -> &[f64] {
        match k {
            0 => &self.xs,
            1 => &self.ys,
            _ => &self.zs,
        }
    }
    fn nodes(&self) -> usize {
        self.ijk.len()
    }
    pub fn find(v: &[f64], x: f64) -> Option<usize> {
        let i = v.partition_point(|a| *a < x - 1e-4);
        (i < v.len() && (v[i] - x).abs() <= 1e-4).then_some(i)
    }
    pub fn index(&self, [i, j, k]: [usize; 3]) -> u32 {
        ((k * self.ys.len() + j) * self.xs.len() + i) as u32
    }
    pub fn node(&self, p: V3) -> Option<u32> {
        let at = [Self::find(&self.xs, p.x)?, Self::find(&self.ys, p.y)?, Self::find(&self.zs, p.z)?];
        Some(self.index(at))
    }
    pub fn at(&self, n: u32) -> V3 {
        let [i, j, k] = self.ijk[n as usize];
        v3(self.xs[i as usize], self.ys[j as usize], self.zs[k as usize])
    }
    #[inline]
    pub fn step(&self, n: u32, d: u8) -> Option<u32> {
        ((self.dirs[n as usize] >> d) & 1 == 1).then(|| (n as i64 + self.delta[d as usize]) as u32)
    }
}

/// What an edge crosses.
#[derive(Clone, Debug)]
pub(super) struct EdgeInfo {
    pub walls: Vec<i64>,
    pub slabs: Vec<i64>,
    /// Slabs crossed so near their edge that the hole is cut smaller than the run.
    pub tight: usize,
}

/// Outdoors, the lowest z of a level run, off the preferred regions: at a plan point.
type Column = (bool, f64, bool);

/// Costs of the directed edges (node * 6 + direction) for runs of one size; 0 is not asked yet.
struct Table {
    clearance: f64,
    lift: f64,
    cost: Vec<f64>,
}

/// A queue entry: the priority, the direction, the cost so far (the larger first), the state. Of
/// ways that cost the same the one along x first is taken: runs of one storey lie parallel, and
/// their straights stay long enough for tees.
struct Open(f64, u8, f64, u32);
impl PartialEq for Open {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Open {}
impl PartialOrd for Open {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Open {
    fn cmp(&self, o: &Self) -> Ordering {
        o.0.total_cmp(&self.0)
            .then_with(|| o.1.cmp(&self.1))
            .then_with(|| self.2.total_cmp(&o.2))
            .then_with(|| o.3.cmp(&self.3))
    }
}

/// Sums of the same lengths in another order are equal priorities.
fn even(f: f64) -> f64 {
    (f * 1e7).round() * 1e-7
}

/// Entries (cost, edge) in buckets of `WIDTH`: those of one bucket come in any order, and an edge
/// found cheaper later is simply taken again.
#[derive(Default)]
struct Buckets {
    lists: Vec<Vec<(f64, u32)>>,
    at: usize,
    count: usize,
}

/// Slab crossings one crossing at a slab's edge costs.
const EDGE_HOLE: usize = 100;
const WIDTH: f64 = 0.1;
/// Dearer entries share the last bucket.
const LAST: usize = 1 << 16;

impl Buckets {
    fn push(&mut self, cost: f64, edge: u32) {
        let i = ((cost / WIDTH) as usize).min(LAST);
        if i >= self.lists.len() {
            self.lists.resize_with(i + 1, Vec::new);
        }
        self.at = if self.count == 0 { i } else { self.at.min(i) };
        self.lists[i].push((cost, edge));
        self.count += 1;
    }
    fn pop(&mut self) -> Option<(f64, u32)> {
        if self.count == 0 {
            return None;
        }
        while self.lists[self.at].is_empty() {
            self.at += 1;
        }
        self.count -= 1;
        self.lists[self.at].pop()
    }
    fn clear(&mut self) {
        self.lists.iter_mut().for_each(Vec::clear);
        self.count = 0;
    }
    /// No entry costs less.
    fn least(&self) -> f64 {
        if self.count == 0 { f64::INFINITY } else { self.at as f64 * WIDTH }
    }
}

/// Least cost from each directed edge to a goal: the edge, what follows it and the turns, without
/// the straights turns need. Grown from the goals outwards: what is nearer than the front is
/// final, everything else costs the front at least.
#[derive(Default)]
struct Field {
    /// 0: not reached yet.
    cost: Vec<f64>,
    /// Bit d: a run arriving in direction d is at a goal; bit 6: at rest.
    goal: Vec<u8>,
    open: Buckets,
}

impl Field {
    fn new(nodes: usize) -> Self {
        Field { cost: vec![0.0; nodes * 6], goal: vec![0; nodes], open: Buckets::default() }
    }
    /// Forgets everything, for a lattice of so many nodes.
    fn clear(&mut self, nodes: usize) {
        self.cost.clear();
        self.cost.resize(nodes * 6, 0.0);
        self.goal.clear();
        self.goal.resize(nodes, 0);
        self.open.clear();
    }
    fn front(&self) -> f64 {
        self.open.least()
    }
    /// Cost still to come for a run at `n` that arrived in direction `d`, nothing above `front`.
    fn rest(&self, n: u32, d: u8, front: f64, bend: f64) -> f64 {
        let i = n as usize;
        if (self.goal[i] >> d) & 1 == 1 {
            return 0.0;
        }
        let mut best = f64::INFINITY;
        for nd in (0..6u8).filter(|nd| d == NONE || *nd != (d ^ 1)) {
            let c = self.cost[i * 6 + nd as usize];
            let c = if c == 0.0 { front } else { c.min(front) };
            best = best.min(if d == NONE || nd == d { c } else { c + bend });
        }
        best
    }
}

/// Straights of a state are kept in quarters of the longest leg: 0 to 4.
const QUARTERS: usize = 5;
/// Headings of a state: the direction arrived in or none, then, for sections that must lie flat,
/// up and down out of a level straight along x and along y.
const HEADINGS: usize = 7;
const FLAT_HEADINGS: usize = 11;

/// The heading of a run that goes up or down (`d`) out of a level straight along `axis`.
pub(super) fn risen(d: u8, axis: u8) -> u8 {
    NONE + 1 + axis * 2 + (d - 4)
}

/// The direction of a heading, and the axis the flat section keeps to when it goes level again:
/// along the other one it would stand on its edge.
fn heading(h: u8) -> (u8, Option<u8>) {
    match h.checked_sub(NONE + 1) {
        Some(k) => (4 + k % 2, Some(k / 2)),
        None => (h, None),
    }
}

/// The states one path has seen, by blocks of a node (twice: before and after the first turn).
#[derive(Default)]
struct Seen {
    /// States of a node, and the path they are of.
    slots: usize,
    path: u32,
    block_of: Vec<(u32, u32)>,
    node: Vec<u32>,
    g: Vec<f64>,
    /// Exact length of the straight behind: summing floored quarters edge by edge would lose up
    /// to a quarter per lattice line crossed.
    leg: Vec<f64>,
    from: Vec<u32>,
}

impl Seen {
    fn start(&mut self, nodes: usize, headings: usize) {
        self.slots = headings * QUARTERS;
        self.path += 1;
        self.block_of.resize(nodes * 2, (0, 0));
        self.node.clear();
        self.g.clear();
        self.leg.clear();
        self.from.clear();
    }
    fn block(&mut self, n: u32, first: bool) -> usize {
        let key = n * 2 + first as u32;
        let e = &mut self.block_of[key as usize];
        if e.0 != self.path {
            *e = (self.path, self.node.len() as u32);
            self.node.push(key);
            let to = self.g.len() + self.slots;
            self.g.resize(to, f64::INFINITY);
            self.leg.resize(to, 0.0);
            self.from.resize(to, u32::MAX);
        }
        e.1 as usize * self.slots
    }
    /// Node, heading, quarters, before the first turn.
    fn state(&self, s: u32) -> (u32, u8, u8, bool) {
        let key = self.node[s as usize / self.slots];
        let slot = s as usize % self.slots;
        (key / 2, (slot / QUARTERS) as u8, (slot % QUARTERS) as u8, key & 1 == 1)
    }
}

/// A node of the tree a path may join at: the axis of the straight part it lies on, the straight
/// a tee there needs and the part.
#[derive(Clone, Copy, Default)]
struct Join {
    turn: u32,
    axis: u8,
    part: u32,
    leg: f64,
}

/// Something in the way: what of, and its box with the largest clearance asked for.
type Body = (u8, V3, V3);
const SOLID: u8 = 1;
const FOREIGN: u8 = 2;
const OWN: u8 = 4;
/// The bits of vertical edges and of points are this much higher than those of level edges.
const RISE: u8 = 4;

/// Searches of one tree that may use every state; the next ones get a tenth of them, so a main
/// closed in by walls does not cost the full limit for every target.
pub(super) const FULL_SEARCHES: usize = 3;

/// A path that has looked at so many places is lost: it gets a field of its own, with its size,
/// its joins and the tree itself in the way.
const LOST: usize = 1500;

/// Steps of a field, or of a path, after which the start is checked for a way out at all, and the
/// places that check looks at.
const LONG: usize = 1000;
const POCKET: usize = 400;

/// Edges barred for one path before it is given up.
const BARRED: usize = 64;

/// The search state of one tree.
pub(super) struct Search<'a> {
    ix: &'a Index,
    rules: &'a Rules,
    pub lat: Lattice,
    tables: Vec<Table>,
    /// The tables of the size searched for and of the smallest of all.
    sized: usize,
    low: usize,
    columns: Vec<Option<Column>>,
    near: Vec<u32>,
    /// Runs that were there before the tree, and which of them its source lies on.
    foreign: RoutedIndex,
    touching: Vec<bool>,
    /// The tree's own runs, and those its source lies on.
    own: RoutedIndex,
    laid: Vec<Routed>,
    /// Port straights of the targets not routed yet: an earlier branch keeps clear of them.
    pending: RoutedIndex,
    /// The target of each of them, and whether its own turn has come.
    pending_of: Vec<usize>,
    pub routed: Vec<bool>,
    bodies: Vec<Body>,
    pad: f64,
    /// Which edges from a node to the next line have any body near.
    marks: Vec<u8>,
    /// Searches given up at the limit of states, less those that found a way since.
    pub given_up: usize,
    /// The size searched for.
    lane: Lane,
    pub tried: (usize, usize),
    /// Least cost to the tree for the smallest size, whatever the tree itself is in the way of.
    field: Field,
    /// Room for the next copy of a table.
    spare: Vec<f64>,
    /// The memory of the field of a lost path, for the next one.
    used: Field,
    /// Number of the path searched for: what is kept of older ones is void.
    turn: u32,
    joins: Vec<Join>,
    join_nodes: Vec<u32>,
    /// Edge costs of this path, with the tree in the way.
    now: Vec<(u32, f64)>,
    /// The same on the straight from the port, where the run is the target's own.
    port: HashMap<u64, f64>,
    seen: Seen,
    /// Edges the path searched for may not take: there it would lie in itself.
    barred: Vec<(u32, u8)>,
    /// The last path began in a pocket without a way out.
    pub sealed: bool,
    /// Why the last path found no way.
    pub why: Why,
}

impl<'a> Search<'a> {
    pub fn new(ix: &'a Index, rules: &'a Rules, extra: &[V3], others: RoutedIndex) -> Self {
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
        let thin = |v: Vec<f64>, keep: Vec<f64>| -> Vec<f64> {
            let keep = uniq(keep);
            let kept = |x: f64| Lattice::find(&keep, x).is_some();
            let mut out: Vec<f64> = vec![];
            for x in uniq(v) {
                if let Some(l) = out.last_mut().filter(|l| x - **l < leg * 0.5) {
                    if !kept(x) {
                        continue;
                    }
                    if !kept(*l) {
                        *l = x;
                        continue;
                    }
                }
                out.push(x);
            }
            out
        };
        let lat = Lattice::new(
            thin(xs, extra.iter().map(|p| p.x).collect()),
            thin(ys, extra.iter().map(|p| p.y).collect()),
            uniq(zs),
        );
        let n = lat.nodes();
        let pad = rules.ends.iter().flatten().fold(rules.clearance, |a, e| a.max(e.clearance));
        let mut s = Search {
            ix,
            rules,
            tables: vec![],
            sized: 0,
            low: 0,
            columns: vec![None; lat.xs.len() * lat.ys.len()],
            near: vec![],
            touching: vec![false; others.segs.len()],
            foreign: others,
            own: RoutedIndex::default(),
            laid: vec![],
            pending: RoutedIndex::default(),
            pending_of: vec![],
            routed: vec![],
            bodies: vec![],
            pad,
            marks: vec![],
            given_up: 0,
            lane: rules.lane(),
            tried: (0, 0),
            field: Field::new(n),
            spare: vec![],
            used: Field::default(),
            turn: 0,
            joins: vec![Join::default(); n],
            join_nodes: vec![],
            now: vec![(0, 0.0); n * 6],
            port: HashMap::default(),
            seen: Seen::default(),
            barred: vec![],
            sealed: false,
            why: Why::CutOff,
            lat,
        };
        s.sized = s.table(rules.clearance, rules.clearance);
        s.low = s.sized;
        s.mark_all();
        s
    }

    /// The smallest clearances of any run of the tree: the field is grown for them.
    pub fn smallest(&mut self, clearance: f64, lift: f64) {
        self.low = self.table(clearance, lift);
    }

    /// Runs through a source line are joined there: a path may come close to them.
    pub fn touch(&mut self, lines: &[(V3, V3)]) {
        for i in 0..self.foreign.segs.len() {
            let r = self.foreign.segs[i];
            if lines.iter().any(|(a, b)| seg_seg_dist(*a, *b, r.a, r.b) < 1e-6) {
                self.touching[i] = true;
                self.own.push(r);
                self.add_body(body_of(OWN, &r, self.pad));
            }
        }
    }

    /// A source line that is a run of the tree: branches meet it at their tees alone.
    pub fn keep_clear(&mut self, r: Routed) {
        self.own.push(r);
        self.add_body(body_of(OWN, &r, self.pad));
    }

    /// Whether a run of clearance `c` fits an edge, with the tree in the way.
    pub fn fits(&mut self, n: u32, d: u8, c: f64) -> bool {
        self.both_ways(n, d, c, c, c).0.is_finite() && self.free_of_tree(n, d, c, c)
    }

    /// The edge crosses a slab at its edge, where the hole is cut smaller than the run.
    pub fn tight(&mut self, n: u32, d: u8, c: f64) -> bool {
        self.crossed(n, d, c, c).is_some_and(|i| i.tight > 0)
    }

    /// The straight a target's port needs.
    pub fn reserve(&mut self, target: usize, r: Routed) {
        self.pending.push(r);
        self.pending_of.push(target);
        self.add_body(body_of(OWN, &r, self.pad));
    }

    /// A run of the tree.
    pub fn lay(&mut self, r: Routed) {
        self.laid.push(r);
        self.own.push(r);
        self.add_body(body_of(OWN, &r, self.pad));
    }

    /// The runs that were there before and those of the tree.
    pub fn into_others(self) -> RoutedIndex {
        let mut all = self.foreign;
        for r in self.laid {
            all.push(r);
        }
        all
    }

    fn table(&mut self, clearance: f64, lift: f64) -> usize {
        let same = |t: &Table| t.clearance == clearance && t.lift == lift;
        if let Some(i) = self.tables.iter().position(same) {
            return i;
        }
        self.tables.push(Table { clearance, lift, cost: vec![0.0; self.lat.nodes() * 6] });
        self.tables.len() - 1
    }

    /// Searches for runs of this size from now on.
    pub fn take(&mut self, lane: Lane) {
        self.sized = self.table(lane.clearance, lane.lift);
        self.lane = lane;
        if lane.clearance > self.pad {
            self.pad = lane.clearance;
            self.mark_all();
        }
    }

    fn mark_all(&mut self) {
        let pad = self.pad;
        let solid = self.ix.obstacles.iter().map(|o| {
            let (lo, hi) = o.bbox();
            (SOLID, v3(lo.x - pad, lo.y - pad, o.z0 - pad), v3(hi.x + pad, hi.y + pad, o.z1 + pad))
        });
        let foreign = self.foreign.segs.iter().map(|r| body_of(FOREIGN, r, pad));
        let own = self.own.segs.iter().chain(&self.pending.segs).map(|r| body_of(OWN, r, pad));
        self.bodies = solid.chain(foreign).chain(own).collect();
        self.marks = vec![0; self.lat.nodes()];
        for i in 0..self.bodies.len() {
            self.mark(i);
        }
    }

    fn add_body(&mut self, b: Body) {
        self.bodies.push(b);
        self.mark(self.bodies.len() - 1);
    }

    /// Marks the nodes whose edge to the next line enters the box of a body: level edges reach
    /// into it along x or y, vertical ones along z.
    fn mark(&mut self, body: usize) {
        let (bit, lo, hi) = self.bodies[body];
        let lat = &self.lat;
        let range = |k: usize, wide: bool| {
            let v = lat.line(k);
            let i = v.partition_point(|x| *x <= comp(lo, k));
            let j = v.partition_point(|x| *x < comp(hi, k));
            (if wide { i.saturating_sub(1) } else { i }, j)
        };
        for rise in [false, true] {
            let (x, y, z) = (range(0, !rise), range(1, !rise), range(2, rise));
            let bit = if rise { bit << RISE } else { bit };
            if x.0 >= x.1 {
                continue;
            }
            for k in z.0..z.1 {
                for j in y.0..y.1 {
                    let row = lat.index([0, j, k]) as usize;
                    self.marks[row + x.0..row + x.1].iter_mut().for_each(|m| *m |= bit);
                }
            }
        }
    }

    #[cfg(test)]
    pub fn add_line(&mut self, k: usize, c: f64) {
        self.add_lines(&[(k, c)]);
    }

    /// Adds lines (axis, coordinate). What is known of places between other lines stays known.
    /// Returns the new number of every old line, or None where all were there already.
    pub fn add_lines(&mut self, lines: &[(usize, f64)]) -> Option<[Vec<u32>; 3]> {
        let mut v = [self.lat.xs.clone(), self.lat.ys.clone(), self.lat.zs.clone()];
        let mut fresh: Vec<(usize, f64)> = vec![];
        for &(k, c) in lines {
            if Lattice::find(&v[k], c).is_none() {
                let i = v[k].partition_point(|a| *a < c);
                v[k].insert(i, c);
                fresh.push((k, c));
            }
        }
        if fresh.is_empty() {
            return None;
        }
        // the old number of each line, if any, and the new number of each old one
        let mut of: [Vec<Option<usize>>; 3] = Default::default();
        let mut to: [Vec<u32>; 3] = Default::default();
        for k in 0..3 {
            let old = self.lat.line(k);
            let mut i = 0;
            for (j, c) in v[k].iter().enumerate() {
                let same = i < old.len() && old[i] == *c;
                of[k].push(same.then_some(i));
                if same {
                    to[k].push(j as u32);
                    i += 1;
                }
            }
        }
        let [xs, ys, zs] = v;
        let old = std::mem::replace(&mut self.lat, Lattice::new(xs, ys, zs));
        let n = self.lat.nodes();
        let (nx, ox) = (self.lat.xs.len(), old.xs.len());
        let was_at = |i: usize, j: usize| Some(of[1][j]? * ox + of[0][i]?);
        let columns = (0..nx * self.lat.ys.len())
            .map(|c| was_at(c % nx, c / nx).and_then(|o| self.columns[o]))
            .collect();
        self.columns = columns;
        // places between two new lines lie beside each other as they did: copied as stretches
        // (new number, old number, length)
        let mut rows: Vec<(usize, usize, usize)> = vec![];
        for (k, ok) in of[2].iter().enumerate() {
            for (j, oj) in of[1].iter().enumerate() {
                let (Some(ok), Some(oj)) = (ok, oj) else { continue };
                let mut i = 0;
                while i < nx {
                    let Some(oi) = of[0][i] else {
                        i += 1;
                        continue;
                    };
                    let from = i;
                    while i < nx && of[0][i].is_some() {
                        i += 1;
                    }
                    rows.push((self.lat.index([from, j, k]) as usize, old.index([oi, *oj, *ok]) as usize, i - from));
                }
            }
        }
        // the nodes on either side of each new line, with the direction towards it
        let mut beside: Vec<(u32, u8)> = vec![];
        for (a, line) in of.iter().enumerate() {
            let last = line.len() - 1;
            for c in (0..=last).filter(|c| line[*c].is_none()) {
                for (at, d) in [(c.checked_sub(1), 2 * a as u8), (Some(c + 1).filter(|i| *i <= last), 2 * a as u8 + 1)] {
                    let Some(at) = at else { continue };
                    let (u, v) = ((a + 1) % 3, (a + 2) % 3);
                    for p in 0..of[u].len() {
                        for q in 0..of[v].len() {
                            let mut n = [0; 3];
                            (n[a], n[u], n[v]) = (at, p, q);
                            beside.push((self.lat.index(n), d));
                        }
                    }
                }
            }
        }
        let mut spare = std::mem::take(&mut self.spare);
        let mut moved_to = |v: &mut Vec<f64>, split: bool| {
            spare.clear();
            spare.resize(n * 6, 0.0);
            for &(to, from, len) in &rows {
                spare[to * 6..(to + len) * 6].copy_from_slice(&v[from * 6..(from + len) * 6]);
            }
            // an edge a new line splits is asked again
            for &(m, d) in beside.iter().filter(|_| split) {
                spare[m as usize * 6 + d as usize] = 0.0;
            }
            std::mem::swap(v, &mut spare);
        };
        for t in &mut self.tables {
            moved_to(&mut t.cost, true);
        }
        let mut field = std::mem::take(&mut self.field);
        moved_to(&mut field.cost, false);
        self.spare = spare;
        let (was_goal, mut marks) = (std::mem::replace(&mut field.goal, vec![0; n]), vec![0u8; n]);
        for &(to, from, len) in &rows {
            field.goal[to..to + len].copy_from_slice(&was_goal[from..from + len]);
            marks[to..to + len].copy_from_slice(&self.marks[from..from + len]);
        }
        self.marks = marks;
        let lat = &self.lat;
        let moved = |e: u32| {
            let at = old.ijk[e as usize / 6];
            lat.index([0, 1, 2].map(|k| to[k][at[k] as usize] as usize)) * 6 + e % 6
        };
        for (c, e) in std::mem::take(&mut field.open).lists.into_iter().flatten() {
            field.open.push(c, moved(e));
        }
        self.joins.resize(n, Join::default());
        self.now.resize(n * 6, (0, 0.0));
        self.begin();
        // the bodies the new lines, or the edges up to them, run into
        for b in 0..self.bodies.len() {
            let (_, lo, hi) = self.bodies[b];
            let met = fresh.iter().any(|&(k, c)| {
                let v = self.lat.line(k);
                let i = v.partition_point(|x| *x < c);
                let (from, to) = (v[i.saturating_sub(1)], v[(i + 1).min(v.len() - 1)]);
                comp(hi, k) >= from && comp(lo, k) <= to
            });
            if met {
                self.mark(b);
            }
        }
        // ways over the new lines may be cheaper: ask from the places beside them
        let mut beside: Vec<u32> = beside.into_iter().map(|b| b.0).collect();
        beside.sort_unstable();
        beside.dedup();
        for m in beside {
            let goal = std::mem::take(&mut field.goal[m as usize]);
            self.goal_at(&mut field, false, m, goal);
            for nd in 0..6u8 {
                let c = field.cost[m as usize * 6 + nd as usize];
                if c != 0.0 {
                    self.relax(&mut field, false, m, nd, c);
                }
            }
        }
        self.field = field;
        Some(to)
    }

    /// (outdoors, lowest z of a level run, off the preferred regions) at a node.
    fn plan_at(&mut self, n: u32) -> Column {
        let [i, j, _] = self.lat.ijk[n as usize].map(|i| i as usize);
        let (lat, r) = (&self.lat, self.rules);
        *self.columns[j * lat.xs.len() + i].get_or_insert_with(|| {
            let p = v2(lat.xs[i], lat.ys[j]);
            let stray = !r.prefer.is_empty() && r.prefer.iter().all(|g| point_in_ring(p, g) < 0);
            (r.outdoors(p), r.head_at(p), stray)
        })
    }

    fn hits(&mut self, a: V3, b: V3, c: f64, lift: f64) -> Vec<u32> {
        let (lo, hi) = (v2(a.x.min(b.x), a.y.min(b.y)), v2(a.x.max(b.x), a.y.max(b.y)));
        let mut near = std::mem::take(&mut self.near);
        self.ix.near(lo, hi, c, &mut near);
        let hit = |id: &u32| {
            let o = &self.ix.obstacles[*id as usize];
            a.z.max(b.z) > o.z0 - lift + EPS
                && a.z.min(b.z) < o.z1 + lift - EPS
                && seg_ring_dist(&o.ring, v2(a.x, a.y), v2(b.x, b.y)) < c - EPS
        };
        let out = near.iter().copied().filter(hit).collect();
        self.near = near;
        out
    }

    #[cfg(test)]
    pub fn inside_walls(&mut self, n: u32) -> Vec<i64> {
        self.walls_at(n, self.lane.clearance)
    }

    fn walls_at(&mut self, n: u32, c: f64) -> Vec<i64> {
        if (self.marks[n as usize] >> RISE) & SOLID == 0 {
            return vec![];
        }
        let p = self.lat.at(n);
        let hits = self.hits(p, p, c, c);
        hits.into_iter()
            .map(|id| &self.ix.obstacles[id as usize])
            .filter(|o| o.pass == Pass::Wall)
            .map(|o| o.tag)
            .collect()
    }

    #[cfg(test)]
    pub fn edge(&mut self, n: u32, d: u8, c: f64) -> Option<EdgeInfo> {
        self.crossed(n, d, c, c)
    }

    /// What a run along an edge crosses; None when blocked by structure or equipment.
    fn crossed(&mut self, n: u32, d: u8, c: f64, lift: f64) -> Option<EdgeInfo> {
        let m = self.lat.step(n, d)?;
        let mut info = EdgeInfo { walls: vec![], slabs: vec![], tight: 0 };
        if self.marks_of(n.min(m), d) & SOLID == 0 {
            return Some(info);
        }
        for id in self.hits(self.lat.at(n), self.lat.at(m), c, lift) {
            let o = &self.ix.obstacles[id as usize];
            match o.pass {
                Pass::Block => return None,
                Pass::Slab if d < 4 => return None,
                Pass::Slab => {
                    info.tight += Self::at_edge(&o.ring, self.lat.at(n), c) as usize;
                    info.slabs.push(o.tag)
                }
                Pass::Wall => info.walls.push(o.tag),
            }
        }
        Some(info)
    }

    /// The run's body reaches within its clearance of the slab's edge.
    fn at_edge(ring: &[V2], p: V3, c: f64) -> bool {
        let q = v2(p.x, p.y);
        (0..ring.len()).any(|i| seg_point(ring[i], ring[(i + 1) % ring.len()], q) < c - 1e-6)
    }

    #[inline]
    fn marks_of(&self, lower: u32, d: u8) -> u8 {
        let m = self.marks[lower as usize];
        if d < 4 { m } else { m >> RISE }
    }

    /// Cost of the edge from `n` there and back for a run of these clearances; `c_in`: the
    /// clearance that tells whether an end lies in a wall.
    fn both_ways(&mut self, n: u32, d: u8, c: f64, lift: f64, c_in: f64) -> (f64, f64) {
        const NO: (f64, f64) = (f64::INFINITY, f64::INFINITY);
        let Some(m) = self.lat.step(n, d) else { return NO };
        let (a, b) = (self.lat.at(n), self.lat.at(m));
        let lift = if d < 4 { lift } else { c };
        if self.marks_of(n.min(m), d) & FOREIGN != 0
            && !self.foreign.clear_but(a, b, (c, lift), None, |id| self.touching[id as usize])
        {
            return NO;
        }
        let Some(info) = self.crossed(n, d, c, lift) else { return NO };
        let r = self.rules;
        let l = (b - a).len();
        let mut f = 1.0;
        let (pa, pb) = (self.plan_at(n), self.plan_at(m));
        // a run in its preferred band is never too low: there is no better height for it
        let low = d < 4 && a.z < pa.1.max(pb.1).min(r.zone.0) - 1e-4;
        if low || pa.0 || pb.0 {
            f *= r.shun;
        }
        if d < 4 {
            if pa.2 || pb.2 {
                f *= r.stray.max(1.0);
            }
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
        // a hole at a slab's edge is cut smaller than the run: only where nothing else goes
        let base = l * f + (info.slabs.len() + EDGE_HOLE * info.tight) as f64 * r.slab_cost;
        let (mut there, mut back) = (base, base);
        if !info.walls.is_empty() {
            let (from, to) = (self.walls_at(n, c_in), self.walls_at(m, c_in));
            for w in &info.walls {
                let (i, o) = (from.contains(w), to.contains(w));
                if i && o {
                    there += l * r.in_wall;
                    back += l * r.in_wall;
                } else {
                    there += if i { 0.0 } else { r.wall_cost };
                    back += if o { 0.0 } else { r.wall_cost };
                }
            }
        }
        (there, back)
    }

    /// Cost of an edge for a run of a table's size; infinite when blocked. The tree itself is not
    /// in the way here.
    #[inline]
    fn known(&mut self, table: usize, n: u32, d: u8) -> f64 {
        let v = self.tables[table].cost[n as usize * 6 + d as usize];
        if v != 0.0 {
            return v;
        }
        self.ask(table, n, d)
    }

    fn ask(&mut self, table: usize, n: u32, d: u8) -> f64 {
        let (c, lift) = (self.tables[table].clearance, self.tables[table].lift);
        let (there, back) = self.both_ways(n, d, c, lift, c);
        let cost = &mut self.tables[table].cost;
        cost[n as usize * 6 + d as usize] = there;
        if let Some(m) = self.lat.step(n, d) {
            cost[m as usize * 6 + (d ^ 1) as usize] = back;
        }
        there
    }

    /// Cost of an edge for the size searched for.
    #[cfg(test)]
    pub fn price(&mut self, n: u32, d: u8) -> f64 {
        self.known(self.sized, n, d)
    }

    /// Cost of an edge for the path searched for, with the tree in the way.
    #[inline]
    fn ahead(&mut self, n: u32, d: u8) -> f64 {
        let i = n as usize * 6 + d as usize;
        if self.now[i].0 == self.turn {
            return self.now[i].1;
        }
        let mut v = self.known(self.sized, n, d);
        if v.is_finite() && !self.free_of_tree(n, d, self.lane.clearance, self.lane.lift) {
            v = f64::INFINITY;
        }
        self.now[i] = (self.turn, v);
        v
    }

    /// The same for the straight at the port, which is the target's own run of clearance `c`.
    fn at_port(&mut self, n: u32, d: u8, c: f64) -> f64 {
        if c == self.lane.clearance {
            return self.ahead(n, d);
        }
        let key = n as u64 * 6 + d as u64;
        if let Some(v) = self.port.get(&key) {
            return *v;
        }
        let mut v = self.both_ways(n, d, c, c, self.lane.clearance).0;
        if v.is_finite() && !self.free_of_tree(n, d, c, c) {
            v = f64::INFINITY;
        }
        self.port.insert(key, v);
        v
    }

    fn free_of_tree(&self, n: u32, d: u8, c: f64, lift: f64) -> bool {
        let Some(m) = self.lat.step(n, d) else { return false };
        if self.marks_of(n.min(m), d) & OWN == 0 {
            return true;
        }
        let lift = if d < 4 { lift } else { c };
        self.clear_of_tree(self.lat.at(n), self.lat.at(m), self.join_ahead(m, d, c), (c, lift))
    }

    /// `touch`: a join point the edge may end on (it arrives perpendicular there).
    fn clear_of_tree(&self, a: V3, b: V3, touch: Option<V3>, c: (f64, f64)) -> bool {
        self.own.clear_but(a, b, c, touch, |_| false)
            && self.pending.clear_but(a, b, c, None, |id| self.routed[self.pending_of[id as usize]])
    }

    /// The join this straight runs into within reach of the main's envelope: a branch teeing
    /// square into a main comes that close to it on its last edges, not only on the one into it.
    fn join_ahead(&self, m: u32, nd: u8, c: f64) -> Option<V3> {
        if self.join_nodes.is_empty() {
            return None;
        }
        let b = self.lat.at(m);
        let reach = c + self.own.pad;
        let mut p = m;
        loop {
            let j = &self.joins[p as usize];
            if j.turn == self.turn {
                return (j.axis != nd / 2).then(|| self.lat.at(p));
            }
            let q = self.lat.step(p, nd)?;
            if (self.lat.at(q) - b).len() > reach + EPS {
                return None;
            }
            p = q;
        }
    }

    /// Starts a new path: the joins of the last one are forgotten.
    pub fn begin(&mut self) {
        self.turn += 1;
        self.join_nodes.clear();
        self.port.clear();
    }

    /// The path may join at this node, on a straight part along `axis`.
    pub fn offer(&mut self, n: u32, axis: u8, leg: f64, part: usize) {
        let j = &mut self.joins[n as usize];
        if j.turn != self.turn {
            self.join_nodes.push(n);
        }
        *j = Join { turn: self.turn, axis, part: part as u32, leg };
    }

    /// Number of places the path may join at.
    pub fn offered(&self) -> usize {
        self.join_nodes.len()
    }

    /// The part offered at a node.
    pub fn part_at(&self, n: u32) -> Option<usize> {
        let j = &self.joins[n as usize];
        (j.turn == self.turn).then_some(j.part as usize)
    }

    /// A goal for every path from now on: a straight along `axis` to tee into.
    pub fn seed(&mut self, n: u32, axis: u8) {
        self.seed_dirs(n, off_axis(axis));
    }

    /// The one goal is a port a run enters moving along `arrive`.
    pub fn seed_port(&mut self, n: u32, arrive: Option<u8>) {
        self.seed_dirs(n, into_port(arrive));
    }

    fn seed_dirs(&mut self, n: u32, dirs: u8) {
        let mut field = std::mem::take(&mut self.field);
        self.goal_at(&mut field, false, n, dirs);
        self.field = field;
    }

    /// Forgets every goal.
    pub fn unseed(&mut self) {
        self.field = Field::new(self.lat.nodes());
    }

    /// Nothing the tree can grow to reaches a start, whatever the search.
    pub fn cut_off(&self, start: V3, dir: Option<u8>) -> bool {
        let Some(n) = self.lat.node(start) else { return true };
        self.field.open.count == 0
            && self.field.rest(n, dir.unwrap_or(NONE), f64::INFINITY, 0.0).is_infinite()
    }

    fn goal_at(&mut self, f: &mut Field, own: bool, n: u32, dirs: u8) {
        let fresh = dirs & !f.goal[n as usize];
        f.goal[n as usize] |= dirs;
        for d in (0..6u8).filter(|d| (fresh >> d) & 1 == 1) {
            let Some(p) = self.lat.step(n, d ^ 1) else { continue };
            let c = self.price_for(own, p, d);
            let was = &mut f.cost[p as usize * 6 + d as usize];
            if c.is_finite() && (*was == 0.0 || c < *was) {
                *was = c;
                f.open.push(c, p * 6 + d as u32);
            }
        }
    }

    /// What a field counts for an edge: for the smallest size without the tree, or (`own`) for
    /// this very path.
    #[inline]
    fn price_for(&mut self, own: bool, n: u32, d: u8) -> f64 {
        if !own {
            return self.known(self.low, n, d);
        }
        let v = self.ahead(n, d);
        if self.port.is_empty() {
            return v;
        }
        self.port.get(&(n as u64 * 6 + d as u64)).map_or(v, |p| p.min(v))
    }

    /// A run going on from `p` in direction `nd` costs `v` to the goal: what arriving at `p` does.
    #[inline]
    fn relax(&mut self, f: &mut Field, own: bool, p: u32, nd: u8, v: f64) {
        for d in (0..6u8).filter(|d| *d != (nd ^ 1)) {
            let Some(q) = self.lat.step(p, d ^ 1) else { continue };
            let i = q as usize * 6 + d as usize;
            let v = if d == nd { v } else { v + self.rules.bend_cost };
            let was = f.cost[i];
            if was != 0.0 && was <= v {
                continue;
            }
            let c = v + self.price_for(own, q, d);
            if c.is_finite() && (was == 0.0 || c < was - 1e-9) {
                f.cost[i] = c;
                f.open.push(c, i as u32);
            }
        }
    }

    /// Whether the run at `n0` has a way to a goal or to more than `most` places around it, turns
    /// and their straights aside.
    fn gets_out(&mut self, n0: u32, d0: u8, c0: f64, goal: Option<u32>, most: usize) -> bool {
        let mut seen: HashMap<u32, bool> = HashMap::default();
        let mut todo = vec![(n0, true)];
        seen.insert(n0, true);
        while let Some((n, first)) = todo.pop() {
            if goal.map_or(self.joins[n as usize].turn == self.turn, |t| t == n) || seen.len() > most {
                return true;
            }
            for d in 0..6u8 {
                let Some(m) = self.lat.step(n, d) else { continue };
                // on the straight at the port the run is the target's own
                let port = first && (d0 == NONE || d == d0);
                let was = seen.get(&m).copied();
                if was == Some(true) || (was.is_some() && !port) {
                    continue;
                }
                let free = self.ahead(n, d).is_finite() || (port && self.at_port(n, d, c0).is_finite());
                if free {
                    seen.insert(m, port);
                    todo.push((m, port));
                }
            }
        }
        false
    }

    /// What bars the ways out around a start.
    pub fn shut(&mut self, start: V3, dir: Option<u8>, c: f64) -> Shut {
        let mut out = Shut::default();
        let Some(n0) = self.lat.node(start) else { return out };
        let (d0, lane) = (dir.unwrap_or(NONE), self.lane);
        let mut seen: HashMap<u32, ()> = HashMap::default();
        let mut todo = vec![n0];
        seen.insert(n0, ());
        while let Some(n) = todo.pop().filter(|_| seen.len() <= POCKET) {
            for d in (0..6u8).filter(|d| n != n0 || d0 == NONE || *d != d0 ^ 1) {
                let first = n == n0;
                let Some(m) = self.lat.step(n, d) else {
                    if first {
                        out.by[d as usize] = -4;
                    }
                    continue;
                };
                let size = if first && (d0 == NONE || d == d0) { (c, c) } else { (lane.clearance, if d < 4 { lane.lift } else { lane.clearance }) };
                let (a, b) = (self.lat.at(n), self.lat.at(m));
                let mut bars = |by: i64| {
                    if first {
                        out.by[d as usize] = by;
                    }
                };
                if self.crossed(n, d, size.0, size.1).is_none() {
                    let hit = self.hits(a, b, size.0, size.1);
                    let solid = |i: &&u32| match self.ix.obstacles[**i as usize].pass {
                        Pass::Block => true,
                        Pass::Slab => d < 4,
                        Pass::Wall => false,
                    };
                    bars(hit.iter().find(solid).map_or(0, |i| self.ix.obstacles[*i as usize].tag));
                    out.structure += 1;
                } else if !self.foreign.clear_but(a, b, size, None, |id| self.touching[id as usize]) {
                    bars(-1);
                    out.others += 1;
                } else if !self.own.clear_but(a, b, size, None, |_| false) {
                    bars(-2);
                    out.tree += 1;
                } else if !self.clear_of_tree(a, b, None, size) {
                    bars(-3);
                    out.kept += 1;
                } else if seen.insert(m, ()).is_none() {
                    todo.push(m);
                }
            }
        }
        out.places = seen.len();
        let gap = |r: &Routed| seg_seg_dist(start, start, r.a, r.b) - r.clearance;
        let next = self.foreign.segs.iter().min_by(|a, b| gap(a).total_cmp(&gap(b)));
        out.run = next.map(|r| (r.a, r.b, r.clearance));
        out
    }

    /// Grows a field until what the run at `n` has still to go is known, and `more` beyond;
    /// false when stopped, or when `out` says after a while that there is no use.
    fn grow(
        &mut self,
        f: &mut Field,
        own: bool,
        (n, d): (u32, u8),
        more: f64,
        out: &mut dyn FnMut(&mut Self) -> bool,
    ) -> bool {
        let mut count = 0usize;
        while f.rest(n, d, f64::INFINITY, self.rules.bend_cost) + more > f.front() {
            let Some((v, e)) = f.open.pop() else { break };
            if v > f.cost[e as usize] {
                continue;
            }
            count += 1;
            if self.rules.stoppable && count % 4096 == 0 && crate::cancel::requested() {
                return false;
            }
            if count == LONG && !out(self) {
                // the entry taken is put back: the field goes on from here for the next
                f.open.push(v, e);
                return false;
            }
            self.relax(f, own, e / 6, (e % 6) as u8, v);
        }
        self.tried.0 += count / 6;
        true
    }

    /// A* from `start` (leaving with the heading `start_dir` when it has one) to a join offered, or to
    /// the port `goal`; returns the lattice points of the path. `end`: the straight leaving the
    /// port is the target's own run.
    pub fn path(
        &mut self,
        start: V3,
        start_dir: Option<u8>,
        start_acc: f64,
        goal: Option<(u32, Option<u8>)>,
        end: Option<EndRun>,
    ) -> Option<Vec<V3>> {
        let n0 = self.lat.node(start)?;
        let h0 = start_dir.unwrap_or(NONE);
        let d0 = heading(h0).0;
        let more = 2.0 * (self.rules.bend_cost + self.lane.min_leg);
        let mut field = std::mem::take(&mut self.field);
        let mut seen = std::mem::take(&mut self.seen);
        self.barred.clear();
        self.sealed = false;
        self.why = Why::CutOff;
        let c0 = end.map_or(self.lane.clearance, |e| e.clearance.min(self.lane.clearance));
        let to = goal.map(|g| g.0);
        let mut out = |s: &mut Self| {
            s.sealed = !s.gets_out(n0, d0, c0, to, POCKET);
            !s.sealed
        };
        let way = match self.grow(&mut field, false, (n0, d0), more, &mut out) {
            true => loop {
                let way = self.walk(&field, &mut seen, (n0, h0, start_acc), goal, end);
                let Some(pts) = &way else { break None };
                let own = self.in_itself(pts);
                if own.is_empty() {
                    break way;
                }
                if self.barred.len() > BARRED {
                    self.why = Why::Turns;
                    break None;
                }
                self.barred.extend(own);
            },
            false => None,
        };
        self.field = field;
        self.seen = seen;
        way
    }

    fn walk(
        &mut self,
        field: &Field,
        seen: &mut Seen,
        (n0, h0, start_acc): (u32, u8, f64),
        goal: Option<(u32, Option<u8>)>,
        end: Option<EndRun>,
    ) -> Option<Vec<V3>> {
        let r = self.rules;
        let d0 = heading(h0).0;
        seen.start(self.lat.nodes(), if r.lie_flat { FLAT_HEADINGS } else { HEADINGS });
        let lane = self.lane;
        // a main wider than the branch asks for a longer straight at the tee than between elbows
        let span = self.join_nodes.iter().fold(lane.min_leg, |a, n| a.max(self.joins[*n as usize].leg));
        let quarter = (span / 4.0).max(1e-6);
        let quarters = |leg: f64| ((leg / quarter) - 1e-6).ceil().max(0.0) as u8;
        let full = quarters(lane.min_leg);
        let qof = |acc: f64| ((acc / quarter + 1e-6).floor() as u8).min(4);
        // an own-size port straight already made by the escape needs nothing more; quarters of
        // the trunk's leg would round it away
        let tangent = end.map_or(lane.tangent, |e| e.tangent);
        let tq = if start_acc + 1e-9 >= tangent { 0 } else { quarters(tangent) };
        let c0 = end.map_or(lane.clearance, |e| e.clearance.min(lane.clearance));
        let mut front = field.front();
        if field.rest(n0, d0, front, r.bend_cost).is_infinite() {
            return None;
        }
        // of this path alone, once it is lost
        let mut own: Option<Field> = None;
        let mut open: BinaryHeap<Open> = BinaryHeap::new();
        let s0 = seen.block(n0, true) + h0 as usize * QUARTERS + qof(start_acc) as usize;
        seen.g[s0] = 0.0;
        seen.leg[s0] = start_acc;
        open.push(Open(0.0, d0, 0.0, s0 as u32));
        let mut expanded = 0usize;
        // searches that keep failing cost all they are given: the next ones get less
        let most = if self.given_up < FULL_SEARCHES { r.max_states } else { r.max_states / 10 };
        let mut way = None;
        self.why = Why::Turns;
        while let Some(Open(_, _, g, s)) = open.pop() {
            // an entry pushed before a cheaper way to this state was found
            if stale(g, seen.g[s as usize], 0.0) {
                continue;
            }
            let (n, h, q, first) = seen.state(s);
            let (d, along) = heading(h);
            let lies = |nd: u8| nd >= 4 || along.is_none_or(|k| k == nd / 2);
            let there = match goal {
                // on the port's axis, or turning there off a full leg: the escape is the
                // port's straight
                Some((t, arrive)) => {
                    n == t
                        && match arrive {
                            Some(a) => d == a || (d != NONE && d != (a ^ 1) && q >= full && lies(a)),
                            None => q >= 2,
                        }
                }
                None => {
                    let j = &self.joins[n as usize];
                    j.turn == self.turn && d != NONE && d / 2 != j.axis && q >= quarters(j.leg)
                }
            };
            if there {
                let mut pts = vec![self.lat.at(n)];
                let mut c = s;
                while seen.from[c as usize] != u32::MAX {
                    c = seen.from[c as usize];
                    pts.push(self.lat.at(seen.state(c).0));
                }
                pts.reverse();
                self.given_up = self.given_up.saturating_sub(1);
                way = Some(pts);
                break;
            }
            expanded += 1;
            if r.stoppable && expanded % 4096 == 0 && crate::cancel::requested() {
                break;
            }
            if expanded > most {
                self.given_up += 1;
                self.tried.1 += 1;
                self.why = Why::Limit;
                break;
            }
            if expanded == LONG && !self.gets_out(n0, d0, c0, goal.map(|g| g.0), POCKET) {
                self.sealed = true;
                self.why = Why::CutOff;
                break;
            }
            if expanded == LOST {
                // a part of the storey cut off for this size costs its own places, not all others
                if !self.gets_out(n0, d0, c0, goal.map(|g| g.0), self.lat.nodes() / 8) {
                    self.why = Why::CutOff;
                    break;
                }
                let Some(f) = self.own_field((n0, d0), c0, goal) else { break };
                front = f.front();
                if f.rest(n0, d0, front, r.bend_cost).is_infinite() {
                    own = Some(f);
                    self.why = Why::CutOff;
                    break;
                }
                // this state again too: it comes back with what it now has still to go
                open.push(Open(0.0, d, g, s));
                let again = std::mem::take(&mut open).into_iter().filter_map(|o| {
                    let (n, h, ..) = seen.state(o.3);
                    let d = heading(h).0;
                    let p = even(o.2 + f.rest(n, d, front, r.bend_cost));
                    p.is_finite().then_some(Open(p, d, o.2, o.3))
                });
                open = again.collect();
                own = Some(f);
                continue;
            }
            let field = own.as_ref().unwrap_or(field);
            // whether a turn may be made here, asked at the first turn
            let mut may_turn: Option<bool> = None;
            for nd in 0..6u8 {
                if d != NONE && nd == (d ^ 1) {
                    continue;
                }
                let turn = d != NONE && nd != d;
                if turn && (q < if first { tq } else { full } || !lies(nd)) {
                    continue;
                }
                if self.barred.contains(&(n, nd)) {
                    continue;
                }
                let Some(m) = self.lat.step(n, nd) else {
                    continue;
                };
                let nfirst = first && !turn;
                let cost = if nfirst { self.at_port(n, nd, c0) } else { self.ahead(n, nd) };
                if cost.is_infinite() {
                    continue;
                }
                let a = self.lat.at(n);
                // a node let inside a main's envelope by `join_ahead` may only go on into the join
                if turn && (self.marks[n as usize] >> RISE) & OWN != 0 {
                    let lift = if nd < 4 { lane.lift } else { lane.clearance };
                    if !*may_turn.get_or_insert_with(|| self.clear_of_tree(a, a, None, (lane.clearance, lift))) {
                        continue;
                    }
                }
                let l = (self.lat.at(m) - a).len();
                let nl = if turn || d == NONE { l } else { seen.leg[s as usize] + l };
                let nq = qof(nl) as usize;
                let ng = g + cost + if turn { r.bend_cost } else { 0.0 };
                let nh = match nd {
                    4.. if !turn && d != NONE => h,
                    4.. if turn && r.lie_flat => risen(nd, d / 2),
                    _ => nd,
                };
                let row = seen.block(m, nfirst) + nh as usize * QUARTERS;
                // a way no dearer with as much straight behind does all this one could
                if seen.g[row + nq..row + QUARTERS].iter().any(|o| *o <= ng + 1e-12) {
                    continue;
                }
                let h = field.rest(m, nd, front, r.bend_cost);
                if h.is_infinite() {
                    continue;
                }
                let ns = row + nq;
                seen.g[ns] = ng;
                seen.leg[ns] = nl;
                seen.from[ns] = s;
                open.push(Open(even(ng + h), nd, ng, ns as u32));
            }
        }
        self.tried.0 += expanded;
        if let Some(f) = own {
            self.used = f;
        }
        way
    }

    /// The edges, both ways, where a path comes back into a straight of its own it is past.
    pub(super) fn in_itself(&self, pts: &[V3]) -> Vec<(u32, u8)> {
        let near = (2.0 * self.lane.clearance).min(self.lane.min_leg) - 1e-6;
        let level = |w: &[V3]| (w[0].z - w[1].z).abs() < 1e-9;
        let legs = clean(pts);
        let meet = |a: &[V3], b: &[V3]| {
            let over = level(a) && level(b) && (a[0].z - b[0].z).abs() >= 2.0 * self.lane.lift - 1e-6;
            !over && seg_seg_dist(a[0], a[1], b[0], b[1]) < near
        };
        let mut out = vec![];
        for (j, b) in legs.windows(2).enumerate().skip(3) {
            for a in legs.windows(2).take(j - 2).filter(|a| meet(a, b)) {
                for w in pts.windows(2).filter(|w| seg_seg_dist(w[0], w[0], b[0], b[1]) < 1e-9 && seg_seg_dist(w[1], w[1], b[0], b[1]) < 1e-9 && meet(a, w)) {
                    let (Some(m), Some(n), Some(d)) = (self.lat.node(w[0]), self.lat.node(w[1]), axis_of(w[1] - w[0])) else { continue };
                    out.extend([(m, d), (n, d ^ 1)]);
                }
            }
        }
        out
    }

    /// The field of this very path: its size, its joins, the tree in the way. None when stopped.
    fn own_field(&mut self, (n0, d0): (u32, u8), c0: f64, goal: Option<(u32, Option<u8>)>) -> Option<Field> {
        if c0 != self.lane.clearance {
            // the straight at the port may run where the size searched for does not fit
            for d in (0..6u8).filter(|d| d0 == NONE || *d == d0) {
                let mut n = n0;
                while self.at_port(n, d, c0).is_finite() {
                    match self.lat.step(n, d) {
                        Some(m) => n = m,
                        None => break,
                    }
                }
            }
        }
        let mut f = std::mem::take(&mut self.used);
        f.clear(self.lat.nodes());
        match goal {
            Some((n, arrive)) => self.goal_at(&mut f, true, n, into_port(arrive)),
            None => {
                for i in 0..self.join_nodes.len() {
                    let n = self.join_nodes[i];
                    self.goal_at(&mut f, true, n, off_axis(self.joins[n as usize].axis));
                }
            }
        }
        let more = 2.0 * (self.rules.bend_cost + self.lane.min_leg);
        self.grow(&mut f, true, (n0, d0), more, &mut |_| true).then_some(f)
    }
}

/// The directions a run may arrive in at a straight part along `axis`.
fn off_axis(axis: u8) -> u8 {
    0b11_1111 & !(0b11 << (axis * 2))
}

/// The directions a run may arrive in at the escape of a port it enters along `arrive`.
fn into_port(arrive: Option<u8>) -> u8 {
    match arrive {
        Some(a) => 0b11_1111 & !(1 << (a ^ 1)),
        None => 0b111_1111,
    }
}

fn body_of(bit: u8, r: &Routed, pad: f64) -> Body {
    let c = r.clearance.max(r.lift) + pad;
    let lo = v3(r.a.x.min(r.b.x) - c, r.a.y.min(r.b.y) - c, r.a.z.min(r.b.z) - c);
    let hi = v3(r.a.x.max(r.b.x) + c, r.a.y.max(r.b.y) + c, r.a.z.max(r.b.z) + c);
    (bit, lo, hi)
}
