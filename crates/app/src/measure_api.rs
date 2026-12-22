// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One plain function per measuring mode: points and triangles in model metres (z from level
//! zero) give a value, its unit and the points to draw. No view and no model needed, so a tool
//! and a command ask the same question.

use ddc_render::glam::DVec3;
use std::collections::HashMap;

pub type Tri = [DVec3; 3];

#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub value: f64,
    /// "m", "m2", "m3", "deg" or "%".
    pub unit: &'static str,
    pub points: Vec<DVec3>,
}

/// Why there is no value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    NotFlat,
    NotParallel,
    OpenBody,
    NotRound,
    Degenerate,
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
    /// Length of the outer outline.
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
    }
}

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

pub fn area(f: &Face) -> Reading {
    reading(f.area, "m2", f.loops.first().cloned().unwrap_or_default())
}

pub fn perimeter(f: &Face) -> Reading {
    reading(
        f.perimeter,
        "m",
        f.loops.first().cloned().unwrap_or_default(),
    )
}

/// Vertices joined within 0.1 mm: the points and the corner numbers of every triangle that has
/// an area.
fn weld(tris: &[Tri]) -> (Vec<DVec3>, Vec<[usize; 3]>) {
    let mut ids: HashMap<[i64; 3], usize> = HashMap::new();
    let mut points = vec![];
    let mut out = vec![];
    for t in tris {
        let c = t.map(|p| {
            let k = [p.x, p.y, p.z].map(|v| (v * 1e4).round() as i64);
            *ids.entry(k).or_insert_with(|| {
                points.push(p);
                points.len() - 1
            })
        });
        if c[0] != c[1] && c[1] != c[2] && c[2] != c[0] {
            out.push(c);
        }
    }
    (points, out)
}

/// The volume inside a closed body.
pub fn volume(tris: &[Tri]) -> Result<Reading, Why> {
    let (p, t) = weld(tris);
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
    let six: f64 = t
        .iter()
        .map(|c| (p[c[0]] - o).dot((p[c[1]] - o).cross(p[c[2]] - o)))
        .sum();
    Ok(reading(six.abs() / 6.0, "m3", vec![]))
}

fn dist_to_tri(p: DVec3, [a, b, c]: Tri) -> f64 {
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

/// The flat face through `at` whose normal is about `normal`: the triangles in one plane that
/// share edges. A facet of a curved surface is not a flat face.
pub fn flat_face(tris: &[Tri], at: DVec3, normal: DVec3) -> Result<Face, Why> {
    let (p, t) = weld(tris);
    let normals: Vec<DVec3> = t
        .iter()
        .map(|c| {
            (p[c[1]] - p[c[0]])
                .cross(p[c[2]] - p[c[0]])
                .normalize_or_zero()
        })
        .collect();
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
    let mut edges: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (i, c) in t.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (c[k], c[(k + 1) % 3]);
            edges.entry((a.min(b), a.max(b))).or_default().push(i);
        }
    }
    let mut taken = vec![false; t.len()];
    taken[seed] = true;
    let mut queue = vec![seed];
    let mut region = vec![];
    // normals of the neighbours that turn away only a little
    let mut bent: Vec<DVec3> = vec![];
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
                } else if dot > 25f64.to_radians().cos() && dot <= 1.0 - 1e-5 {
                    let m = if normals[j].dot(n) < 0.0 {
                        -normals[j]
                    } else {
                        normals[j]
                    };
                    if bent.iter().all(|x| x.dot(m) < 1.0 - 4e-5) {
                        bent.push(m);
                    }
                }
            }
        }
    }
    if bent.len() >= 2 {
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
    let outer = loops.first().ok_or(Why::Degenerate)?;
    let perimeter = (0..outer.len())
        .map(|i| outer[i].distance(outer[(i + 1) % outer.len()]))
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

/// The radius of the round part under `at`: a round flat face (eight corners or more), else the
/// curved side of a cylinder.
pub fn radius(tris: &[Tri], at: DVec3, normal: DVec3) -> Result<Reading, Why> {
    let tris = &tris[..0];
    match flat_face(tris, at, normal) {
        // a facet of a curved side has few corners and falls through
        Ok(f) if f.loops.first().is_some_and(|l| l.len() >= 8) => {
            return round(&f.loops[0], f.normal)
        }
        _ => {}
    }
    let (p, t) = weld(tris);
    let normals: Vec<DVec3> = t
        .iter()
        .map(|c| {
            (p[c[1]] - p[c[0]])
                .cross(p[c[2]] - p[c[0]])
                .normalize_or_zero()
        })
        .collect();
    let seed = (0..t.len())
        .filter(|&i| normals[i].dot(normal.normalize_or_zero()).abs() > 0.9)
        .map(|i| (i, dist_to_tri(at, t[i].map(|k| p[k]))))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .ok_or(Why::NotRound)?
        .0;
    let mut edges: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (i, c) in t.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (c[k], c[(k + 1) % 3]);
            edges.entry((a.min(b), a.max(b))).or_default().push(i);
        }
    }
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
