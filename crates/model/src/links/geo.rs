// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! UI-free link geometry: slicing a mesh with a horizontal plane (plan lines) and intersections
//! of host solids with link solids. Intersection: AABB with tolerance (broad phase, sweep along x), then
//! triangle intersection (an edge of one x a triangle of the other) or containment (a point
//! inside the smaller solid lies in the other's closed mesh, ray parity). Face contact is not an intersection:
//! the AABB overlap must exceed the tolerance on every axis (except thin solids, thickness <= tolerance).
//! Limitations: intersections of coplanar triangles are ignored.

use std::collections::{BTreeMap, HashMap};

use ddc_geom::math::v3;
use ddc_geom::mep::clash::{Aabb, Bvh};

type P3 = [f64; 3];

/// Surfaces nearer than this only touch, m.
const CONTACT: f64 = 0.001;
/// Corners asked per body for the size of an overlap.
const MAX_CORNERS: usize = 256;

/// Solid: vertices (m) and triangles.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Body {
    pub pos: Vec<P3>,
    pub tri: Vec<[u32; 3]>,
}

/// Intersection: solid indices (host, link) and the shared AABB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clash {
    pub host: usize,
    pub link: usize,
    pub min: P3,
    pub max: P3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Box3 {
    min: P3,
    max: P3,
}

impl Body {
    fn aabb(&self) -> Option<Box3> {
        let mut it = self
            .tri
            .iter()
            .flatten()
            .filter_map(|&i| self.pos.get(i as usize));
        let first = *it.next()?;
        Some(it.fold(
            Box3 {
                min: first,
                max: first,
            },
            |b, p| Box3 {
                min: lo(b.min, *p),
                max: hi(b.max, *p),
            },
        ))
    }

    /// Is `p` inside this closed mesh.
    pub(crate) fn holds(&self, p: P3) -> bool {
        inside(p, self)
    }

    /// Triangles as corner points.
    pub(crate) fn tris(&self) -> impl Iterator<Item = [P3; 3]> + '_ {
        self.tri.iter().filter_map(|t| {
            Some([
                *self.pos.get(t[0] as usize)?,
                *self.pos.get(t[1] as usize)?,
                *self.pos.get(t[2] as usize)?,
            ])
        })
    }
}

fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: P3, b: P3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: P3, b: P3) -> P3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn lo(a: P3, b: P3) -> P3 {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])]
}

fn hi(a: P3, b: P3) -> P3 {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])]
}

fn len(a: P3) -> f64 {
    dot(a, a).sqrt()
}

fn tri_box(t: &[P3; 3]) -> Box3 {
    Box3 {
        min: lo(lo(t[0], t[1]), t[2]),
        max: hi(hi(t[0], t[1]), t[2]),
    }
}

fn boxes_meet(a: &Box3, b: &Box3, tol: f64) -> bool {
    (0..3).all(|k| a.min[k] <= b.max[k] + tol && b.min[k] <= a.max[k] + tol)
}

/// Shared AABB if the solids overlap deeper than the tolerance on every axis
/// (a thin solid at least by touching).
fn overlap(a: &Box3, b: &Box3, tol: f64) -> Option<Box3> {
    let o = Box3 {
        min: hi(a.min, b.min),
        max: lo(a.max, b.max),
    };
    let deep = (0..3).all(|k| {
        let depth = o.max[k] - o.min[k];
        let thin = (a.max[k] - a.min[k]).min(b.max[k] - b.min[k]) <= tol;
        depth > tol || (thin && depth >= -tol)
    });
    deep.then_some(o)
}

/// Segment pq intersects the triangle (boundary included); a parallel/coplanar one does not.
fn seg_tri(p: P3, q: P3, t: &[P3; 3]) -> bool {
    const EPS: f64 = 1e-9;
    let d = sub(q, p);
    let e1 = sub(t[1], t[0]);
    let e2 = sub(t[2], t[0]);
    let h = cross(d, e2);
    let det = dot(e1, h);
    let scale = len(d) * len(e1) * len(e2);
    if scale == 0.0 || det.abs() <= 1e-12 * scale {
        return false;
    }
    let f = 1.0 / det;
    let s = sub(p, t[0]);
    let u = f * dot(s, h);
    if !(-EPS..=1.0 + EPS).contains(&u) {
        return false;
    }
    let qv = cross(s, e1);
    let v = f * dot(d, qv);
    if v < -EPS || u + v > 1.0 + EPS {
        return false;
    }
    let tt = f * dot(e2, qv);
    (-EPS..=1.0 + EPS).contains(&tt)
}

fn tri_tri(a: &[P3; 3], b: &[P3; 3]) -> bool {
    (0..3).any(|k| seg_tri(a[k], a[(k + 1) % 3], b))
        || (0..3).any(|k| seg_tri(b[k], b[(k + 1) % 3], a))
}

/// Signed distance of p to the plane of t (0 for a degenerate triangle).
fn plane_dist(p: P3, t: &[P3; 3]) -> f64 {
    let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
    let l = len(n);
    if l == 0.0 {
        0.0
    } else {
        dot(sub(p, t[0]), n) / l
    }
}

/// Where an edge of one triangle goes through the other with its ends more than `tol` off its
/// plane on both sides: real penetration, not touching or a shared face.
fn cuts(a: &[P3; 3], b: &[P3; 3], tol: f64, out: &mut Vec<P3>) {
    for (p, t) in [(a, b), (b, a)] {
        for k in 0..3 {
            let (u, v) = (p[k], p[(k + 1) % 3]);
            let (du, dv) = (plane_dist(u, t), plane_dist(v, t));
            if du * dv < 0.0 && du.abs() > tol && dv.abs() > tol && seg_tri(u, v, t) {
                let s = du / (du - dv);
                out.push([0, 1, 2].map(|i| u[i] + (v[i] - u[i]) * s));
            }
        }
    }
}

/// Number of intersections of a ray from `p` (skewed direction, to avoid hitting edges) with the mesh.
fn inside(p: P3, body: &Body) -> bool {
    let dir = [0.546_3, 0.617_2, 0.565_8];
    let far = 1e6;
    let q = [
        p[0] + dir[0] * far,
        p[1] + dir[1] * far,
        p[2] + dir[2] * far,
    ];
    body.tris().filter(|t| seg_tri(p, q, t)).count() % 2 == 1
}

fn mid(t: &[P3; 3]) -> P3 {
    [0, 1, 2].map(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0)
}

/// Large triangles first, with twice their area.
fn large(tris: impl Iterator<Item = [P3; 3]>) -> Vec<([P3; 3], f64)> {
    const TRIES: usize = 8;
    let area = |t: &[P3; 3]| len(cross(sub(t[1], t[0]), sub(t[2], t[0])));
    let mut large: Vec<([P3; 3], f64)> = tris.map(|t| (t, area(&t))).filter(|t| t.1 > 0.0).collect();
    large.sort_by(|a, b| b.1.total_cmp(&a.1));
    large.truncate(TRIES);
    large
}

/// A point in the material: halfway from the middle of a large triangle to the surface behind it.
/// An open mesh has no inside, so the triangle's own middle stands for it.
fn inner_point(body: &Body) -> Option<P3> {
    let large = large(body.tris());
    let p = material(&large, body).next();
    let n = body.pos.len().max(1) as f64;
    p.or(large.first().map(|_| [0, 1, 2].map(|k| body.pos.iter().map(|p| p[k]).sum::<f64>() / n)))
}

/// Points in the material of `body` behind these triangles of it.
fn material<'a>(large: &'a [([P3; 3], f64)], body: &'a Body) -> impl Iterator<Item = P3> + 'a {
    large.iter().filter_map(move |(t, double)| {
        let (m, n) = (mid(t), cross(sub(t[1], t[0]), sub(t[2], t[0])).map(|v| v / double));
        for dir in [n, n.map(|v| -v)] {
            // the nearest surface along the normal, the triangle itself aside
            let depth = body.tris().filter_map(|s| ray_tri(m, dir, &s)).filter(|d| *d > 1e-6).fold(f64::INFINITY, f64::min);
            if depth.is_finite() {
                let p = [0, 1, 2].map(|k| m[k] + dir[k] * depth / 2.0);
                if p[0].is_nan() {
                    return Some(p);
                }
            }
        }
        None
    })
}

/// Distance along the unit `dir` from `p` to the triangle.
fn ray_tri(p: P3, dir: P3, t: &[P3; 3]) -> Option<f64> {
    let (e1, e2) = (sub(t[1], t[0]), sub(t[2], t[0]));
    let h = cross(dir, e2);
    let det = dot(e1, h);
    if det.abs() < 1e-14 {
        return None;
    }
    let s = sub(p, t[0]);
    let u = dot(s, h) / det;
    let q = cross(s, e1);
    let v = dot(dir, q) / det;
    (u >= -1e-9 && v >= -1e-9 && u + v <= 1.0 + 1e-9).then(|| dot(e2, q) / det)
}

type Near = Vec<([P3; 3], Box3)>;

/// Triangles of a body near the shared box.
fn near(body: &Body, o: &Box3, tol: f64) -> Near {
    body.tris().map(|t| (t, tri_box(&t))).filter(|(_, bx)| boxes_meet(bx, o, tol)).collect()
}

fn box_in(i: &Box3, o: &Box3, tol: f64) -> bool {
    (0..3).all(|k| i.min[k] >= o.min[k] - tol && i.max[k] <= o.max[k] + tol)
}

fn volume(b: &Body) -> f64 {
    b.tris().map(|t| dot(t[0], cross(t[1], t[2]))).sum()
}

/// The separate shells among the triangles of a body that lie in the box; corners at one place
/// are one corner, whatever their indices.
fn shells_in(body: &Body, o: &Box3, tol: f64) -> Vec<Body> {
    fn root(up: &mut [usize], mut i: usize) -> usize {
        while up[i] != i {
            up[i] = up[up[i]];
            i = up[i];
        }
        i
    }
    let tris: Vec<[P3; 3]> = body.tris().filter(|t| box_in(&tri_box(t), o, tol)).collect();
    let mut at: HashMap<[i64; 3], usize> = HashMap::new();
    let mut up: Vec<usize> = vec![];
    let ids: Vec<usize> = tris
        .iter()
        .map(|t| {
            let c = t.map(|p| {
                *at.entry(p.map(|x| (x * 1e6).round() as i64)).or_insert_with(|| {
                    up.push(up.len());
                    up.len() - 1
                })
            });
            let r = root(&mut up, c[0]);
            for x in [c[1], c[2]] {
                let x = root(&mut up, x);
                up[x] = r;
            }
            r
        })
        .collect();
    let mut of: BTreeMap<usize, Body> = BTreeMap::new();
    for (t, i) in tris.iter().zip(ids) {
        let shell = of.entry(root(&mut up, i)).or_default();
        let n = shell.pos.len() as u32;
        shell.pos.extend(t);
        shell.tri.push([n, n + 1, n + 2]);
    }
    of.into_values().collect()
}

/// The box of what lies entirely inside the other solid without cutting its surface: a whole body,
/// or the separate parts of one (the other parts may stick out).
fn one_in_other(a: &Body, b: &Body, tol: f64) -> Option<Box3> {
    let held = |o: &Body, i: &Body| {
        let (bo, bi) = (o.aabb()?, i.aabb()?);
        if box_in(&bi, &bo, tol + 1e9) && inner_point(i).is_some_and(|p| inside(p, o)) {
            return Some(bi);
        }
        let outward = volume(i) >= 0.0;
        let part_in = |s: &Body| {
            let big = large(s.tris());
            // a shell turned the other way is the wall of a cavity: the material is around it
            let own = if (volume(s) >= 0.0) == outward { s } else { i };
            let p = material(&big, own).next();
            p.is_some_and(|p| inside(p, o))
        };
        let parts = shells_in(i, &bo, tol).into_iter().filter(part_in).filter_map(|s| s.aabb());
        parts.reduce(|x, y| Box3 { min: lo(x.min, y.min), max: hi(x.max, y.max) })
    };
    held(b, a).or_else(|| held(a, b))
}

/// Bodies with flush faces go into each other without one edge through a face: a point deeper than
/// `tol` in both of them shows it.
fn flush(a: &Body, b: &Body, o: &Box3, tol: f64) -> bool {
    // that far along every axis is at least `tol` from any plane
    let r = tol * 3f64.sqrt();
    let deep = |p: P3| {
        let around = (0..6).map(|k| {
            let mut q = p;
            q[k / 2] += if k % 2 == 0 { r } else { -r };
            q
        });
        std::iter::once(p).chain(around).all(|q| inside(q, a) && inside(q, b))
    };
    let of = |x: &Body| {
        let big = large(x.tris().filter(|t| boxes_meet(&tri_box(t), o, 0.0)));
        let found = material(&big, x).any(deep);
        found
    };
    deep([0, 1, 2].map(|k| (o.min[k] + o.max[k]) / 2.0)) || of(a) || of(b)
}

fn bodies_clash(a: &Body, b: &Body, o: &Box3, tol: f64) -> bool {
    let (ta, tb) = (near(a, o, tol), near(b, o, tol));
    for (x, bx) in &ta {
        for (y, by) in &tb {
            if boxes_meet(bx, by, 0.0) && tri_tri(x, y) {
                return true;
            }
        }
    }
    one_in_other(a, b, tol).is_some()
}

/// The box of the overlap of two bodies whose surfaces go through each other; that of the inner
/// parts when they lie in the other; `None` when they only touch.
fn bodies_overlap(a: &Body, b: &Body, o: &Box3, tol: f64) -> Option<Box3> {
    let (ta, tb) = (near(a, o, tol), near(b, o, tol));
    let at = |p: P3| v3(p[0], p[1], p[2]);
    let boxed = |b: &Box3| Aabb { min: at(b.min), max: at(b.max) };
    let mut points: Vec<P3> = vec![];
    if !ta.is_empty() && !tb.is_empty() {
        let tree = Bvh::build(&tb.iter().map(|t| boxed(&t.1)).collect::<Vec<_>>());
        let mut cand = vec![];
        for (x, bx) in &ta {
            cand.clear();
            tree.query(&boxed(bx), &mut cand);
            for &j in &cand {
                cuts(x, &tb[j].0, tol, &mut points);
            }
        }
    }
    if points.is_empty() {
        return one_in_other(a, b, tol).or_else(|| flush(a, b, o, tol).then_some(*o).filter(|_| false));
    }
    // the corners that lie in the other body complete the box of the cut lines
    for (p, q) in [(a, b), (b, a)] {
        let ends: Vec<P3> = p.pos.iter().copied().filter(|c| (0..3).all(|k| c[k] >= o.min[k] && c[k] <= o.max[k])).collect();
        let step = ends.len().div_ceil(MAX_CORNERS).max(1);
        points.extend(ends.into_iter().step_by(step).filter(|c| inside(*c, q)));
    }
    let first = points[0];
    Some(points.iter().fold(Box3 { min: first, max: first }, |b, p| Box3 { min: lo(b.min, *p), max: hi(b.max, *p) }))
}

/// Pairs (host solid, link solid) that intersect; at most `limit`. `tol` is the contact
/// tolerance, m (e.g. 0.001).
pub fn clash(host: &[Body], link: &[Body], tol: f64, limit: usize) -> Vec<Clash> {
    clash_by(host, link, tol, limit, false)
}

/// Like [`clash`], but surfaces that only touch (or lie within `tol` of each other) are not a
/// clash: a surface edge has to pass through the other solid's surface by more than 1 mm on both
/// sides, and the shared box has to be deeper than `tol`. The box is that of the overlap itself.
pub fn clash_deep(host: &[Body], link: &[Body], tol: f64, limit: usize) -> Vec<Clash> {
    clash_by(host, link, tol, limit, true)
}

fn clash_by(host: &[Body], link: &[Body], tol: f64, limit: usize, deep: bool) -> Vec<Clash> {
    let hb: Vec<Option<Box3>> = host.iter().map(Body::aabb).collect();
    let lb: Vec<Option<Box3>> = link.iter().map(Body::aabb).collect();
    let boxes = [&hb, &lb];
    // sweep along x over both sets: (left edge, 0 = host / 1 = link, index); active ones are
    // solids whose right edge is not yet left of the current left edge, so pairs are searched only among them
    let mut ev: Vec<(f64, u8, usize)> = (0..2u8)
        .flat_map(|s| {
            boxes[s as usize]
                .iter()
                .enumerate()
                .filter_map(move |(i, b)| b.map(|b| (b.min[0], s, i)))
        })
        .collect();
    ev.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut active: [Vec<usize>; 2] = [vec![], vec![]];
    let mut pairs: Vec<(usize, usize, Box3)> = vec![];
    for (x, side, k) in ev {
        let (s, other) = (side as usize, 1 - side as usize);
        let Some(me) = boxes[s][k] else { continue };
        active[other].retain(|&o| boxes[other][o].is_some_and(|b| b.max[0] + tol >= x));
        for &o in &active[other] {
            let Some(ob) = boxes[other][o] else { continue };
            let (h, l, a, b) = if s == 0 {
                (k, o, me, ob)
            } else {
                (o, k, ob, me)
            };
            if let Some(ov) = overlap(&a, &b, tol) {
                pairs.push((h, l, ov));
            }
        }
        active[s].push(k);
    }
    pairs.sort_by_key(|p| (p.0, p.1));
    let mut out = vec![];
    for (i, j, o) in pairs {
        let hit = if deep {
            bodies_overlap(&host[i], &link[j], &o, tol.min(CONTACT))
        } else {
            bodies_clash(&host[i], &link[j], &o, tol).then_some(o)
        };
        if let Some(o) = hit {
            out.push(Clash {
                host: i,
                link: j,
                min: o.min,
                max: o.max,
            });
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

/// Slice of triangles by plane z: segments [(x, y); 2]. A vertex on the plane counts as
/// above it, so a triangle lying in the plane yields no lines and a mixed one yields exactly one.
pub fn section(pos: &[P3], tri: &[[u32; 3]], z: f64) -> Vec<[[f64; 2]; 2]> {
    let mut out = vec![];
    for t in tri {
        let (Some(a), Some(b), Some(c)) = (
            pos.get(t[0] as usize),
            pos.get(t[1] as usize),
            pos.get(t[2] as usize),
        ) else {
            continue;
        };
        let p = [*a, *b, *c];
        let d = p.map(|q| q[2] - z);
        let up = d.map(|x| x >= 0.0);
        if up[0] == up[1] && up[1] == up[2] {
            continue;
        }
        let mut pts: Vec<[f64; 2]> = Vec::with_capacity(2);
        for k in 0..3 {
            let (i, j) = (k, (k + 1) % 3);
            if up[i] != up[j] {
                let s = d[i] / (d[i] - d[j]);
                pts.push([
                    p[i][0] + (p[j][0] - p[i][0]) * s,
                    p[i][1] + (p[j][1] - p[i][1]) * s,
                ]);
            }
        }
        if let [u, v] = pts[..] {
            if (u[0] - v[0]).hypot(u[1] - v[1]) > 1e-9 {
                out.push([u, v]);
            }
        }
    }
    out
}
