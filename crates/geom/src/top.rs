// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A non-horizontal wall top: a polyline (u, h) in the wall's unrolled view, with u along the axis from `a` and h above the bottom.
//! Points are ascending in u; equal u means a step; beyond the end points the top continues horizontally.
//! Volume is the exact integral of h over the layer plan; the display body is a mesh cut at the
//! profile's kinks and steps, with the top face on the polyline: the mesh volume equals the integral.

use crate::math::{v2, v3, V2, V3};
use crate::mesh::Mesh;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

/// Height of the top above the wall bottom at axis point `u` (at a step, the left value).
pub fn height_at(top: &[(f64, f64)], u: f64) -> f64 {
    let (Some(first), Some(last)) = (top.first(), top.last()) else {
        return 0.0;
    };
    if u <= first.0 {
        return first.1;
    }
    if u >= last.0 {
        return last.1;
    }
    for w in top.windows(2) {
        let (p, q) = (w[0], w[1]);
        if u >= p.0 && u <= q.0 && q.0 > p.0 {
            return p.1 + (q.1 - p.1) * (u - p.0) / (q.0 - p.0);
        }
    }
    last.1
}

/// Area and first moment ∫u dA of a polygon in (u, v) coordinates.
fn moments(r: &[(f64, f64)]) -> (f64, f64) {
    let (mut a, mut m) = (0.0, 0.0);
    for i in 0..r.len() {
        let (p, q) = (r[i], r[(i + 1) % r.len()]);
        let c = p.0 * q.1 - q.0 * p.1;
        a += c;
        m += (p.0 + q.0) * c;
    }
    (a / 2.0, m / 6.0)
}

/// Clipping a polygon by the half-plane `sign·(u − at) ≥ 0`.
fn clip(r: &[(f64, f64)], at: f64, sign: f64) -> Vec<(f64, f64)> {
    let mut out = vec![];
    for i in 0..r.len() {
        let (p, q) = (r[i], r[(i + 1) % r.len()]);
        let (dp, dq) = (sign * (p.0 - at), sign * (q.0 - at));
        if dp >= 0.0 {
            out.push(p);
        }
        if (dp >= 0.0) != (dq >= 0.0) {
            let t = dp / (dp - dq);
            out.push((at, p.1 + (q.1 - p.1) * t));
        }
    }
    out
}

/// ∫ h(u) dA over plan ring `ring` (any winding) of a wall with its axis from `a` along unit `dir`.
pub fn integral(ring: &[V2], a: V2, dir: V2, top: &[(f64, f64)]) -> f64 {
    let n = v2(-dir.y, dir.x);
    let uv: Vec<(f64, f64)> = ring
        .iter()
        .map(|&p| ((p - a).dot(dir), (p - a).dot(n)))
        .collect();
    let (area, _) = moments(&uv);
    let sign = area.signum();
    if top.is_empty() || area == 0.0 {
        return 0.0;
    }
    // spans: (−∞, u0], [u_i, u_i+1], [u_n, +∞)
    let mut total = 0.0;
    let mut piece = |lo: Option<f64>, hi: Option<f64>, h: &dyn Fn(f64, f64) -> f64| {
        let mut r = uv.clone();
        if let Some(lo) = lo {
            r = clip(&r, lo, 1.0);
        }
        if let Some(hi) = hi {
            r = clip(&r, hi, -1.0);
        }
        if r.len() >= 3 {
            let (a, m) = moments(&r);
            total += sign * h(a, m);
        }
    };
    let (f, l) = (top[0], top[top.len() - 1]);
    piece(None, Some(f.0), &|a, _| a * f.1);
    for w in top.windows(2) {
        let (p, q) = (w[0], w[1]);
        if q.0 - p.0 > 1e-12 {
            let k = (q.1 - p.1) / (q.0 - p.0);
            piece(Some(p.0), Some(q.0), &|a, m| a * (p.1 - k * p.0) + k * m);
        }
    }
    piece(Some(l.0), None, &|a, _| a * l.1);
    total
}

/// Linear pieces of the top on [u0, u1], extended beyond the ends: (ua, ha, ub, hb), ua < ub.
pub fn pieces(top: &[(f64, f64)], u0: f64, u1: f64) -> Vec<(f64, f64, f64, f64)> {
    let (Some(&f), Some(&l)) = (top.first(), top.last()) else {
        return vec![];
    };
    let mut segs = vec![(f64::NEG_INFINITY, f.1, f.0, f.1)];
    segs.extend(
        top.windows(2)
            .filter(|w| w[1].0 > w[0].0)
            .map(|w| (w[0].0, w[0].1, w[1].0, w[1].1)),
    );
    segs.push((l.0, l.1, f64::INFINITY, l.1));
    let at = |s: (f64, f64, f64, f64), u: f64| {
        if s.0.is_finite() && s.2.is_finite() {
            s.1 + (s.3 - s.1) * (u - s.0) / (s.2 - s.0)
        } else {
            s.1
        }
    };
    segs.into_iter()
        .filter_map(|s| {
            let (a, b) = (s.0.max(u0), s.2.min(u1));
            (b > a).then(|| (a, at(s, a), b, at(s, b)))
        })
        .collect()
}

/// The line held between `lo` and `hi`, with a kink where it leaves them.
pub fn clamped(line: &[(f64, f64)], lo: f64, hi: f64) -> Vec<(f64, f64)> {
    let mut out = vec![];
    for w in line.windows(2) {
        let (p, q) = (w[0], w[1]);
        out.push((p.0, p.1.clamp(lo, hi)));
        let mut kinks: Vec<(f64, f64)> = [lo, hi]
            .into_iter()
            .filter(|z| q.0 > p.0 && (p.1 - z) * (q.1 - z) < 0.0)
            .map(|z| (p.0 + (q.0 - p.0) * (z - p.1) / (q.1 - p.1), z))
            .collect();
        kinks.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.extend(kinks);
    }
    out.extend(line.last().map(|l| (l.0, l.1.clamp(lo, hi))));
    out
}

/// Minimum top height over the axis span [u0, u1].
pub fn min_height(top: &[(f64, f64)], u0: f64, u1: f64) -> f64 {
    pieces(top, u0, u1)
        .iter()
        .flat_map(|p| [p.1, p.3])
        .fold(f64::INFINITY, f64::min)
}

/// Area of the part of the unrolled rectangle [u0, u1] × [z0, z1] under the top (exact clipping).
pub fn area_under(top: &[(f64, f64)], u0: f64, u1: f64, z0: f64, z1: f64) -> f64 {
    let mut total = 0.0;
    for (ua, ha, ub, hb) in pieces(top, u0, u1) {
        let mut us = vec![ua, ub];
        for z in [z0, z1] {
            if (ha - z) * (hb - z) < 0.0 {
                us.push(ua + (ub - ua) * (z - ha) / (hb - ha));
            }
        }
        us.sort_by(f64::total_cmp);
        let g = |u: f64| (ha + (hb - ha) * (u - ua) / (ub - ua)).clamp(z0, z1) - z0;
        total += us
            .windows(2)
            .map(|w| (w[1] - w[0]) * (g(w[0]) + g(w[1])) / 2.0)
            .sum::<f64>();
    }
    total
}

fn u_of(p: V3, a: V2, dir: V2) -> f64 {
    (v2(p.x, p.y) - a).dot(dir)
}

/// Cuts the mesh with the plane u = c; the new edge vertex is a top vertex if both endpoints are top.
fn slice(mesh: &mut Mesh, top_v: &mut Vec<bool>, a: V2, dir: V2, c: f64, eps: f64) {
    let mut cache = HashMap::<(u32, u32), u32>::new();
    let (mut tris, mut faces) = (vec![], vec![]);
    let old = std::mem::take(&mut mesh.triangles);
    for (t, &f) in old.iter().zip(&mesh.face_of) {
        let d: Vec<f64> = t
            .iter()
            .map(|&i| {
                let d = u_of(mesh.positions[i as usize], a, dir) - c;
                if d.abs() <= eps {
                    0.0
                } else {
                    d
                }
            })
            .collect();
        if !(d.iter().any(|&x| x < 0.0) && d.iter().any(|&x| x > 0.0)) {
            tris.push(*t);
            faces.push(f);
            continue;
        }
        let mut poly: Vec<(u32, f64)> = vec![];
        for k in 0..3 {
            let (i, j) = (t[k], t[(k + 1) % 3]);
            let (di, dj) = (d[k], d[(k + 1) % 3]);
            poly.push((i, di));
            if di * dj < 0.0 {
                let v = *cache.entry((i.min(j), i.max(j))).or_insert_with(|| {
                    let (p, q) = (mesh.positions[i as usize], mesh.positions[j as usize]);
                    mesh.positions.push(p + (q - p) * (di / (di - dj)));
                    top_v.push(top_v[i as usize] && top_v[j as usize]);
                    (mesh.positions.len() - 1) as u32
                });
                poly.push((v, 0.0));
            }
        }
        for side in [-1.0, 1.0] {
            let part: Vec<u32> = poly
                .iter()
                .filter(|(_, d)| side * d >= 0.0)
                .map(|p| p.0)
                .collect();
            for k in 1..part.len().saturating_sub(1) {
                tris.push([part[0], part[k], part[k + 1]]);
                faces.push(f);
            }
        }
    }
    mesh.triangles = tris;
    mesh.face_of = faces;
}

/// Step at u = c from `zl` to `zr`: top vertices on the plane are duplicated (copies go to the
/// right). Up to the lower top both parts share every line of the plane, whatever ends on it (the
/// edge of an opening too); only the piece above is closed with a vertical face. Returns the copies.
fn split_step(
    mesh: &mut Mesh,
    top_v: &mut Vec<bool>,
    a: V2,
    dir: V2,
    c: f64,
    eps: f64,
    (zl, zr): (f64, f64),
) -> Vec<(u32, u32)> {
    let on = |m: &Mesh, i: u32| (u_of(m.positions[i as usize], a, dir) - c).abs() <= eps;
    let mut dup = HashMap::<u32, u32>::new();
    for i in 0..mesh.positions.len() as u32 {
        if top_v[i as usize] && on(mesh, i) {
            mesh.positions.push(mesh.positions[i as usize]);
            top_v.push(true);
            dup.insert(i, (mesh.positions.len() - 1) as u32);
        }
    }
    for t in &mut mesh.triangles {
        let cu: f64 = t
            .iter()
            .map(|&i| u_of(mesh.positions[i as usize], a, dir))
            .sum::<f64>()
            / 3.0;
        if cu > c {
            for i in t.iter_mut() {
                if let Some(&j) = dup.get(i) {
                    *i = j;
                }
            }
        }
    }
    let mut lower = HashMap::<u32, u32>::new();
    for (&l, &r) in &dup {
        mesh.positions[l as usize].z = zl;
        mesh.positions[r as usize].z = zr;
        let (high, low) = if zl > zr { (l, r) } else { (r, l) };
        lower.insert(high, low);
    }
    // an upright edge below a higher point passes through the lower one
    let upright = |m: &Mesh, i: u32, j: u32| {
        let (p, q) = (m.positions[i as usize], m.positions[j as usize]);
        v2(p.x - q.x, p.y - q.y).len() <= eps
    };
    for n in 0..mesh.triangles.len() {
        let t = mesh.triangles[n];
        let pair = (0..6).map(|k| (t[k % 3], t[(k + 1 + k / 3) % 3])).find(|&(y, v)| lower.contains_key(&y) && !top_v[v as usize] && upright(mesh, y, v));
        if let Some((y, v)) = pair {
            let x = lower[&y];
            mesh.triangles[n] = t.map(|i| if i == v { x } else { i });
            mesh.triangles.push(t.map(|i| if i == y { x } else { i }));
            mesh.face_of.push(mesh.face_of[n]);
        }
    }
    // open edges on the step plane → patch contours
    let mut edges = HashSet::<(u32, u32)>::new();
    for t in &mesh.triangles {
        for k in 0..3 {
            edges.insert((t[k], t[(k + 1) % 3]));
        }
    }
    let mut nxt = BTreeMap::<u32, u32>::new();
    for &(p, q) in &edges {
        if !edges.contains(&(q, p)) && on(mesh, p) && on(mesh, q) {
            nxt.insert(q, p);
        }
    }
    let face = mesh.face_of.iter().copied().max().map_or(0, |f| f + 1);
    while let Some((&s, _)) = nxt.iter().next() {
        let mut ring = vec![s];
        let mut cur = nxt.remove(&s).unwrap_or(s);
        while cur != s {
            ring.push(cur);
            match nxt.remove(&cur) {
                Some(n) => cur = n,
                None => break,
            }
        }
        let pos = |i: u32| mesh.positions[i as usize];
        // degenerate ears first (vertices on one vertical), then a fan
        let mut k = 0;
        while ring.len() > 3 && k < ring.len() {
            let n = ring.len();
            let (p, q, r) = (ring[(k + n - 1) % n], ring[k], ring[(k + 1) % n]);
            if (pos(q) - pos(p)).cross(pos(r) - pos(p)).len() <= eps * eps {
                mesh.triangles.push([p, q, r]);
                mesh.face_of.push(face);
                ring.remove(k);
                k = 0;
            } else {
                k += 1;
            }
        }
        for k in 1..ring.len().saturating_sub(1) {
            mesh.triangles.push([ring[0], ring[k], ring[k + 1]]);
            mesh.face_of.push(face);
        }
    }
    dup.into_iter().collect()
}

/// Gives every flat, edge-connected part of a face its own id and returns the face of each
/// part. A cut body marks all its sides with one id: that is no plane, and only a plane can be
/// filled again after a cut.
fn split_planes(mesh: &mut Mesh) -> Vec<u32> {
    fn root(up: &mut [usize], mut i: usize) -> usize {
        while up[i] != i {
            up[i] = up[up[i]];
            i = up[i];
        }
        i
    }
    let normal = |t: &[u32; 3]| {
        let [p, q, r] = t.map(|i| mesh.positions[i as usize]);
        (q - p).cross(r - p)
    };
    let mut up: Vec<usize> = (0..mesh.triangles.len()).collect();
    let mut first = HashMap::<(u32, u32), usize>::new();
    let mut flat_done = vec![false; mesh.triangles.len()];
    for (i, t) in mesh.triangles.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let j = *first.entry((a.min(b), a.max(b))).or_insert(i);
            if j == i || mesh.face_of[i] != mesh.face_of[j] {
                continue;
            }
            let (m, n) = (normal(t), normal(&mesh.triangles[j]));
            let (lm, ln) = (m.len(), n.len());
            // a sliver has no plane of its own: it joins one neighbour and links no two
            let sliver = if lm <= 1e-12 { Some(i) } else if ln <= 1e-12 { Some(j) } else { None };
            let join = match sliver {
                Some(s) => !std::mem::replace(&mut flat_done[s], true),
                // the far corner of the smaller one on the bigger one's plane: a needle's own normal is noise
                None => {
                    let (big, unit, other) = if lm >= ln { (i, m * (1.0 / lm), j) } else { (j, n * (1.0 / ln), i) };
                    let o = mesh.positions[mesh.triangles[big][0] as usize];
                    let far = mesh.triangles[other].iter().map(|&v| unit.dot(mesh.positions[v as usize] - o).abs());
                    far.fold(0.0, f64::max) <= 1e-7 && m.dot(n) > 0.0
                }
            };
            if join {
                let (x, y) = (root(&mut up, i), root(&mut up, j));
                up[x] = y;
            }
        }
    }
    let mut ids = HashMap::<usize, u32>::new();
    let mut faces = vec![];
    for i in 0..mesh.triangles.len() {
        let r = root(&mut up, i);
        let id = *ids.entry(r).or_insert_with(|| {
            faces.push(mesh.face_of[i]);
            (faces.len() - 1) as u32
        });
        mesh.face_of[i] = id;
    }
    faces
}

/// The ids of [`split_planes`] back to the faces; faces added since (step walls) get one new id.
fn join_planes(mesh: &mut Mesh, faces: &[u32]) {
    let new = faces.iter().max().map_or(0, |f| f + 1);
    for f in &mut mesh.face_of {
        *f = faces.get(*f as usize).copied().unwrap_or(new);
    }
}

/// The top face cannot be moved alone: some corner below it reaches the lowest point of the top (a
/// cut body has corners at the height of its openings all along the wall), the top goes below the
/// bottom, or it steps in the plane of an upright face that reaches it. A body with parts above its
/// top face keeps them, so it is never cut.
#[allow(clippy::too_many_arguments)]
fn needs_exact_cut(mesh: &Mesh, top_v: &[bool], a: V2, dir: V2, base: f64, top: &[(f64, f64)], cuts: &[f64], (ez, eps): (f64, f64)) -> bool {
    let highest = |lid: bool| mesh.positions.iter().zip(top_v).filter(|(_, &on)| on == lid).fold(f64::NEG_INFINITY, |m, (p, _)| m.max(p.z));
    let (lid, rest) = (highest(true), highest(false));
    if rest > lid + ez {
        return false;
    }
    let (lo, hi) = mesh.positions.iter().map(|&p| u_of(p, a, dir)).fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), u| (l.min(u), h.max(u)));
    let bottom = mesh.positions.iter().fold(f64::INFINITY, |m, p| m.min(p.z));
    let low = base + min_height(top, lo + eps, hi - eps);
    (rest > bottom + ez && rest >= low - ez)
        || low < bottom - ez
        || mesh.triangles.iter().any(|t| {
            let us = t.map(|i| u_of(mesh.positions[i as usize], a, dir));
            let on = t.iter().filter(|&&i| top_v[i as usize]).count();
            (1..3).contains(&on) && cuts.iter().any(|c| us.iter().all(|u| (u - c).abs() <= eps))
        })
}

/// No corner of the mesh lies above the top at its own place, on its own side of a step.
fn stays_under(mesh: &Mesh, a: V2, dir: V2, base: f64, top: &[(f64, f64)], (ez, eps): (f64, f64)) -> bool {
    mesh.triangles.iter().all(|t| {
        let p = t.map(|i| mesh.positions[i as usize]);
        let us = p.map(|p| u_of(p, a, dir));
        let (u0, u1) = (us[0].min(us[1]).min(us[2]), us[0].max(us[1]).max(us[2]));
        let upright = u1 - u0 <= 4.0 * eps;
        let spans = if upright { pieces(top, u0 - 2.0 * eps, u1 + 2.0 * eps) } else { pieces(top, u0 + eps, u1 - eps) };
        let high = spans.iter().fold(f64::NEG_INFINITY, |m, s| m.max(s.1).max(s.3));
        p.iter().zip(us).all(|(p, u)| {
            // the piece at the corner; on a step face the higher side counts
            let at = spans.iter().find(|s| u <= s.2 + 2.0 * eps).or(spans.last());
            let h = if upright { high } else { at.map_or(high, |s| s.1 + (s.3 - s.1) * (u - s.0) / (s.2 - s.0)) };
            p.z <= base + h + ez
        })
    })
}

/// The exact way: the body with its top raised, less the space above the polyline. False when the
/// boolean refuses the body, which then stays as it was.
#[allow(clippy::too_many_arguments)]
fn cut_above(mesh: &mut Mesh, top_v: &[bool], a: V2, dir: V2, base: f64, height: f64, top: &[(f64, f64)], cuts: &[f64], eps: f64) -> bool {
    let n = v2(-dir.y, dir.x);
    let raised = base + top.iter().fold(height, |m, t| m.max(t.1)) + 1.0;
    // in the wall's own frame a step and a face in its plane have exactly the same u
    let mut local = mesh.clone();
    let mut own = HashMap::<[u64; 3], V3>::new();
    let bits = |p: V3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
    for (i, p) in local.positions.iter_mut().enumerate() {
        let u = u_of(*p, a, dir);
        let u = cuts.iter().copied().find(|c| (u - c).abs() <= eps).unwrap_or(u);
        let q = v3(u, (v2(p.x, p.y) - a).dot(n), p.z);
        if !top_v[i] {
            own.insert(bits(q), *p);
        }
        *p = q;
    }
    let normals = |m: &Mesh| -> Vec<V3> {
        let of = |t: &[u32; 3]| {
            let [p, q, r] = t.map(|i| m.positions[i as usize]);
            (q - p).cross(r - p)
        };
        m.triangles.iter().map(of).collect()
    };
    let flat = normals(&local);
    for (p, _) in local.positions.iter_mut().zip(top_v).filter(|(_, &on)| on) {
        p.z = raised;
    }
    // a side with a long triangle past a corner of an opening folds over it when the top goes up
    if flat.iter().zip(normals(&local)).any(|(m, n)| m.len() > 1e-12 && m.dot(n) <= 0.0) {
        let all = local.positions.len();
        crate::face_fill::refill_faces(&mut local, top_v, all);
    }
    let span = |f: fn(&V3) -> f64| local.positions.iter().map(f).fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| (l.min(x), h.max(x)));
    let ((u0, u1), (w0, w1)) = (span(|p| p.x), span(|p| p.y));
    let (u0, u1, w0, w1) = (u0 - 1.0, u1 + 1.0, w0 - 1.0, w1 + 1.0);
    // a stretch lower than the boolean can tell from the bottom goes away as a whole
    let bottom = local.positions.iter().fold(f64::INFINITY, |m, p| m.min(p.z));
    let at = |h: f64| if (base + h - bottom).abs() <= 1e-5 { bottom } else { base + h };
    // the space above: its outline counter-clockwise in (u, z)
    let mut ring = vec![];
    for (ua, ha, ub, hb) in pieces(top, u0, u1) {
        for q in [v2(ua, at(ha)), v2(ub, at(hb))] {
            if ring.last().is_none_or(|l: &V2| (*l - q).len() > eps) {
                ring.push(q);
            }
        }
    }
    let below = ring.len();
    ring.extend([v2(u1, raised + 1.0), v2(u0, raised + 1.0)]);
    let Some(caps) = crate::mesh_ops::triangulate_region(&ring, &[]) else { return false };
    let lid = mesh.triangles.iter().position(|t| t.iter().all(|&i| top_v[i as usize]));
    let lid = lid.map_or(0, |t| mesh.face_of[t]);
    let step = mesh.face_of.iter().copied().max().map_or(0, |f| f + 1);
    let k = ring.len() as u32;
    let mut space = Mesh::default();
    for w in [w0, w1] {
        space.positions.extend(ring.iter().map(|p| v3(p.x, w, p.y)));
    }
    for t in caps {
        let [p, q, r] = t.map(|i| i as u32);
        space.triangles.extend([[p, q, r], [p + k, r + k, q + k]]);
        space.face_of.extend([step, step]);
    }
    for i in 0..k {
        let j = (i + 1) % k;
        space.triangles.extend([[i, i + k, j + k], [i, j + k, j]]);
        let upright = i as usize + 1 >= below || (ring[i as usize].x - ring[j as usize].x).abs() <= eps;
        let f = if upright { step } else { lid };
        space.face_of.extend([f, f]);
    }
    let cut = match crate::csg2::mesh_boolean(&local, &space, crate::csg::BoolOp::Subtract, crate::math::Tol::default()) {
        Ok(cut) => cut,
        Err(_e) => {
            #[cfg(test)]
            tests::WHY.set(format!("{_e:?}"));
            return false;
        }
    };
    if cut.mesh.triangles.is_empty() {
        return false;
    }
    *mesh = cut.mesh;
    for p in &mut mesh.positions {
        *p = own.get(&bits(*p)).copied().unwrap_or_else(|| {
            let q = a + dir * p.x + n * p.y;
            v3(q.x, q.y, p.z)
        });
    }
    true
}

/// Bodies cut exactly before, by the bits of all that shapes them: an edit builds every wall of
/// its storey again. In memory only; the older half goes when the newer one is full.
#[derive(Default)]
struct Memo {
    new: HashMap<Vec<u64>, Mesh>,
    old: HashMap<Vec<u64>, Mesh>,
    words: usize,
}

/// 8-byte words in one half of the memo: 16 MB.
const HALF: usize = 1 << 21;

static MEMO: LazyLock<Mutex<Memo>> = LazyLock::new(Default::default);

impl Memo {
    fn get(&mut self, key: &[u64]) -> Option<Mesh> {
        if let Some(m) = self.new.get(key) {
            return Some(m.clone());
        }
        let (key, m) = self.old.remove_entry(key)?;
        self.put(key, m.clone());
        Some(m)
    }

    fn put(&mut self, key: Vec<u64>, m: Mesh) {
        let words = key.len() + 3 * m.positions.len() + 2 * m.triangles.len();
        if words > HALF {
            return;
        }
        if self.words + words > HALF {
            self.old = std::mem::take(&mut self.new);
            self.words = 0;
        }
        self.words += words;
        self.new.insert(key, m);
    }
}

/// All that [`cut_above`] reads: the marks of the top face, the cuts and `eps` follow from these.
fn memo_key(mesh: &Mesh, a: V2, dir: V2, base: f64, height: f64, top: &[(f64, f64)]) -> Vec<u64> {
    let mut key = Vec::with_capacity(8 + 3 * mesh.positions.len() + 3 * mesh.triangles.len() + mesh.face_of.len() + 2 * top.len());
    key.extend([mesh.positions.len() as u64, mesh.triangles.len() as u64]);
    key.extend([a.x, a.y, dir.x, dir.y, base, height].map(f64::to_bits));
    key.extend(mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).map(f64::to_bits));
    key.extend(mesh.triangles.iter().flatten().chain(&mesh.face_of).map(|&i| u64::from(i)));
    key.extend(top.iter().flat_map(|t| [t.0, t.1]).map(f64::to_bits));
    key
}

/// [`cut_above`], done once for the same body.
#[allow(clippy::too_many_arguments)]
fn cut_once(mesh: &mut Mesh, top_v: &[bool], a: V2, dir: V2, base: f64, height: f64, top: &[(f64, f64)], cuts: &[f64], eps: f64) -> bool {
    #[cfg(test)]
    if tests::NO_MEMO.get() {
        return cut_above(mesh, top_v, a, dir, base, height, top, cuts, eps);
    }
    let memo = || MEMO.lock().unwrap_or_else(|e| e.into_inner());
    let key = memo_key(mesh, a, dir, base, height, top);
    if let Some(m) = memo().get(&key) {
        *mesh = m;
        return true;
    }
    // unlocked: other threads build storeys meanwhile
    let done = cut_above(mesh, top_v, a, dir, base, height, top, cuts, eps);
    // a refusal is not kept: a stop of the work around it looks the same
    if done {
        memo().put(key, mesh.clone());
    }
    done
}

/// Snaps the body top onto the polyline: cuts the mesh at the profile's kinks and steps and moves only
/// the top-face vertices (z = `base + height`, normal up); other faces at the same
/// elevation (the underside of a lintel above the wall) are left untouched. Mesh volume = [`integral`].
pub fn apply(mesh: &mut Mesh, a: V2, dir: V2, base: f64, height: f64, top: &[(f64, f64)]) {
    let zt = base + height;
    let ez = 1e-6 * zt.abs().max(1.0);
    let n0 = mesh.positions.len();
    let mut top_v = vec![false; mesh.positions.len()];
    for t in &mesh.triangles {
        let [p, q, r] = t.map(|i| mesh.positions[i as usize]);
        let flat = [p, q, r].iter().all(|v| (v.z - zt).abs() <= ez);
        if flat && (q - p).cross(r - p).z > 0.0 {
            for &i in t {
                top_v[i as usize] = true;
            }
        }
    }
    if !top_v.iter().any(|&b| b) {
        return;
    }
    let planes = split_planes(mesh);
    let (lo, hi) = mesh
        .positions
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), &p| {
            let u = u_of(p, a, dir);
            (l.min(u), h.max(u))
        });
    let eps = 1e-9 * (hi - lo).abs().max(1.0);
    let inside = |u: f64| u > lo + eps && u < hi - eps;
    let mut cuts: Vec<f64> = top.iter().map(|p| p.0).filter(|&u| inside(u)).collect();
    cuts.dedup_by(|x, y| (*x - *y).abs() <= eps);
    if needs_exact_cut(mesh, &top_v, a, dir, base, top, &cuts, (ez, eps)) {
        if cut_once(mesh, &top_v, a, dir, base, height, top, &cuts, eps) {
            join_planes(mesh, &planes);
            return;
        }
        #[cfg(test)]
        tests::REFUSED.set(true);
    }
    let above_lid = mesh.positions.iter().any(|p| p.z > zt + ez);
    let whole = (mesh.clone(), top_v.clone());
    for &c in &cuts {
        slice(mesh, &mut top_v, a, dir, c, eps);
    }
    let mut fixed = HashMap::<u32, f64>::new();
    for &c in &cuts {
        let at: Vec<f64> = top
            .iter()
            .filter(|t| (t.0 - c).abs() <= eps)
            .map(|t| t.1)
            .collect();
        let (hl, hr) = (at[0], at[at.len() - 1]);
        if (hr - hl).abs() > ez {
            for (l, r) in split_step(mesh, &mut top_v, a, dir, c, eps, (base + hl, base + hr)) {
                fixed.insert(l, hl);
                fixed.insert(r, hr);
            }
        }
    }
    for (i, p) in mesh.positions.iter_mut().enumerate() {
        if top_v[i] {
            // at an end face with a step, the value from the body's side is used
            let u = u_of(*p, a, dir);
            let at = || top.iter().filter(|t| (t.0 - u).abs() <= eps).map(|t| t.1);
            let end = if u <= lo + eps {
                at().next_back()
            } else if u >= hi - eps {
                at().next()
            } else {
                None
            };
            let h = fixed
                .get(&(i as u32))
                .copied()
                .or(end)
                .unwrap_or_else(|| height_at(top, u));
            p.z = base + h;
        }
    }
    // slice points inside a side face stayed at the old height: refill it from its outline
    crate::face_fill::refill_faces(mesh, &top_v, n0);
    // a side whose outline touches itself (openings with a common corner) is not filled again
    if !above_lid && !stays_under(mesh, a, dir, base, top, (ez, eps)) {
        let (mut exact, lid) = whole;
        if cut_once(&mut exact, &lid, a, dir, base, height, top, &cuts, eps) {
            *mesh = exact;
        } else {
            #[cfg(test)]
            tests::REFUSED.set(true);
        }
    }
    join_planes(mesh, &planes);
}

/// Snaps the body bottom onto the polyline `base` (u, dz from `zb`): the mirror of [`apply`]; the bottom face
/// (z = `zb`, normal down) becomes the top face after reflecting in z.
pub fn apply_base(mesh: &mut Mesh, a: V2, dir: V2, zb: f64, base: &[(f64, f64)]) {
    if base.is_empty() || base.iter().all(|p| p.1 == 0.0) {
        return;
    }
    let flip = |m: &mut Mesh| {
        for p in m.positions.iter_mut() {
            p.z = -p.z;
        }
        for t in m.triangles.iter_mut() {
            t.swap(1, 2);
        }
    };
    flip(mesh);
    let neg: Vec<(f64, f64)> = base.iter().map(|&(u, d)| (u, -d)).collect();
    apply(mesh, a, dir, -zb, 0.0, &neg);
    flip(mesh);
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local!(pub(super) static WHY: std::cell::Cell<String> = const { std::cell::Cell::new(String::new()) });
    thread_local!(pub(super) static NO_MEMO: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

    #[test]
    fn a_clamped_line_has_the_area_between_its_limits() {
        let line = [(0.0, 0.0), (4.0, 8.0), (4.0, 3.0), (6.0, 3.0)];
        let held = clamped(&line, 2.0, 6.0);
        assert_eq!(held, vec![(0.0, 2.0), (1.0, 2.0), (3.0, 6.0), (4.0, 6.0), (4.0, 3.0), (6.0, 3.0)]);
        let ring = [v2(0.0, 0.0), v2(6.0, 0.0), v2(6.0, 1.0), v2(0.0, 1.0)];
        let above = integral(&ring, v2(0.0, 0.0), v2(1.0, 0.0), &held) - 2.0 * 6.0;
        assert!((above - area_under(&line, 0.0, 6.0, 2.0, 6.0)).abs() < 1e-12, "{above}");
    }

    // the exact cut refused a body and the plain way took over
    thread_local!(pub(super) static REFUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

    /// A needle's own normal is noise: flatness is measured from the bigger triangle beside it.
    #[test]
    fn a_needle_stays_in_the_face_of_its_neighbour() {
        let mut mesh = Mesh {
            positions: vec![v3(0.0, 0.0, 0.0), v3(10.0, 0.0, 0.0), v3(5.0, -1e-6, 1e-12), v3(5.0, 5.0, 0.0)],
            triangles: vec![[1, 0, 2], [0, 1, 3]],
            face_of: vec![2, 2],
        };
        split_planes(&mut mesh);
        assert_eq!(mesh.face_of[0], mesh.face_of[1]);
    }

    fn rect(x0: f64, x1: f64, y0: f64, y1: f64) -> Vec<V2> {
        vec![v2(x0, y0), v2(x1, y0), v2(x1, y1), v2(x0, y1)]
    }

    #[test]
    fn flat_profile_equals_prism() {
        let r = rect(0.0, 4.0, 0.0, 0.3);
        let v = integral(&r, v2(0.0, 0.0), v2(1.0, 0.0), &[(0.0, 3.0), (4.0, 3.0)]);
        assert!((v - 4.0 * 0.3 * 3.0).abs() < 1e-12);
    }

    #[test]
    fn gable_and_step_integrate_exactly() {
        // gable: 3 m at the edges, 5 m mid-wall for a 4 m wall, thickness 0.2
        let r = rect(0.0, 4.0, -0.1, 0.1);
        let g = [(0.0, 3.0), (2.0, 5.0), (4.0, 3.0)];
        let v = integral(&r, v2(0.0, 0.0), v2(1.0, 0.0), &g);
        assert!((v - 0.2 * (4.0 * 3.0 + 4.0)).abs() < 1e-12, "{v}");
        // step 2 → 3 at u = 1, plan wider than the profile: edges are horizontal
        let s = [(0.0, 2.0), (1.0, 2.0), (1.0, 3.0), (2.0, 3.0)];
        let r = rect(-1.0, 3.0, 0.0, 1.0);
        let v = integral(&r, v2(0.0, 0.0), v2(1.0, 0.0), &s);
        assert!((v - (2.0 * 2.0 + 2.0 * 3.0)).abs() < 1e-12, "{v}");
        assert_eq!(height_at(&s, 1.0), 2.0);
        assert_eq!(height_at(&s, 1.5), 3.0);
    }

    #[test]
    fn mitred_and_rotated_footprint() {
        // axis at 90°, plan is a trapezoid (mitre), clockwise winding
        let r = vec![v2(0.0, 0.0), v2(0.2, 0.2), v2(0.2, 3.8), v2(0.0, 4.0)];
        let g = [(0.0, 3.0), (4.0, 5.0)];
        let v = integral(&r, v2(0.0, 0.0), v2(0.0, 1.0), &g);
        // h(u) = 3 + u/2; area 0.76, ū = 2 (symmetry)
        assert!((v - 0.76 * 4.0).abs() < 1e-12, "{v}");
    }

    fn prism(x0: f64, x1: f64, h: f64) -> Mesh {
        let tol = crate::Tol::default();
        let p = crate::Profile::new(rect(x0, x1, -0.1, 0.1), vec![], tol).unwrap();
        crate::Solid::extrude(&p, h, tol).triangulate().unwrap()
    }

    #[test]
    fn mesh_volume_matches_integral() {
        let r = rect(0.0, 4.0, -0.1, 0.1);
        for g in [
            vec![(0.0, 3.0), (2.0, 5.0), (4.0, 3.0)],
            vec![(0.0, 2.0), (1.5, 2.0), (1.5, 3.5), (5.0, 3.5)],
            vec![(-1.0, 3.0), (1.0, 2.0), (1.0, 4.0), (3.0, 4.0), (3.0, 2.5)],
            vec![(0.0, 4.0), (0.0, 2.0), (4.0, 2.5)],
        ] {
            let mut m = prism(0.0, 4.0, 3.0);
            apply(&mut m, v2(0.0, 0.0), v2(1.0, 0.0), 0.0, 3.0, &g);
            let q = integral(&r, v2(0.0, 0.0), v2(1.0, 0.0), &g);
            assert!(m.is_watertight(), "{g:?}");
            assert!(
                (m.volume() - q).abs() < 1e-9,
                "{g:?}: {} vs {q}",
                m.volume()
            );
        }
    }

    #[test]
    fn base_on_sloped_slab_matches_integral() {
        // bottom follows a sloped slab 0 → 0.4, polyline top: volume = ∫(top − bottom)
        let r = rect(0.0, 4.0, -0.1, 0.1);
        let (g, b) = (
            [(0.0, 3.0), (2.0, 5.0), (4.0, 3.0)],
            [(0.0, 0.0), (4.0, 0.4)],
        );
        let mut m = prism(0.0, 4.0, 3.0);
        apply(&mut m, v2(0.0, 0.0), v2(1.0, 0.0), 0.0, 3.0, &g);
        apply_base(&mut m, v2(0.0, 0.0), v2(1.0, 0.0), 0.0, &b);
        let q = integral(&r, v2(0.0, 0.0), v2(1.0, 0.0), &g)
            - integral(&r, v2(0.0, 0.0), v2(1.0, 0.0), &b);
        assert!(m.is_watertight());
        assert!((m.volume() - q).abs() < 1e-9, "{} vs {q}", m.volume());
    }

    #[test]
    fn downward_face_at_top_level_untouched() {
        // lintel above a wall: its underside at the top elevation faces down, so it is not a top face
        let mut m = prism(0.0, 4.0, 3.0);
        let lintel = prism(1.0, 2.0, 1.0);
        let off = m.positions.len() as u32;
        m.positions.extend(
            lintel
                .positions
                .iter()
                .map(|p| crate::math::v3(p.x, p.y, p.z + 3.0)),
        );
        m.triangles
            .extend(lintel.triangles.iter().map(|t| t.map(|i| i + off)));
        m.face_of.extend(&lintel.face_of);
        let g = [(0.0, 3.0), (2.0, 5.0), (4.0, 3.0)];
        apply(&mut m, v2(0.0, 0.0), v2(1.0, 0.0), 0.0, 3.0, &g);
        let low = m.positions[off as usize..off as usize + lintel.positions.len()]
            .iter()
            .filter(|p| (p.z - 3.0).abs() < 1e-12)
            .count();
        assert_eq!(low, 4);
    }

    #[test]
    fn opening_cut_under_profile() {
        let g = [(0.0, 3.0), (2.0, 5.0), (4.0, 3.0)];
        assert_eq!(min_height(&g, 1.0, 3.0), 4.0);
        assert_eq!(min_height(&g, -2.0, 0.5), 3.0);
        // opening 1..3 × 3.5..4.5 under the gable: minus two triangles above the slopes
        let a = area_under(&g, 1.0, 3.0, 3.5, 4.5);
        let exact = 2.0 - 2.0 * (0.5 * 0.5 * 0.5);
        assert!((a - exact).abs() < 1e-12, "{a}");
        assert!((area_under(&g, 1.0, 3.0, 0.0, 1.0) - 2.0).abs() < 1e-12);
        assert_eq!(area_under(&g, 0.0, 4.0, 6.0, 7.0), 0.0);
    }

    /// Walls of a closed plan, butt-joined at the corners, with windows: the bodies are the cut
    /// cells the display uses. No drawn vertex may stand above the top, at any angle or width.
    #[test]
    fn cut_wall_bodies_stay_under_their_top() {
        use crate::cut::cut_walls;
        use crate::layered::{join, layer_footprints, Layer, Opening, Strip};
        let tol = crate::math::Tol::default();
        let plan = [v2(0.0, 0.0), v2(9.9, 0.0), v2(9.9, 6.8), v2(0.0, 6.8)];
        let mut bad = vec![];
        for (rise, t, windows) in [(0.4, 0.2, true), (1.9, 0.4, true), (3.5, 0.4, true), (3.5, 0.6, false), (6.0, 0.4, true)] {
            let strips: Vec<Strip> = (0..4)
                .map(|i| Strip {
                    a: plan[i],
                    b: plan[(i + 1) % 4],
                    layers: vec![Layer::new(t)],
                    offset0: -t / 2.0,
                    base: 3.0,
                    height: 2.0 + rise,
                })
                .collect();
            let joined = join(&strips, tol).unwrap();
            let fps: Vec<_> = strips
                .iter()
                .enumerate()
                .map(|(i, s)| layer_footprints(s, &joined.pieces[i], i, tol).unwrap())
                .collect();
            let win = |along| Opening { along, width: 1.2, sill: 0.7, height: 1.2 };
            let ops: Vec<Vec<Opening>> = strips
                .iter()
                .map(|s| {
                    let l = (s.b - s.a).len();
                    if windows { vec![win(1.1), win(l - 2.3)] } else { vec![] }
                })
                .collect();
            let cut = cut_walls(&strips, &fps, &ops, &[], &[], tol);
            for (i, s) in strips.iter().enumerate() {
                let l = (s.b - s.a).len();
                // gable ends on the even walls, a level eave on the others
                let top = if i % 2 == 0 {
                    vec![(0.0, 2.0), (l / 2.0, 2.0 + rise), (l, 2.0)]
                } else {
                    vec![(0.0, 2.0), (l, 2.0)]
                };
                for body in cut.walls[i].iter().flatten() {
                    let mut m = body.as_ref().unwrap().mesh.clone();
                    apply(&mut m, s.a, s.dir(), s.base, s.height, &top);
                    let over = m
                        .triangles
                        .iter()
                        .flatten()
                        .map(|&v| m.positions[v as usize])
                        .map(|p| p.z - s.base - height_at(&top, u_of(p, s.a, s.dir())))
                        .fold(0.0, f64::max);
                    // the face numbers of the cut body survive (and one for step walls)
                    if over > 1e-6 || !m.is_watertight() || m.face_of.iter().any(|&f| f > 3) {
                        bad.push((rise, t, windows, i, over, m.is_watertight()));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "(rise, thickness, windows, wall, above the top, closed): {bad:?}");
    }

    /// The wall between two roofs, higher than both: its top steps down and up again where the
    /// lower roof begins and ends.
    #[test]
    fn a_wall_whose_top_steps_between_two_roofs_stays_under_it() {
        use crate::cut::cut_walls;
        use crate::layered::{join, layer_footprints, Layer, Opening, Strip};
        let tol = crate::math::Tol::default();
        let plan = [v2(0.0, 0.0), v2(10.0, 0.0), v2(10.0, 8.0), v2(0.0, 8.0)];
        let (high, low, mid) = (2.755845082, 1.835720559, 2.255845082);
        let down = vec![(0.0, high), (1.4, high), (1.4, low), (2.0, mid), (6.0, mid), (6.6, low), (6.6, high), (8.0, high)];
        let up = vec![(0.0, low), (1.4, low), (1.4, high), (5.3, high), (5.3, low), (8.0, low)];
        let mut bad = vec![];
        for (n, top) in [down, up].iter().enumerate() {
            for (layers, height, windows) in [
                (&[0.38][..], 9.0, false),
                (&[0.01, 0.1, 0.25, 0.02][..], 9.0, false),
                (&[0.38][..], 9.0, true),
                (&[0.01, 0.1, 0.25, 0.02][..], 6.0, true),
                (&[0.38][..], 3.0, true),
            ] {
                let total: f64 = layers.iter().sum();
                let strips: Vec<Strip> = (0..4)
                    .map(|i| Strip {
                        a: plan[i],
                        b: plan[(i + 1) % 4],
                        layers: layers.iter().map(|&t| Layer::new(t)).collect(),
                        offset0: -total / 2.0,
                        base: 0.0,
                        height,
                    })
                    .collect();
                let joined = join(&strips, tol).unwrap();
                let fps: Vec<_> = strips.iter().enumerate().map(|(i, s)| layer_footprints(s, &joined.pieces[i], i, tol).unwrap()).collect();
                // the first window lies across the step, under both parts of the top
                let win = |along| Opening { along, width: 1.2, sill: 0.5, height: 1.0 };
                let ops: Vec<Vec<Opening>> = (0..4).map(|i| if windows && i == 1 { vec![win(0.9), win(3.5)] } else { vec![] }).collect();
                let cut = cut_walls(&strips, &fps, &ops, &[], &[], tol);
                let s = &strips[1];
                for body in cut.walls[1].iter().flatten() {
                    let mut m = body.as_ref().unwrap().mesh.clone();
                    let closed = m.is_watertight();
                    apply(&mut m, s.a, s.dir(), s.base, s.height, top);
                    let over = |v: u32| {
                        let p = m.positions[v as usize];
                        let u = u_of(p, s.a, s.dir());
                        let at = top.iter().filter(|t| (t.0 - u).abs() < 1e-6).map(|t| t.1).fold(height_at(top, u), f64::max);
                        p.z - at
                    };
                    let over = m.triangles.iter().flatten().map(|&v| over(v)).fold(0.0, f64::max);
                    if over > 1e-6 || (closed && !m.is_watertight()) {
                        bad.push((n, layers.len(), height, windows, over, m.is_watertight()));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "(top, layers, height, windows, above the top, closed): {bad:?}");
    }

    /// The highest a triangle rises above the top that holds over its own stretch of the wall.
    fn above(top: &[(f64, f64)], t: [(f64, f64); 3]) -> f64 {
        let (u0, u1) = (t[0].0.min(t[1].0).min(t[2].0), t[0].0.max(t[1].0).max(t[2].0));
        if u1 - u0 < 1e-6 {
            // on a step face the higher side counts
            let near = pieces(top, u0 - 1e-6, u1 + 1e-6);
            let high = near.iter().fold(f64::NEG_INFINITY, |m, p| m.max(p.1).max(p.3));
            return t.iter().map(|p| p.1 - high).fold(f64::NEG_INFINITY, f64::max);
        }
        let mut over = f64::NEG_INFINITY;
        for (ua, ha, ub, hb) in pieces(top, u0, u1) {
            if ub - ua > 1e-6 {
                for p in clip(&clip(&t, ua, 1.0), ub, -1.0) {
                    over = over.max(p.1 - ha - (hb - ha) * (p.0 - ua) / (ub - ua));
                }
            }
        }
        over
    }

    /// The same mesh to the last bit.
    fn same(p: &Mesh, q: &Mesh) -> bool {
        let bits = |m: &Mesh| m.positions.iter().flat_map(|p| [p.x, p.y, p.z]).map(f64::to_bits).collect::<Vec<_>>();
        bits(p) == bits(q) && p.triangles == q.triangles && p.face_of == q.face_of
    }

    /// Whatever shapes a body, its last bit too, makes it another body in the memo; the memo
    /// stays within its size and keeps what is asked for.
    #[test]
    fn the_memo_tells_every_change_of_a_body() {
        use crate::layered::Opening;
        let win = Opening { along: 3.0, width: 1.2, sill: 0.9, height: 1.2 };
        let one = Body { t: 0.3, height: 9.0, top: vec![(0.0, 1.2), (4.5, 4.2), (LEN, 1.2)], base: vec![], ops: vec![win], miter: (1.0, 1.0), turned: true };
        let next = |x: f64| f64::from_bits(x.to_bits() + 1);
        let mut others = vec![one.clone(); 9];
        others[1].t = 0.31;
        others[2].height = 9.5;
        others[3].top[1].1 = next(4.2);
        others[4].top[1].0 = next(4.5);
        others[5].ops[0].along = 3.1;
        others[6].ops[0].height = 1.3;
        others[7].miter.0 = 0.0;
        others[8].turned = false;
        let key = |b: &Body| {
            let (m, _, a, dir) = b.build();
            memo_key(&m, a, dir, 3.0, b.height, &b.top)
        };
        let keys: HashSet<Vec<u64>> = others.iter().map(key).collect();
        assert_eq!(keys.len(), others.len());
        let (m, _, a, dir) = one.build();
        let mut raised = m.clone();
        raised.face_of[0] += 1;
        assert!(!keys.contains(&memo_key(&raised, a, dir, 3.0, 9.0, &one.top)) && !keys.contains(&memo_key(&m, a, dir, next(3.0), 9.0, &one.top)));
        assert_eq!(others.iter().filter_map(Body::fault).collect::<Vec<_>>(), Vec::<String>::new());

        let mut memo = Memo::default();
        for k in 0..3000 {
            memo.put(vec![k; 2000], m.clone());
            assert!(memo.get(&vec![0; 2000]).is_some_and(|x| same(&x, &m)), "in use: {k}");
            assert!(memo.words <= HALF && memo.new.len() + memo.old.len() <= 2 * HALF / 2000);
        }
        assert!(memo.get(&vec![1; 2000]).is_none(), "out of use");
        memo.put(vec![7; HALF + 1], m.clone());
        assert!(memo.get(&vec![7; HALF + 1]).is_none() && memo.get(&vec![0; 2000]).is_some(), "too big to keep");
    }

    /// A cut stopped with the work around it says nothing about the body: the next one is whole.
    #[test]
    fn a_stopped_cut_is_not_remembered() {
        use crate::layered::Opening;
        let win = Opening { along: 2.7, width: 1.2, sill: 0.9, height: 1.2 };
        let top = vec![(0.0, 4.2), (3.3, 4.2), (3.3, 1.15), (LEN, 1.15)];
        let body = Body { t: 0.27, height: 9.0, top, base: vec![], ops: vec![win], miter: (0.0, 0.0), turned: true };
        let (uncut, _, a, dir) = body.build();
        let build = |alone: bool| {
            let mut m = uncut.clone();
            NO_MEMO.set(alone);
            REFUSED.set(false);
            apply(&mut m, a, dir, 3.0, body.height, &body.top);
            NO_MEMO.set(false);
            (m, REFUSED.get())
        };
        let (whole, refused) = build(true);
        assert!(!refused);
        let stop = crate::cancel::Token::new();
        stop.cancel();
        let (_, refused) = crate::cancel::scope(&stop, || build(false));
        assert!(refused, "the stop reaches the cut");
        for _ in 0..2 {
            let (m, refused) = build(false);
            assert!(!refused && same(&m, &whole));
        }
    }

    #[derive(Debug, Clone)]
    struct Body {
        t: f64,
        height: f64,
        top: Vec<(f64, f64)>,
        /// The line of its bottom, empty where it is level.
        base: Vec<(f64, f64)>,
        ops: Vec<crate::layered::Opening>,
        miter: (f64, f64),
        turned: bool,
    }

    const LEN: f64 = 9.0;

    impl Body {
        /// The uncut body with its outline, its axis and the long sides' ends.
        fn build(&self) -> (Mesh, [V2; 4], V2, V2) {
            use crate::cut::{cut_prism, opening_cutter, Cutter};
            let (a, dir) = if self.turned { (v2(3.1, -7.7), v2(0.8, 0.6)) } else { (v2(0.0, 0.0), v2(1.0, 0.0)) };
            let s = crate::layered::Strip { a, b: a + dir * LEN, layers: vec![crate::layered::Layer::new(self.t)], offset0: -self.t / 2.0, base: 3.0, height: self.height };
            let n = s.normal();
            let h = self.t / 2.0;
            let at = |u: f64, w: f64| a + dir * u + n * w;
            let ring = [at(self.ends(-h).0, -h), at(self.ends(-h).1, -h), at(self.ends(h).1, h), at(self.ends(h).0, h)];
            let cutters: Vec<Cutter> = self.ops.iter().map(|o| opening_cutter(&s, o)).collect();
            let refs: Vec<&Cutter> = cutters.iter().collect();
            (cut_prism(&ring, 3.0, 3.0 + self.height, &refs, crate::math::Tol::default()).unwrap().mesh, ring, a, dir)
        }

        fn ends(&self, w: f64) -> (f64, f64) {
            (self.miter.0 * w, LEN - self.miter.1 * w)
        }

        /// What is wrong with the body under its top.
        fn fault(&self) -> Option<String> {
            let (uncut, ring, a, dir) = self.build();
            let (was, ids) = (uncut.is_watertight(), uncut.face_of.iter().copied().max().unwrap_or(0));
            REFUSED.set(false);
            // without the memo, then twice with it
            let built = [true, false, false].map(|off| {
                let mut m = uncut.clone();
                NO_MEMO.set(off);
                apply(&mut m, a, dir, 3.0, self.height, &self.top);
                apply_base(&mut m, a, dir, 3.0, &self.base);
                NO_MEMO.set(false);
                m
            });
            let alike = built[1..].iter().all(|m| same(m, &built[0]));
            let [_, _, m] = built;
            let refused = REFUSED.get();
            let floor: Vec<(f64, f64)> = self.base.iter().map(|&(u, z)| (u, -z)).collect();
            let area = |u0: f64, u1: f64, z0: f64, z1: f64| area_under(&self.top, u0, u1, z0, z1) - area_under(&self.base, u0, u1, z0, z1);
            let (top, n, h) = (&self.top, v2(-dir.y, dir.x), self.t / 2.0);
            let gone: f64 = self.ops.iter().map(|o| area(o.along, o.along + o.width, o.sill, o.sill + o.height)).sum();
            let (mut over, mut sides) = (f64::NEG_INFINITY, [0.0; 2]);
            for tri in &m.triangles {
                let p = tri.map(|i| m.positions[i as usize]);
                over = over.max(above(top, p.map(|p| (u_of(p, a, dir), p.z - 3.0))));
                if !floor.is_empty() {
                    over = over.max(above(&floor, p.map(|p| (u_of(p, a, dir), 3.0 - p.z))));
                }
                let w = p.map(|p| (v2(p.x, p.y) - a).dot(n));
                for (k, face) in [-h, h].into_iter().enumerate() {
                    if w.iter().all(|w| (w - face).abs() < 1e-6) {
                        sides[k] += (p[1] - p[0]).cross(p[2] - p[0]).len() / 2.0;
                    }
                }
            }
            let volume = m.volume() - (integral(&ring, a, dir, top) - integral(&ring, a, dir, &self.base) - gone * self.t);
            let side = [-h, h].map(|w| area(self.ends(w).0, self.ends(w).1, 0.0, 1e3) - gone);
            let side = (sides[0] - side[0]).abs().max((sides[1] - side[1]).abs());
            let closed = was && m.is_watertight();
            let face = m.face_of.iter().copied().max().unwrap_or(0);
            // a stretch as low as the tolerance may go away as a whole
            let tol = if top.iter().any(|p| p.1 < 1e-5) { 1e-4 } else { 1e-6 };
            let ok = over <= 1e-6 && volume.abs() <= tol && side <= tol && closed && !refused && alike && face <= ids + if self.base.is_empty() { 1 } else { 2 };
            (!ok).then(|| format!("over {over:.6} volume {volume:.6} side {side:.6} closed {was} {closed} refused {refused} {} alike {alike} faces {ids} {face}: {self:?}", WHY.take()))
        }
    }

    /// Tops of a wall, 4.2 m at their high places and `low` at the others, with the places of their kinks.
    fn tops(low: f64) -> Vec<(Vec<(f64, f64)>, Vec<f64>)> {
        let hi = 4.2;
        let mut out = vec![
            // a gable, a valley, a hip or a gable cut off, two lean-tos, a knee wall with level parts
            (vec![(0.0, low), (4.5, hi), (LEN, low)], vec![4.5]),
            (vec![(0.0, hi), (4.5, low), (LEN, hi)], vec![4.5]),
            (vec![(0.0, low), (3.0, hi), (6.3, hi), (LEN, low)], vec![3.0, 6.3]),
            (vec![(0.0, low), (LEN, hi)], vec![4.5]),
            (vec![(0.0, hi), (LEN, low)], vec![4.5]),
            (vec![(0.0, low), (1.5, low), (4.5, hi), (7.5, low), (LEN, low)], vec![1.5, 4.5]),
            // a slope that ends in a step, a gable beside a lower roof
            (vec![(0.0, hi), (3.0, 3.1), (3.0, low), (LEN, low + 0.4)], vec![3.0]),
            (vec![(0.0, low), (3.0, hi), (6.3, 2.9), (6.3, low), (LEN, low)], vec![3.0, 6.3]),
        ];
        for (p, q) in [(hi, low), (low, hi)] {
            out.push((vec![(0.0, p), (3.0, p), (3.0, q), (LEN, q)], vec![3.0]));
            out.push((vec![(0.0, p), (3.0, p), (3.0, q), (6.3, q), (6.3, p), (LEN, p)], vec![3.0, 6.3]));
        }
        out
    }

    /// Walls 1 to 60 cm thick under steps, gables, valleys, hips, lean-tos and knee walls, their low
    /// places from the bottom to above the heads of the openings; windows and doors moved over every
    /// kink, one or two, also touching at a corner. The body is closed, no point of it lies above
    /// the top at its own place, volume and long sides are those of the outline less the openings, and the exact cut refuses
    /// none. Some stand on a stepped or sloped line.
    #[test]
    fn bodies_under_any_top_are_exact_wherever_the_openings_are() {
        use crate::layered::Opening;
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut pick = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) as usize % n
        };
        let thick = [0.1, 0.2, 0.3, 0.38, 0.5];
        let mut bodies = vec![];
        for low in [2.8, 2.1, 1.5, 0.9, 0.6, 0.05, 1e-6] {
            for (top, kinks) in tops(low) {
                for c in kinks {
                    for (sill, height) in [(0.9, 1.2), (0.0, 2.1), (1.4, 1.1)] {
                        let w = 1.2;
                        for along in [c - w - 0.3, c - w - 0.01, c - w, c - w + 0.01, c - w / 2.0, c - 0.01, c, c + 0.01, c + 0.3] {
                            // clear of the mitred end
                            if along < 0.28 {
                                continue;
                            }
                            let k = bodies.len();
                            let ops = vec![Opening { along, width: w, sill, height }];
                            bodies.push(Body { t: thick[k % 5], height: 9.0, top: top.clone(), base: vec![], ops, miter: (1.0, 1.0), turned: k % 2 == 1 });
                        }
                    }
                }
                // two windows with a corner in common
                let ops = vec![Opening { along: 1.0, width: 1.0, sill: 0.9, height: 1.2 }, Opening { along: 2.0, width: 1.0, sill: 2.1, height: 0.5 }];
                bodies.push(Body { t: 0.3, height: 9.0, top, base: vec![], ops, miter: (0.0, 1.0), turned: false });
            }
        }
        for _ in 0..2000 {
            let low = [0.05, 0.7, 1.4, 2.1, 2.5, 2.756, 3.3][pick(7)];
            let all = tops(low);
            let (top, kinks) = all[pick(all.len())].clone();
            let ops = kinks
                .iter()
                .take(1 + pick(2))
                .map(|c| {
                    let width = [0.4, 0.9, 1.2][pick(3)];
                    let along = c + [0.0, -width, -width / 2.0, 0.01, -0.01, 0.1 * pick(12) as f64 - width][pick(6)];
                    let (sill, height) = [(0.0, 2.1), (0.9, 1.2), (0.5, 1.6), (1.4, 0.7)][pick(4)];
                    Opening { along: along.max(0.4), width, sill, height }
                })
                .collect();
            let miter = ([-1.0, 0.0, 1.0][pick(3)], [-1.0, 0.0, 1.0][pick(3)]);
            let base = if low < 0.7 {
                vec![]
            } else {
                [vec![], vec![], vec![(0.0, 0.0), (3.0, 0.0), (3.0, 0.3), (LEN, 0.3)], vec![(0.0, 0.5), (LEN, 0.1)]][pick(4)].clone()
            };
            bodies.push(Body { t: [0.01, 0.1, 0.2, 0.38, 0.6][pick(5)], height: [2.7, 3.0, 6.0, 9.0][pick(4)], top, base, ops, miter, turned: pick(2) == 1 });
        }
        let bad: Vec<String> = std::thread::scope(|s| {
            let parts: Vec<_> = bodies.chunks(bodies.len().div_ceil(4)).map(|part| s.spawn(move || part.iter().filter_map(Body::fault).collect::<Vec<_>>())).collect();
            parts.into_iter().flat_map(|p| p.join().unwrap()).collect()
        });
        let some: Vec<&str> = bad.iter().step_by((bad.len() / 25).max(1)).map(String::as_str).collect();
        assert!(bad.is_empty(), "{} of {} bodies:\n{}", bad.len(), bodies.len(), some.join("\n"));
    }

    /// An arc wall between two straight ones, with and without a window, under a kinked sloped top.
    #[test]
    fn arc_wall_bodies_stay_under_their_top() {
        use crate::arc::{arc_bodies, arc_walls, ArcAxis};
        use crate::layered::{Layer, Opening, Strip};
        let tol = crate::math::Tol::default();
        let strip = |a, b| Strip { a, b, layers: vec![Layer::new(0.4)], offset0: -0.2, base: 3.0, height: 9.0 };
        let strips = [strip(v2(0.0, 0.0), v2(8.0, 0.0)), strip(v2(8.0, 0.0), v2(8.0, 6.0)), strip(v2(0.0, 6.0), v2(0.0, 0.0))];
        let mut bad = vec![];
        for bulge in [0.2, -0.2, 0.6] {
            let ax = ArcAxis::new(strips[0].a, strips[0].b, bulge, tol).unwrap();
            let l = ax.length();
            let walls = arc_walls(&strips, &[bulge, 0.0, 0.0], tol).unwrap();
            let top = [(0.0, 3.0), (l * 0.4, 5.5), (l, 3.2)];
            for windows in [false, true] {
                let ops = if windows { vec![Opening { along: 1.5, width: 1.2, sill: 0.7, height: 1.2 }] } else { vec![] };
                for body in arc_bodies(&strips[0], bulge, &walls.rings[0], &ops, tol).unwrap().iter().flatten() {
                    let mut m = body.as_ref().unwrap().mesh.clone();
                    let closed = m.is_watertight();
                    apply_arc(&mut m, &ax, 3.0, 9.0, &top);
                    let over = m
                        .triangles
                        .iter()
                        .flatten()
                        .map(|&v| m.positions[v as usize])
                        .map(|p| p.z - 3.0 - height_at(&top, ax.param_of(v2(p.x, p.y)).clamp(0.0, l)))
                        .fold(0.0, f64::max);
                    if over > 1e-6 || (closed && !m.is_watertight()) {
                        bad.push((bulge, windows, over, closed, m.is_watertight()));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "(bulge, windows, above the top, closed before, closed after): {bad:?}");
    }
}

/// Like [`apply`] for a wall with an arc axis: u is the length along the axis, profile kinks are radial planes.
pub fn apply_arc(mesh: &mut Mesh, ax: &crate::arc::ArcAxis, base: f64, height: f64, top: &[(f64, f64)]) {
    let zt = base + height;
    let ez = 1e-6 * zt.abs().max(1.0);
    let n0 = mesh.positions.len();
    let mut top_v = vec![false; mesh.positions.len()];
    for t in &mesh.triangles {
        let [p, q, r] = t.map(|i| mesh.positions[i as usize]);
        let flat = [p, q, r].iter().all(|v| (v.z - zt).abs() <= ez);
        if flat && (q - p).cross(r - p).z > 0.0 {
            for &i in t {
                top_v[i as usize] = true;
            }
        }
    }
    if !top_v.iter().any(|&b| b) {
        return;
    }
    let planes = split_planes(mesh);
    let len = ax.length();
    let mut cuts: Vec<f64> = top.iter().map(|p| p.0).filter(|&u| u > 1e-9 && u < len - 1e-9).collect();
    cuts.dedup_by(|x, y| (*x - *y).abs() <= 1e-9);
    for &c in &cuts {
        // the radial plane through the centre at axis length c
        slice(mesh, &mut top_v, ax.center, ax.tangent_at(c), 0.0, 1e-9);
    }
    for (i, p) in mesh.positions.iter_mut().enumerate() {
        if top_v[i] {
            let u = ax.param_of(v2(p.x, p.y)).clamp(0.0, len);
            p.z = base + height_at(top, u);
        }
    }
    crate::face_fill::refill_faces(mesh, &top_v, n0);
    join_planes(mesh, &planes);
}

/// ∫ h(u) dA over the plan ring of an arc wall (u is length along the axis): in 1° sectors and at kinks;
/// `exact` is the exact ring area (chords give slightly less), corrected by the area ratio.
pub fn integral_arc(ring: &[V2], exact: f64, ax: &crate::arc::ArcAxis, top: &[(f64, f64)]) -> f64 {
    let poly = |pts: &[V2]| {
        let mut s = 0.0;
        for i in 0..pts.len() {
            s += pts[i].cross(pts[(i + 1) % pts.len()]);
        }
        s / 2.0
    };
    let whole = poly(ring).abs();
    if top.is_empty() || whole <= 0.0 {
        return 0.0;
    }
    let len = ax.length();
    let mut us = vec![0.0, len];
    us.extend(top.iter().map(|p| p.0).filter(|&u| u > 1e-9 && u < len - 1e-9));
    us.sort_by(f64::total_cmp);
    us.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let step = (1f64.to_radians() * ax.radius).max(1e-4);
    let half = |pts: Vec<V2>, s: f64, fwd: bool| -> Vec<V2> {
        let t = ax.tangent_at(s) * if fwd { 1.0 } else { -1.0 };
        let mut out = vec![];
        for i in 0..pts.len() {
            let (p, q) = (pts[i], pts[(i + 1) % pts.len()]);
            let (fp, fq) = ((p - ax.center).dot(t), (q - ax.center).dot(t));
            if fp >= 0.0 {
                out.push(p);
            }
            if (fp >= 0.0) != (fq >= 0.0) {
                out.push(p + (q - p) * (fp / (fp - fq)));
            }
        }
        out
    };
    let mut total = 0.0;
    for pair in us.windows(2) {
        let n = ((pair[1] - pair[0]) / step).ceil().max(1.0) as usize;
        for k in 0..n {
            let s0 = pair[0] + (pair[1] - pair[0]) * k as f64 / n as f64;
            let s1 = pair[0] + (pair[1] - pair[0]) * (k + 1) as f64 / n as f64;
            let mut pts = ring.to_vec();
            if s0 > 1e-9 {
                pts = half(pts, s0, true);
            }
            if s1 < len - 1e-9 {
                pts = half(pts, s1, false);
            }
            if pts.len() >= 3 {
                let h = 0.5 * (height_at(top, s0 + 1e-7) + height_at(top, s1 - 1e-7));
                total += poly(&pts).abs() * h;
            }
        }
    }
    total * exact / whole
}
