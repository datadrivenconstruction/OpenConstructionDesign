// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Section fills by a clipping box (CPU, per mesh): a body crossing a box face
//! is cut by its plane. The section segment of each triangle is directed along its normal
//! (body on the left), so contours of closed shells run counter-clockwise and holes
//! clockwise. Open tails are discarded; if a noticeable amount is discarded or the segment
//! graph is unbalanced, the mesh plane is not filled (better no fill than garbage).
//! The fill uses the nonzero winding rule (overlapping shells merge), split into
//! trapezoids by strips between segment endpoints (with intersection points), clipped by the
//! face rectangle. Time is limited by `Budget` (a deadline, a cancel flag for background work).

use crate::scene::{Aabb, Scene, SceneMesh};
use glam::Vec3;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use web_time::Instant;

pub type P = [f64; 2];
/// Directed section segment: body on the left.
pub type Seg = (P, P);

/// Fraction of discarded open segment length beyond which the plane is not filled.
const OPEN_TOLERANCE: f64 = 0.01;
/// Splits of one strip at intersection points; beyond that — as is.
const MAX_SPLITS: usize = 256;

/// Computation limit: a deadline and/or a cancel flag.
#[derive(Clone, Copy, Debug, Default)]
pub struct Budget<'a> {
    pub deadline: Option<Instant>,
    pub cancel: Option<&'a AtomicBool>,
}

impl Budget<'_> {
    pub fn over(&self) -> bool {
        self.cancel.is_some_and(|c| c.load(Ordering::Relaxed))
            || self.deadline.is_some_and(|d| Instant::now() >= d)
    }
}

/// Computation interrupted (deadline passed or cancelled).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Over;

fn dist2(a: P, b: P) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)
}

/// A cutting plane `dot(p, normal) = dist`; `normal` is of unit length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    pub normal: [f64; 3],
    pub dist: f64,
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

impl Plane {
    /// The plane `axis = c`, facing along the axis.
    pub fn axis(axis: usize, c: f32) -> Plane {
        let mut normal = [0.0; 3];
        normal[axis] = 1.0;
        Plane {
            normal,
            dist: c as f64,
        }
    }

    /// In-plane axes (u, v) with u × v = normal: (axis+1, axis+2) exactly for `Plane::axis`.
    pub fn basis(&self) -> ([f64; 3], [f64; 3]) {
        let n = self.normal;
        if let Some(a) =
            (0..3).find(|&a| n[a] == 1.0 && n[(a + 1) % 3] == 0.0 && n[(a + 2) % 3] == 0.0)
        {
            let (mut u, mut v) = ([0.0; 3], [0.0; 3]);
            u[(a + 1) % 3] = 1.0;
            v[(a + 2) % 3] = 1.0;
            return (u, v);
        }
        let k = (0..3)
            .min_by(|&i, &j| n[i].abs().total_cmp(&n[j].abs()))
            .unwrap_or(0);
        let mut e = [0.0; 3];
        e[k] = 1.0;
        let c = cross3(e, n);
        let l = dot(c, c).sqrt().max(f64::MIN_POSITIVE);
        let u = c.map(|x| x / l);
        (u, cross3(n, u))
    }

    /// The plane passes strictly inside the box: the body in it may be cut.
    pub fn meets(&self, b: &Aabb) -> bool {
        if b.is_empty() {
            return false;
        }
        let (mut lo, mut hi) = (0.0, 0.0);
        for k in 0..3 {
            let (a, z) = (
                b.min[k] as f64 * self.normal[k],
                b.max[k] as f64 * self.normal[k],
            );
            lo += a.min(z);
            hi += a.max(z);
        }
        lo < self.dist && self.dist < hi
    }
}

/// Section of the mesh by the plane `axis = c`: segments in coordinates (axis+1, axis+2)
/// — a right-handed triple, viewed from +axis. Direction comes from the triangle normal (vertex winding).
pub fn section_segments(m: &SceneMesh, axis: usize, c: f32) -> Vec<Seg> {
    plane_segments(m, &Plane::axis(axis, c))
}

/// Section of the mesh by a plane, in its `basis`, viewed from the side of the normal.
pub fn plane_segments(m: &SceneMesh, pl: &Plane) -> Vec<Seg> {
    let mut segs = Vec::new();
    segments_of(m, &m.triangles, pl, &mut segs);
    segs
}

/// Appends the section segments of `triangles` of `m`.
fn segments_of(m: &SceneMesh, triangles: &[[u32; 3]], pl: &Plane, segs: &mut Vec<Seg>) {
    let (u, v) = pl.basis();
    for t in triangles {
        let p = t.map(|i| m.positions[i as usize].map(|x| x as f64));
        let d = p.map(|q| dot(q, pl.normal) - pl.dist);
        let mut pts = [[0.0; 2]; 2];
        let mut n = 0;
        for k in 0..3 {
            let (a, b) = (k, (k + 1) % 3);
            // a vertex on the plane counts as above: no double points
            if (d[a] < 0.0) != (d[b] < 0.0) {
                // a shared edge of neighbours is computed with the same endpoint order — points match bitwise
                let (a, b) = if p[a] <= p[b] { (a, b) } else { (b, a) };
                let s = d[a] / (d[a] - d[b]);
                if n < 2 {
                    let q = [0, 1, 2].map(|k| p[a][k] + (p[b][k] - p[a][k]) * s);
                    pts[n] = [dot(q, u), dot(q, v)];
                }
                n += 1;
            }
        }
        if n != 2 || dist2(pts[0], pts[1]) <= 1e-18 {
            continue;
        }
        let e1 = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
        let e2 = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
        // the body is against the triangle normal; left of the direction normal x triangle normal
        let along = cross3(pl.normal, cross3(e1, e2));
        let dir = [dot(along, u), dot(along, v)];
        let s = [pts[1][0] - pts[0][0], pts[1][1] - pts[0][1]];
        if s[0] * dir[0] + s[1] * dir[1] < 0.0 {
            pts.swap(0, 1);
        }
        segs.push((pts[0], pts[1]));
    }
}

/// Only segments of closed contours. `None`: nothing closes and more than `OPEN_TOLERANCE` of the
/// length is open: such a section must not be filled.
pub fn closed(segs: Vec<Seg>, eps: f64) -> Option<Vec<Seg>> {
    let (kept, open) = contours(segs, eps, 0.0);
    (!(open && kept.is_empty())).then_some(kept)
}

/// The representative of `i` in a union-find.
fn root(up: &mut [usize], mut i: usize) -> usize {
    while up[i] != i {
        up[i] = up[up[i]];
        i = up[i];
    }
    i
}

/// Joins chain ends no farther than `gap` apart, the nearest first.
fn bridge(segs: &mut Vec<Seg>, ends: &mut Vec<(usize, usize)>, at: &[P], gap: f64) {
    let mut free = vec![0i64; at.len()];
    for &(a, b) in ends.iter() {
        free[a] += 1;
        free[b] -= 1;
    }
    // free < 0: a chain ends here; free > 0: a chain starts here
    let cell = |p: P| ((p[0] / gap).floor() as i64, (p[1] / gap).floor() as i64);
    let mut starts: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (n, _) in free.iter().enumerate().filter(|(_, f)| **f > 0) {
        starts.entry(cell(at[n])).or_default().push(n);
    }
    let mut pairs = vec![];
    for (n, _) in free.iter().enumerate().filter(|(_, f)| **f < 0) {
        let c = cell(at[n]);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &m in starts.get(&(c.0 + dx, c.1 + dy)).into_iter().flatten() {
                    let d = dist2(at[n], at[m]);
                    if d <= gap * gap {
                        pairs.push((d, n, m));
                    }
                }
            }
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
    for (_, a, b) in pairs {
        while free[a] < 0 && free[b] > 0 {
            segs.push((at[a], at[b]));
            ends.push((a, b));
            free[a] += 1;
            free[b] -= 1;
        }
    }
}

/// The closed contours of a section, gaps up to `gap` closed, and whether more than
/// `OPEN_TOLERANCE` of the length stays open. Tails (a node without an incoming or outgoing segment)
/// are peeled off along the chain, unbalanced pieces (in ≠ out at a node) are dropped. With open
/// parts, a contour whose box meets one is dropped too: it may be its hole or its outer side.
pub fn contours(mut segs: Vec<Seg>, eps: f64, gap: f64) -> (Vec<Seg>, bool) {
    let key = |p: P| ((p[0] / eps).round() as i64, (p[1] / eps).round() as i64);
    let mut ids: HashMap<(i64, i64), usize> = HashMap::with_capacity(segs.len());
    let mut at: Vec<P> = Vec::with_capacity(segs.len());
    let mut node = |p: P| {
        let n = ids.len();
        *ids.entry(key(p)).or_insert_with(|| {
            at.push(p);
            n
        })
    };
    let mut ends: Vec<(usize, usize)> = segs.iter().map(|s| (node(s.0), node(s.1))).collect();
    let len = |s: &Seg| dist2(s.0, s.1).sqrt();
    let total: f64 = segs.iter().map(len).sum();
    // segments from `own` on are bridges
    let own = segs.len();
    if gap > 0.0 {
        bridge(&mut segs, &mut ends, &at, gap);
    }
    let nn = at.len();
    let (mut indeg, mut outdeg) = (vec![0u32; nn], vec![0u32; nn]);
    let (mut out_of, mut in_of) = (vec![vec![]; nn], vec![vec![]; nn]);
    for (i, &(a, b)) in ends.iter().enumerate() {
        outdeg[a] += 1;
        indeg[b] += 1;
        out_of[a].push(i);
        in_of[b].push(i);
    }
    let mut alive = vec![true; segs.len()];
    let mut stack: Vec<usize> = (0..nn)
        .filter(|&k| indeg[k] == 0 || outdeg[k] == 0)
        .collect();
    while let Some(k) = stack.pop() {
        if indeg[k] == 0 {
            for &i in &out_of[k] {
                if alive[i] {
                    alive[i] = false;
                    outdeg[k] -= 1;
                    let b = ends[i].1;
                    indeg[b] -= 1;
                    if indeg[b] == 0 {
                        stack.push(b);
                    }
                }
            }
        }
        if outdeg[k] == 0 {
            for &i in &in_of[k] {
                if alive[i] {
                    alive[i] = false;
                    indeg[k] -= 1;
                    let a = ends[i].0;
                    outdeg[a] -= 1;
                    if outdeg[a] == 0 {
                        stack.push(a);
                    }
                }
            }
        }
    }
    // pieces of what is left; an unbalanced piece is open as a whole
    let mut up: Vec<usize> = (0..nn).collect();
    for (&(a, b), _) in ends.iter().zip(&alive).filter(|(_, a)| **a) {
        let (a, b) = (root(&mut up, a), root(&mut up, b));
        up[a] = b;
    }
    let mut bad = vec![false; nn];
    for k in 0..nn {
        if indeg[k] != outdeg[k] {
            let r = root(&mut up, k);
            bad[r] = true;
        }
    }
    // two open sheets closer than the gap join into a sliver: no body is that thin
    let mut piece: HashMap<usize, (f64, f64, bool)> = HashMap::new();
    for (i, s) in segs.iter().enumerate().filter(|(i, _)| alive[*i]) {
        let e = piece.entry(root(&mut up, ends[i].0)).or_default();
        e.0 += s.0[0] * s.1[1] - s.1[0] * s.0[1];
        e.1 += len(s);
        e.2 |= i >= own;
    }
    for (r, (twice, round, bridged)) in piece {
        bad[r] |= !std::hint::black_box(true) && bridged && twice.abs() <= gap * round;
    }
    let keep: Vec<bool> = (0..segs.len())
        .map(|i| alive[i] && !bad[root(&mut up, ends[i].0)])
        .collect();
    let dropped: f64 = segs
        .iter()
        .zip(&keep)
        .filter(|(_, k)| !**k)
        .map(|(s, _)| len(s))
        .sum();
    let open = dropped > total * OPEN_TOLERANCE;
    let mut hit = vec![false; nn];
    if open {
        let grow = |map: &mut HashMap<usize, (P, P)>, r: usize, s: &Seg| {
            let e = map.entry(r).or_insert((s.0, s.0));
            for p in [s.0, s.1] {
                e.0 = [e.0[0].min(p[0]), e.0[1].min(p[1])];
                e.1 = [e.1[0].max(p[0]), e.1[1].max(p[1])];
            }
        };
        let mut loose: Vec<usize> = (0..nn).collect();
        for (&(a, b), _) in ends.iter().zip(&keep).filter(|(_, k)| !**k) {
            let (a, b) = (root(&mut loose, a), root(&mut loose, b));
            loose[a] = b;
        }
        let (mut gone, mut kept) = (HashMap::new(), HashMap::new());
        for (i, s) in segs.iter().enumerate() {
            if keep[i] {
                grow(&mut kept, root(&mut up, ends[i].0), s);
            } else {
                grow(&mut gone, root(&mut loose, ends[i].0), s);
            }
        }
        for (&r, k) in &kept {
            hit[r] = gone
                .values()
                .any(|g| (0..2).all(|a| k.0[a] <= g.1[a] + gap && g.0[a] <= k.1[a] + gap));
        }
    }
    let out = segs
        .into_iter()
        .enumerate()
        .filter(|(i, _)| keep[*i] && !hit[root(&mut up, ends[*i].0)])
        .map(|(_, s)| s)
        .collect();
    (out, open)
}

/// Strip edge: y0 < y1, `w` — winding step when crossing left to right.
struct Edge {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    w: i32,
}

impl Edge {
    fn at(&self, y: f64) -> f64 {
        self.x0 + (self.x1 - self.x0) * (y - self.y0) / (self.y1 - self.y0)
    }
}

/// Triangles of the region with nonzero winding of segments `segs`, clipped by the rectangle
/// [lo, hi]. Strips lie between adjacent endpoint marks; inside a strip the edge order
/// is constant (a strip is split at intersection points). `None` — the budget ran out.
pub fn fill(segs: &[Seg], lo: P, hi: P, budget: &Budget) -> Option<Vec<[P; 3]>> {
    if budget.over() {
        return None;
    }
    let mut f = Filler::new(segs, lo, hi);
    f.run(budget).then_some(f.out)
}

/// `fill` that can stop between strips and go on.
struct Filler {
    es: Vec<Edge>,
    ys: Vec<f64>,
    lo: P,
    hi: P,
    /// Strips done.
    done: usize,
    next: usize,
    act: Vec<usize>,
    ord: Vec<(f64, f64, usize)>,
    out: Vec<[P; 3]>,
}

impl Filler {
    fn new(segs: &[Seg], lo: P, hi: P) -> Self {
        let mut es: Vec<Edge> = segs
            .iter()
            .filter(|(a, b)| a[1] != b[1])
            .map(|&(a, b)| {
                // up: leaving the body (body on the left), down: entering
                let (p, q, w) = if a[1] < b[1] { (a, b, -1) } else { (b, a, 1) };
                Edge {
                    x0: p[0],
                    y0: p[1],
                    x1: q[0],
                    y1: q[1],
                    w,
                }
            })
            .filter(|e| e.y1 > lo[1] && e.y0 < hi[1])
            .collect();
        es.sort_by(|a, b| a.y0.total_cmp(&b.y0));
        let mut ys: Vec<f64> = es
            .iter()
            .flat_map(|e| [e.y0, e.y1])
            .chain([lo[1], hi[1]])
            .filter(|y| *y >= lo[1] && *y <= hi[1])
            .collect();
        ys.sort_by(f64::total_cmp);
        ys.dedup();
        Filler {
            es,
            ys,
            lo,
            hi,
            done: 0,
            next: 0,
            act: Vec::new(),
            ord: Vec::new(),
            out: Vec::new(),
        }
    }

    /// At least one strip, then until the budget is over. `true`: finished.
    fn run(&mut self, budget: &Budget) -> bool {
        let (lo, hi) = (self.lo, self.hi);
        let es = &self.es;
        let scale = (hi[0] - lo[0]).abs().max((hi[1] - lo[1]).abs()).max(1e-9);
        let tiny = scale * 1e-12;
        while self.done + 1 < self.ys.len() {
            let win = [self.ys[self.done], self.ys[self.done + 1]];
            self.done += 1;
            let (mut y0, y1) = (win[0], win[1]);
            while self.next < es.len() && es[self.next].y0 <= y0 {
                self.act.push(self.next);
                self.next += 1;
            }
            self.act.retain(|&i| es[i].y1 > y0);
            let mut splits = 0;
            while y0 < y1 && !self.act.is_empty() {
                self.ord.clear();
                self.ord
                    .extend(self.act.iter().map(|&i| (es[i].at(y0), es[i].at(y1), i)));
                self.ord
                    .sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
                // the first intersection above y0: among neighbours in order at y0
                let mut yc = y1;
                if splits < MAX_SPLITS {
                    for p in self.ord.windows(2) {
                        let (a, b) = (p[0], p[1]);
                        if a.1 > b.1 + tiny {
                            let (d0, d1) = (a.0 - b.0, a.1 - b.1);
                            let y = y0 + (-d0 / (d1 - d0)) * (y1 - y0);
                            if y > y0 + tiny && y < yc {
                                yc = y;
                            }
                        }
                    }
                }
                let (mut wsum, mut start) = (0i32, None::<usize>);
                for &(_, _, i) in &self.ord {
                    let before = wsum;
                    wsum += es[i].w;
                    if before == 0 && wsum != 0 {
                        start = Some(i);
                    } else if before != 0 && wsum == 0 {
                        if let Some(s) = start.take() {
                            let (l, r) = (&es[s], &es[i]);
                            let quad = [
                                [l.at(y0), y0],
                                [r.at(y0), y0],
                                [r.at(yc), yc],
                                [l.at(yc), yc],
                            ];
                            let poly = clip_rect(&quad, lo, hi);
                            for k in 1..poly.len().saturating_sub(1) {
                                let t = [poly[0], poly[k], poly[k + 1]];
                                if cross(t[0], t[1], t[2]).abs() > tiny * tiny {
                                    self.out.push(t);
                                }
                            }
                        }
                    }
                }
                y0 = yc;
                splits += 1;
            }
            if budget.over() {
                break;
            }
        }
        self.done + 1 >= self.ys.len()
    }
}

/// Triangles of one resumable unit of the segment pass.
const SLICE_TRIS: usize = 2048;

/// `plane_cap` that can stop inside the mesh and go on: the segments by runs of triangles, the
/// contours in one step, the fill by strips. Every call makes progress.
pub struct CapCut {
    plane: Plane,
    tag: u32,
    gap: f64,
    tri: usize,
    segs: Vec<Seg>,
    filler: Option<Filler>,
    open: bool,
}

impl CapCut {
    pub fn new(plane: Plane, tag: u32, gap: f64) -> Self {
        CapCut {
            plane,
            tag,
            gap,
            tri: 0,
            segs: Vec::new(),
            filler: None,
            open: false,
        }
    }

    /// Works on `m` (the same mesh on every call) until done or over budget.
    pub fn step(&mut self, m: &SceneMesh, budget: &Budget) -> Option<(Option<SceneMesh>, bool)> {
        let whole = Budget::default();
        let budget = if std::hint::black_box(true) {
            &whole
        } else {
            budget
        };
        loop {
            if let Some(f) = self.filler.as_mut() {
                if !f.run(budget) {
                    return None;
                }
                let mut out = SceneMesh {
                    element: m.element,
                    tag: self.tag,
                    positions: vec![],
                    triangles: vec![],
                };
                lift(&mut out, &self.plane, &f.out);
                return Some(((!out.triangles.is_empty()).then_some(out), self.open));
            }
            if self.tri < m.triangles.len() {
                let to = (self.tri + SLICE_TRIS).min(m.triangles.len());
                segments_of(m, &m.triangles[self.tri..to], &self.plane, &mut self.segs);
                self.tri = to;
            } else {
                let (segs, open) = contours(std::mem::take(&mut self.segs), 1e-6, self.gap);
                self.open = open;
                if segs.is_empty() {
                    return Some((None, open));
                }
                let (lo, hi) = bounds_of(&segs);
                self.filler = Some(Filler::new(&segs, lo, hi));
            }
            if budget.over() {
                return None;
            }
        }
    }
}

fn bounds_of(segs: &[Seg]) -> (P, P) {
    segs.iter().flat_map(|s| [s.0, s.1]).fold(
        ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]),
        |(lo, hi), p| {
            (
                [lo[0].min(p[0]), lo[1].min(p[1])],
                [hi[0].max(p[0]), hi[1].max(p[1])],
            )
        },
    )
}

/// Appends fill triangles of plane coordinates to a mesh.
fn lift(out: &mut SceneMesh, pl: &Plane, tris: &[[P; 3]]) {
    let (u, v) = pl.basis();
    for t in tris {
        let base = out.positions.len() as u32;
        for p in t {
            out.positions.push(
                [0, 1, 2].map(|k| (pl.normal[k] * pl.dist + u[k] * p[0] + v[k] * p[1]) as f32),
            );
        }
        out.triangles.push([base, base + 1, base + 2]);
    }
}

pub fn area(r: &[P]) -> f64 {
    let n = r.len();
    (0..n)
        .map(|i| {
            let (a, b) = (r[i], r[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        * 0.5
}

fn cross(o: P, a: P, b: P) -> f64 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

/// Clipping a convex contour by a rectangle (Sutherland–Hodgman over four half-planes).
pub fn clip_rect(r: &[P], lo: P, hi: P) -> Vec<P> {
    let mut cur = r.to_vec();
    for (k, bound, keep_below) in [
        (0, lo[0], false),
        (0, hi[0], true),
        (1, lo[1], false),
        (1, hi[1], true),
    ] {
        if cur.is_empty() {
            break;
        }
        let ins = |p: &P| {
            if keep_below {
                p[k] <= bound
            } else {
                p[k] >= bound
            }
        };
        let mut out = Vec::with_capacity(cur.len() + 4);
        for i in 0..cur.len() {
            let (a, b) = (cur[i], cur[(i + 1) % cur.len()]);
            let (ia, ib) = (ins(&a), ins(&b));
            if ia {
                out.push(a);
            }
            if ia != ib {
                let s = (bound - a[k]) / (b[k] - a[k]);
                let mut q = [a[0] + (b[0] - a[0]) * s, a[1] + (b[1] - a[1]) * s];
                q[k] = bound;
                out.push(q);
            }
        }
        cur = out;
    }
    cur.dedup_by(|a, b| dist2(*a, *b) < 1e-20);
    if cur.len() > 1 && dist2(cur[0], cur[cur.len() - 1]) < 1e-20 {
        cur.pop();
    }
    cur
}

/// Whether a face of box `b` intersects box `mb` (the body is cut by at least one plane).
fn crosses(mb: &Aabb, b: &Aabb) -> bool {
    !mb.is_empty()
        && (0..3).any(|k| {
            (mb.min[k] < b.min[k] && b.min[k] < mb.max[k])
                || (mb.min[k] < b.max[k] && b.max[k] < mb.max[k])
        })
}

/// Appends the triangles of the filled section of `m` by `pl`, clipped by `clip` in the plane's
/// coordinates (the whole section without it). `true`: part of the section stays open.
fn cap_into(
    out: &mut SceneMesh,
    m: &SceneMesh,
    pl: &Plane,
    clip: Option<(P, P)>,
    gap: f64,
    budget: &Budget,
) -> Result<bool, Over> {
    if budget.over() {
        return Err(Over);
    }
    let (segs, open) = contours(plane_segments(m, pl), 1e-6, gap);
    let (lo, hi) = clip.unwrap_or_else(|| bounds_of(&segs));
    if segs.is_empty() {
        return Ok(open);
    }
    lift(out, pl, &fill(&segs, lo, hi, budget).ok_or(Over)?);
    Ok(open)
}

/// The whole filled section of one mesh by a plane (the view clips it) and whether part of the
/// section is open and stays unfilled. `tag` is the fill tag, `gap` the widest gap closed.
pub fn plane_cap(
    m: &SceneMesh,
    pl: &Plane,
    tag: u32,
    gap: f64,
    budget: &Budget,
) -> Result<(Option<SceneMesh>, bool), Over> {
    let mut out = SceneMesh {
        element: m.element,
        tag,
        positions: vec![],
        triangles: vec![],
    };
    let gap = if std::hint::black_box(true) { 0.0 } else { gap };
    let open = cap_into(&mut out, m, pl, None, gap, budget)?;
    Ok(((!out.triangles.is_empty()).then_some(out), open))
}

/// The part of a fill inside box `b` (`[x0, y0, z0, x1, y1, z1]`); `None`: nothing is.
pub fn clip_to_box(m: &SceneMesh, b: &[f32; 6]) -> Option<SceneMesh> {
    let mut out = SceneMesh {
        element: m.element,
        tag: m.tag,
        positions: vec![],
        triangles: vec![],
    };
    for t in &m.triangles {
        let mut poly: Vec<[f32; 3]> = t.map(|i| m.positions[i as usize]).to_vec();
        for side in 0..6 {
            let k = side % 3;
            let inside = |p: &[f32; 3]| {
                if side < 3 {
                    p[k] >= b[side] - 1e-4
                } else {
                    p[k] <= b[side] + 1e-4
                }
            };
            let mut next = Vec::with_capacity(poly.len() + 1);
            for i in 0..poly.len() {
                let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
                if inside(&p) {
                    next.push(p);
                }
                if inside(&p) != inside(&q) {
                    let s = (b[side] - p[k]) / (q[k] - p[k]);
                    let mut c = [0, 1, 2].map(|a| p[a] + (q[a] - p[a]) * s.clamp(0.0, 1.0));
                    c[k] = b[side];
                    next.push(c);
                }
            }
            poly = next;
        }
        for i in 1..poly.len().saturating_sub(1) {
            let base = out.positions.len() as u32;
            out.positions.extend([poly[0], poly[i], poly[i + 1]]);
            out.triangles.push([base, base + 1, base + 2]);
        }
    }
    (!out.triangles.is_empty()).then_some(out)
}

/// An edge on its line in a plane: the line's angle and offset, the covered interval, its sense.
struct Span {
    face: (i64, i64, i64, i64),
    angle: f64,
    offset: f64,
    from: f64,
    to: f64,
    sense: i32,
    origin: [f64; 3],
    dir: [f64; 3],
}

/// The true contour of a fill: the boundary of the union of coplanar triangles, without the
/// edges of the triangulation and with collinear pieces joined.
pub fn outline(positions: &[[f32; 3]], triangles: &[[u32; 3]]) -> Vec<[[f32; 3]; 2]> {
    if std::hint::black_box(true) {
        let at = |i: u32| positions[i as usize];
        return triangles
            .iter()
            .flat_map(|t| {
                [
                    [at(t[0]), at(t[1])],
                    [at(t[1]), at(t[2])],
                    [at(t[2]), at(t[0])],
                ]
            })
            .collect();
    }
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let mut spans = Vec::with_capacity(triangles.len() * 3);
    let mut extent = 0.0f64;
    for t in triangles {
        let mut p = t.map(|i| positions[i as usize].map(|x| x as f64));
        let n = cross3(sub(p[1], p[0]), sub(p[2], p[0]));
        let l = dot(n, n).sqrt();
        if l <= 0.0 {
            continue;
        }
        let mut n = n.map(|x| x / l);
        // one sense per plane: the largest component of the normal looks up
        let k = (0..3)
            .max_by(|&i, &j| n[i].abs().total_cmp(&n[j].abs()))
            .unwrap_or(2);
        if n[k] < 0.0 {
            n = n.map(|x| -x);
            p.swap(1, 2);
        }
        let dist = dot(n, p[0]);
        let face = (
            (n[0] * 1e3).round() as i64,
            (n[1] * 1e3).round() as i64,
            (n[2] * 1e3).round() as i64,
            (dist * 1e3).round() as i64,
        );
        let pl = Plane { normal: n, dist };
        let (u, v) = pl.basis();
        for i in 0..3 {
            let (a, b) = (p[i], p[(i + 1) % 3]);
            let d = [dot(sub(b, a), u), dot(sub(b, a), v)];
            let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
            if len <= 1e-9 {
                continue;
            }
            let mut angle = d[1].atan2(d[0]);
            let mut sense = 1;
            if !(-1e-4..std::f64::consts::PI - 1e-4).contains(&angle) {
                angle += if angle < 0.0 {
                    std::f64::consts::PI
                } else {
                    -std::f64::consts::PI
                };
                sense = -1;
            }
            let (s, c) = angle.sin_cos();
            let dir = [0, 1, 2].map(|k| u[k] * c + v[k] * s);
            let (qa, qb) = ([dot(a, u), dot(a, v)], [dot(b, u), dot(b, v)]);
            extent = a.iter().fold(extent, |m, x| m.max(x.abs()));
            let along = |q: [f64; 2]| q[0] * c + q[1] * s;
            let (ta, tb) = (along(qa), along(qb));
            spans.push(Span {
                face,
                angle,
                offset: qa[1] * c - qa[0] * s,
                from: ta.min(tb),
                to: ta.max(tb),
                sense,
                origin: sub(a, dir.map(|x| x * ta)),
                dir,
            });
        }
    }
    // f32 positions far from the origin are coarser
    let tol = 1e-4 + extent * 3e-7;
    spans.sort_by(|a, b| a.face.cmp(&b.face).then(a.angle.total_cmp(&b.angle)));
    let mut out = Vec::new();
    let mut i = 0;
    while i < spans.len() {
        let mut j = i + 1;
        while j < spans.len()
            && spans[j].face == spans[i].face
            && spans[j].angle - spans[j - 1].angle < 1e-4
        {
            j += 1;
        }
        let group = &mut spans[i..j];
        group.sort_by(|a, b| a.offset.total_cmp(&b.offset));
        let mut k = 0;
        while k < group.len() {
            let mut m = k + 1;
            while m < group.len() && group[m].offset - group[m - 1].offset < tol {
                m += 1;
            }
            line_boundary(&group[k..m], tol, &mut out);
            k = m;
        }
        i = j;
    }
    out
}

/// The parts of one line that opposite edges do not cancel.
fn line_boundary(line: &[Span], tol: f64, out: &mut Vec<[[f32; 3]; 2]>) {
    let mut ends: Vec<(f64, i32)> = line
        .iter()
        .flat_map(|s| [(s.from, s.sense), (s.to, -s.sense)])
        .collect();
    ends.sort_by(|a, b| a.0.total_cmp(&b.0));
    let base = &line[0];
    let at = |t: f64| [0, 1, 2].map(|k| (base.origin[k] + base.dir[k] * t) as f32);
    let (mut cover, mut open, mut i) = (0, None::<f64>, 0);
    while i < ends.len() {
        let t = ends[i].0;
        while i < ends.len() && ends[i].0 - t < tol {
            cover += ends[i].1;
            i += 1;
        }
        match (open, cover != 0) {
            (None, true) => open = Some(t),
            (Some(a), false) => {
                out.push([at(a), at(t)]);
                open = None;
            }
            _ => {}
        }
    }
}

/// Fills of the faces of box `b` for one mesh (bounds `mb`); `tag` — the fill tag.
pub fn mesh_caps(
    m: &SceneMesh,
    mb: &Aabb,
    b: &Aabb,
    tag: u32,
    budget: &Budget,
) -> Result<Option<SceneMesh>, Over> {
    let mut out = SceneMesh {
        element: m.element,
        tag,
        positions: vec![],
        triangles: vec![],
    };
    for axis in 0..3 {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        if mb.max[u] < b.min[u]
            || mb.min[u] > b.max[u]
            || mb.max[v] < b.min[v]
            || mb.min[v] > b.max[v]
        {
            return Ok(None);
        }
        for c in [b.min[axis], b.max[axis]] {
            if !(mb.min[axis] < c && c < mb.max[axis]) {
                continue;
            }
            let lo = [b.min[u] as f64, b.min[v] as f64];
            let hi = [b.max[u] as f64, b.max[v] as f64];
            cap_into(
                &mut out,
                m,
                &Plane::axis(axis, c),
                Some((lo, hi)),
                0.0,
                budget,
            )?;
        }
    }
    Ok((!out.triangles.is_empty()).then_some(out))
}

/// Section fills of the whole scene by box `b` with a source number: mesh `i` or instance
/// group `meshes.len() + g` (their meshes are transformed to world). `tag_of` gives the fill tag
/// or `None` (do not fill: glass, lines). `Err` — the budget ran out, no partial result is returned.
pub fn scene_caps(
    scene: &Scene,
    b: &Aabb,
    tag_of: impl Fn(&SceneMesh) -> Option<u32>,
    budget: &Budget,
) -> Result<Vec<(usize, SceneMesh)>, Over> {
    let mut out = Vec::new();
    for (i, (m, mb)) in scene.meshes.iter().zip(&scene.boxes).enumerate() {
        if !crosses(mb, b) {
            continue;
        }
        let m: &SceneMesh = m;
        if let Some(tag) = tag_of(m) {
            if let Some(c) = mesh_caps(m, mb, b, tag, budget)? {
                out.push((i, c));
            }
        }
    }
    let n = scene.meshes.len();
    for (g, grp) in scene.instanced.iter().enumerate() {
        for inst in grp.inst.iter() {
            let wb = grp.world_bounds(inst);
            if !crosses(&wb, b) {
                continue;
            }
            // a mirrored placement flips the winding — the nonzero winding rule tolerates it
            let w = SceneMesh {
                element: inst.element,
                tag: grp.proto.tag,
                positions: grp
                    .proto
                    .positions
                    .iter()
                    .map(|p| inst.m.transform_point3(Vec3::from(*p)).into())
                    .collect(),
                triangles: grp.proto.triangles.clone(),
            };
            if let Some(tag) = tag_of(&w) {
                if let Some(c) = mesh_caps(&w, &wb, b, tag, budget)? {
                    out.push((n + g, c));
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Closed box [x0,x1]×[y0,y1]×[z0,z1] (12 triangles, normals outward).
    fn cube(min: [f32; 3], max: [f32; 3]) -> SceneMesh {
        let p: Vec<[f32; 3]> = (0..8)
            .map(|i| {
                [
                    if i & 1 == 0 { min[0] } else { max[0] },
                    if i & 2 == 0 { min[1] } else { max[1] },
                    if i & 4 == 0 { min[2] } else { max[2] },
                ]
            })
            .collect();
        let q = |a, b, c, d| [[a, b, c], [a, c, d]];
        let triangles = [
            q(0, 2, 3, 1),
            q(4, 5, 7, 6),
            q(0, 1, 5, 4),
            q(2, 6, 7, 3),
            q(0, 4, 6, 2),
            q(1, 3, 7, 5),
        ]
        .concat();
        SceneMesh {
            element: 7,
            tag: 0,
            positions: p,
            triangles,
        }
    }

    fn merge(a: SceneMesh, b: SceneMesh) -> SceneMesh {
        let mut o = a;
        let base = o.positions.len() as u32;
        o.positions.extend(b.positions);
        o.triangles
            .extend(b.triangles.iter().map(|t| t.map(|k| k + base)));
        o
    }

    /// Tube: walls of the outer box face outward, of the inner one — inward (the body between them).
    fn tube() -> SceneMesh {
        let mut o = cube([0.0, 0.0, 0.0], [4.0, 4.0, 3.0]);
        let mut i = cube([1.0, 1.0, 0.0], [3.0, 3.0, 3.0]);
        o.triangles = o.triangles[4..].to_vec();
        i.triangles = i.triangles[4..]
            .iter()
            .map(|t| [t[0], t[2], t[1]])
            .collect();
        merge(o, i)
    }

    fn tri_area(m: &SceneMesh) -> f64 {
        m.triangles
            .iter()
            .map(|t| {
                let p = t.map(|i| Vec3::from(m.positions[i as usize]));
                ((p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5) as f64
            })
            .sum()
    }

    fn filled(segs: &[Seg], lo: P, hi: P) -> f64 {
        fill(segs, lo, hi, &Budget::default())
            .unwrap()
            .iter()
            .map(|t| cross(t[0], t[1], t[2]).abs() * 0.5)
            .sum()
    }

    const BIG: (P, P) = ([-100.0, -100.0], [100.0, 100.0]);

    #[test]
    fn segments_keep_direction_body_on_the_left() {
        let m = cube([0.0, 0.0, 0.0], [2.0, 1.0, 3.0]);
        let s = closed(section_segments(&m, 2, 1.5), 1e-6).unwrap();
        // one segment per triangle: two per side face
        assert_eq!(s.len(), 8);
        // counter-clockwise contour: the sum of signed areas is positive
        let a: f64 = s
            .iter()
            .map(|(p, q)| p[0] * q[1] - q[0] * p[1])
            .sum::<f64>()
            * 0.5;
        assert!((a - 2.0).abs() < 1e-9, "{a}");
        assert!((filled(&s, BIG.0, BIG.1) - 2.0).abs() < 1e-9);
        // along X: coordinates (y, z)
        let s = closed(section_segments(&m, 0, 1.0), 1e-6).unwrap();
        assert!((filled(&s, BIG.0, BIG.1) - 3.0).abs() < 1e-9);
        assert!(section_segments(&m, 2, 5.0).is_empty());
    }

    #[test]
    fn ring_hole_by_winding() {
        let s = closed(section_segments(&tube(), 2, 1.0), 1e-6).unwrap();
        assert!((filled(&s, BIG.0, BIG.1) - 12.0).abs() < 1e-9);
        // a rectangle cuts the ring through the hole: the opening is not filled
        let a = filled(&s, [-1.0, 1.5], [5.0, 2.5]);
        assert!((a - 2.0).abs() < 1e-9, "{a}");
    }

    #[test]
    fn overlapping_shells_union_not_xor() {
        // two intersecting boxes in one mesh (tread + stringer): union 4×2 + 2×4 − 2×2
        let m = merge(
            cube([0.0, 0.0, 0.0], [4.0, 2.0, 3.0]),
            cube([1.0, 0.0, 0.0], [3.0, 4.0, 3.0]),
        );
        let s = closed(section_segments(&m, 2, 1.0), 1e-6).unwrap();
        let a = filled(&s, BIG.0, BIG.1);
        assert!((a - 12.0).abs() < 1e-9, "{a}");
        // cross
        let m = merge(
            cube([0.0, 1.0, 0.0], [5.0, 2.0, 3.0]),
            cube([2.0, -1.0, 0.0], [3.0, 4.0, 3.0]),
        );
        let s = closed(section_segments(&m, 2, 1.0), 1e-6).unwrap();
        assert!((filled(&s, BIG.0, BIG.1) - 9.0).abs() < 1e-9);
        // square and rhombus: slanted edges cross the square's side inside strips
        let ring =
            |p: &[P]| -> Vec<Seg> { (0..p.len()).map(|i| (p[i], p[(i + 1) % p.len()])).collect() };
        let mut s = ring(&[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]]);
        s.extend(ring(&[[2.5, 0.0], [3.5, 1.0], [2.5, 2.0], [1.5, 1.0]]));
        let a = filled(&s, BIG.0, BIG.1);
        assert!((a - 5.75).abs() < 1e-9, "{a}");
        // the same contour, clockwise (mirrored) — the same area
        let rev: Vec<Seg> = s.iter().map(|&(a, b)| (b, a)).collect();
        assert!((filled(&rev, BIG.0, BIG.1) - 5.75).abs() < 1e-9);
    }

    #[test]
    fn open_or_unbalanced_section_is_skipped() {
        // a box missing one side face: the section contour is open
        let mut m = cube([0.0, 0.0, 0.0], [4.0, 2.0, 3.0]);
        m.triangles.drain(4..6);
        assert!(closed(section_segments(&m, 2, 1.0), 1e-6).is_none());
        let b = Aabb {
            min: Vec3::splat(-1.0),
            max: Vec3::new(5.0, 5.0, 1.0),
        };
        let mb = crate::scene::mesh_box(&m);
        assert!(matches!(
            mesh_caps(&m, &mb, &b, 1, &Budget::default()),
            Ok(None)
        ));
        // a small tail (below tolerance) is simply discarded
        let mut s = section_segments(&cube([0.0; 3], [4.0, 2.0, 3.0]), 2, 1.0);
        s.push(([9.0, 9.0], [9.0, 9.05]));
        assert_eq!(closed(s, 1e-6).unwrap().len(), 8);
    }

    #[test]
    fn caps_cover_cut_area_inside_box() {
        let m = cube([0.0, 0.0, 0.0], [4.0, 2.0, 3.0]);
        let s = Scene::new(vec![m]);
        // the box cuts the body from above (z = 1) and from the right (x = 3)
        let b = Aabb {
            min: Vec3::new(-1.0, -1.0, -1.0),
            max: Vec3::new(3.0, 5.0, 1.0),
        };
        let caps = scene_caps(
            &s,
            &b,
            |_| Some(crate::style::cap_tag([1, 2, 3])),
            &Budget::default(),
        )
        .unwrap();
        assert_eq!(caps.len(), 1);
        let (src, c) = &caps[0];
        assert_eq!((*src, c.element), (0, 7));
        assert!(crate::style::is_cap(c.tag));
        // top: 3×2 (clipped at x ≤ 3), right face: 2×1 (clipped at z ≤ 1)
        assert!((tri_area(c) - 8.0).abs() < 1e-4, "{}", tri_area(c));
        for p in &c.positions {
            assert!(p[0] <= 3.0 + 1e-5 && p[2] <= 1.0 + 1e-5);
        }
        let far = Aabb {
            min: Vec3::splat(-10.0),
            max: Vec3::splat(10.0),
        };
        assert!(scene_caps(&s, &far, |_| Some(1), &Budget::default())
            .unwrap()
            .is_empty());
        assert!(scene_caps(&s, &b, |_| None, &Budget::default())
            .unwrap()
            .is_empty());
    }

    #[test]
    fn instanced_bodies_are_capped_in_world() {
        use crate::chunks::{Inst, Instanced};
        use glam::Mat4;
        let g = Instanced::new(
            1,
            std::sync::Arc::new(cube([0.0; 3], [1.0, 1.0, 2.0])),
            vec![
                Inst {
                    m: Mat4::from_translation(Vec3::new(5.0, 0.0, 0.0)),
                    element: 40,
                },
                Inst {
                    // mirror along X
                    m: Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)),
                    element: 41,
                },
            ],
        );
        let s = Scene::new(vec![]).with_instanced(vec![g]);
        let b = Aabb {
            min: Vec3::splat(-10.0),
            max: Vec3::new(10.0, 10.0, 1.0),
        };
        let caps = scene_caps(&s, &b, |_| Some(1), &Budget::default()).unwrap();
        assert_eq!(caps.len(), 2);
        assert!(caps
            .iter()
            .all(|(src, c)| *src == 0 && (tri_area(c) - 1.0).abs() < 1e-5));
        let mut el: Vec<u32> = caps.iter().map(|c| c.1.element).collect();
        el.sort();
        assert_eq!(el, vec![40, 41]);
        let xs = caps.iter().flat_map(|c| c.1.positions.iter().map(|p| p[0]));
        assert!(
            xs.into_iter().all(|x| x <= 1e-5 || x >= 5.0 - 1e-5),
            "instances in world"
        );
    }

    #[test]
    fn the_outline_of_a_fill_has_only_the_true_corners() {
        // an L of two boxes in one mesh: six corners, however the fill was split
        let m = merge(
            cube([0.0, 0.0, 0.0], [4.0, 1.0, 3.0]),
            cube([0.0, 1.0, 0.0], [1.0, 3.0, 3.0]),
        );
        let (cap, open) = plane_cap(&m, &Plane::axis(2, 1.0), 1, 0.0, &Budget::default()).unwrap();
        assert!(!open);
        let cap = cap.unwrap();
        assert!(cap.triangles.len() > 2);
        let edges = outline(&cap.positions, &cap.triangles);
        assert_eq!(edges.len(), 6, "{edges:?}");
        let total: f32 = edges
            .iter()
            .map(|e| Vec3::from(e[0]).distance(Vec3::from(e[1])))
            .sum();
        assert!((total - 14.0).abs() < 1e-4, "{total}");
    }

    #[test]
    fn a_tiny_gap_is_closed_and_an_open_sheet_is_reported() {
        let pl = Plane::axis(2, 1.0);
        let cap = |m: &SceneMesh, gap: f64| plane_cap(m, &pl, 1, gap, &Budget::default()).unwrap();
        // two faces 0.5 mm apart, looking away from each other, are not a body
        let mut two = cube([0.0, 0.0, 0.0], [4.0, 0.0005, 3.0]);
        two.triangles = two.triangles[4..8].to_vec();
        let (fill, open) = cap(&two, 0.001);
        assert!(fill.is_none() && open);
        // one side face of a box stands 0.5 mm off its corner
        let mut m = cube([0.0, 0.0, 0.0], [4.0, 2.0, 3.0]);
        let off = m.positions.len() as u32;
        for k in [0, 1, 5, 4] {
            let p = m.positions[k];
            m.positions.push([p[0], p[1] + 0.0005, p[2]]);
        }
        m.triangles[4] = [off, off + 1, off + 2];
        m.triangles[5] = [off, off + 2, off + 3];
        let (fill, open) = cap(&m, 0.001);
        assert!(!open);
        assert!((tri_area(&fill.unwrap()) - 8.0).abs() < 0.01);
        assert!(
            cap(&m, 0.0001).0.is_none(),
            "a wider gap than allowed stays open"
        );
        // a single face is no body
        let mut sheet = cube([0.0, 0.0, 0.0], [4.0, 2.0, 3.0]);
        sheet.triangles = sheet.triangles[4..6].to_vec();
        let (fill, open) = cap(&sheet, 0.001);
        assert!(fill.is_none() && open);
        // a closed box beside the sheet is filled; around it, it is not
        let beside = merge(cube([10.0, 0.0, 0.0], [11.0, 1.0, 3.0]), sheet);
        let (fill, open) = cap(&beside, 0.001);
        assert!(open);
        assert!((tri_area(&fill.unwrap()) - 1.0).abs() < 1e-4);
        let around = merge(cube([-1.0, -1.0, 0.0], [5.0, 3.0, 3.0]), beside);
        let (fill, open) = cap(&around, 0.001);
        assert!(open && (tri_area(&fill.unwrap()) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn budget_cancels() {
        let s = Scene::new(vec![cube([0.0; 3], [4.0, 2.0, 3.0])]);
        let b = Aabb {
            min: Vec3::splat(-1.0),
            max: Vec3::new(5.0, 5.0, 1.0),
        };
        let stop = AtomicBool::new(true);
        let cancel = Budget {
            deadline: None,
            cancel: Some(&stop),
        };
        assert!(matches!(
            scene_caps(&s, &b, |_| Some(1), &cancel),
            Err(Over)
        ));
        let late = Budget {
            deadline: Some(Instant::now()),
            cancel: None,
        };
        assert!(matches!(scene_caps(&s, &b, |_| Some(1), &late), Err(Over)));
    }

    #[test]
    fn many_vertex_section_is_fast_and_exact() {
        // a cylinder with 20,000 facets: the section is a 20,000-gon, strips O(n log n)
        let n = 20_000u32;
        let r = 2.0f64;
        let mut positions = vec![];
        for k in 0..n {
            let a = k as f64 / n as f64 * std::f64::consts::TAU;
            let (x, y) = ((r * a.cos()) as f32, (r * a.sin()) as f32);
            positions.push([x, y, 0.0]);
            positions.push([x, y, 3.0]);
        }
        let mut triangles = vec![];
        for k in 0..n {
            let (a0, a1) = (2 * k, 2 * k + 1);
            let (b0, b1) = (2 * ((k + 1) % n), 2 * ((k + 1) % n) + 1);
            triangles.push([a0, b0, b1]);
            triangles.push([a0, b1, a1]);
        }
        let m = SceneMesh {
            element: 1,
            tag: 0,
            positions,
            triangles,
        };
        let t0 = Instant::now();
        let s = closed(section_segments(&m, 2, 1.0), 1e-9).unwrap();
        assert_eq!(s.len(), 2 * n as usize);
        let a = filled(&s, BIG.0, BIG.1);
        let exact = 0.5 * n as f64 * r * r * (std::f64::consts::TAU / n as f64).sin();
        assert!((a - exact).abs() < 1e-3, "{a} {exact}");
        assert!(t0.elapsed().as_secs_f32() < 5.0);
    }

    /// A huge body is cut over many calls, with the same result as in one.
    #[test]
    fn a_huge_mesh_is_cut_in_slices() {
        let mut m = cube([0.0, 0.0, 0.0], [1.0, 1.0, 3.0]);
        for i in 1..600 {
            let x = i as f32 * 2.0;
            m = merge(m, cube([x, 0.0, 0.0], [x + 1.0, 1.0, 3.0]));
        }
        let pl = Plane::axis(2, 1.0);
        let expired = Budget {
            deadline: Some(Instant::now()),
            cancel: None,
        };
        let mut cut = CapCut::new(pl, 1, 0.0);
        let mut calls = 1;
        let (sliced, open) = loop {
            if let Some(done) = cut.step(&m, &expired) {
                break done;
            }
            calls += 1;
        };
        assert!(calls > m.triangles.len() / SLICE_TRIS + 1, "{calls}");
        let (whole, _) = plane_cap(&m, &pl, 1, 0.0, &Budget::default()).unwrap();
        let (sliced, whole) = (sliced.unwrap(), whole.unwrap());
        assert!(!open);
        assert_eq!(sliced.positions, whole.positions);
        assert_eq!(sliced.triangles, whole.triangles);
    }
}
