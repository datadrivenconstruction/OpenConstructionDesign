// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Parallel views along any direction (axonometric, isometric, oblique from above or below):
//! vertical prisms as closed bodies, and the visible edges of bodies with exact hidden-line
//! removal over every face of every body.
//!
//! Drawing coordinates (s, t): s along `ViewDir::right`, t along `ViewDir::up`, metres.

use crate::pm::Pm;
use std::collections::{BTreeMap, HashSet};

use super::{collinear_merge, cutouts, section_occ, ArcVoid, Frame, Line2, Prism, Zfn};
use crate::csg::{Body, Poly};
use crate::layered::par_map;
use crate::math::{v2, v3, Tol, V2, V3};
use crate::{mass, mesh_ops, poly};

/// Direction of a parallel view: `dir` points from the eye into the scene; `right` and `up` span
/// the drawing, `right × dir = up`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewDir {
    pub right: V3,
    pub up: V3,
    pub dir: V3,
}

impl ViewDir {
    /// From orbit angles: the eye is at `target + (cos p·cos y, cos p·sin y, sin p)·distance`
    /// and `right` stays horizontal, so the view is defined straight from above or below too.
    pub fn orbit(yaw: f64, pitch: f64) -> Option<ViewDir> {
        if !(yaw.is_finite() && pitch.is_finite()) {
            return None;
        }
        let (sp, cp) = pitch.sin_cos_p();
        let (sy, cy) = yaw.sin_cos_p();
        let dir = v3(-cp * cy, -cp * sy, -sp);
        let right = v3(-sy, cy, 0.0);
        Some(ViewDir { right, up: right.cross(dir), dir })
    }

    /// (s, depth, t): a right-handed frame, so the face tests of [`section_occ`] hold in it.
    fn to(&self, p: V3) -> V3 {
        v3(self.right.dot(p), self.dir.dot(p), self.up.dot(p))
    }

    /// Drawing point of a model point.
    pub fn project(&self, p: V3) -> V2 {
        v2(self.right.dot(p), self.up.dot(p))
    }
}

/// Visible edges of `bodies` seen along `v`: creases, face boundaries and silhouettes, each
/// hidden where any face of any body lies in front of it. `Line2::item` is the body's index.
pub fn axon_lines(bodies: &[Body], v: &ViewDir) -> Vec<Line2> {
    let meshes: Vec<_> = par_map(bodies, Body::to_mesh);
    let dmin = meshes
        .iter()
        .flat_map(|m| m.positions.iter())
        .map(|p| v.dir.dot(*p))
        .fold(f64::INFINITY, f64::min);
    if !dmin.is_finite() {
        return vec![];
    }
    // every face in front of the depth origin: the occluders clip what lies behind the viewer
    let shift = v3(0.0, 1.0 - dmin, 0.0);
    let to = |p: V3| v.to(p) + shift;
    let tris: Vec<[V3; 3]> = meshes
        .iter()
        .flat_map(|m| m.triangles.iter().map(|t| t.map(|i| to(m.positions[i as usize]))))
        .collect();
    let frame = Frame { o: v2(0.0, 0.0), u: v2(1.0, 0.0), far: None, cut: false };
    let occ = section_occ(&[], &[], &tris, &frame).occ;
    let work: Vec<(usize, &Body, &crate::mesh::Mesh)> =
        bodies.iter().zip(&meshes).enumerate().map(|(k, (b, m))| (k, b, m)).collect();
    let seen: Vec<Vec<Line2>> = par_map(&work, |&(k, b, m)| {
        let mut edges = b.feature_edges(1e-7, 0.966);
        edges.extend(silhouettes(m, v.dir));
        let mut done: HashSet<[i64; 6]> = HashSet::new();
        let mut out = vec![];
        for (p, q) in edges {
            let key = |a: V3, b: V3| [a.x, a.y, a.z, b.x, b.y, b.z].map(|c| (c * 1e6).round() as i64);
            if !done.insert(key(p, q)) || !done.insert(key(q, p)) {
                continue;
            }
            let (a, b) = (to(p), to(q));
            let (a2, b2) = (v2(a.x, a.z), v2(b.x, b.z));
            if (b2 - a2).len() <= 1e-9 {
                continue;
            }
            // pieces under a micrometre are rounding at vertices where hidden edges meet visible ones
            let seen = occ.visible(a2, b2, a.y, b.y).into_iter().filter(|(a, b)| (*b - *a).len() > 1e-6);
            out.extend(seen.map(|(a, b)| Line2 { item: k, a, b }));
        }
        out
    });
    collinear_merge(seen.into_iter().flatten().collect())
}

/// Edges between a face turned to the viewer and one turned away: the outline of curved
/// surfaces, whose facets meet at angles too small to count as creases.
fn silhouettes(m: &crate::mesh::Mesh, dir: V3) -> Vec<(V3, V3)> {
    let mut side: BTreeMap<(u32, u32), Vec<f64>> = BTreeMap::new();
    for t in &m.triangles {
        let [a, b, c] = t.map(|i| m.positions[i as usize]);
        let n = (b - a).cross(c - a);
        if n.len() <= 1e-18 {
            continue;
        }
        let f = n.dot(dir);
        for (i, j) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            side.entry((i.min(j), i.max(j))).or_default().push(f);
        }
    }
    side.into_iter()
        .filter(|(_, f)| f.iter().any(|x| *x < 0.0) && f.iter().any(|x| *x > 0.0))
        .map(|((i, j), _)| (m.positions[i as usize], m.positions[j as usize]))
        .collect()
}

/// Even-odd inside test over all loops of a prism.
fn inside(rings: &[Vec<V2>], p: V2) -> bool {
    let mut c = false;
    for r in rings {
        for i in 0..r.len() {
            let (a, b) = (r[i], r[(i + 1) % r.len()]);
            if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (b.x - a.x) * (p.y - a.y) / (b.y - a.y) {
                c = !c;
            }
        }
    }
    c
}

fn bbox(rings: &[Vec<V2>]) -> Option<(V2, V2)> {
    let mut it = rings.iter().flatten();
    let f = *it.next()?;
    Some(it.fold((f, f), |(lo, hi), p| (v2(lo.x.min(p.x), lo.y.min(p.y)), v2(hi.x.max(p.x), hi.y.max(p.y)))))
}

fn rect(lo: V2, hi: V2) -> Vec<V2> {
    vec![lo, v2(hi.x, lo.y), hi, v2(lo.x, hi.y)]
}

/// Lines (n, c) of `n·p = c` where the elevation function changes slope or steps.
fn kinks(z: &Zfn, out: &mut Vec<(V2, f64)>) {
    if z.dir.len() <= 1e-12 {
        return;
    }
    for (u, _) in &z.prof {
        let l = (z.dir, u + z.dir.dot(z.o));
        if !out.iter().any(|m| (m.0 - l.0).len() <= 1e-12 && (m.1 - l.1).abs() <= 1e-12) {
            out.push(l);
        }
    }
}

/// The part of a band between `lo` and `hi` along the plan edge a→b where `hi > lo`, as faces
/// turned to the right of a→b (the outside of a counter-clockwise loop).
fn band(a: V2, b: V2, lo: [f64; 2], hi: [f64; 2], tag: &mut u32, out: &mut Vec<Poly>) {
    let (ga, gb) = (hi[0] - lo[0], hi[1] - lo[1]);
    let eps = 1e-9;
    if ga <= eps && gb <= eps {
        return;
    }
    let p = |t: f64| (a + (b - a) * t, lo[0] + (lo[1] - lo[0]) * t, hi[0] + (hi[1] - hi[0]) * t);
    // where the band changes sign only the positive part is a face
    let (t0, t1) = if ga <= eps {
        (ga / (ga - gb), 1.0)
    } else if gb <= eps {
        (0.0, ga / (ga - gb))
    } else {
        (0.0, 1.0)
    };
    let (pa, la, ha) = p(t0);
    let (pb, lb, hb) = p(t1);
    let mut pts = vec![v3(pa.x, pa.y, la), v3(pb.x, pb.y, lb), v3(pb.x, pb.y, hb), v3(pa.x, pa.y, ha)];
    pts.dedup_by(|x, y| (*x - *y).len() <= 1e-12);
    if pts.len() > 3 && (pts[0] - pts[pts.len() - 1]).len() <= 1e-12 {
        pts.pop();
    }
    if pts.len() >= 3 {
        out.extend(Poly::new(pts, *tag));
        *tag += 1;
    }
}

/// A vertical prism as a closed body: top and bottom follow their elevation functions (split
/// where those kink or step), sides along every loop edge, steps where neighbouring parts of
/// the top or bottom meet at different heights, voids (openings, arc-wall voids) subtracted.
/// None for an empty prism or loops that cannot be split into faces.
pub fn prism_body(pr: &Prism, arcs: &[ArcVoid]) -> Option<Body> {
    let (lo, hi) = bbox(&pr.rings)?;
    let pad = (hi - lo).len() + 1.0;
    let big = rect(lo - v2(pad, pad), hi + v2(pad, pad));
    let huge = rect(lo - v2(4.0 * pad, 4.0 * pad), hi + v2(4.0 * pad, 4.0 * pad));
    let mut lines = vec![];
    kinks(&pr.top, &mut lines);
    kinks(&pr.bottom, &mut lines);
    // a line along the outline or beside it splits nothing (and would only add slivers)
    lines.retain(|(n, c)| {
        let eps = 1e-9 * n.len();
        let side = |s: f64| pr.rings.iter().flatten().any(|p| s * (n.dot(*p) - c) > eps);
        side(1.0) && side(-1.0)
    });
    let mut cells = vec![big.clone()];
    for (n, c) in &lines {
        cells = cells
            .iter()
            .flat_map(|cell| [poly::clip_half(cell, *n, *c), poly::clip_half(cell, -*n, -*c)])
            .filter(|r| r.len() >= 3 && poly::area(r).abs() > 1e-12)
            .collect();
    }
    // loops: outer counter-clockwise, each hole with the outer it lies in
    let (outers, holes): (Vec<&Vec<V2>>, Vec<&Vec<V2>>) =
        pr.rings.iter().filter(|r| r.len() >= 3).partition(|r| poly::area(r) > 0.0);
    let mut hosts: Vec<Vec<Vec<V2>>> = outers.iter().map(|o| vec![(*o).clone()]).collect();
    for h in holes {
        if let Some(k) = outers.iter().position(|o| inside(std::slice::from_ref(*o), h[0])) {
            hosts[k].push(h.clone());
        }
    }
    let mut polys = vec![];
    let mut tag = 0u32;
    for host in &hosts {
        for cell in &cells {
            // a cell beside this loop holds none of it
            if cells.len() > 1 && poly::area(&poly::clip_convex(&host[0], cell)).abs() <= 1e-12 {
                continue;
            }
            let pieces = if cells.len() == 1 {
                vec![(host[0].clone(), host[1..].to_vec())]
            } else {
                // the plan outside the cell, as half-planes off each of its edges
                let outs: Vec<Vec<V2>> = (0..cell.len())
                    .map(|i| {
                        let (a, b) = (cell[i], cell[(i + 1) % cell.len()]);
                        let n = v2(-(b - a).y, (b - a).x);
                        poly::clip_half(&huge, n, n.dot(a))
                    })
                    .filter(|r| r.len() >= 3)
                    .collect();
                poly::subtract(host, &outs)?
            };
            for (outer, hs) in pieces {
                if outer.len() < 3 {
                    continue;
                }
                let mid = outer.iter().fold(v2(0.0, 0.0), |s, p| s + *p) * (1.0 / outer.len() as f64);
                let tris = mesh_ops::triangulate_region(&outer, &hs)?;
                let pts: Vec<V2> = outer.iter().chain(hs.iter().flatten()).copied().collect();
                let at = |p: V2, z: &Zfn| v3(p.x, p.y, z.at(p, mid));
                for t in &tris {
                    let [a, b, c] = t.map(|i| pts[i]);
                    if let Some(f) = Poly::new(vec![at(a, &pr.top), at(b, &pr.top), at(c, &pr.top)], tag) {
                        polys.push(f);
                    }
                    if let Some(f) = Poly::new(vec![at(c, &pr.bottom), at(b, &pr.bottom), at(a, &pr.bottom)], tag + 1) {
                        polys.push(f);
                    }
                }
                tag += 2;
                for r in std::iter::once(&outer).chain(hs.iter()) {
                    for i in 0..r.len() {
                        let (a, b) = (r[i], r[(i + 1) % r.len()]);
                        let e = b - a;
                        if e.len() <= 1e-12 {
                            continue;
                        }
                        let top = [pr.top.at(a, mid), pr.top.at(b, mid)];
                        let bot = [pr.bottom.at(a, mid), pr.bottom.at(b, mid)];
                        let x = (a + b) * 0.5 + v2(e.y, -e.x) * (1e-6 / e.len());
                        if inside(&pr.rings, x) {
                            // a cut between two parts of the prism: only where their heights differ
                            band(a, b, [pr.top.at(a, x), pr.top.at(b, x)], top, &mut tag, &mut polys);
                            band(a, b, bot, [pr.bottom.at(a, x), pr.bottom.at(b, x)], &mut tag, &mut polys);
                        } else {
                            band(a, b, bot, top, &mut tag, &mut polys);
                        }
                    }
                }
            }
        }
    }
    let mut body = Body { polys };
    for c in cutouts(pr, arcs) {
        if c.z1 <= c.z0 {
            continue;
        }
        let mut r = huge.clone();
        for (o, m) in c.pl.iter().copied().chain(c.near) {
            r = poly::clip_half(&r, -m, -m.dot(o));
        }
        if r.len() >= 3 && poly::area(&r) > 1e-12 {
            body = body.subtract(&mass::extrude(&r, c.z0, c.z1 - c.z0), Tol::default());
        }
    }
    (!body.is_empty()).then_some(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_prism(w: f64, h: f64) -> Prism {
        Prism {
            rings: vec![rect(v2(0.0, 0.0), v2(w, w))],
            bottom: Zfn::flat(0.0),
            top: Zfn::flat(h),
            voids: vec![],
        }
    }

    #[test]
    fn a_box_seen_from_a_corner_shows_nine_edges_and_hides_three() {
        let b = prism_body(&box_prism(1.0, 1.0), &[]).unwrap();
        assert!((b.volume() - 1.0).abs() < 1e-9, "volume {}", b.volume());
        let v = ViewDir::orbit(-std::f64::consts::FRAC_PI_4 * 3.0, 0.6).unwrap();
        let lines = axon_lines(&[b], &v);
        // the hexagon outline and the three edges at the near corner
        assert_eq!(lines.len(), 9, "{lines:?}");
        let len: f64 = lines.iter().map(|l| (l.b - l.a).len()).sum();
        assert!(len > 6.0 && len < 9.0, "{len}");
    }

    #[test]
    fn a_body_in_front_hides_the_one_behind() {
        let near = prism_body(&box_prism(1.0, 1.0), &[]).unwrap();
        let small = Prism {
            rings: vec![rect(v2(0.25, 0.25), v2(0.75, 0.75))],
            bottom: Zfn::flat(0.25),
            top: Zfn::flat(0.75),
            voids: vec![],
        };
        let far = prism_body(&small, &[]).unwrap().translated(v3(-3.0, 0.0, 0.0));
        // from +x along the ground: the near box covers the far one exactly
        let v = ViewDir::orbit(0.0, 0.0).unwrap();
        let lines = axon_lines(&[near, far], &v);
        assert!(lines.iter().all(|l| l.item == 0), "{lines:?}");
        assert_eq!(lines.len(), 4);
    }

    #[test]
    fn a_gable_top_and_an_opening_make_a_closed_body() {
        let mut p = box_prism(4.0, 3.0);
        p.top = Zfn { o: v2(0.0, 0.0), z: 3.0, grad: v2(0.0, 0.0), dir: v2(1.0, 0.0), prof: vec![(0.0, 0.0), (2.0, 1.0), (4.0, 0.0)] };
        p.voids.push(super::super::Void { o: v2(0.0, 0.0), dir: v2(1.0, 0.0), u0: 1.0, u1: 3.0, z0: 1.0, z1: 2.0 });
        let b = prism_body(&p, &[]).unwrap();
        // 4·4·3 + gable 4·1/2·4 − opening 2·1·4
        assert!((b.volume() - (48.0 + 8.0 - 8.0)).abs() < 1e-6, "volume {}", b.volume());
        let v = ViewDir::orbit(-2.2, 0.6).unwrap();
        assert!(!axon_lines(&[b], &v).is_empty());
    }

    #[test]
    fn a_step_in_the_top_gets_its_riser() {
        let mut p = box_prism(2.0, 1.0);
        p.top = Zfn { o: v2(0.0, 0.0), z: 1.0, grad: v2(0.0, 0.0), dir: v2(1.0, 0.0), prof: vec![(1.0, 0.0), (1.0, 1.0)] };
        let b = prism_body(&p, &[]).unwrap();
        assert!((b.volume() - (2.0 * 2.0 * 1.0 + 1.0 * 2.0 * 1.0)).abs() < 1e-6, "volume {}", b.volume());
    }

    #[test]
    fn straight_down_and_degenerate_input() {
        assert!(ViewDir::orbit(f64::NAN, 0.0).is_none());
        let v = ViewDir::orbit(0.3, std::f64::consts::FRAC_PI_2).unwrap();
        assert!((v.up.len() - 1.0).abs() < 1e-12);
        let b = prism_body(&box_prism(1.0, 1.0), &[]).unwrap();
        assert_eq!(axon_lines(&[b], &v).len(), 4, "a square from above");
        assert!(axon_lines(&[], &v).is_empty());
        assert!(prism_body(&Prism { rings: vec![], bottom: Zfn::flat(0.0), top: Zfn::flat(1.0), voids: vec![] }, &[]).is_none());
    }
}
