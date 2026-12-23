// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One plain function per measuring mode: points and triangles in model metres (z from level
//! zero) give a value, its unit and the points to draw. No view and no model needed, so a tool
//! and a command ask the same question.

use ddc_render::glam::DVec3;
use std::collections::{HashMap, HashSet};

pub type Tri = [DVec3; 3];

#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub value: f64,
    /// "m", "m2", "m3", "deg" or "%".
    pub unit: &'static str,
    pub points: Vec<DVec3>,
    /// Read off the facets of a round surface: close, not exact.
    pub approx: bool,
    /// Parts of the body run into each other: what they share is counted twice.
    pub overlap: bool,
}

/// Why there is no value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    NotFlat,
    NotParallel,
    OpenBody,
    NotRound,
    Degenerate,
    /// The body encloses nothing (two-sided sheets).
    NoVolume,
}

/// A flat face of a body.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub normal: DVec3,
    /// A point of the face.
    pub at: DVec3,
    /// Outlines, the outer one first.
    pub loops: Vec<Vec<DVec3>>,
    pub area: f64,
    /// Length of all outlines, holes included.
    pub perimeter: f64,
}

impl Face {
    pub fn centre(&self) -> DVec3 {
        let l = self.loops.first().map_or(&[][..], Vec::as_slice);
        if l.is_empty() {
            return self.at;
        }
        l.iter().copied().sum::<DVec3>() / l.len() as f64
    }

    /// `p` moved along the normal onto the plane of the face.
    pub fn on_plane(&self, p: DVec3) -> DVec3 {
        p - self.normal * (p - self.at).dot(self.normal)
    }
}

fn reading(value: f64, unit: &'static str, points: Vec<DVec3>) -> Reading {
    Reading {
        value,
        unit,
        points,
        approx: false,
        overlap: false,
    }
}

/// A faceted circle: this many corners or more (an octagon column stays a polygon).
const ROUND_CORNERS: usize = 12;

pub fn distance(a: DVec3, b: DVec3) -> Reading {
    reading(a.distance(b), "m", vec![a, b])
}

/// Rise over run, percent.
pub fn slope(a: DVec3, b: DVec3) -> Result<Reading, Why> {
    let run = (b - a).truncate().length();
    if run < 1e-9 {
        return Err(Why::Degenerate);
    }
    Ok(reading(100.0 * (b.z - a.z).abs() / run, "%", vec![a, b]))
}

/// The angle at `v` between the rays to `a` and `b`.
pub fn angle(a: DVec3, v: DVec3, b: DVec3) -> Result<Reading, Why> {
    let (p, q) = (a - v, b - v);
    if p.length() < 1e-9 || q.length() < 1e-9 {
        return Err(Why::Degenerate);
    }
    let c = (p.normalize().dot(q.normalize())).clamp(-1.0, 1.0);
    Ok(reading(c.acos().to_degrees(), "deg", vec![a, v, b]))
}

/// The clear distance between two parallel faces.
pub fn gap(a: &Face, b: &Face) -> Result<Reading, Why> {
    if a.normal.dot(b.normal).abs() < 0.9999 {
        return Err(Why::NotParallel);
    }
    let p = a.centre();
    let q = p + a.normal * (b.at - p).dot(a.normal);
    Ok(reading(p.distance(q), "m", vec![p, q]))
}

/// The angle between two faces, 0 to 90 degrees.
pub fn face_angle(a: &Face, b: &Face) -> Result<Reading, Why> {
    let n = if a.normal.dot(b.normal) < 0.0 {
        -b.normal
    } else {
        b.normal
    };
    let v = a.centre();
    angle(v + a.normal, v, v + n)
}

/// An outline with an arc in it: two or more corners in a row that turn a little, the same way,
/// between sides of like length (a lone shallow bend is not an arc).
fn has_arc(ring: &[DVec3], normal: DVec3) -> bool {
    let n = ring.len();
    let turn = |i: usize| {
        let a = ring[i % n] - ring[(i + n - 1) % n];
        let b = ring[(i + 1) % n] - ring[i % n];
        let (la, lb) = (a.length(), b.length());
        let cos = a.dot(b) / (la * lb).max(1e-18);
        let small = cos < 1.0 - 4e-5 && cos > 31f64.to_radians().cos();
        (small && la < 2.0 * lb && lb < 2.0 * la).then(|| a.cross(b).dot(normal) > 0.0)
    };
    n > 3 && (0..n).any(|i| turn(i).is_some_and(|s| turn(i + 1) == Some(s)))
}

fn of_face(f: &Face, value: f64, unit: &'static str) -> Reading {
    let mut r = reading(value, unit, f.loops.first().cloned().unwrap_or_default());
    r.approx = f.loops.iter().any(|l| has_arc(l, f.normal));
    r
}

pub fn area(f: &Face) -> Reading {
    of_face(f, f.area, "m2")
}

pub fn perimeter(f: &Face) -> Reading {
    of_face(f, f.perimeter, "m")
}

/// Vertices joined within 0.1 mm: the points and the corner numbers of every triangle that has
/// an area.
fn weld(tris: &[Tri]) -> (Vec<DVec3>, Vec<[usize; 3]>) {
    const TOL: f64 = 1e-4;
    let mut cells: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    let mut points: Vec<DVec3> = vec![];
    let mut out = vec![];
    for t in tris {
        let c = t.map(|p| {
            let k = [p.x, p.y, p.z].map(|v| (v / TOL).floor() as i64);
            // two copies of a vertex may fall on the two sides of a cell border
            for d in 0..27 {
                let n = [k[0] + d / 9 - 1, k[1] + d / 3 % 3 - 1, k[2] + d % 3 - 1];
                if let Some(&i) = cells
                    .get(&n)
                    .and_then(|l| l.iter().find(|&&i| points[i].distance(p) <= TOL))
                {
                    return i;
                }
            }
            points.push(p);
            cells.entry(k).or_default().push(points.len() - 1);
            points.len() - 1
        });
        if c[0] != c[1] && c[1] != c[2] && c[2] != c[0] {
            out.push(c);
        }
    }
    (points, out)
}

/// Each corner triple once, and whether every one of them came twice or more (a two-sided
/// mesh; a face shared by two bodies repeats only some).
fn single(t: &[[usize; 3]]) -> (Vec<[usize; 3]>, bool) {
    let key = |mut c: [usize; 3]| {
        c.sort_unstable();
        c
    };
    let mut count: HashMap<[usize; 3], usize> = HashMap::new();
    for &c in t {
        *count.entry(key(c)).or_default() += 1;
    }
    let all = !t.is_empty() && count.values().all(|&n| n >= 2);
    let mut seen = HashSet::new();
    let once = t.iter().copied().filter(|&c| seen.insert(key(c))).collect();
    (once, all)
}

#[cfg(test)]
thread_local! {
    /// Triangles read to measure face widths.
    static WIDTH_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How wide a flat run is between the edges where it turns away a little (`bent`): twice its
/// area over their length. Exact for a strip and for a ring, which has them on both sides.
fn face_width(
    p: &[DVec3],
    t: &[[usize; 3]],
    region: &[usize],
    bent: impl Fn(usize, usize) -> bool,
) -> f64 {
    #[cfg(test)]
    WIDTH_WORK.with(|w| w.set(w.get() + region.len()));
    let (mut area2, mut length) = (0.0, 0.0);
    for c in region.iter().map(|&i| t[i]) {
        area2 += (p[c[1]] - p[c[0]]).cross(p[c[2]] - p[c[0]]).length();
        for k in 0..3 {
            let (a, b) = (c[k], c[(k + 1) % 3]);
            if bent(a, b) {
                length += p[a].distance(p[b]);
            }
        }
    }
    area2 / length.max(1e-12)
}

/// Whether `region`, a flat run of triangles with normal `n`, is one facet of a round surface:
/// two or more ways it turns away a little (cosine above `cos`) into neighbours no narrower
/// than half of it. A flat face between two fillets is far wider than the strips beside it.
fn round_facet(
    p: &[DVec3],
    t: &[[usize; 3]],
    normals: &[DVec3],
    edges: &HashMap<(usize, usize), Vec<usize>>,
    region: &[usize],
    n: DVec3,
    cos: f64,
) -> bool {
    let gentle = |j: usize| {
        let dot = normals[j].dot(n).abs();
        dot > cos && dot <= 1.0 - 1e-5
    };
    let bent_edge =
        |a: usize, b: usize| edges[&(a.min(b), a.max(b))].iter().any(|&j| gentle(j));
    let mut bent: Vec<DVec3> = vec![];
    let mut own = None;
    for &i in region {
        for k in 0..3 {
            let (a, b) = (t[i][k], t[i][(k + 1) % 3]);
            for &j in &edges[&(a.min(b), a.max(b))] {
                if !gentle(j) {
                    continue;
                }
                let m = if normals[j].dot(n) < 0.0 {
                    -normals[j]
                } else {
                    normals[j]
                };
                if bent.iter().any(|x| x.dot(m) >= 1.0 - 4e-5) {
                    continue;
                }
                let area2 = (p[t[j][1]] - p[t[j][0]])
                    .cross(p[t[j][2]] - p[t[j][0]])
                    .length();
                let own = *own.get_or_insert_with(|| face_width(p, t, region, bent_edge));
                if own <= 2.0 * area2 / p[a].distance(p[b]) {
                    bent.push(m);
                    if bent.len() >= 2 {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Whether any flat run of the body is a facet of a round surface.
fn faceted(p: &[DVec3], t: &[[usize; 3]]) -> bool {
    let normals = normals_of(p, t);
    let edges = by_edge(t);
    let mut taken = vec![false; t.len()];
    (0..t.len()).any(|first| {
        if taken[first] {
            return false;
        }
        taken[first] = true;
        let n = normals[first];
        let o = p[t[first][0]];
        let mut region = vec![first];
        let mut k = 0;
        while k < region.len() {
            let c = t[region[k]];
            k += 1;
            for e in 0..3 {
                let (a, b) = (c[e], c[(e + 1) % 3]);
                for &j in &edges[&(a.min(b), a.max(b))] {
                    if !taken[j]
                        && normals[j].dot(n).abs() > 1.0 - 1e-5
                        && t[j].iter().all(|&v| (p[v] - o).dot(n).abs() < 1e-3)
                    {
                        taken[j] = true;
                        region.push(j);
                    }
                }
            }
        }
        round_facet(p, t, &normals, &edges, &region, n, 31f64.to_radians().cos())
    })
}

/// The triangles that share each edge.
fn by_edge(t: &[[usize; 3]]) -> HashMap<(usize, usize), Vec<usize>> {
    let mut edges: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (i, c) in t.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (c[k], c[(k + 1) % 3]);
            edges.entry((a.min(b), a.max(b))).or_default().push(i);
        }
    }
    edges
}

fn normals_of(p: &[DVec3], t: &[[usize; 3]]) -> Vec<DVec3> {
    t.iter()
        .map(|c| {
            (p[c[1]] - p[c[0]])
                .cross(p[c[2]] - p[c[0]])
                .normalize_or_zero()
        })
        .collect()
}

/// The connected parts, each wound one way throughout (kept copies of a two-sided mesh may
/// face either way).
fn parts(t: &mut [[usize; 3]]) -> Vec<Vec<usize>> {
    let edges = by_edge(t);
    let mut taken = vec![false; t.len()];
    let mut out = vec![];
    for first in 0..t.len() {
        if taken[first] {
            continue;
        }
        taken[first] = true;
        let mut part = vec![first];
        let mut k = 0;
        while k < part.len() {
            let c = t[part[k]];
            k += 1;
            for e in 0..3 {
                let (a, b) = (c[e], c[(e + 1) % 3]);
                for &j in &edges[&(a.min(b), a.max(b))] {
                    if taken[j] {
                        continue;
                    }
                    // a neighbour walks the shared edge the other way
                    let d = t[j];
                    if (0..3).any(|m| d[m] == a && d[(m + 1) % 3] == b) {
                        t[j].swap(1, 2);
                    }
                    taken[j] = true;
                    part.push(j);
                }
            }
        }
        out.push(part);
    }
    out
}

/// The volume inside a closed body.
pub fn volume(tris: &[Tri]) -> Result<Reading, Why> {
    let (p, mut t) = weld(tris);
    let (once, doubled) = single(&t);
    if doubled {
        t = once;
    }
    let mut whole = t.clone();
    let shells = parts(&mut whole);
    if doubled {
        t = whole;
    }
    // closed: every edge is walked once each way
    let mut edges: HashMap<(usize, usize), i32> = HashMap::new();
    for c in &t {
        for k in 0..3 {
            let (a, b) = (c[k], c[(k + 1) % 3]);
            *edges.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
    }
    if t.is_empty() || edges.values().any(|&n| n != 0) {
        return Err(Why::OpenBody);
    }
    let o = p[0];
    let six = |i: usize| {
        let c = t[i];
        (p[c[0]] - o).dot((p[c[1]] - o).cross(p[c[2]] - o))
    };
    let mut total = 0.0;
    // the boxes of the solid shells (a hollow is wound inwards and takes away)
    let mut solids: Vec<(DVec3, DVec3)> = vec![];
    let mut overlap = false;
    for s in &shells {
        let mut v: f64 = s.iter().map(|&i| six(i)).sum::<f64>() / 6.0;
        if doubled {
            v = v.abs();
        }
        total += v;
        if v <= 0.0 {
            continue;
        }
        let pts = s.iter().flat_map(|&i| t[i]).map(|k| p[k]);
        let (lo, hi) = pts.fold((DVec3::MAX, DVec3::MIN), |b, q| (b.0.min(q), b.1.max(q)));
        overlap |= solids
            .iter()
            .any(|b| (b.1.min(hi) - b.0.max(lo)).min_element() > 1e-3);
        solids.push((lo, hi));
    }
    if total.abs() < 1e-9 {
        return Err(Why::NoVolume);
    }
    let mut r = reading(total.abs(), "m3", vec![]);
    r.approx = faceted(&p, &t);
    r.overlap = overlap;
    Ok(r)
}

pub(crate) fn dist_to_tri(p: DVec3, [a, b, c]: Tri) -> f64 {
    let n = (b - a).cross(c - a).normalize_or_zero();
    let q = p - n * (p - a).dot(n);
    let inside = [(a, b), (b, c), (c, a)]
        .iter()
        .all(|&(u, v)| (v - u).cross(q - u).dot(n) >= 0.0);
    if inside {
        return p.distance(q);
    }
    [(a, b), (b, c), (c, a)]
        .iter()
        .map(|&(u, v)| {
            let d = v - u;
            let s = ((p - u).dot(d) / d.length_squared().max(1e-18)).clamp(0.0, 1.0);
            p.distance(u + d * s)
        })
        .fold(f64::MAX, f64::min)
}

/// A face of a section fill. A fill is a set of strips that meet at T-junctions, so its area is
/// the sum of its triangles and its outline the boundary segments, not the welded edges.
pub fn cut_face(tris: &[Tri], normal: DVec3) -> Result<Face, Why> {
    let Some(o) = tris.first().map(|t| t[0]) else {
        return Err(Why::Degenerate);
    };
    let n = normal.normalize_or_zero();
    let area = tris
        .iter()
        .map(|t| (t[1] - t[0]).cross(t[2] - t[0]).length() / 2.0)
        .sum();
    // local coordinates: f32 keeps them exact enough far from the origin
    let pos: Vec<[f32; 3]> = tris
        .iter()
        .flatten()
        .map(|p| (*p - o).as_vec3().to_array())
        .collect();
    let idx: Vec<[u32; 3]> = (0..tris.len() as u32)
        .map(|i| [3 * i, 3 * i + 1, 3 * i + 2])
        .collect();
    let segs = ddc_render::caps::outline(&pos, &idx);
    let key = |p: [f32; 3]| p.map(|v| (f64::from(v) * 1e4).round() as i64);
    let mut ends: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    for (i, s) in segs.iter().enumerate() {
        ends.entry(key(s[0])).or_default().push(i);
        ends.entry(key(s[1])).or_default().push(i);
    }
    let mut used = vec![false; segs.len()];
    let mut loops = vec![];
    let mut perimeter = 0.0;
    let at = |p: [f32; 3]| o + DVec3::from(p.map(f64::from));
    for first in 0..segs.len() {
        if used[first] {
            continue;
        }
        let (mut i, mut from) = (first, segs[first][0]);
        let mut ring = vec![];
        loop {
            used[i] = true;
            let [a, b] = segs[i];
            let to = if key(a) == key(from) { b } else { a };
            perimeter += at(a).distance(at(b));
            ring.push(at(from));
            from = to;
            match ends
                .get(&key(to))
                .and_then(|l| l.iter().find(|&&j| !used[j]))
            {
                Some(&j) => i = j,
                None => break,
            }
        }
        if ring.len() >= 3 {
            loops.push(corners_only(ring));
        }
    }
    if loops.is_empty() {
        return Err(Why::Degenerate);
    }
    let size = |l: &[DVec3]| {
        (0..l.len())
            .map(|i| (l[i] - o).cross(l[(i + 1) % l.len()] - o))
            .sum::<DVec3>()
            .dot(n)
            .abs()
    };
    loops.sort_by(|a, b| size(b).total_cmp(&size(a)));
    Ok(Face {
        normal: n,
        at: o,
        loops,
        area,
        perimeter,
    })
}

/// The flat face through `at` whose normal is about `normal`: the triangles in one plane that
/// share edges. A facet of a curved surface is not a flat face.
pub fn flat_face(tris: &[Tri], at: DVec3, normal: DVec3) -> Result<Face, Why> {
    let (p, t) = weld(tris);
    let t = single(&t).0;
    let normals = normals_of(&p, &t);
    let normal = normal.normalize_or_zero();
    let seed = (0..t.len())
        .filter(|&i| normals[i].dot(normal).abs() > 0.99)
        .map(|i| (i, dist_to_tri(at, t[i].map(|k| p[k]))))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .ok_or(Why::NotFlat)?
        .0;
    // towards the side the face was seen from
    let n = if normals[seed].dot(normal) < 0.0 {
        -normals[seed]
    } else {
        normals[seed]
    };
    let o = p[t[seed][0]];
    let edges = by_edge(&t);
    let mut taken = vec![false; t.len()];
    taken[seed] = true;
    let mut queue = vec![seed];
    let mut region = vec![];
    while let Some(i) = queue.pop() {
        region.push(i);
        for k in 0..3 {
            let (a, b) = (t[i][k], t[i][(k + 1) % 3]);
            for &j in &edges[&(a.min(b), a.max(b))] {
                if taken[j] {
                    continue;
                }
                let dot = normals[j].dot(n).abs();
                if dot > 1.0 - 1e-5 && t[j].iter().all(|&v| (p[v] - o).dot(n).abs() < 1e-3) {
                    taken[j] = true;
                    queue.push(j);
                }
            }
        }
    }
    if round_facet(
        &p,
        &t,
        &normals,
        &edges,
        &region,
        n,
        25f64.to_radians().cos(),
    ) {
        return Err(Why::NotFlat);
    }
    // the outline: edges of one triangle of the face, walked with the face on the left
    let mut uses: HashMap<(usize, usize), Vec<(usize, usize)>> = HashMap::new();
    let mut area = 0.0;
    for &i in &region {
        let mut c = t[i];
        if normals[i].dot(n) < 0.0 {
            c.swap(1, 2);
        }
        area += (p[c[1]] - p[c[0]]).cross(p[c[2]] - p[c[0]]).length() / 2.0;
        for k in 0..3 {
            let (a, b) = (c[k], c[(k + 1) % 3]);
            uses.entry((a.min(b), a.max(b))).or_default().push((a, b));
        }
    }
    let mut next: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut starts = vec![];
    for u in uses.values().filter(|u| u.len() == 1) {
        next.entry(u[0].0).or_default().push(u[0].1);
        starts.push(u[0].0);
    }
    starts.sort_unstable();
    let mut loops: Vec<Vec<DVec3>> = vec![];
    for s in starts {
        let mut at = s;
        let mut ring = vec![];
        while let Some(to) = next.get_mut(&at).and_then(Vec::pop) {
            ring.push(p[at] - n * (p[at] - o).dot(n));
            at = to;
            if at == s {
                break;
            }
        }
        if ring.len() >= 3 {
            loops.push(corners_only(ring));
        }
    }
    let size = |l: &[DVec3]| {
        (0..l.len())
            .map(|i| (l[i] - o).cross(l[(i + 1) % l.len()] - o))
            .sum::<DVec3>()
            .dot(n)
            .abs()
    };
    loops.sort_by(|a, b| size(b).total_cmp(&size(a)));
    if loops.is_empty() {
        return Err(Why::Degenerate);
    }
    let perimeter = loops
        .iter()
        .map(|l| {
            (0..l.len())
                .map(|i| l[i].distance(l[(i + 1) % l.len()]))
                .sum::<f64>()
        })
        .sum();
    Ok(Face {
        normal: n,
        at: o,
        loops,
        area,
        perimeter,
    })
}

/// A point's coordinates; the value is its height above level zero.
pub fn point(p: DVec3) -> Reading {
    reading(p.z, "m", vec![p])
}

/// The circle through points of a plane: centre and radius, when all of them lie on it.
fn circle(q: &[(f64, f64)]) -> Option<((f64, f64), f64)> {
    let n = q.len() as f64;
    let c = q
        .iter()
        .fold((0.0, 0.0), |a, p| (a.0 + p.0 / n, a.1 + p.1 / n));
    let (mut uu, mut uv, mut vv, mut ur, mut vr) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for p in q {
        let (u, v) = (p.0 - c.0, p.1 - c.1);
        let r = u * u + v * v;
        (uu, uv, vv) = (uu + u * u, uv + u * v, vv + v * v);
        (ur, vr) = (ur + u * r, vr + v * r);
    }
    let det = uu * vv - uv * uv;
    if det.abs() <= 1e-9 * (uu + vv).powi(2) {
        return None;
    }
    let o = (
        c.0 + (ur * vv - vr * uv) / (2.0 * det),
        c.1 + (vr * uu - ur * uv) / (2.0 * det),
    );
    let d = |p: &(f64, f64)| (p.0 - o.0).hypot(p.1 - o.1);
    let r = q.iter().map(d).sum::<f64>() / n;
    q.iter()
        .all(|p| (d(p) - r).abs() <= (0.01 * r).max(5e-4))
        .then_some((o, r))
}

/// The circle of `points` seen along `axis`, as a reading: centre and a point of the rim.
fn round(points: &[DVec3], axis: DVec3) -> Result<Reading, Why> {
    let (x, y) = axis.any_orthonormal_pair();
    let o = points.first().copied().ok_or(Why::NotRound)?;
    let flat: Vec<_> = points
        .iter()
        .map(|&p| ((p - o).dot(x), (p - o).dot(y)))
        .collect();
    let (c, r) = circle(&flat).ok_or(Why::NotRound)?;
    let centre = o + x * c.0 + y * c.1;
    Ok(reading(r, "m", vec![centre, centre + x * r]))
}

/// The radius of the round part under `at`: a round flat face (twelve corners or more), else the
/// curved side of a cylinder.
pub fn radius(tris: &[Tri], at: DVec3, normal: DVec3) -> Result<Reading, Why> {
    match flat_face(tris, at, normal) {
        // a facet of a curved side has few corners and falls through
        Ok(f) if f.loops.first().is_some_and(|l| l.len() >= ROUND_CORNERS) => {
            return round(&f.loops[0], f.normal)
        }
        _ => {}
    }
    let (p, t) = weld(tris);
    let t = single(&t).0;
    let normals = normals_of(&p, &t);
    let seed = (0..t.len())
        .filter(|&i| normals[i].dot(normal.normalize_or_zero()).abs() > 0.9)
        .map(|i| (i, dist_to_tri(at, t[i].map(|k| p[k]))))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .ok_or(Why::NotRound)?
        .0;
    let edges = by_edge(&t);
    let mut taken = vec![false; t.len()];
    taken[seed] = true;
    let mut queue = vec![seed];
    let mut points = vec![];
    let mut axis = DVec3::ZERO;
    let turn = 30f64.to_radians().cos();
    while let Some(i) = queue.pop() {
        points.extend(t[i].map(|k| p[k]));
        for k in 0..3 {
            let (a, b) = (t[i][k], t[i][(k + 1) % 3]);
            for &j in &edges[&(a.min(b), a.max(b))] {
                if !taken[j] && normals[j].dot(normals[i]).abs() > turn {
                    taken[j] = true;
                    queue.push(j);
                    // the axis of a cylinder is across the normals of its facets
                    let across = normals[seed].cross(normals[j]);
                    if across.length_squared() > axis.length_squared() {
                        axis = across;
                    }
                }
            }
        }
    }
    if axis.length_squared() < 1e-6 {
        return Err(Why::NotRound);
    }
    round(&points, axis.normalize())
}

/// The ring without the points that lie on a straight run.
fn corners_only(ring: Vec<DVec3>) -> Vec<DVec3> {
    let n = ring.len();
    let kept: Vec<DVec3> = (0..n)
        .filter(|&i| {
            let (a, b, c) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
            (b - a).normalize_or_zero().dot((c - b).normalize_or_zero()) < 1.0 - 1e-9
        })
        .map(|i| ring[i])
        .collect();
    if kept.len() >= 3 {
        kept
    } else {
        ring
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The twelve triangles of a box from the origin, wound outwards.
    fn cuboid(x: f64, y: f64, z: f64) -> Vec<Tri> {
        let v: [DVec3; 8] = std::array::from_fn(|i| {
            DVec3::new(
                if i & 1 == 0 { 0.0 } else { x },
                if i & 2 == 0 { 0.0 } else { y },
                if i & 4 == 0 { 0.0 } else { z },
            )
        });
        [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ]
        .iter()
        .flat_map(|q| [[v[q[0]], v[q[1]], v[q[2]]], [v[q[0]], v[q[2]], v[q[3]]]])
        .collect()
    }

    #[test]
    fn faces_and_volume_of_a_box() {
        let b = cuboid(2.0, 3.0, 4.0);
        let top = flat_face(&b, DVec3::new(1.0, 1.0, 4.0), DVec3::Z).unwrap();
        assert!(
            (top.area - 6.0).abs() < 1e-9 && (top.perimeter - 10.0).abs() < 1e-9,
            "{top:?}"
        );
        assert_eq!(top.loops[0].len(), 4);
        let low = flat_face(&b, DVec3::new(1.0, 1.0, 0.0), -DVec3::Z).unwrap();
        assert!((gap(&top, &low).unwrap().value - 4.0).abs() < 1e-9);
        let side = flat_face(&b, DVec3::new(0.0, 1.0, 1.0), -DVec3::X).unwrap();
        assert!((face_angle(&top, &side).unwrap().value - 90.0).abs() < 1e-9);
        assert_eq!(gap(&top, &side), Err(Why::NotParallel));
        assert!((volume(&b).unwrap().value - 24.0).abs() < 1e-9);
        assert_eq!(volume(&b[2..]), Err(Why::OpenBody));
    }

    #[test]
    fn radius_of_a_cylinder_side_and_of_its_end() {
        let ring = |i: usize, z: f64| {
            let a = i as f64 / 24.0 * std::f64::consts::TAU;
            DVec3::new(2.0 + 0.3 * a.cos(), 1.0 + 0.3 * a.sin(), z)
        };
        let mut tris: Vec<Tri> = (0..24)
            .flat_map(|i| {
                [
                    [ring(i, 0.0), ring(i + 1, 0.0), ring(i + 1, 1.0)],
                    [ring(i, 0.0), ring(i + 1, 1.0), ring(i, 1.0)],
                ]
            })
            .collect();
        tris.extend((1..23).map(|i| [ring(0, 1.0), ring(i, 1.0), ring(i + 1, 1.0)]));
        let side = (ring(3, 0.5) + ring(4, 0.5)) / 2.0;
        let n = (side - DVec3::new(2.0, 1.0, 0.5)).normalize();
        let r = radius(&tris, side, n).unwrap();
        assert!(
            (r.value - 0.3).abs() < 1e-6 && (r.points[0].x - 2.0).abs() < 1e-6,
            "{r:?}"
        );
        assert!(
            (radius(&tris, DVec3::new(2.0, 1.0, 1.0), DVec3::Z)
                .unwrap()
                .value
                - 0.3)
                .abs()
                < 1e-6
        );
        assert_eq!(
            radius(&cuboid(1.0, 1.0, 1.0), DVec3::new(0.5, 0.5, 1.0), DVec3::Z),
            Err(Why::NotRound)
        );
    }

    /// A prism of `n` sides and radius `r` along z, from 0 to 1.
    fn prism(n: usize, r: f64) -> Vec<Tri> {
        let ring = |i: usize, z: f64| {
            let a = (i % n) as f64 / n as f64 * std::f64::consts::TAU;
            DVec3::new(r * a.cos(), r * a.sin(), z)
        };
        let mut t: Vec<Tri> = (0..n)
            .flat_map(|i| {
                [
                    [ring(i, 0.0), ring(i + 1, 0.0), ring(i + 1, 1.0)],
                    [ring(i, 0.0), ring(i + 1, 1.0), ring(i, 1.0)],
                ]
            })
            .collect();
        for i in 1..n - 1 {
            t.push([ring(0, 1.0), ring(i, 1.0), ring(i + 1, 1.0)]);
            t.push([ring(0, 0.0), ring(i + 1, 0.0), ring(i, 0.0)]);
        }
        t
    }

    #[test]
    fn a_two_sided_mesh_keeps_its_volume_and_area() {
        let once = cuboid(2.0, 3.0, 4.0);
        let mut both = once.clone();
        both.extend(once.iter().map(|&[a, b, c]| [a, c, b]));
        // the copies of the first faces come first, so kept windings are mixed
        both.rotate_left(18);
        assert!((volume(&both).unwrap().value - 24.0).abs() < 1e-9);
        let top = flat_face(&both, DVec3::new(1.0, 1.0, 4.0), DVec3::Z).unwrap();
        assert!((top.area - 6.0).abs() < 1e-9, "{top:?}");
        let sheet = [once[0], once[1]];
        let two: Vec<Tri> = sheet
            .iter()
            .flat_map(|&[a, b, c]| [[a, b, c], [a, c, b]])
            .collect();
        assert!(matches!(volume(&two), Err(Why::OpenBody | Why::NoVolume)));
    }

    #[test]
    fn faceted_and_overlapping_bodies_say_so() {
        let round = volume(&prism(24, 1.0)).unwrap();
        assert!(round.approx && !round.overlap, "{round:?}");
        let mut two = cuboid(1.0, 1.0, 1.0);
        assert!(!volume(&two).unwrap().approx);
        two.extend(
            cuboid(1.0, 1.0, 1.0)
                .iter()
                .map(|t| t.map(|p| p + DVec3::splat(0.5))),
        );
        assert!(volume(&two).unwrap().overlap);
        let end = flat_face(&prism(24, 1.0), DVec3::new(0.0, 0.0, 1.0), DVec3::Z).unwrap();
        assert!(area(&end).approx && perimeter(&end).approx);
    }

    #[test]
    fn an_octagon_is_not_round() {
        let t = prism(8, 1.0);
        assert_eq!(
            radius(&t, DVec3::new(0.0, 0.0, 1.0), DVec3::Z),
            Err(Why::NotRound)
        );
    }

    #[test]
    fn a_flat_face_between_two_fillets_is_flat() {
        // a strip 4 m wide, bent by 10 degrees into narrow strips on both sides
        let (s, c) = (10f64.to_radians().sin(), 10f64.to_radians().cos());
        let x = [-2.0 - 0.1 * c, -2.0, 2.0, 2.0 + 0.1 * c];
        let z = [-0.1 * s, 0.0, 0.0, -0.1 * s];
        let at = |i: usize, y: f64| DVec3::new(x[i], y, z[i]);
        let t: Vec<Tri> = (0..3)
            .flat_map(|i| {
                [
                    [at(i, 0.0), at(i + 1, 0.0), at(i + 1, 1.0)],
                    [at(i, 0.0), at(i + 1, 1.0), at(i, 1.0)],
                ]
            })
            .collect();
        let f = flat_face(&t, DVec3::new(0.0, 0.5, 0.0), DVec3::Z).unwrap();
        assert!((f.area - 4.0).abs() < 1e-9, "{f:?}");
    }

    /// A round top of 2000 sides with a chamfer: every rim edge has a bent neighbour.
    #[test]
    fn the_width_of_a_fine_face_is_read_once() {
        let n = 2000;
        let drop = 0.01 * 20f64.to_radians().tan();
        let at = |i: usize, r: f64, z: f64| {
            let a = (i % n) as f64 * std::f64::consts::TAU / n as f64;
            DVec3::new(r * a.cos(), r * a.sin(), z)
        };
        let mut t = vec![];
        for i in 0..n {
            let (a, b) = (at(i, 1.0, 0.0), at(i + 1, 1.0, 0.0));
            let (c, d) = (at(i + 1, 1.01, -drop), at(i, 1.01, -drop));
            t.push([a, d, c]);
            t.push([a, c, b]);
        }
        for i in 1..n - 1 {
            t.push([at(0, 1.0, 0.0), at(i, 1.0, 0.0), at(i + 1, 1.0, 0.0)]);
        }
        WIDTH_WORK.with(|w| w.set(0));
        let f = flat_face(&t, DVec3::ZERO, DVec3::Z).unwrap();
        assert!((f.area - std::f64::consts::PI).abs() < 1e-3, "{}", f.area);
        let work = WIDTH_WORK.with(std::cell::Cell::get);
        assert!(work > 0 && work <= t.len(), "{work}");
    }

    #[test]
    fn a_vertex_on_a_weld_cell_border_is_one_vertex() {
        let mut t = cuboid(1.0, 1.0, 1.0);
        for p in &mut t[0] {
            p.x -= 2e-7;
            p.y -= 2e-7;
            p.z -= 2e-7;
        }
        assert!((volume(&t).unwrap().value - 1.0).abs() < 1e-5);
    }

    #[test]
    fn the_perimeter_counts_the_holes() {
        // a 3 by 3 plate with a 1 by 1 hole
        let q = |x0: f64, y0: f64, x1: f64, y1: f64| {
            let v = |x, y| DVec3::new(x, y, 0.0);
            [
                [v(x0, y0), v(x1, y0), v(x1, y1)],
                [v(x0, y0), v(x1, y1), v(x0, y1)],
            ]
        };
        let g = [0.0, 1.0, 2.0, 3.0];
        let t: Vec<Tri> = (0..3)
            .flat_map(|i| (0..3).map(move |j| (i, j)))
            .filter(|&c| c != (1, 1))
            .flat_map(|(i, j)| q(g[i], g[j], g[i + 1], g[j + 1]))
            .collect();
        let f = flat_face(&t, DVec3::new(0.5, 0.5, 0.0), DVec3::Z).unwrap();
        assert!((perimeter(&f).value - 16.0).abs() < 1e-9, "{f:?}");
    }

    /// The outline (counter-clockwise) raised from z = 0 to `h`.
    fn extrude(o: &[(f64, f64)], h: f64) -> Vec<Tri> {
        let n = o.len();
        let at = |i: usize, z: f64| DVec3::new(o[i % n].0, o[i % n].1, z);
        let mut t = vec![];
        for i in 0..n {
            t.push([at(i, 0.0), at(i + 1, 0.0), at(i + 1, h)]);
            t.push([at(i, 0.0), at(i + 1, h), at(i, h)]);
        }
        for i in 1..n - 1 {
            t.push([at(0, h), at(i, h), at(i + 1, h)]);
            t.push([at(0, 0.0), at(i + 1, 0.0), at(i, 0.0)]);
        }
        t
    }

    #[test]
    fn two_bodies_face_to_face_are_closed() {
        let mut two = cuboid(1.0, 1.0, 1.0);
        two.extend(
            cuboid(1.0, 1.0, 1.0)
                .iter()
                .map(|t| t.map(|p| p + DVec3::X)),
        );
        let v = volume(&two).unwrap();
        assert!((v.value - 2.0).abs() < 1e-9 && !v.approx, "{v:?}");
    }

    #[test]
    fn a_shallow_bend_is_exact_and_an_arc_is_not() {
        // a roof of two 10 degree slopes
        let rise = 2.0 * 10f64.to_radians().tan();
        let roof = extrude(
            &[
                (0.0, 0.0),
                (4.0, 0.0),
                (4.0, 1.0),
                (2.0, 1.0 + rise),
                (0.0, 1.0),
            ],
            1.0,
        );
        assert!(!volume(&roof).unwrap().approx);
        // a square slab with one corner rounded in four steps
        let mut o = vec![(0.0, 0.0), (4.0, 0.0), (4.0, 3.0)];
        o.extend((1..=4).map(|i| {
            let a = f64::from(i) * std::f64::consts::FRAC_PI_8;
            (3.0 + a.cos(), 3.0 + a.sin())
        }));
        o.push((0.0, 4.0));
        let slab = extrude(&o, 0.2);
        assert!(volume(&slab).unwrap().approx);
        let top = flat_face(&slab, DVec3::new(1.0, 1.0, 0.2), DVec3::Z).unwrap();
        assert!(area(&top).approx && perimeter(&top).approx);
    }

    /// A profile of (radius, height) turned about the vertical axis in `n` steps.
    fn turned(profile: &[(f64, f64)], n: usize) -> Vec<Tri> {
        let at = |(r, z): (f64, f64), i: usize| {
            let a = (i % n) as f64 * std::f64::consts::TAU / n as f64;
            DVec3::new(r * a.cos(), r * a.sin(), z)
        };
        profile
            .windows(2)
            .flat_map(|w| {
                (0..n).flat_map(move |i| {
                    let q = [at(w[0], i), at(w[1], i), at(w[1], i + 1), at(w[0], i + 1)];
                    [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]
                })
            })
            .collect()
    }

    #[test]
    fn a_thin_flat_ring_with_chamfers_is_flat() {
        // 100 mm wide; chamfers steep and shallow, up to 40 mm wide
        for (slope, wide) in [(45f64, 0.02), (20.0, 0.02), (20.0, 0.04)] {
            let (s, c) = slope.to_radians().sin_cos();
            let (x, z) = (wide * c, -wide * s);
            let t = turned(&[(0.9 - x, z), (0.9, 0.0), (1.0, 0.0), (1.0 + x, z)], 96);
            let f = flat_face(&t, DVec3::new(0.95, 0.0, 0.0), DVec3::Z).unwrap();
            let exact = 48.0 * (std::f64::consts::TAU / 96.0).sin() * (1.0 - 0.81);
            assert!((f.area - exact).abs() < 1e-9, "{slope} {wide}: {}", f.area);
        }
    }

    #[test]
    fn a_ring_facet_of_a_turned_body_is_not_flat() {
        // a rounded rim: ring facets 100 mm wide, each turned 15 degrees from the next
        let mut profile = vec![(0.5, -0.1)];
        for k in -2..=2 {
            let (s, c) = (15.0 * k as f64).to_radians().sin_cos();
            let (r, z) = profile[profile.len() - 1];
            profile.push((r + 0.1 * c, z - 0.1 * s));
        }
        let t = turned(&profile, 96);
        let ((a, z), (b, _)) = (profile[2], profile[3]);
        let at = DVec3::new((a + b) / 2.0, 0.0, z);
        assert_eq!(flat_face(&t, at, DVec3::Z), Err(Why::NotFlat));
    }

    #[test]
    fn a_facet_of_a_round_surface_is_not_flat() {
        let ring = |i: usize, z: f64| {
            let a = i as f64 / 24.0 * std::f64::consts::TAU;
            DVec3::new(a.cos(), a.sin(), z)
        };
        let side: Vec<Tri> = (0..24)
            .flat_map(|i| {
                [
                    [ring(i, 0.0), ring(i + 1, 0.0), ring(i + 1, 1.0)],
                    [ring(i, 0.0), ring(i + 1, 1.0), ring(i, 1.0)],
                ]
            })
            .collect();
        let at = (ring(3, 0.5) + ring(4, 0.5)) / 2.0;
        assert_eq!(flat_face(&side, at, at), Err(Why::NotFlat));
    }
}
