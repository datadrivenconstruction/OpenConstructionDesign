// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tetrahedra from a closed triangle body. Points are spread over the sharp edges, the faces and
//! the inside at the wanted distance, joined by a Delaunay mesh, and the cells outside of the body
//! are dropped. The result is checked: every sharp edge and every outer side must belong to the
//! body, else the size there is reduced and the mesh is made again.

use std::collections::HashMap;

use super::body::{key, Body};
use super::delaunay::{hash, Delaunay, SIDE};
use super::improve::{improve, quality, Cells};
use super::size::Size;
use super::v3::*;
use super::{Ctl, Phase, SolidError};

/// Where a mesh point may move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum At {
    Corner(usize),
    /// Curve and the length along it.
    Edge(usize, f64),
    Face(usize),
    Inner,
}

/// Straight tetrahedra with the origin of every point.
pub struct Coarse {
    pub x: Vec<P3>,
    pub at: Vec<At>,
    pub t: Vec<[usize; 4]>,
    /// Outer triangles, seen from outside, with their face of the body.
    pub skin: Vec<([usize; 3], usize)>,
    pub lines: Vec<Line>,
    pub min_quality: f64,
}

/// Piece `i` of `n` of a curve between two mesh points.
#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub ends: [usize; 2],
    pub curve: usize,
    pub i: usize,
    pub n: usize,
}

/// Wanted element sizes; everything scales together from one mesh to the next finer one.
#[derive(Clone, Copy, Debug)]
pub struct Density {
    /// Largest element edge.
    pub h: f64,
    /// Angle in radians that one edge may span on a round face.
    pub turn: f64,
    /// Largest edge as a share of the wall thickness.
    pub wall: f64,
    /// Smallest edge the rules above may ask for.
    pub least: f64,
}

impl Density {
    pub fn new(h: f64) -> Density {
        Density { h, turn: 0.5, wall: 0.9, least: h / 8.0 }
    }
    pub fn scaled(self, k: f64) -> Density {
        Density { h: self.h * k, turn: self.turn * k, wall: self.wall * k, least: self.least * k }
    }
}

const GRADE: f64 = 0.35;
/// Share of the wanted size that two points keep between them on a face and inside.
const GAP: [f64; 2] = [0.75, 0.72];

/// Point `k` of an even spread over triangle `i`, as barycentric coordinates.
fn spread(k: usize, i: usize) -> P3 {
    let (k, i) = (k as f64, i as f64);
    let mut u = (0.5 + k * 0.754_877_666_246_692_7 + i * 0.317).fract();
    let mut v = (0.5 + k * 0.569_840_290_998_053_2 + i * 0.711).fract();
    if u + v > 1.0 {
        (u, v) = (1.0 - u, 1.0 - v);
    }
    [1.0 - u - v, u, v]
}

/// Sizes asked for by round faces and thin walls.
fn sources(b: &Body, d: Density, ctl: &mut Ctl) -> Result<Vec<(P3, f64)>, SolidError> {
    let mut out = vec![];
    for (&(v, w), &[x, y]) in &b.edges {
        if b.face[x] != b.face[y] {
            continue;
        }
        let turn = dot(b.n[x], b.n[y]).clamp(-1.0, 1.0).acos();
        let l = dist(b.p[v], b.p[w]);
        // radius = mean width of the two facets across the edge / angle between them
        let s = ((b.area[x] + b.area[y]) / l / turn.max(1e-12) * d.turn).max(d.least);
        if turn < 1e-3 || s >= d.h {
            continue;
        }
        let n = (l / (0.5 * s)).ceil().max(1.0) as usize;
        out.extend((0..=n).map(|i| (lerp(b.p[v], b.p[w], i as f64 / n as f64), s)));
    }
    let total = b.t.len();
    for (i, t) in b.t.iter().enumerate() {
        if i % 256 == 0 {
            ctl.step(Phase::Points, i, 2 * total)?;
        }
        let n = (2.0 * b.area[i] / (d.h * d.h)).ceil() as usize + 1;
        let inward = mul(b.n[i], -1.0);
        for k in 0..n {
            let p = mix(t.map(|v| b.p[v]), spread(k, i));
            if let Some(w) = b.depth(add(p, mul(inward, 1e-7 * d.h)), inward) {
                if w * d.wall < d.h {
                    out.push((p, (w * d.wall).max(d.least)));
                }
            }
        }
    }
    Ok(out)
}

/// Mesh points with a grid for "is anything nearer than r".
struct Points {
    x: Vec<P3>,
    at: Vec<At>,
    cell: f64,
    grid: HashMap<[i32; 3], Vec<u32>>,
    limit: usize,
}

impl Points {
    fn cell(&self, p: P3) -> [i32; 3] {
        p.map(|x| (x / self.cell).floor() as i32)
    }
    fn push(&mut self, p: P3, at: At) -> Result<usize, SolidError> {
        if self.x.len() >= self.limit {
            return Err(SolidError::TooFine { points: self.limit });
        }
        let id = self.x.len();
        self.grid.entry(self.cell(p)).or_default().push(id as u32);
        self.x.push(p);
        self.at.push(at);
        Ok(id)
    }
    fn near(&self, p: P3, r: f64) -> bool {
        let (a, b) = (self.cell(p.map(|x| x - r)), self.cell(p.map(|x| x + r)));
        (a[0]..=b[0]).any(|x| {
            (a[1]..=b[1]).any(|y| {
                (a[2]..=b[2]).any(|z| {
                    let l = self.grid.get(&[x, y, z]).into_iter().flatten();
                    l.into_iter().any(|&j| dist(self.x[j as usize], p) < r)
                })
            })
        })
    }
}

/// Points along the sharp edges, spaced by the integral of 1 / size.
fn along_curves(b: &Body, s: &Size, h: f64, pt: &mut Points) -> Result<Vec<Line>, SolidError> {
    let mut corner = HashMap::new();
    for &v in &b.corners {
        corner.insert(v, pt.push(b.p[v], At::Corner(v))?);
    }
    let mut lines = vec![];
    for (ci, c) in b.curves.iter().enumerate() {
        let l = c.length();
        let w = |i: usize, n: usize| s.at(b.curve_point(ci, l * i as f64 / n as f64));
        let least = (0..=16).map(|i| w(i, 16)).fold(h, f64::min);
        let n = ((l / least * 8.0).ceil() as usize).clamp(16, 200_000);
        let mut sum = vec![0.0];
        let mut w0 = 1.0 / w(0, n);
        for i in 1..=n {
            let w1 = 1.0 / w(i, n);
            sum.push(sum[i - 1] + (w0 + w1) / 2.0 * l / n as f64);
            w0 = w1;
        }
        let (start, end) = (corner.get(&c.v[0]), corner.get(&c.v[c.v.len() - 1]));
        let least = if c.closed { 3 } else { 1 };
        let k = ((sum[n] - 0.15).ceil().max(0.0) as usize).max(least);
        let mut id = vec![];
        let mut j = 0;
        for i in 0..=k {
            let g = sum[n] * i as f64 / k as f64;
            while j + 1 < n && sum[j + 1] < g {
                j += 1;
            }
            let u = (j as f64 + (g - sum[j]) / (sum[j + 1] - sum[j])) * l / n as f64;
            id.push(match (i, start, end) {
                (0, Some(&v), _) => v,
                (i, _, Some(&v)) if i == k => v,
                (i, _, _) if i == k && c.closed => id[0],
                _ => pt.push(b.curve_point(ci, u.min(l)), At::Edge(ci, u.min(l)))?,
            });
        }
        lines.extend((0..k).map(|i| Line { ends: [id[i], id[i + 1]], curve: ci, i, n: k }));
    }
    Ok(lines)
}

fn on_faces(b: &Body, s: &Size, pt: &mut Points, ctl: &mut Ctl) -> Result<(), SolidError> {
    let mut cand: Vec<(u32, u32, u32)> = vec![];
    for (i, t) in b.t.iter().enumerate() {
        let p = t.map(|v| b.p[v]);
        let w = p.iter().map(|&p| s.at(p)).fold(s.at(mix(p, [1.0 / 3.0; 3])), f64::min);
        let n = (b.area[i] / (0.22 * w).powi(2)).ceil() as usize + 1;
        if cand.len() + n > 60 * pt.limit {
            return Err(SolidError::TooFine { points: pt.limit });
        }
        let seed = hash(i as u32 + 1);
        cand.extend((0..n as u32).map(|k| (hash(seed.wrapping_add(k)), i as u32, k)));
    }
    cand.sort_unstable();
    for (c, &(_, i, k)) in cand.iter().enumerate() {
        if c % 4096 == 0 {
            ctl.step(Phase::Points, cand.len() + c, 2 * cand.len())?;
        }
        let p = b.lift(i as usize, spread(k as usize, i as usize));
        if !pt.near(p, GAP[0] * s.at(p)) {
            pt.push(p, At::Face(b.face[i as usize]))?;
        }
    }
    Ok(())
}

/// Body-centred grid, halved where the size asks for it.
fn inside(b: &Body, s: &Size, h: f64, pt: &mut Points, ctl: &mut Ctl) -> Result<(), SolidError> {
    let (lo, hi) = bounds(&b.p);
    let a = 1.15 * h;
    let start = [0, 1, 2].map(|k| lo[k] - [0.37, 0.41, 0.33][k] * a);
    let n = [0, 1, 2].map(|k| ((hi[k] - start[k]) / a).ceil().max(1.0) as usize);
    if n.iter().map(|&n| n as f64).product::<f64>() > 40.0 * pt.limit as f64 {
        return Err(SolidError::TooFine { points: pt.limit });
    }
    let mut cand: Vec<(f64, P3)> = vec![];
    for x in 0..n[0] {
        for y in 0..n[1] {
            for z in 0..n[2] {
                let c = add(start, mul([x as f64, y as f64, z as f64], a));
                let mut st = vec![(c, a, 0)];
                while let Some((c, w, d)) = st.pop() {
                    let m = c.map(|x| x + w / 2.0);
                    if d < 6 && w > 1.5 * s.at(m) {
                        for i in (0..8i32).rev() {
                            let q = [0, 1, 2].map(|k| c[k] + f64::from((i >> k) & 1) * w / 2.0);
                            st.push((q, w / 2.0, d + 1));
                        }
                    } else {
                        cand.extend([(w, c), (w, m)]);
                    }
                }
            }
        }
        if cand.len() > 60 * pt.limit {
            return Err(SolidError::TooFine { points: pt.limit });
        }
    }
    cand.sort_by(|p, q| p.0.total_cmp(&q.0));
    for (i, &(_, c)) in cand.iter().enumerate() {
        if i % 4096 == 0 {
            ctl.step(Phase::Inside, i, cand.len())?;
        }
        if !pt.near(c, GAP[1] * s.at(c)) && b.inside(c) {
            pt.push(c, At::Inner)?;
        }
    }
    Ok(())
}

fn circumcentre([a, b, c, d]: [P3; 4]) -> P3 {
    let (u, v, w) = (sub(b, a), sub(c, a), sub(d, a));
    let k = 1.0 / (2.0 * dot(u, cross(v, w)));
    let s = add(
        add(mul(cross(v, w), dot(u, u)), mul(cross(w, u), dot(v, v))),
        mul(cross(u, v), dot(w, w)),
    );
    add(a, mul(s, k))
}

/// Faces of the body a mesh point lies on.
pub fn faces_of(b: &Body, at: At) -> &[usize] {
    match at {
        At::Corner(v) => &b.around[v],
        At::Edge(c, _) => &b.curves[c].faces,
        At::Face(_) | At::Inner => &[],
    }
}

pub fn lies_on(b: &Body, at: At, face: usize) -> bool {
    match at {
        At::Face(f) => f == face,
        _ => faces_of(b, at).contains(&face),
    }
}

/// Face of the body that a triangle of mesh points covers.
pub fn shared_face(b: &Body, x: &[P3], at: &[At], f: [usize; 3]) -> Option<usize> {
    let all = |p: usize| f.iter().all(|&v| lies_on(b, at[v], p));
    let one = f.iter().find_map(|&v| if let At::Face(p) = at[v] { Some(p) } else { None });
    if let Some(p) = one {
        return Some(p).filter(|&p| all(p));
    }
    let c: Vec<usize> = faces_of(b, at[f[0]]).iter().copied().filter(|&p| all(p)).collect();
    if c.len() < 2 {
        return c.first().copied();
    }
    // three corners can share two faces: the one that lies nearer and runs the same way
    let p = f.map(|v| x[v]);
    let n = unit(cross(sub(p[1], p[0]), sub(p[2], p[0])));
    let m = mix(p, [1.0 / 3.0; 3]);
    let fit = |&q: &usize| match b.nearest_on(m, q) {
        Some((t, d)) => dot(b.n[t], n) - d / dist(p[0], p[1]),
        None => f64::NEG_INFINITY,
    };
    c.into_iter().max_by(|p, q| fit(p).total_cmp(&fit(q)))
}

pub fn mesh(b: &Body, d: Density, limit: usize, ctl: &mut Ctl) -> Result<Coarse, SolidError> {
    let mut src = sources(b, d, ctl)?;
    let mut at = [0.0; 3];
    for _ in 0..6 {
        let s = Size::new(d.h, GRADE, src.clone());
        let (m, bad) = attempt(b, &s, d.h, limit, ctl)?;
        let Some(&first) = bad.first() else { return Ok(m) };
        at = first;
        src.extend(bad.into_iter().map(|p| (p, 0.6 * s.at(p))));
    }
    Err(SolidError::NoMesh { at })
}

fn attempt(
    b: &Body,
    s: &Size,
    h: f64,
    limit: usize,
    ctl: &mut Ctl,
) -> Result<(Coarse, Vec<P3>), SolidError> {
    let mut pt = Points { x: vec![], at: vec![], cell: h, grid: HashMap::new(), limit };
    let lines = along_curves(b, s, h, &mut pt)?;
    on_faces(b, s, &mut pt, ctl)?;
    inside(b, s, h, &mut pt, ctl)?;
    let Points { x, at, .. } = pt;
    let n = x.len();
    let all = Delaunay::build(&x, |i| ctl.step(Phase::Cells, i, n))?;
    let all = all.ok_or(SolidError::NoMesh { at: b.p[0] })?;
    let mut keep = vec![];
    for (i, t) in all.into_iter().enumerate() {
        if i % 4096 == 0 {
            ctl.step(Phase::Cells, n, n)?;
        }
        let p = t.map(|v| x[v]);
        if !b.inside(mul(add(add(p[0], p[1]), add(p[2], p[3])), 0.25)) {
            continue;
        }
        // four points of one face: a cap outside of it unless the circumcentre is inside
        let one = shared_all(b, &at, t);
        if !one || (quality(p) >= 1e-3 && b.inside(circumcentre(p))) {
            keep.push(t);
        }
    }
    let mut cells = Cells::new(x, at, keep);
    let line: HashMap<(usize, usize), usize> =
        lines.iter().enumerate().map(|(i, l)| (key(l.ends[0], l.ends[1]), i)).collect();
    improve(b, &mut cells, &line, ctl)?;
    Ok(finish(b, cells, lines))
}

fn shared_all(b: &Body, at: &[At], t: [usize; 4]) -> bool {
    let all = |p: usize| t.iter().all(|&v| lies_on(b, at[v], p));
    match at[t[0]] {
        At::Face(p) => all(p),
        a => faces_of(b, a).iter().any(|&p| all(p)),
    }
}

/// Outer sides, and the places where they do not follow the body.
fn finish(b: &Body, c: Cells, lines: Vec<Line>) -> (Coarse, Vec<P3>) {
    let Cells { x, at, t, .. } = c;
    let t: Vec<[usize; 4]> = t.into_iter().flatten().collect();
    let mut count: HashMap<[usize; 3], u8> = HashMap::new();
    let sorted = |mut f: [usize; 3]| {
        f.sort_unstable();
        f
    };
    for c in &t {
        for s in SIDE {
            *count.entry(sorted(s.map(|k| c[k]))).or_default() += 1;
        }
    }
    let mut skin = vec![];
    let mut bad = vec![];
    let mut rim: HashMap<(usize, usize), u8> = HashMap::new();
    for c in &t {
        for s in SIDE {
            let f = s.map(|k| c[k]);
            if count[&sorted(f)] != 1 {
                continue;
            }
            match shared_face(b, &x, &at, f) {
                Some(p) => skin.push((f, p)),
                None => bad.push(mix(f.map(|v| x[v]), [1.0 / 3.0; 3])),
            }
            for k in 0..3 {
                let e = rim.entry(key(f[k], f[(k + 1) % 3])).or_default();
                *e = e.saturating_add(1);
            }
        }
    }
    let middle = |a: usize, b: usize| lerp(x[a], x[b], 0.5);
    let lost = lines.iter().filter(|l| !rim.contains_key(&key(l.ends[0], l.ends[1])));
    bad.extend(lost.map(|l| middle(l.ends[0], l.ends[1])));
    let mut pinched: Vec<_> = rim.iter().filter(|(_, &n)| n != 2).map(|(&e, _)| e).collect();
    pinched.sort_unstable();
    bad.extend(pinched.into_iter().map(|(a, b)| middle(a, b)));
    let min_quality = t.iter().map(|t| quality(t.map(|v| x[v]))).fold(1.0, f64::min);
    (Coarse { x, at, t, skin, lines, min_quality }, bad)
}
