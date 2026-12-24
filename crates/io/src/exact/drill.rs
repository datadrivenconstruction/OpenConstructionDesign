// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An extrusion or revolution with its cuts as one exact body. A cut is taken only when it
//! enters flat faces square on, lies strictly inside them and meets no other wall of the body
//! or of another cut; anything else is refused with the reason, never approximated.

use std::f64::consts::{PI, TAU};

use ddc_geom::component::{Base, CutTool, Cutter, Drilled};
use ddc_geom::gsolid::Frame;
use ddc_geom::math::{v2, v3, V2, V3};
use ddc_geom::mesh::Mesh;

use super::build::{self, Bld, Seg};
use super::{Ax3, Body, Curve, Surface};

/// Lengths closer than this are the same, m.
const EPS: f64 = 1e-6;
/// Samples per turn of a circle in the containment tests.
const FINE: usize = 720;
const COARSE: usize = 64;

/// The exact body of `d`, checked: every edge twice in opposite directions and the Euler
/// characteristic of the holes it was given.
pub fn drilled(d: &Drilled) -> Result<Body, String> {
    let base = match &d.base {
        Base::Extrusion { profile, start, end, at } => build::extrusion(profile, *start, *end, at)?,
        Base::Revolution { profile, axis, angle, at } => build::revolve(profile, v2(0.0, 0.0), *axis, 0.0, *angle, at)?,
    };
    base.check()?;
    let chi = euler(&base);
    if d.cuts.is_empty() {
        return Ok(base);
    }
    if base.shells.len() != 1 {
        return Err("a cut into a body with inner shells".into());
    }
    let margin = margin(&base);
    let mut k = Bld { b: base };
    let mut done: Vec<Taken> = vec![];
    let mut through = 0i64;
    let cuts: Vec<Cutter> = d.cuts.iter().zip(idle(d, margin)).filter(|(_, idle)| idle.is_none()).map(|(c, _)| c.clone()).collect();
    for c in merged(&cuts) {
        through += cut(&mut k, &c, &d.uncut, margin, &mut done)?;
    }
    let body = k.b;
    body.check()?;
    let (got, want) = (euler(&body), chi - 2 * through);
    if got != want {
        return Err(format!("the Euler characteristic is {got}, {want} was expected"));
    }
    Ok(body)
}

/// How far a mesh may lie inside a curved wall of `b`: the sag of its chords.
fn margin(b: &Body) -> f64 {
    let curve = b
        .faces
        .iter()
        .map(|f| match &f.surface {
            Surface::Cylinder { r, .. } | Surface::Sphere { r, .. } | Surface::Cone { r, .. } => *r,
            Surface::Torus { major, minor, .. } => major + minor,
            _ => 0.0,
        })
        .fold(0.0, f64::max);
    EPS + curve * (1.0 - (PI / 32.0).cos())
}

/// Why a requested cut has no face of its own in the result.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Idle {
    /// It lies wholly outside the body.
    Outside,
    /// It lies wholly inside another cut.
    Swallowed,
}

/// An outline round the cutter (`outer`) or inside it, in its (x, y), and its depth.
fn reach(c: &Cutter, outer: bool) -> Option<(Vec<V2>, [f64; 2])> {
    match &c.tool {
        CutTool::Round(m) => {
            let p = pieces(m);
            let z = [p.first()?.z[0], p.last()?.z[1]];
            let radii = p.iter().flat_map(|p| p.r);
            let r = if outer { radii.fold(0.0, f64::max) / (PI / COARSE as f64).cos() } else { radii.fold(f64::MAX, f64::min) };
            Some((circle_points(r, COARSE), z))
        }
        CutTool::Prism { section, z } => Some((seg_points(&build::rings(section).into_iter().next()?, COARSE * 4), *z)),
    }
}

/// Whether `p` is inside the closed mesh: an odd number of crossings along a skew ray.
fn enclosed(mesh: &Mesh, p: V3) -> bool {
    let dir = v3(0.5773, 0.5812, 0.5735);
    let crossings = mesh.triangles.iter().filter(|t| {
        let [a, b, c] = t.map(|i| mesh.positions[i as usize]);
        let (u, v) = (b - a, c - a);
        let h = dir.cross(v);
        let det = u.dot(h);
        if det.abs() < 1e-18 {
            return false;
        }
        let s = p - a;
        let q = s.cross(u);
        let (x, y) = (s.dot(h) / det, dir.dot(q) / det);
        x >= 0.0 && y >= 0.0 && x + y <= 1.0 && v.dot(q) / det > 0.0
    });
    crossings.count() % 2 == 1
}

fn outside(c: &Cutter, uncut: &Mesh, margin: f64) -> bool {
    let Some((ring, z)) = reach(c, true) else { return false };
    // no wall of the body reaches into the tool, so it is all inside or all outside
    !intrudes(uncut, &c.at, &ring, [z[0] + EPS, z[1] - EPS], margin)
        && !enclosed(uncut, world(&c.at, ring[0].x, ring[0].y, (z[0] + z[1]) / 2.0))
}

/// Whether `c` lies wholly inside `o`, both along one direction. Cautious: false when unsure.
fn within(c: &Cutter, o: &Cutter) -> bool {
    if c.at.z.cross(o.at.z).len() >= 1e-9 {
        return false;
    }
    let (Some((a, za)), Some((b, zb))) = (reach(c, true), reach(o, false)) else { return false };
    let level = |z: f64| local(&o.at, world(&c.at, 0.0, 0.0, z)).z;
    let (p, q) = (level(za[0]), level(za[1]));
    if p.min(q) < zb[0] - EPS || p.max(q) > zb[1] + EPS {
        return false;
    }
    let a: Vec<V2> = a.iter().map(|p| local(&o.at, world(&c.at, p.x, p.y, za[0]))).map(|p| v2(p.x, p.y)).collect();
    let held = |p: V2| inside(p, &b) || (0..b.len()).any(|j| to_segment(p, b[j], b[(j + 1) % b.len()]) <= EPS);
    let side = |o: V2, d: V2, p: V2| (d - o).cross(p - o);
    (0..a.len()).all(|i| {
        let (a0, a1) = (a[i], a[(i + 1) % a.len()]);
        held(a0)
            && held((a0 + a1) * 0.5)
            && (0..b.len()).all(|j| {
                let (b0, b1) = (b[j], b[(j + 1) % b.len()]);
                !(side(a0, a1, b0) * side(a0, a1, b1) < -1e-18 && side(b0, b1, a0) * side(b0, b1, a1) < -1e-18)
            })
    })
}

/// For every cut, why it adds no face, if so. Of two equal cuts one stays.
fn idle(d: &Drilled, margin: f64) -> Vec<Option<Idle>> {
    let mut out: Vec<Option<Idle>> = d.cuts.iter().map(|c| outside(c, &d.uncut, margin).then_some(Idle::Outside)).collect();
    for i in 0..d.cuts.len() {
        if out[i].is_none() && (0..d.cuts.len()).any(|j| j != i && out[j].is_none() && within(&d.cuts[i], &d.cuts[j])) {
            out[i] = Some(Idle::Swallowed);
        }
    }
    out
}

/// Whether `p`, in the cutter's frame, lies on its side wall.
fn on_wall(c: &Cutter, p: V3) -> bool {
    match &c.tool {
        CutTool::Round(m) => {
            let m = pieces(m);
            !m.is_empty()
                && p.z >= m[0].z[0] - 2.0 * EPS
                && p.z <= m[m.len() - 1].z[1] + 2.0 * EPS
                && m.iter().any(|s| p.z >= s.z[0] - EPS && p.z <= s.z[1] + EPS && (p.x.hypot(p.y) - s.at(p.z)).abs() <= 2.0 * EPS)
        }
        CutTool::Prism { section, z } => {
            let p2 = v2(p.x, p.y);
            p.z >= z[0] - 2.0 * EPS
                && p.z <= z[1] + 2.0 * EPS
                && build::rings(section).into_iter().next().is_some_and(|segs| {
                    segs.iter().any(|s| match s.arc() {
                        None => to_segment(p2, s.a, s.b) <= 2.0 * EPS,
                        Some((c, r, _)) => ((p2 - c).len() - r).abs() <= 2.0 * EPS,
                    })
                })
        }
    }
}

/// The first cut of `d` that should show in `b` and has no wall there.
pub fn unwitnessed<'a>(b: &Body, d: &'a Drilled) -> Option<&'a str> {
    let wall_of = |c: &Cutter| {
        b.faces.iter().any(|f| {
            let side = match &f.surface {
                Surface::Plane(ax) => ax.z.dot(c.at.z).abs() < 1e-6,
                Surface::Cylinder { .. } | Surface::Cone { .. } => true,
                _ => false,
            };
            side && f.loops.iter().flatten().all(|&(e, _)| b.edges[e as usize].v.iter().all(|&v| on_wall(c, local(&c.at, b.verts[v as usize]))))
        })
    };
    d.cuts.iter().zip(idle(d, margin(b))).find(|(c, idle)| idle.is_none() && !wall_of(c)).map(|(c, _)| c.name.as_str())
}

/// V - E + F, less one for every inner loop.
pub fn euler(b: &Body) -> i64 {
    let mut used = vec![false; b.verts.len()];
    for e in &b.edges {
        e.v.iter().for_each(|&v| used[v as usize] = true);
    }
    let inner: usize = b.faces.iter().map(|f| f.loops.len().saturating_sub(1)).sum();
    used.iter().filter(|u| **u).count() as i64 - b.edges.len() as i64 + b.faces.len() as i64 - inner as i64
}

fn local(at: &Frame, p: V3) -> V3 {
    let d = p - at.o;
    v3(d.dot(at.x), d.dot(at.y), d.dot(at.z))
}

fn world(at: &Frame, x: f64, y: f64, z: f64) -> V3 {
    at.o + at.x * x + at.y * y + at.z * z
}

/// One straight piece of a meridian: z0 < z1, radius r0 to r1.
#[derive(Clone, Copy)]
struct Piece {
    z: [f64; 2],
    r: [f64; 2],
}

impl Piece {
    fn at(&self, z: f64) -> f64 {
        self.r[0] + (self.r[1] - self.r[0]) * (z - self.z[0]) / (self.z[1] - self.z[0])
    }
}

fn pieces(m: &[(f64, f64)]) -> Vec<Piece> {
    m.windows(2).filter(|w| w[1].0 - w[0].0 > EPS).map(|w| Piece { z: [w[0].0, w[1].0], r: [w[0].1, w[1].1] }).collect()
}

/// The meridians of the union of coaxial round pieces, one per connected stretch.
fn union(all: &[Piece]) -> Vec<Vec<(f64, f64)>> {
    let mut zs: Vec<f64> = all.iter().flat_map(|p| p.z).collect();
    for (i, a) in all.iter().enumerate() {
        for b in &all[i + 1..] {
            let (lo, hi) = (a.z[0].max(b.z[0]), a.z[1].min(b.z[1]));
            if hi - lo > EPS {
                let (d0, d1) = (a.at(lo) - b.at(lo), a.at(hi) - b.at(hi));
                if d0 * d1 < 0.0 {
                    zs.push(lo + (hi - lo) * d0 / (d0 - d1));
                }
            }
        }
    }
    zs.sort_by(f64::total_cmp);
    zs.dedup_by(|a, b| (*a - *b).abs() <= EPS);
    let mut out: Vec<Vec<(f64, f64)>> = vec![];
    let mut open = false;
    for w in zs.windows(2) {
        let mid = (w[0] + w[1]) / 2.0;
        let best = all.iter().filter(|p| p.z[0] < mid && p.z[1] > mid).max_by(|a, b| a.at(mid).total_cmp(&b.at(mid)));
        let Some(p) = best else {
            open = false;
            continue;
        };
        if !open {
            out.push(vec![]);
            open = true;
        }
        let Some(m) = out.last_mut() else { continue };
        for q in [(w[0], p.at(w[0])), (w[1], p.at(w[1]))] {
            if m.last().is_some_and(|l| (l.0 - q.0).abs() <= EPS && (l.1 - q.1).abs() <= EPS) {
                continue;
            }
            // a point on the straight line between its neighbours is not a break
            if m.len() >= 2 {
                let (a, b) = (m[m.len() - 2], m[m.len() - 1]);
                let (u, v) = (v2(b.0 - a.0, b.1 - a.1), v2(q.0 - b.0, q.1 - b.1));
                if u.cross(v).abs() <= 1e-12 * u.len() * v.len() && u.dot(v) > 0.0 {
                    m.pop();
                }
            }
            m.push(q);
        }
    }
    out
}

/// Round cuts on one axis made one: a bore with its counterbore and countersink.
fn merged(cuts: &[Cutter]) -> Vec<Cutter> {
    let mut rounds: Vec<(&Cutter, Vec<Piece>)> = vec![];
    let mut out = vec![];
    for c in cuts {
        let CutTool::Round(m) = &c.tool else {
            out.push(c.clone());
            continue;
        };
        let found = rounds.iter_mut().find(|(a, _)| {
            let d = c.at.o - a.at.o;
            a.at.z.cross(c.at.z).len() < 1e-9 && (d - a.at.z * d.dot(a.at.z)).len() < EPS
        });
        match found {
            None => rounds.push((c, pieces(m))),
            Some((a, list)) => {
                let shift = (c.at.o - a.at.o).dot(a.at.z);
                let back = c.at.z.dot(a.at.z) < 0.0;
                list.extend(pieces(m).into_iter().map(|p| {
                    if back {
                        Piece { z: [shift - p.z[1], shift - p.z[0]], r: [p.r[1], p.r[0]] }
                    } else {
                        Piece { z: [shift + p.z[0], shift + p.z[1]], r: p.r }
                    }
                }));
            }
        }
    }
    for (c, list) in rounds {
        for m in union(&list) {
            out.push(Cutter { name: c.name.clone(), at: c.at, tool: CutTool::Round(m) });
        }
    }
    out
}

/// What an earlier cut occupies.
struct Taken {
    at: Frame,
    z: [f64; 2],
    ring: Vec<V2>,
    radius: f64,
}

fn circle_points(r: f64, n: usize) -> Vec<V2> {
    (0..n).map(|k| TAU * k as f64 / n as f64).map(|t| v2(r * t.cos(), r * t.sin())).collect()
}

fn seg_points(s: &[Seg], per_turn: usize) -> Vec<V2> {
    let mut out = vec![];
    for s in s {
        out.push(s.a);
        if let Some((c, _, sweep)) = s.arc() {
            let n = ((per_turn as f64 * sweep.abs() / TAU).ceil() as usize).max(2);
            let d = s.a - c;
            for k in 1..n {
                let (sn, cs) = (sweep * k as f64 / n as f64).sin_cos();
                out.push(c + v2(d.x * cs - d.y * sn, d.x * sn + d.y * cs));
            }
        }
    }
    out
}

fn inside(p: V2, ring: &[V2]) -> bool {
    let n = ring.len();
    (0..n).filter(|&i| {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x)
    })
    .count()
        % 2
        == 1
}

fn to_segment(p: V2, a: V2, b: V2) -> f64 {
    let d = b - a;
    let t = ((p - a).dot(d) / d.dot(d).max(1e-300)).clamp(0.0, 1.0);
    (p - a - d * t).len()
}

/// Whether two outlines come within `m` of each other (boundaries only).
fn touch(a: &[V2], b: &[V2], m: f64) -> bool {
    let bounds = |r: &[V2]| r.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |s, p| [s[0].min(p.x), s[1].min(p.y), s[2].max(p.x), s[3].max(p.y)]);
    let (p, q) = (bounds(a), bounds(b));
    if p[0] > q[2] + m || q[0] > p[2] + m || p[1] > q[3] + m || q[1] > p[3] + m {
        return false;
    }
    (0..a.len()).any(|i| {
        let (a0, a1) = (a[i], a[(i + 1) % a.len()]);
        (0..b.len()).any(|j| {
            let (b0, b1) = (b[j], b[(j + 1) % b.len()]);
            let side = |o: V2, d: V2, p: V2| (d - o).cross(p - o);
            let crossing = side(a0, a1, b0) * side(a0, a1, b1) < 0.0 && side(b0, b1, a0) * side(b0, b1, a1) < 0.0;
            crossing || to_segment(b0, a0, a1) <= m || to_segment(a0, b0, b1) <= m
        })
    })
}

/// Whether the areas of two outlines overlap or come within `m`.
fn near(a: &[V2], b: &[V2], m: f64) -> bool {
    touch(a, b, m) || a.first().is_some_and(|p| inside(*p, b)) || b.first().is_some_and(|p| inside(*p, a))
}

/// The boundary of a planar face in the cutter's (x, y).
fn face_loops(b: &Body, face: usize, at: &Frame) -> Option<Vec<Vec<V2>>> {
    let mut out = vec![];
    for l in &b.faces[face].loops {
        let mut ring = vec![];
        for &(e, fwd) in l {
            let ed = &b.edges[e as usize];
            let (p0, p1) = (b.verts[ed.v[0] as usize], b.verts[ed.v[1] as usize]);
            let mut pts = match &ed.curve {
                Curve::Line => vec![p0, p1],
                Curve::Circle { ax, r } => {
                    let ang = |p: V3| {
                        let q = ax.local(p);
                        q.y.atan2(q.x)
                    };
                    let a0 = ang(p0);
                    let ccw = (ang(p1) - a0).rem_euclid(TAU);
                    let sweep = match (ed.v[0] == ed.v[1], ed.sense) {
                        (true, true) => TAU,
                        (true, false) => -TAU,
                        (false, true) => ccw,
                        (false, false) => ccw - TAU,
                    };
                    let n = ((FINE as f64 * sweep.abs() / TAU).ceil() as usize).max(2);
                    (0..=n).map(|k| a0 + sweep * k as f64 / n as f64).map(|t| ax.at(r * t.cos(), r * t.sin(), 0.0)).collect()
                }
                _ => return None,
            };
            if !fwd {
                pts.reverse();
            }
            pts.pop();
            ring.extend(pts.into_iter().map(|p| {
                let q = local(at, p);
                v2(q.x, q.y)
            }));
        }
        out.push(ring);
    }
    Some(out)
}

fn strictly_inside(ring: &[V2], loops: &[Vec<V2>]) -> bool {
    let size = loops.iter().flatten().map(|p| p.len()).fold(0.0, f64::max);
    let m = 2.0 * EPS + size * 1e-5;
    let odd = loops.iter().filter(|l| inside(ring[0], l)).count() % 2 == 1;
    odd && loops.iter().all(|l| !touch(ring, l, m) && !l.first().is_some_and(|p| inside(*p, ring)))
}

/// Whether the mesh reaches into the prism over `ring` between the levels `z`.
fn intrudes(mesh: &Mesh, at: &Frame, ring: &[V2], z: [f64; 2], margin: f64) -> bool {
    mesh.triangles.iter().any(|t| {
        let mut poly: Vec<V3> = t.iter().map(|&i| local(at, mesh.positions[i as usize])).collect();
        for (level, sign) in [(z[0], 1.0), (z[1], -1.0)] {
            let mut next = vec![];
            for i in 0..poly.len() {
                let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                let (da, db) = ((a.z - level) * sign, (b.z - level) * sign);
                if da > 0.0 {
                    next.push(a);
                }
                if (da > 0.0) != (db > 0.0) {
                    next.push(a + (b - a) * (da / (da - db)));
                }
            }
            poly = next;
        }
        let flat: Vec<V2> = poly.iter().map(|p| v2(p.x, p.y)).collect();
        !flat.is_empty() && near(&flat, ring, margin)
    })
}

/// A flat face square to the cut, with the cut's outline strictly inside it.
struct Entry {
    face: usize,
    h: f64,
    /// Outward normal along the local z of the cut.
    up: bool,
}

fn radius(p: &[Piece], z: f64) -> f64 {
    let z = z.clamp(p[0].z[0], p[p.len() - 1].z[1]);
    p.iter().filter(|p| z >= p.z[0] - EPS && z <= p.z[1] + EPS).map(|p| p.at(z.clamp(p.z[0], p.z[1]))).fold(0.0, f64::max)
}

fn entries(b: &Body, at: &Frame, z: [f64; 2], ring_at: &dyn Fn(f64) -> Vec<V2>) -> Vec<Entry> {
    let mut out: Vec<Entry> = b
        .faces
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let Surface::Plane(ax) = &f.surface else { return None };
            let n = ax.z.dot(at.z) * if f.sense { 1.0 } else { -1.0 };
            let h = local(at, ax.o).z;
            if n.abs() < 1.0 - 1e-9 || h < z[0] - EPS || h > z[1] + EPS {
                return None;
            }
            let loops = face_loops(b, i, at)?;
            strictly_inside(&ring_at(h), &loops).then_some(Entry { face: i, h, up: n > 0.0 })
        })
        .collect();
    out.sort_by(|a, b| a.h.total_cmp(&b.h));
    out
}

/// A circle of a hole wall: its two half arcs, or the single point of a tip.
#[derive(Clone, Copy)]
enum Ring {
    Arcs([u32; 2], [u32; 2]),
    Tip(u32),
}

fn ring(k: &mut Bld, at: &Frame, z: f64, r: f64) -> Ring {
    let c = world(at, 0.0, 0.0, z);
    if r <= EPS {
        return Ring::Tip(k.v(c));
    }
    let v0 = k.v(world(at, r, 0.0, z));
    let v1 = k.v(world(at, -r, 0.0, z));
    Ring::Arcs([k.arc(v0, v1, c, at.z), k.arc(v1, v0, c, at.z)], [v0, v1])
}

/// The loop round a ring, counter-clockwise about the cut's z, or clockwise.
fn around(r: Ring, ccw: bool) -> Vec<(u32, bool)> {
    match r {
        Ring::Tip(_) => vec![],
        Ring::Arcs([a, b], _) if ccw => vec![(a, true), (b, true)],
        Ring::Arcs([a, b], _) => vec![(b, false), (a, false)],
    }
}

/// The walls of a round hole between two rings of its meridian.
fn wall(k: &mut Bld, at: &Frame, a: (f64, f64, Ring), b: (f64, f64, Ring)) {
    let ((z0, r0, i), (z1, r1, j)) = (a, b);
    let axis = |z: f64, dir: V3| Ax3::new(world(at, 0.0, 0.0, z), dir, at.x);
    if z1 - z0 <= EPS {
        // a shoulder: material lies above it when the hole narrows upwards
        let plane = axis(z0, if r1 < r0 { -at.z } else { at.z });
        let (below, above) = (around(i, false), around(j, true));
        let loops = if r1 < r0 { vec![below, above] } else { vec![above, below] };
        k.face(Surface::Plane(plane), true, loops.into_iter().filter(|l| !l.is_empty()).collect());
        return;
    }
    let surface = if (r1 - r0).abs() <= EPS {
        Surface::Cylinder { ax: axis(z0, at.z), r: r0 }
    } else {
        let (z, r, dir) = if r1 > r0 { (z1, r1, at.z) } else { (z0, r0, -at.z) };
        Surface::Cone { ax: axis(z, dir), r, semi: ((r1 - r0).abs() / (z1 - z0)).atan() }
    };
    let corners = |r: Ring| match r {
        Ring::Arcs(_, v) => v,
        Ring::Tip(v) => [v, v],
    };
    let (v, w) = (corners(i), corners(j));
    let l0 = k.edge([v[0], w[0]], Curve::Line);
    let l1 = k.edge([v[1], w[1]], Curve::Line);
    for half in 0..2 {
        let (first, second) = if half == 0 { (l0, l1) } else { (l1, l0) };
        let mut l = vec![(first, true)];
        if let Ring::Arcs(a, _) = j {
            l.push((a[half], true));
        }
        l.push((second, false));
        if let Ring::Arcs(a, _) = i {
            l.push((a[half], false));
        }
        k.face(surface.clone(), false, vec![l]);
    }
}

/// Walls of a prism hole from level `lo` to `hi`; returns the loops that close it at both ends.
fn prism_walls(k: &mut Bld, at: &Frame, segs: &[Seg], lo: f64, hi: f64) -> (Vec<(u32, bool)>, Vec<(u32, bool)>) {
    let n = segs.len();
    let vb: Vec<u32> = segs.iter().map(|s| k.v(world(at, s.a.x, s.a.y, lo))).collect();
    let vt: Vec<u32> = segs.iter().map(|s| k.v(world(at, s.a.x, s.a.y, hi))).collect();
    let vert: Vec<u32> = (0..n).map(|i| k.edge([vb[i], vt[i]], Curve::Line)).collect();
    let (mut eb, mut et) = (vec![], vec![]);
    for (i, s) in segs.iter().enumerate() {
        let j = (i + 1) % n;
        let (surface, sense) = match s.arc() {
            None => {
                eb.push(k.edge([vb[i], vb[j]], Curve::Line));
                et.push(k.edge([vt[i], vt[j]], Curve::Line));
                let d = s.b - s.a;
                let along = at.x * d.x + at.y * d.y;
                // the outward normal of the material points into the hole
                (Surface::Plane(Ax3::new(world(at, s.a.x, s.a.y, lo), at.z.cross(along), along)), true)
            }
            Some((c, r, sweep)) => {
                let dir = if sweep > 0.0 { at.z } else { -at.z };
                eb.push(k.arc(vb[i], vb[j], world(at, c.x, c.y, lo), dir));
                et.push(k.arc(vt[i], vt[j], world(at, c.x, c.y, hi), dir));
                let d = s.a - c;
                (Surface::Cylinder { ax: Ax3::new(world(at, c.x, c.y, lo), at.z, at.x * d.x + at.y * d.y), r }, sweep < 0.0)
            }
        };
        k.face(surface, sense, vec![vec![(vert[i], true), (et[i], true), (vert[j], false), (eb[i], false)]]);
    }
    ((0..n).map(|i| (eb[i], true)).collect(), (0..n).rev().map(|i| (et[i], false)).collect())
}

/// Stretches of material a cut runs through: (from, to, entry at the low end, at the high end).
fn stretches(e: &[Entry], z: [f64; 2]) -> Vec<(f64, f64, Option<usize>, Option<usize>)> {
    let mut out = vec![];
    let mut i = 0;
    while i < e.len() {
        match (e[i].up, e.get(i + 1)) {
            (false, Some(n)) if n.up => {
                out.push((e[i].h, n.h, Some(e[i].face), Some(n.face)));
                i += 1;
            }
            (false, _) => out.push((e[i].h, z[1], Some(e[i].face), None)),
            (true, _) => out.push((z[0], e[i].h, None, Some(e[i].face))),
        }
        i += 1;
    }
    out.retain(|s| s.1 - s.0 > 10.0 * EPS);
    out
}

fn clear(done: &[Taken], new: &Taken) -> bool {
    done.iter().all(|t| {
        if t.at.z.cross(new.at.z).len() < 1e-9 {
            let (a, b) = (local(&new.at, world(&t.at, 0.0, 0.0, t.z[0])).z, local(&new.at, world(&t.at, 0.0, 0.0, t.z[1])).z);
            if a.min(b) > new.z[1] + EPS || a.max(b) < new.z[0] - EPS {
                return true;
            }
            let ring: Vec<V2> = t.ring.iter().map(|p| local(&new.at, world(&t.at, p.x, p.y, t.z[0]))).map(|p| v2(p.x, p.y)).collect();
            !near(&ring, &new.ring, EPS)
        } else {
            axis_gap(t, new) > t.radius + new.radius + EPS
        }
    })
}

/// Distance between the axis segments of two cuts that are not parallel.
fn axis_gap(a: &Taken, b: &Taken) -> f64 {
    let ends = |t: &Taken| [world(&t.at, 0.0, 0.0, t.z[0]), world(&t.at, 0.0, 0.0, t.z[1])];
    let (p, q) = (ends(a), ends(b));
    let (u, v, w) = (p[1] - p[0], q[1] - q[0], p[0] - q[0]);
    let (uu, uv, vv, uw, vw) = (u.dot(u), u.dot(v), v.dot(v), u.dot(w), v.dot(w));
    let s = ((uv * vw - vv * uw) / (uu * vv - uv * uv)).clamp(0.0, 1.0);
    let t = ((uv * s + vw) / vv).clamp(0.0, 1.0);
    let s = ((uv * t - uw) / uu).clamp(0.0, 1.0);
    (w + u * s - v * t).len()
}

const NOT_SQUARE: &str = "it does not enter a flat face square on and inside its edges";
const CROSSES: &str = "it crosses another wall of the body";
const OVERLAPS: &str = "it overlaps another cut";

/// Adds one cut to the body; returns the number of through holes it made.
fn cut(k: &mut Bld, c: &Cutter, uncut: &Mesh, margin: f64, done: &mut Vec<Taken>) -> Result<i64, String> {
    let fail = |why: &str| format!("void '{}': {why}", c.name);
    let at = &c.at;
    let mut through = 0;
    match &c.tool {
        CutTool::Round(m) => {
            let p = pieces(m);
            if p.is_empty() {
                return Err(fail("it has no depth"));
            }
            let z = [p[0].z[0], p[p.len() - 1].z[1]];
            let found = entries(&k.b, at, z, &|h| circle_points(radius(&p, h).max(10.0 * EPS), FINE));
            let spans = stretches(&found, z);
            if spans.is_empty() {
                return Err(fail(NOT_SQUARE));
            }
            for (lo, hi, low, high) in spans {
                // the meridian of this stretch, its ends cut at the stretch
                let mut line: Vec<(f64, f64)> = vec![(lo, radius(&p, lo))];
                line.extend(m.iter().copied().filter(|q| q.0 > lo + EPS && q.0 < hi - EPS));
                line.push((hi, radius(&p, hi)));
                let top = line.iter().map(|q| q.1).fold(0.0, f64::max);
                let taken = Taken { at: *at, z: [lo, hi], ring: circle_points(top / (PI / COARSE as f64).cos(), COARSE), radius: top };
                if !clear(done, &taken) {
                    return Err(fail(OVERLAPS));
                }
                let last = line.len() - 2;
                for (i, w) in line.windows(2).enumerate() {
                    let r = w[0].1.max(w[1].1);
                    if r <= EPS {
                        return Err(fail("it narrows to nothing inside the body"));
                    }
                    let a = if i == 0 { if low.is_some() { w[0].0 + EPS } else { w[0].0 - EPS } } else { w[0].0 };
                    let b = if i == last { if high.is_some() { w[1].0 - EPS } else { w[1].0 + EPS } } else { w[1].0 };
                    let prism = circle_points(r / (PI / COARSE as f64).cos(), COARSE);
                    if b > a && intrudes(uncut, at, &prism, [a, b], margin) {
                        return Err(fail(CROSSES));
                    }
                }
                let rings: Vec<(f64, f64, Ring)> = line.iter().map(|&(z, r)| (z, r, ring(k, at, z, r))).collect();
                let mut new_faces = k.b.faces.len();
                for w in rings.windows(2) {
                    wall(k, at, w[0], w[1]);
                }
                for (end, entry, ccw, normal) in [(rings[0], low, true, at.z), (rings[rings.len() - 1], high, false, -at.z)] {
                    let l = around(end.2, ccw);
                    match entry {
                        _ if l.is_empty() => {
                            if entry.is_some() {
                                return Err(fail("its tip reaches the face"));
                            }
                        }
                        Some(f) => k.b.faces[f].loops.push(l),
                        None => {
                            k.face(Surface::Plane(Ax3::new(world(at, 0.0, 0.0, end.0), normal, at.x)), true, vec![l]);
                        }
                    }
                }
                while new_faces < k.b.faces.len() {
                    k.b.shells[0].push(new_faces as u32);
                    new_faces += 1;
                }
                through += i64::from(low.is_some() && high.is_some());
                done.push(taken);
            }
        }
        CutTool::Prism { section, z } => {
            let Some(segs) = build::rings(section).into_iter().next() else { return Err(fail("it has no outline")) };
            let fine = seg_points(&segs, FINE);
            let spans = stretches(&entries(&k.b, at, *z, &|_| fine.clone()), *z);
            if spans.is_empty() {
                return Err(fail(NOT_SQUARE));
            }
            let coarse = seg_points(&segs, COARSE * 4);
            let reach = coarse.iter().map(|p| p.len()).fold(0.0, f64::max);
            let curved = segs.iter().filter_map(Seg::arc).map(|a| a.1).fold(0.0, f64::max);
            let sag = curved * (1.0 - (PI / (COARSE * 4) as f64).cos());
            for (lo, hi, low, high) in spans {
                let taken = Taken { at: *at, z: [lo, hi], ring: coarse.clone(), radius: reach };
                if !clear(done, &taken) {
                    return Err(fail(OVERLAPS));
                }
                let a = if low.is_some() { lo + EPS } else { lo - EPS };
                let b = if high.is_some() { hi - EPS } else { hi + EPS };
                if intrudes(uncut, at, &coarse, [a, b], margin + sag) {
                    return Err(fail(CROSSES));
                }
                let mut new_faces = k.b.faces.len();
                let (bottom, top) = prism_walls(k, at, &segs, lo, hi);
                for (z, l, entry, normal) in [(lo, bottom, low, at.z), (hi, top, high, -at.z)] {
                    match entry {
                        Some(f) => k.b.faces[f].loops.push(l),
                        None => {
                            k.face(Surface::Plane(Ax3::new(world(at, 0.0, 0.0, z), normal, at.x)), true, vec![l]);
                        }
                    }
                }
                while new_faces < k.b.faces.len() {
                    k.b.shells[0].push(new_faces as u32);
                    new_faces += 1;
                }
                through += i64::from(low.is_some() && high.is_some());
                done.push(taken);
            }
        }
    }
    Ok(through)
}
