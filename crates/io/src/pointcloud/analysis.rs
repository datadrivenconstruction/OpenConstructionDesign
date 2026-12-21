// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Cloud analysis in project coordinates (f64): plane and line fits, plan slices with snaps,
//! floor heights, and distances from points to a model's triangles (deviation).

use ddc_geom::pm::Pm;
use std::collections::HashMap;

/// A best-fit plane: unit normal `n` through the centroid `c`; `rms` is the mean square
/// distance of the fitted points, rooted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plane {
    pub n: [f64; 3],
    pub c: [f64; 3],
    pub rms: f64,
    pub count: usize,
}

impl Plane {
    pub fn dist(&self, p: [f64; 3]) -> f64 {
        dot(sub(p, self.c), self.n)
    }
    pub fn project(&self, p: [f64; 3]) -> [f64; 3] {
        let d = self.dist(p);
        [
            p[0] - d * self.n[0],
            p[1] - d * self.n[1],
            p[2] - d * self.n[2],
        ]
    }
    /// Normal within `deg` of vertical: a floor or a ceiling.
    pub fn is_horizontal(&self, deg: f64) -> bool {
        self.n[2].abs() >= deg.to_radians().cos_p()
    }
    /// Normal within `deg` of horizontal: a wall face.
    pub fn is_vertical(&self, deg: f64) -> bool {
        self.n[2].abs() <= deg.to_radians().sin_p()
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Eigenvalues and eigenvectors (columns) of a symmetric 3x3 matrix, by Jacobi rotations.
fn eigen3(mut a: [[f64; 3]; 3]) -> ([f64; 3], [[f64; 3]; 3]) {
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..50 {
        let (mut p, mut q, mut big) = (0, 1, 0.0f64);
        for (i, j) in [(0, 1), (0, 2), (1, 2)] {
            if a[i][j].abs() > big {
                (p, q, big) = (i, j, a[i][j].abs());
            }
        }
        if big < 1e-15 {
            break;
        }
        let th = 0.5 * (a[q][q] - a[p][p]) / a[p][q];
        let sgn = if th >= 0.0 { 1.0 } else { -1.0 };
        let t = sgn / (th.abs() + (th * th + 1.0).sqrt());
        let (c, s) = (1.0 / (t * t + 1.0).sqrt(), t / (t * t + 1.0).sqrt());
        for k in 0..3 {
            let (akp, akq) = (a[k][p], a[k][q]);
            a[k][p] = c * akp - s * akq;
            a[k][q] = s * akp + c * akq;
        }
        for k in 0..3 {
            let (apk, aqk) = (a[p][k], a[q][k]);
            a[p][k] = c * apk - s * aqk;
            a[q][k] = s * apk + c * aqk;
        }
        for row in v.iter_mut() {
            let (vp, vq) = (row[p], row[q]);
            row[p] = c * vp - s * vq;
            row[q] = s * vp + c * vq;
        }
    }
    ([a[0][0], a[1][1], a[2][2]], v)
}

/// Least-squares plane of at least three points that are not on one line.
pub fn fit_plane(pts: &[[f64; 3]]) -> Option<Plane> {
    if pts.len() < 3 {
        return None;
    }
    let k = pts.len() as f64;
    let mut c = [0.0; 3];
    for p in pts {
        for i in 0..3 {
            c[i] += p[i] / k;
        }
    }
    let mut m = [[0.0; 3]; 3];
    for p in pts {
        let d = sub(*p, c);
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += d[i] * d[j] / k;
            }
        }
    }
    let (w, v) = eigen3(m);
    let mut idx = [0, 1, 2];
    idx.sort_by(|&x, &y| w[x].total_cmp(&w[y]));
    // a line or a point: the two smallest spreads are both zero
    if w[idx[1]] <= 1e-12 * w[idx[2]].max(1e-30) || w[idx[2]] <= 1e-18 {
        return None;
    }
    let mut n = [v[0][idx[0]], v[1][idx[0]], v[2][idx[0]]];
    let l = dot(n, n).sqrt();
    n = [n[0] / l, n[1] / l, n[2] / l];
    // one orientation for the same plane: up, else towards +x, else +y
    let flip = n[2] < -1e-9
        || (n[2].abs() <= 1e-9 && (n[0] < -1e-9 || (n[0].abs() <= 1e-9 && n[1] < 0.0)));
    if flip {
        n = [-n[0], -n[1], -n[2]];
    }
    Some(Plane {
        n,
        c,
        rms: w[idx[0]].max(0.0).sqrt(),
        count: pts.len(),
    })
}

/// A best-fit line in plan: point `p`, unit direction `d`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line2 {
    pub p: [f64; 2],
    pub d: [f64; 2],
    pub rms: f64,
}

impl Line2 {
    pub fn foot(&self, q: [f64; 2]) -> [f64; 2] {
        let t = (q[0] - self.p[0]) * self.d[0] + (q[1] - self.p[1]) * self.d[1];
        [self.p[0] + t * self.d[0], self.p[1] + t * self.d[1]]
    }
}

/// Least-squares line of plan points (a wall face seen in a slice); `None` for fewer than two
/// distinct points.
pub fn fit_line(pts: &[[f64; 2]]) -> Option<Line2> {
    if pts.len() < 2 {
        return None;
    }
    let k = pts.len() as f64;
    let (mx, my) = pts
        .iter()
        .fold((0.0, 0.0), |a, p| (a.0 + p[0] / k, a.1 + p[1] / k));
    let (mut sxx, mut sxy, mut syy) = (0.0, 0.0, 0.0);
    for p in pts {
        let (x, y) = (p[0] - mx, p[1] - my);
        sxx += x * x / k;
        sxy += x * y / k;
        syy += y * y / k;
    }
    let tr = sxx + syy;
    if tr <= 1e-18 {
        return None;
    }
    let disc = (((sxx - syy) / 2.0).powi(2) + sxy * sxy).sqrt();
    let small = (tr / 2.0 - disc).max(0.0);
    let ang = 0.5 * (2.0 * sxy).atan2_p(sxx - syy);
    Some(Line2 {
        p: [mx, my],
        d: [ang.cos_p(), ang.sin_p()],
        rms: small.sqrt(),
    })
}

/// What a plan snap to a cloud found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SliceSnap {
    /// The slice point nearest the cursor.
    Point([f64; 2]),
    /// The cursor dropped onto the line fitted through the points around it (a wall face).
    Face { at: [f64; 2], dir: [f64; 2] },
}

impl SliceSnap {
    pub fn at(&self) -> [f64; 2] {
        match *self {
            SliceSnap::Point(p) | SliceSnap::Face { at: p, .. } => p,
        }
    }
}

/// Points of a horizontal band of the cloud, seen from above and thinned to one per `cell`.
#[derive(Debug, Clone, Default)]
pub struct Slice {
    pub cell: f64,
    pub pts: Vec<[f64; 2]>,
    /// Every point there was in the band, before thinning or the `max` cut.
    pub found: usize,
    map: HashMap<(i64, i64), Vec<u32>>,
}

impl Slice {
    /// Points with `z0 <= z <= z1`, one per `cell` square, at most `max` of them.
    pub fn new(
        points: impl Iterator<Item = [f64; 3]>,
        z0: f64,
        z1: f64,
        cell: f64,
        max: usize,
    ) -> Slice {
        let cell = cell.max(1e-4);
        let mut s = Slice {
            cell,
            ..Default::default()
        };
        let mut taken = std::collections::HashSet::new();
        for p in points {
            let z = p[2];
            if z.is_nan() || z < z0 || z > z1 || !p[0].is_finite() || !p[1].is_finite() {
                continue;
            }
            s.found += 1;
            if s.pts.len() >= max || !taken.insert(s.key([p[0], p[1]])) {
                continue;
            }
            let k = s.key([p[0], p[1]]);
            s.map.entry(k).or_default().push(s.pts.len() as u32);
            s.pts.push([p[0], p[1]]);
        }
        s
    }

    fn key(&self, p: [f64; 2]) -> (i64, i64) {
        (
            (p[0] / self.cell).floor() as i64,
            (p[1] / self.cell).floor() as i64,
        )
    }

    /// Points within `r` of `q`.
    pub fn near(&self, q: [f64; 2], r: f64) -> Vec<[f64; 2]> {
        let mut out = vec![];
        if self.pts.is_empty() || r.is_nan() || r <= 0.0 {
            return out;
        }
        let n = ((r / self.cell).ceil() as i64).min(2048);
        let (cx, cy) = self.key(q);
        for x in cx - n..=cx + n {
            for y in cy - n..=cy + n {
                for &i in self.map.get(&(x, y)).into_iter().flatten() {
                    let p = self.pts[i as usize];
                    if (p[0] - q[0]).hypot_p(p[1] - q[1]) <= r {
                        out.push(p);
                    }
                }
            }
        }
        out
    }

    /// Snap near `q` within `r`: the foot on a wall face when the points around it lie on one
    /// line (spread under `flat`), else the nearest point.
    pub fn snap(&self, q: [f64; 2], r: f64, flat: f64) -> Option<SliceSnap> {
        let near = self.near(q, r);
        let best = near.iter().copied().min_by(|a, b| {
            (a[0] - q[0])
                .hypot_p(a[1] - q[1])
                .total_cmp(&(b[0] - q[0]).hypot_p(b[1] - q[1]))
        })?;
        if near.len() >= 5 {
            if let Some(l) = fit_line(&near) {
                if l.rms <= flat {
                    let at = l.foot(q);
                    if (at[0] - q[0]).hypot_p(at[1] - q[1]) <= r {
                        return Some(SliceSnap::Face { at, dir: l.d });
                    }
                }
            }
        }
        Some(SliceSnap::Point(best))
    }
}

/// Heights of horizontal layers that hold at least `min_share` of the points (floors, ceilings):
/// peaks of a `bin`-wide height histogram, refined to the mean height of their bin's points.
pub fn floor_heights(z: impl Iterator<Item = f64>, bin: f64, min_share: f64) -> Vec<f64> {
    let bin = bin.max(1e-3);
    let mut hist: HashMap<i64, (usize, f64)> = HashMap::new();
    let mut n = 0usize;
    for v in z.filter(|v| v.is_finite()) {
        n += 1;
        let e = hist.entry((v / bin).floor() as i64).or_default();
        e.0 += 1;
        e.1 += v;
    }
    if n == 0 {
        return vec![];
    }
    let need = ((n as f64 * min_share).ceil() as usize).max(1);
    let count = |k: i64| hist.get(&k).map_or(0, |e| e.0);
    let mut out: Vec<f64> = hist
        .iter()
        .filter(|(k, e)| e.0 >= need && e.0 >= count(**k - 1) && e.0 > count(**k + 1))
        .map(|(_, e)| e.1 / e.0 as f64)
        .collect();
    out.sort_by(f64::total_cmp);
    out
}

/// Triangles of model elements with a grid for distance queries up to `reach`.
pub struct Mesh {
    tris: Vec<[[f64; 3]; 3]>,
    cell: f64,
    grid: HashMap<(i64, i64, i64), Vec<u32>>,
    /// Triangles too big for the grid: tested for every point.
    big: Vec<u32>,
    reach: f64,
}

/// Grid cells one triangle may fill before it is tested for every point instead.
const MAX_CELLS: i64 = 20_000;

impl Mesh {
    pub fn new(tris: Vec<[[f64; 3]; 3]>, reach: f64) -> Mesh {
        let reach = reach.max(1e-3);
        let cell = reach.max(0.05);
        let mut m = Mesh {
            tris,
            cell,
            grid: HashMap::new(),
            big: vec![],
            reach,
        };
        for (i, t) in m.tris.iter().enumerate() {
            let lo = |k: usize| ((t[0][k].min(t[1][k]).min(t[2][k]) - reach) / cell).floor() as i64;
            let hi = |k: usize| ((t[0][k].max(t[1][k]).max(t[2][k]) + reach) / cell).floor() as i64;
            let cells = (hi(0) - lo(0) + 1) * (hi(1) - lo(1) + 1) * (hi(2) - lo(2) + 1);
            if !(1..=MAX_CELLS).contains(&cells) {
                m.big.push(i as u32);
                continue;
            }
            for x in lo(0)..=hi(0) {
                for y in lo(1)..=hi(1) {
                    for z in lo(2)..=hi(2) {
                        m.grid.entry((x, y, z)).or_default().push(i as u32);
                    }
                }
            }
        }
        m
    }

    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    /// Distance from `p` to the nearest triangle, if one is within the reach.
    pub fn distance(&self, p: [f64; 3]) -> Option<f64> {
        self.signed(p).map(f64::abs)
    }

    /// As `distance`, positive in front of the nearest face (the side its winding faces),
    /// negative behind it (inside the element).
    pub fn signed(&self, p: [f64; 3]) -> Option<f64> {
        let k = (
            (p[0] / self.cell).floor() as i64,
            (p[1] / self.cell).floor() as i64,
            (p[2] / self.cell).floor() as i64,
        );
        let near = self.grid.get(&k).into_iter().flatten().chain(&self.big);
        let (t, q, d) = near
            .map(|&i| {
                let t = &self.tris[i as usize];
                let q = tri_closest(p, t);
                (t, q, dot(sub(p, q), sub(p, q)).sqrt())
            })
            .filter(|x| x.2 <= self.reach)
            .min_by(|a, b| a.2.total_cmp(&b.2))?;
        let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        Some(if dot(sub(p, q), n) < 0.0 { -d } else { d })
    }
}

/// Distance from `p` to triangle `t`.
pub fn tri_dist(p: [f64; 3], t: &[[f64; 3]; 3]) -> f64 {
    let q = tri_closest(p, t);
    dot(sub(p, q), sub(p, q)).sqrt()
}

/// Point of triangle `t` closest to `p` (by Voronoi regions).
pub fn tri_closest(p: [f64; 3], t: &[[f64; 3]; 3]) -> [f64; 3] {
    let [a, b, c] = *t;
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let lerp =
        |o: [f64; 3], d: [f64; 3], s: f64| [o[0] + d[0] * s, o[1] + d[1] * s, o[2] + d[2] * s];
    if dot(cross(ab, ac), cross(ab, ac)) <= 1e-24 {
        // degenerate: the nearest of its edges
        let seg = |u: [f64; 3], v: [f64; 3]| {
            let d = sub(v, u);
            let l = dot(d, d);
            let s = if l > 0.0 {
                (dot(sub(p, u), d) / l).clamp(0.0, 1.0)
            } else {
                0.0
            };
            lerp(u, d, s)
        };
        let d2 = |q: [f64; 3]| dot(sub(p, q), sub(p, q));
        return [seg(b, c), seg(a, c)]
            .into_iter()
            .fold(seg(a, b), |m, q| if d2(q) < d2(m) { q } else { m });
    }
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return lerp(a, ab, d1 / (d1 - d3));
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return lerp(a, ac, d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return lerp(b, sub(c, b), (d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let den = 1.0 / (va + vb + vc);
    let (v, w) = (vb * den, vc * den);
    [
        a[0] + ab[0] * v + ac[0] * w,
        a[1] + ab[1] * v + ac[1] * w,
        a[2] + ab[2] * v + ac[2] * w,
    ]
}

/// Summary of point-to-model distances, metres; sizes are of the distance, the side apart.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DevStats {
    /// Points measured (within the reach of the model).
    pub n: usize,
    /// Of them, within the tolerance.
    pub within: usize,
    pub mean: f64,
    pub p50: f64,
    pub p95: f64,
    pub max: f64,
    pub tol: f64,
    /// Beyond the tolerance in front of the faces (the model lies behind the scan there).
    pub front: usize,
    /// Beyond the tolerance behind the faces (the scan is inside the element).
    pub behind: usize,
    /// Mean of the signed distances: a whole-element shift shows here.
    pub mean_signed: f64,
}

/// Stats of measured signed distances; NaN entries (not measured) are left out.
pub fn stats(d: &[f32], tol: f64) -> DevStats {
    let signed: Vec<f32> = d.iter().copied().filter(|x| x.is_finite()).collect();
    if signed.is_empty() {
        return DevStats {
            tol,
            ..Default::default()
        };
    }
    let mut v: Vec<f32> = signed.iter().map(|x| x.abs()).collect();
    v.sort_by(f32::total_cmp);
    let q = |f: f64| v[((v.len() - 1) as f64 * f).round() as usize] as f64;
    let n = v.len() as f64;
    DevStats {
        n: v.len(),
        within: v.iter().filter(|x| (**x as f64) <= tol).count(),
        mean: v.iter().map(|x| *x as f64).sum::<f64>() / n,
        p50: q(0.5),
        p95: q(0.95),
        max: *v.last().unwrap_or(&0.0) as f64,
        tol,
        front: signed.iter().filter(|x| (**x as f64) > tol).count(),
        behind: signed.iter().filter(|x| (**x as f64) < -tol).count(),
        mean_signed: signed.iter().map(|x| *x as f64).sum::<f64>() / n,
    }
}

/// Heat color of a distance: green within `tol`, then yellow to red at `max`; gray when not
/// measured. Colors of a common deviation legend, readable on both canvases.
pub fn heat(d: f32, tol: f32, max: f32) -> [u8; 3] {
    if !d.is_finite() {
        return [150, 150, 150];
    }
    if d <= tol {
        return [46, 158, 91];
    }
    let t = ((d - tol) / (max - tol).max(1e-6)).clamp(0.0, 1.0);
    let lerp = |a: u8, b: u8, s: f32| (a as f32 + (b as f32 - a as f32) * s).round() as u8;
    if t < 0.5 {
        let s = t * 2.0;
        [lerp(201, 224, s), lerp(162, 122, s), lerp(39, 31, s)]
    } else {
        let s = (t - 0.5) * 2.0;
        [lerp(224, 214, s), lerp(122, 69, s), lerp(31, 69, s)]
    }
}

/// Heat color of a signed distance: green within `tol`; in front of the face yellow to red at
/// `max`, behind it light to dark blue; gray when not measured.
pub fn heat_signed(d: f32, tol: f32, max: f32) -> [u8; 3] {
    if !d.is_finite() || d >= -tol {
        return heat(d.abs(), tol, max);
    }
    let t = ((-d - tol) / (max - tol).max(1e-6)).clamp(0.0, 1.0);
    let lerp = |a: u8, b: u8, s: f32| (a as f32 + (b as f32 - a as f32) * s).round() as u8;
    [lerp(96, 37, t), lerp(165, 84, t), lerp(230, 199, t)]
}
