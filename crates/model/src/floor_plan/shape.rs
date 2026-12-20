// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! From an outline to wings with one corridor network and rows of rooms beside it.

use super::fm;
use super::geo::*;

/// An inner corner of at least this turn, degrees, splits the outline; flatter ones are facets.
const CORNER: f64 = 14.0;
/// Inner corners flatter than this are split along their bisector: two wings meeting at a knee.
const KNEE: f64 = 65.0;
/// A wing deeper than two rows of this and a corridor gets an inner row between two corridors.
const ROW_DEEP: f64 = 8.0;

/// The outline as the plan uses it: facets, the brief's edge of each, and the frame of a ring sector.
#[derive(Clone, Debug)]
pub struct Outline {
    pub ring: Vec<P>,
    pub edge: Vec<usize>,
    pub arc: Option<ArcBar>,
    /// Where the plan's own frame stands, and the points of `ring` as the brief gives them.
    pub pose: Pose,
    pub real: Vec<P>,
}

/// A frame of the plan's own: its origin, its x axis, and whether y runs to the right of it.
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    o: P,
    u: P,
    mirror: bool,
}

impl Pose {
    const HERE: Pose = Pose { o: (0.0, 0.0), u: (1.0, 0.0), mirror: false };
    pub fn dir(&self, v: P) -> P {
        let y = if self.mirror { -v.1 } else { v.1 };
        (self.u.0 * v.0 - self.u.1 * y, self.u.1 * v.0 + self.u.0 * y)
    }
    fn put(&self, q: P) -> P {
        add(self.o, self.dir(q), 1.0)
    }
    fn own(&self, q: P) -> P {
        let d = sub(q, self.o);
        let y = cross(self.u, d);
        (dot(self.u, d), if self.mirror { -y } else { y })
    }
    pub fn mirrored(&self) -> bool {
        self.mirror
    }
    /// What settles a tie: the place in the plan's own frame, to the centimetre.
    pub fn key(&self, q: P) -> (i64, i64) {
        let p = self.own(q);
        ((p.0 * 100.0).round() as i64, (p.1 * 100.0).round() as i64)
    }
}

impl Outline {
    /// A point of the plan where the building stands; one on the outline stays on the brief's edge.
    pub fn put(&self, q: P) -> P {
        let n = self.ring.len();
        let side = (0..n).find(|i| self.arc.is_none() && on_seg(q, self.ring[*i], self.ring[(i + 1) % n], 1e-5));
        side.map_or_else(
            || self.pose.put(q),
            |i| {
                let (a, b) = (self.ring[i], self.ring[(i + 1) % n]);
                let (c, d) = (self.real[i], self.real[(i + 1) % n]);
                add(c, sub(d, c), (dist(a, q) / dist(a, b).max(1e-9)).min(1.0))
            },
        )
    }

    /// The outline as the brief gives it; `pose` still tells the plan's own frame.
    fn placed(&self) -> Outline {
        let arc = self.arc.clone().map(|a| ArcBar { frame: a.frame.put(&self.pose), ..a });
        Outline { ring: self.real.clone(), edge: self.edge.clone(), arc, pose: self.pose, real: self.real.clone() }
    }
}

impl Frame {
    fn put(self, at: &Pose) -> Frame {
        match self {
            Frame::Line { o, u } => Frame::Line { o: at.put(o), u: at.dir(u) },
            // a ring sector is never mirrored, see `framed`
            Frame::Arc { c, r, a0 } => Frame::Arc { c: at.put(c), r, a0: a0 + fm::atan2(at.u.1, at.u.0) },
        }
    }
}

#[derive(Clone, Debug)]
pub struct ArcBar {
    pub frame: Frame,
    pub len: f64,
    pub depth: f64,
    /// Brief edges at t = -d/2, at the far end, at t = d/2 and at the near end.
    pub edges: [usize; 4],
}

type Corners = (Vec<[f64; 3]>, Vec<usize>);

/// The corners against the clock, with the number of the edge each starts.
fn turned(points: &[[f64; 3]]) -> Corners {
    let mut pts: Vec<[f64; 3]> = points.to_vec();
    let n = pts.len();
    let flat: Vec<P> = pts.iter().map(|p| (p[0], p[1])).collect();
    let mut name: Vec<usize> = (0..n).collect();
    if area(&flat) < 0.0 {
        // reversed, an edge starts at what was its end and keeps its bend
        pts = (0..n).rev().map(|i| [points[i][0], points[i][1], points[(i + n - 1) % n][2]]).collect();
        name = (0..n).rev().map(|i| (i + n - 1) % n).collect();
    }
    (pts, name)
}

/// Points [x, y, bend]: `bend` is how far the edge to the next point bulges outward, metres.
pub fn outline_of(points: &[[f64; 3]]) -> Outline {
    let (pts, name) = turned(points);
    traced(&pts, &name)
}

/// Coordinates nearer than this are one coordinate while the plan is made.
const ALIGN: f64 = 0.03;

/// Coordinates to the centimetre, those almost equal made equal.
fn aligned(v: &mut [f64]) {
    let mut order: Vec<usize> = (0..v.len()).collect();
    order.sort_by(|a, b| v[*a].total_cmp(&v[*b]));
    let mut at = 0;
    while at < order.len() {
        let low = v[order[at]];
        let n = order[at..].iter().take_while(|i| v[**i] - low < ALIGN).count();
        let mean = order[at..at + n].iter().map(|i| v[*i]).sum::<f64>() / n as f64;
        for i in &order[at..at + n] {
            v[*i] = (mean * 100.0).round() / 100.0;
        }
        at += n;
    }
}

/// The outline in a frame that depends on its shape alone: the longest edge on the x axis, the
/// building above it, the first corner and the handedness chosen by the corners that follow. `mark`:
/// what else tells one edge from another. Turned, moved, mirrored or begun at another corner, an
/// outline gets the same plan.
pub fn framed(points: &[[f64; 3]], mark: &dyn Fn(usize) -> f64) -> Outline {
    let (pts, name) = turned(points);
    let n = pts.len();
    let sector = traced(&pts, &name).arc.is_some();
    let bent = pts.iter().any(|p| p[2].abs() >= 1e-6);
    let xy = |p: &[f64; 3]| (p[0], p[1]);
    let long = (0..n).map(|i| dist(xy(&pts[i]), xy(&pts[(i + 1) % n]))).fold(0.0, f64::max);
    let mut best: Option<(Vec<[f64; 4]>, Corners, Pose)> = None;
    for mirror in [false, true] {
        if mirror && sector {
            continue;
        }
        // the other way round, an edge starts at what was its end
        let (p, e): Corners =
            if mirror { (0..n).rev().map(|i| ([pts[i][0], pts[i][1], pts[(i + n - 1) % n][2]], name[(i + n - 1) % n])).unzip() } else { (pts.clone(), name.clone()) };
        for i in 0..n {
            let (a, b) = (xy(&p[i]), xy(&p[(i + 1) % n]));
            if dist(a, b) < long - ALIGN {
                continue;
            }
            let pose = Pose { o: a, u: unit(sub(b, a)), mirror };
            let turn = |j: usize| (i + j) % n;
            let key: Vec<[f64; 4]> = (0..n)
                .map(|j| {
                    let q = pose.own(xy(&p[turn(j)]));
                    [q.0, q.1, p[turn(j)][2], mark(e[turn(j)])]
                })
                .collect();
            // differences below the tolerance are noise of the numbers given
            let less = |k: &Vec<[f64; 4]>| {
                let first = key.iter().flatten().zip(k.iter().flatten()).find(|(x, y)| (**x - **y).abs() > 2.0 * ALIGN);
                first.is_some_and(|(x, y)| x < y)
            };
            if best.as_ref().is_none_or(|b| less(&b.0)) {
                best = Some((key, ((0..n).map(|j| p[turn(j)]).collect(), (0..n).map(|j| e[turn(j)]).collect()), pose));
            }
        }
    }
    let Some((key, (real, name), pose)) = best else { return traced(&pts, &name) };
    let (mut x, mut y): (Vec<f64>, Vec<f64>) = key.iter().map(|k| (k[0], k[1])).unzip();
    if !bent {
        aligned(&mut x);
        aligned(&mut y);
        if (0..n).any(|i| dist((x[i], y[i]), (x[(i + 1) % n], y[(i + 1) % n])) < 0.02) {
            (x, y) = key.iter().map(|k| (k[0], k[1])).unzip();
        }
    }
    let mm = |v: f64| if bent { (v * 1000.0).round() / 1000.0 } else { v };
    let own: Vec<[f64; 3]> = (0..n).map(|i| [mm(x[i]), mm(y[i]), mm(key[i][2])]).collect();
    let mut out = traced(&own, &name);
    // a mirrored outline runs with the clock, where a bend to the outside counts the other way
    let side = if pose.mirror { -1.0 } else { 1.0 };
    let real = traced(&real.iter().map(|p| [p[0], p[1], p[2] * side]).collect::<Vec<_>>(), &name).ring;
    out.real = if sector || real.len() != out.ring.len() { out.ring.iter().map(|q| pose.put(*q)).collect() } else { real };
    out.pose = pose;
    out
}

fn traced(pts: &[[f64; 3]], name: &[usize]) -> Outline {
    let n = pts.len();
    let (mut ring, mut edge, mut arcs) = (vec![], vec![], vec![]);
    for i in 0..n {
        let (p, q) = (pts[i], pts[(i + 1) % n]);
        let (a, b, h) = ((p[0], p[1]), (q[0], q[1]), p[2]);
        ring.push(a);
        edge.push(name[i]);
        if h.abs() < 1e-6 {
            continue;
        }
        let c = dist(a, b);
        let r = (c * c / 4.0 + h * h) / (2.0 * h.abs());
        let u = unit(sub(b, a));
        let sg = h.signum();
        let cen = add(mid(a, b), (u.1, -u.0), sg * (h.abs() - r));
        arcs.push((cen, r, sg, a, b, i));
        let a0 = fm::atan2(a.1 - cen.1, a.0 - cen.0);
        let a1 = fm::atan2(b.1 - cen.1, b.0 - cen.0);
        let da = if sg > 0.0 { (a1 - a0).rem_euclid(std::f64::consts::TAU) } else { -(a0 - a1).rem_euclid(std::f64::consts::TAU) };
        let k = ((da.abs() * r / 1.8).ceil() as usize).clamp(2, 60);
        for j in 1..k {
            let x = a0 + da * j as f64 / k as f64;
            ring.push((cen.0 + r * fm::cos(x), cen.1 + r * fm::sin(x)));
            edge.push(name[i]);
        }
    }
    let mut arc = None;
    if n == 4 && arcs.len() == 2 && arcs[0].2 * arcs[1].2 < 0.0 && dist(arcs[0].0, arcs[1].0) < 0.05 * arcs[0].1.max(arcs[1].1) {
        let (o, i) = if arcs[0].2 > 0.0 { (arcs[0], arcs[1]) } else { (arcs[1], arcs[0]) };
        let a0 = fm::atan2(o.3 .1 - o.0 .1, o.3 .0 - o.0 .0);
        let a1 = fm::atan2(o.4 .1 - o.0 .1, o.4 .0 - o.0 .0);
        let (r, depth) = ((o.1 + i.1) / 2.0, o.1 - i.1);
        if depth > 0.0 {
            arc = Some(ArcBar {
                frame: Frame::Arc { c: o.0, r, a0 },
                len: (a1 - a0).rem_euclid(std::f64::consts::TAU) * r,
                depth,
                edges: [name[o.5], name[(o.5 + 1) % 4], name[i.5], name[(o.5 + 3) % 4]],
            });
        }
    }
    Outline { real: ring.clone(), ring, edge, arc, pose: Pose::HERE }
}

#[derive(Clone, Debug)]
pub struct Piece {
    pub f: Frame,
    /// In the piece's own frame.
    pub poly: Vec<P>,
    pub lo: f64,
    pub hi: f64,
    pub t0: f64,
    pub t1: f64,
    /// Corridor centre line.
    pub tc: f64,
    /// Ends of the corridor that no other wing joins.
    pub free: [bool; 2],
    /// Passages through a row to another corridor: (side, from, to).
    pub stubs: Vec<(i8, f64, f64)>,
    /// Stretches of this corridor another one opens into.
    pub need: Vec<(f64, f64)>,
    pub deep: bool,
}

impl Piece {
    fn new(f: Frame, poly: Vec<P>) -> Piece {
        let ext = |g: fn(&P) -> f64| (poly.iter().map(g).fold(f64::MAX, f64::min), poly.iter().map(g).fold(f64::MIN, f64::max));
        let (lo, hi) = ext(|p| p.0);
        let (t0, t1) = ext(|p| p.1);
        Piece { f, lo, hi, t0, t1, tc: 0.0, free: [true, true], stubs: vec![], need: vec![], deep: false, poly }
    }
    pub fn of(poly: &[P], u: P) -> Piece {
        let f = Frame::Line { o: poly[0], u };
        Piece::new(f, poly.iter().map(|q| f.st(*q)).collect())
    }
    /// How far from end `e` a room of area `a` across the whole wing reaches.
    pub fn wide(&self, e: usize, a: f64) -> Option<f64> {
        let h = (self.hi - self.lo) / 200.0;
        let mut acc = 0.0;
        for i in 0..200 {
            let x = (i as f64 + 0.5) * h;
            let (lo, hi) = span(&self.poly, if e == 0 { self.lo + x } else { self.hi - x });
            let d = (hi - lo) * (1.0 - self.f.k() * (lo + hi) / 2.0) * h;
            if acc + d >= a {
                return Some((i as f64 + (a - acc) / d) * h);
            }
            acc += d;
        }
        None
    }
    pub fn end(&self, e: usize) -> P {
        (if e == 0 { self.lo } else { self.hi }, self.tc)
    }
    fn nearer_end(&self, p: P) -> usize {
        let s = self.f.st(p).0;
        usize::from((s - self.lo).abs() >= (s - self.hi).abs())
    }
}

/// One way to cut the outline into wings: their outlines, their directions, and for a wing that only
/// backs an inner row, a point of the cut its corridor runs along.
#[derive(Clone, Debug)]
pub struct Cutting {
    pub polys: Vec<Vec<P>>,
    pub dirs: Vec<P>,
    pub deep: Vec<(usize, P)>,
}

fn inner_corners(p: &[P]) -> Vec<(usize, f64)> {
    let n = p.len();
    let mut out = vec![];
    for i in 0..n {
        let (a, b) = (sub(p[i], p[(i + n - 1) % n]), sub(p[(i + 1) % n], p[i]));
        let turn = fm::atan2(cross(a, b), dot(a, b));
        if turn < -CORNER.to_radians() {
            out.push((i, -turn));
        }
    }
    out
}

/// The outline cut by the ray from corner `i` along `d` to the first edge it meets.
fn cut_at(poly: &[P], i: usize, d: P) -> Option<(Vec<P>, Vec<P>)> {
    let n = poly.len();
    let p = poly[i];
    let mut best: Option<(f64, usize)> = None;
    for j in 0..n {
        if j == i || (j + 1) % n == i {
            continue;
        }
        let (a, b) = (poly[j], poly[(j + 1) % n]);
        let e = sub(b, a);
        let den = cross(d, e);
        if den.abs() < 1e-9 {
            continue;
        }
        let t = cross(sub(a, p), e) / den;
        let w = cross(sub(a, p), d) / den;
        if t > 1e-4 && (-1e-9..=1.0 + 1e-9).contains(&w) && best.is_none_or(|b| t < b.0) {
            best = Some((t, j));
        }
    }
    let (t, j) = best?;
    let q = add(p, d, t);
    let walk = |from: usize, to: usize| {
        let mut v = vec![];
        let mut k = from;
        loop {
            v.push(poly[k]);
            if k == to {
                return v;
            }
            k = (k + 1) % n;
        }
    };
    let mut one = vec![p];
    one.extend(walk((i + 1) % n, j));
    one.push(q);
    let mut two = vec![q];
    two.extend(walk((j + 1) % n, i));
    let (one, two) = (straighten(&clean(one, 1e-4)), straighten(&clean(two, 1e-4)));
    (one.len() >= 3 && two.len() >= 3).then_some((one, two))
}

fn decompose(poly: &[P], most: usize) -> Vec<Vec<Vec<P>>> {
    fn rec(mut todo: Vec<Vec<P>>, mut done: Vec<Vec<P>>, most: usize, out: &mut Vec<Vec<Vec<P>>>) {
        if out.len() >= most {
            return;
        }
        let Some(p) = todo.pop() else {
            out.push(done);
            return;
        };
        let Some((i, turn)) = inner_corners(&p).into_iter().max_by(|a, b| a.1.total_cmp(&b.1)) else {
            done.push(p);
            return rec(todo, done, most, out);
        };
        let n = p.len();
        let d1 = unit(sub(p[i], p[(i + n - 1) % n]));
        let d2 = unit(sub(p[i], p[(i + 1) % n]));
        let ways = if turn < KNEE.to_radians() { vec![unit(add(d1, d2, 1.0))] } else { vec![d1, d2] };
        for d in ways {
            if let Some((a, b)) = cut_at(&p, i, d) {
                let mut t = todo.clone();
                t.push(b);
                t.push(a);
                rec(t, done.clone(), most, out);
            }
        }
    }
    let mut out = vec![];
    rec(vec![poly.to_vec()], vec![], most, &mut out);
    out
}

/// Directions a wing may run in: (direction, length, depth), longest first.
fn directions(poly: &[P]) -> Vec<(P, f64, f64)> {
    let mut c: Vec<(f64, P, f64, f64)> = vec![];
    for i in 0..poly.len() {
        let d = sub(poly[(i + 1) % poly.len()], poly[i]);
        if norm(d) < 1.0 {
            continue;
        }
        let mut u = unit(d);
        if u.0 < -1e-9 || (u.0.abs() < 1e-9 && u.1 < 0.0) {
            u = (-u.0, -u.1);
        }
        if c.iter().any(|x| dist(x.1, u) < 1e-4) {
            continue;
        }
        let ext = |v: P| {
            let x: Vec<f64> = poly.iter().map(|q| dot(*q, v)).collect();
            x.iter().copied().fold(f64::MIN, f64::max) - x.iter().copied().fold(f64::MAX, f64::min)
        };
        let (w, h) = (ext(u), ext((-u.1, u.0)));
        c.push((w * h, u, w, h));
    }
    c.sort_by(|a, b| ((a.0 * 1e3).round()).total_cmp(&(b.0 * 1e3).round()).then(b.2.total_cmp(&a.2)));
    let Some(&m) = c.first() else { return vec![] };
    let mut out: Vec<(P, f64, f64)> = c.iter().filter(|x| x.0 < m.0 * 1.02).map(|x| (x.1, x.2, x.3)).collect();
    let v = (-m.1 .1, m.1 .0);
    if !out.iter().any(|x| dot(x.0, v).abs() > 0.99) {
        out.push((v, m.3, m.2));
    }
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out
}

/// Every way worth trying to cut the outline.
pub fn cuttings(o: &Outline, c: f64) -> Vec<Cutting> {
    if o.arc.is_some() {
        return vec![Cutting { polys: vec![], dirs: vec![], deep: vec![] }];
    }
    let mut out: Vec<Cutting> = vec![];
    for polys in decompose(&o.ring, 14) {
        let opts: Vec<Vec<P>> = polys
            .iter()
            .map(|p| {
                let d = directions(p);
                let most = if d.first().is_some_and(|x| x.1 >= 2.2 * x.2) && polys.len() == 1 { 1 } else { 2 };
                d.iter().take(most).map(|x| x.0).collect()
            })
            .collect();
        if opts.iter().any(Vec::is_empty) {
            continue;
        }
        let total = opts.iter().map(Vec::len).product::<usize>().min(16);
        for mut k in 0..total {
            let mut dirs = vec![];
            for o in opts.iter().rev() {
                dirs.push(o[k % o.len()]);
                k /= o.len();
            }
            dirs.reverse();
            out.push(Cutting { polys: polys.clone(), dirs, deep: vec![] });
        }
    }
    let deeper: Vec<Cutting> = out.iter().filter_map(|x| deepen(x, c)).collect();
    out.extend(deeper);
    out
}

/// A wing too deep for two rows is cut along its spine: row, corridor, inner row | corridor, row.
fn deepen(x: &Cutting, c: f64) -> Option<Cutting> {
    let mut y = Cutting { polys: vec![], dirs: vec![], deep: vec![] };
    for (poly, &u) in x.polys.iter().zip(&x.dirs) {
        let p = Piece::of(poly, u);
        let d = p.t1 - p.t0;
        if d < 2.0 * ROW_DEEP + c {
            y.polys.push(poly.clone());
            y.dirs.push(u);
            continue;
        }
        let row = ((d - 2.0 * c) * 0.36).clamp(4.8, 6.5);
        let n = (-u.1, u.0);
        let at = p.f.xy((0.0, p.t1 - row - c));
        let cut = dot(at, n);
        let (a, b) = (clip(poly, n, cut), clip(poly, (-n.0, -n.1), -cut));
        if a.len() < 3 || b.len() < 3 {
            return None;
        }
        y.polys.extend([a, b]);
        y.dirs.extend([u, u]);
        y.deep.push((y.polys.len() - 1, at));
    }
    (!y.deep.is_empty()).then_some(y)
}

pub fn corridor_at(t0: f64, t1: f64, c: f64, f: f64) -> f64 {
    t0 + c / 2.0 + (t1 - t0 - c) * f.clamp(0.0, 1.0)
}

/// Where the corridor line of `p` crosses the joint `a b`.
fn meet(p: &Piece, a: P, b: P) -> Option<P> {
    let (x, y) = (p.f.st(a), p.f.st(b));
    if (x.1 - y.1).abs() < 1e-9 {
        return None;
    }
    let w = (p.tc - x.1) / (y.1 - x.1);
    (-1e-9..=1.0 + 1e-9).contains(&w).then(|| add(a, sub(b, a), w))
}

/// The corridor of `b` runs on through a row of `a` to the corridor of `a`.
fn stub(ps: &mut [Piece], a: usize, b: usize, joint: (P, P), c: f64, cosb: f64) -> bool {
    let Some(x) = meet(&ps[b], joint.0, joint.1) else { return false };
    let (s, t) = ps[a].f.st(x);
    let w = c / cosb.max(0.5);
    if s - w / 2.0 < ps[a].lo - 1e-6 || s + w / 2.0 > ps[a].hi + 1e-6 {
        return false;
    }
    let side = if t > ps[a].tc { 1 } else { -1 };
    ps[a].stubs.push((side, s - w / 2.0, s + w / 2.0));
    let e = ps[b].nearer_end(x);
    ps[b].free[e] = false;
    true
}

/// Two corridors side by side with an inner row between them: one passage through the row.
fn side_link(ps: &mut [Piece], a: usize, b: usize, joint: (P, P), c: f64, link: usize) -> bool {
    let (back, row) = if ps[b].deep { (b, a) } else { (a, b) };
    let (x0, x1) = (ps[row].f.st(joint.0).0, ps[row].f.st(joint.1).0);
    let (lo, hi) = (x0.min(x1).max(ps[row].lo), x0.max(x1).min(ps[row].hi));
    if hi - lo < 3.0 * c || ((ps[back].f.st(joint.0).1 - ps[back].tc).abs() - c / 2.0).abs() > 1e-3 {
        return false;
    }
    let x = match link {
        0 => lo + c / 2.0,
        2 => hi - c / 2.0,
        _ => (lo + hi) / 2.0,
    };
    let t = ps[row].f.st(mid(joint.0, joint.1)).1;
    let side = if t > ps[row].tc { 1 } else { -1 };
    ps[row].stubs.push((side, x - c / 2.0, x + c / 2.0));
    let y = ps[back].f.st(ps[row].f.xy((x, t))).0;
    ps[back].need.push((y - c / 2.0, y + c / 2.0));
    true
}

fn connect(x: &Cutting, c: f64, f: f64, link: usize) -> Option<Vec<Piece>> {
    let n = x.polys.len();
    let mut ps: Vec<Piece> = x.polys.iter().zip(&x.dirs).map(|(p, u)| Piece::of(p, *u)).collect();
    for (i, p) in ps.iter_mut().enumerate() {
        p.tc = match x.deep.iter().find(|d| d.0 == i) {
            Some((_, at)) => {
                p.deep = true;
                let m = p.f.st(*at).1;
                if (m - p.t0).abs() < (m - p.t1).abs() {
                    p.t0 + c / 2.0
                } else {
                    p.t1 - c / 2.0
                }
            }
            None => corridor_at(p.t0, p.t1, c, f),
        };
    }
    let mut joins = vec![];
    for i in 0..n {
        for j in 0..i {
            joins.extend(shared(&x.polys[i], &x.polys[j]).into_iter().filter(|e| dist(e.0, e.1) > c + 0.6).map(|e| (j, i, e)));
        }
    }
    let root = (0..n).fold(0, |b, i| if ps[i].hi - ps[i].lo > ps[b].hi - ps[b].lo + 1e-9 { i } else { b });
    let mut seen = vec![false; n];
    seen[root] = true;
    while seen.contains(&false) {
        let mut step = false;
        for &(i, j, e) in &joins {
            let (a, b) = if seen[i] { (i, j) } else { (j, i) };
            if !seen[a] || seen[b] {
                continue;
            }
            let k = unit(sub(e.1, e.0));
            let nn = (-k.1, k.0);
            let (ea, eb) = (dot(nn, ps[a].f.dir()).abs(), dot(nn, ps[b].f.dir()).abs());
            let ok = if ea < 0.5 && eb > 0.6 {
                stub(&mut ps, a, b, e, c, eb)
            } else if ea > 0.6 && eb < 0.5 {
                stub(&mut ps, b, a, e, c, ea)
            } else if ea > 0.6 && eb > 0.6 {
                match meet(&ps[a], e.0, e.1) {
                    Some(x) => {
                        let t = ps[b].f.st(x).1;
                        let fits = ps[b].t0 + c / 2.0 - 1e-6 <= t && t <= ps[b].t1 - c / 2.0 + 1e-6;
                        if fits {
                            ps[b].tc = t;
                            for q in [a, b] {
                                let e = ps[q].nearer_end(x);
                                ps[q].free[e] = false;
                            }
                        }
                        fits
                    }
                    None => false,
                }
            } else if ea < 0.5 && eb < 0.5 && (ps[a].deep || ps[b].deep) {
                side_link(&mut ps, a, b, e, c, link)
            } else {
                false
            };
            if ok {
                seen[b] = true;
                step = true;
                break;
            }
        }
        if !step {
            return None;
        }
    }
    Some(ps)
}

/// A row of rooms beside a corridor, between two passages.
#[derive(Clone, Debug)]
pub struct Strip {
    pub piece: usize,
    pub side: i8,
    pub poly: Vec<P>,
    pub a: f64,
    pub b: f64,
}

#[derive(Clone, Debug)]
pub struct Shape {
    pub c: f64,
    pub out: Outline,
    /// Brief edges without windows, per storey.
    pub blind: Vec<Vec<usize>>,
    pub p: Vec<Piece>,
    pub strips: Vec<Strip>,
    /// Structure lines across every wing.
    pub lines: Vec<Vec<f64>>,
}

pub fn bays(p: &Piece, target: f64) -> Vec<f64> {
    let n = ((p.hi - p.lo) / target).round().max(1.0) as usize;
    let g = (p.hi - p.lo) / n as f64;
    (0..=n).map(|i| p.lo + g * i as f64).collect()
}

impl Shape {
    /// The shape where the building stands, for what is asked of its outer edges.
    pub fn placed(&self) -> Shape {
        let mut s = self.clone();
        for p in &mut s.p {
            p.f = p.f.put(&self.out.pose);
        }
        s.out = self.out.placed();
        s
    }

    /// `entry`: a passage through the row on one side, where a flat's hall meets the landing.
    pub fn new(out: &Outline, blind: &[Vec<usize>], x: &Cutting, c: f64, f: f64, link: usize, entry: Option<(i8, f64, f64)>, grid: f64) -> Option<Shape> {
        let mut p = match &out.arc {
            Some(a) => {
                let d = a.depth / 2.0;
                let mut q = Piece::new(a.frame, vec![(0.0, -d), (a.len, -d), (a.len, d), (0.0, d)]);
                q.tc = corridor_at(-d, d, c, f);
                vec![q]
            }
            None => connect(x, c, f, link)?,
        };
        p[0].stubs.extend(entry);
        let mut strips = vec![];
        if p.iter().any(|q| q.hi - q.lo < 1.5) {
            return None;
        }
        for (i, q) in p.iter().enumerate() {
            for side in [-1i8, 1] {
                let s = f64::from(side);
                let e = q.tc + s * c / 2.0;
                let poly = clip(&q.poly, (0.0, -s), -s * e);
                let size = area(&poly).abs();
                if size < 0.01 {
                    continue;
                }
                // too small for a room, and the plan must cover the whole outline
                if size < 2.0 {
                    return None;
                }
                if poly.iter().map(|v| (v.1 - e).abs()).fold(0.0, f64::max) < 1.5 {
                    return None;
                }
                let mut at = poly.iter().map(|v| v.0).fold(f64::MAX, f64::min);
                let hi = poly.iter().map(|v| v.0).fold(f64::MIN, f64::max);
                let mut cuts: Vec<(i8, f64, f64)> = q.stubs.iter().filter(|x| x.0 == side).copied().collect();
                cuts.sort_by(|a, b| a.1.total_cmp(&b.1));
                for (_, a, b) in cuts {
                    if a - at > 0.05 {
                        strips.push(Strip { piece: i, side, poly: poly.clone(), a: at, b: a });
                    }
                    at = b;
                }
                if hi - at > 0.05 {
                    strips.push(Strip { piece: i, side, poly: poly.clone(), a: at, b: hi });
                }
            }
        }
        if strips.is_empty() {
            return None;
        }
        let lines = p.iter().map(|q| bays(q, grid)).collect();
        Some(Shape { c, out: out.clone(), blind: blind.to_vec(), p, strips, lines })
    }

    fn is_blind(&self, k: usize, edge: usize) -> bool {
        self.blind.get(k).is_some_and(|b| b.contains(&edge))
    }

    /// Is the point `q` of wing `pi` on an outer edge storey `k` may open.
    pub fn lit(&self, pi: usize, q: P, k: usize) -> bool {
        let p = &self.p[pi];
        if let Some(a) = &self.out.arc {
            let near = |x: f64, y: f64| (x - y).abs() < 1e-6;
            let e = if near(q.1, p.t0) {
                0
            } else if near(q.1, p.t1) {
                2
            } else if near(q.0, p.hi) {
                1
            } else if near(q.0, p.lo) {
                3
            } else {
                return false;
            };
            return !self.is_blind(k, a.edges[e]);
        }
        let x = p.f.xy(q);
        let r = &self.out.ring;
        (0..r.len()).any(|i| !self.is_blind(k, self.out.edge[i]) && on_seg(x, r[i], r[(i + 1) % r.len()], 1e-4))
    }

    /// Does the row end at `s` on an outer edge with windows.
    fn end_lit(&self, pi: usize, poly: &[P], s: f64, k: usize) -> bool {
        let p = &self.p[pi];
        let (lo, hi) = span(poly, s + if s < (p.lo + p.hi) / 2.0 { 1e-4 } else { -1e-4 });
        let m = (lo + hi) / 2.0;
        (0..poly.len()).any(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            if (a.1 - b.1).abs() < 1e-9 || m < a.1.min(b.1) - 1e-6 || m > a.1.max(b.1) + 1e-6 {
                return false;
            }
            let q = (a.0 + (b.0 - a.0) * (m - a.1) / (b.1 - a.1), m);
            (q.0 - s).abs() < 0.02 && self.lit(pi, q, k)
        })
    }

    /// Stretches of a drawn outline on outer edges with windows, each with the brief's edge.
    pub fn lit_edges(&self, poly: &[P], k: usize) -> Vec<(P, P, usize)> {
        let n = poly.len();
        let mut out: Vec<(P, P, usize)> = vec![];
        if let (Some(a), Frame::Arc { c, r, .. }) = (&self.out.arc, self.p[0].f) {
            let p = &self.p[0];
            for i in 0..n {
                let (x, y) = (poly[i], poly[(i + 1) % n]);
                let at = |t: f64| (dist(x, c) - (r - t)).abs() < 1e-4 && (dist(y, c) - (r - t)).abs() < 1e-4;
                let end = |s: f64| {
                    let (u, v) = (p.f.xy((s, p.t0)), p.f.xy((s, p.t1)));
                    on_seg(x, u, v, 1e-4) && on_seg(y, u, v, 1e-4)
                };
                let e = if at(p.t0) {
                    0
                } else if at(p.t1) {
                    2
                } else if end(p.hi) {
                    1
                } else if end(p.lo) {
                    3
                } else {
                    continue;
                };
                if !self.is_blind(k, a.edges[e]) {
                    out.push((x, y, a.edges[e]));
                }
            }
            return out;
        }
        let r = &self.out.ring;
        for i in 0..n {
            for j in 0..r.len() {
                if !self.is_blind(k, self.out.edge[j]) {
                    out.extend(common(poly[i], poly[(i + 1) % n], r[j], r[(j + 1) % r.len()]).map(|e| (e.0, e.1, self.out.edge[j])));
                }
            }
        }
        out
    }
}

/// A stretch of rooms along one side of a corridor, with its area and facade measured along it.
#[derive(Clone, Debug)]
pub struct Seg {
    pub piece: usize,
    pub side: i8,
    pub poly: Vec<P>,
    pub s0: f64,
    pub s1: f64,
    /// Corridor edge of the stretch; shorter than the stretch where a wing ends at a slant.
    pub e0: f64,
    pub e1: f64,
    pub cap: f64,
    /// The first room holds the lift at its corner.
    pub notch: bool,
    /// Windows possible in the end walls.
    pub end: [bool; 2],
    h: f64,
    acc: Vec<f64>,
    lit: Vec<f64>,
}

impl Seg {
    #[allow(clippy::too_many_arguments)]
    pub fn new(sh: &Shape, piece: usize, side: i8, poly: &[P], s0: f64, s1: f64, k: usize, notch: bool) -> Seg {
        let p = &sh.p[piece];
        let n = (((s1 - s0) / 0.25).ceil() as usize).max(8);
        let h = (s1 - s0) / n as f64;
        let (mut acc, mut lit) = (vec![0.0], vec![0.0]);
        for i in 0..n {
            let s = s0 + (i as f64 + 0.5) * h;
            let (lo, hi) = span(poly, s);
            acc.push(acc[i] + (hi - lo) * (1.0 - p.f.k() * (lo + hi) / 2.0) * h);
            let open = sh.lit(piece, (s, if side > 0 { hi } else { lo }), k);
            lit.push(lit[i] + if open { h } else { 0.0 });
        }
        let e = p.tc + f64::from(side) * sh.c / 2.0;
        let on: Vec<f64> = poly.iter().filter(|q| (q.1 - e).abs() < 1e-6).map(|q| q.0).collect();
        let (e0, e1) = if on.is_empty() {
            (s0, s0)
        } else {
            (on.iter().copied().fold(f64::MAX, f64::min).max(s0), on.iter().copied().fold(f64::MIN, f64::max).min(s1))
        };
        let end = [sh.end_lit(piece, poly, s0, k), sh.end_lit(piece, poly, s1, k)];
        Seg { piece, side, poly: poly.to_vec(), s0, s1, e0, e1, cap: acc[n], notch, end, h, acc, lit }
    }
    fn tab(&self, t: &[f64], s: f64) -> f64 {
        let x = ((s - self.s0) / self.h).clamp(0.0, (t.len() - 1) as f64);
        let i = (x as usize).min(t.len() - 2);
        t[i] + (t[i + 1] - t[i]) * (x - i as f64)
    }
    pub fn area_between(&self, a: f64, b: f64) -> f64 {
        self.tab(&self.acc, b) - self.tab(&self.acc, a)
    }
    pub fn lit_between(&self, a: f64, b: f64) -> f64 {
        self.tab(&self.lit, b) - self.tab(&self.lit, a)
    }
    pub fn lit_all(&self) -> f64 {
        self.lit[self.lit.len() - 1]
    }
    /// Where the area from the start of the stretch reaches `a`.
    pub fn at(&self, a: f64) -> f64 {
        let i = self.acc.partition_point(|x| *x <= a).clamp(1, self.acc.len() - 1) - 1;
        let d = self.acc[i + 1] - self.acc[i];
        self.s0 + self.h * (i as f64 + if d > 1e-12 { ((a - self.acc[i]) / d).min(1.0) } else { 0.0 })
    }
}
