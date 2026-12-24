// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Stiffness matrix in blocks of 3 x 3 and its solution by conjugate gradients. The
//! preconditioner has two levels: Gauss-Seidel sweeps within fixed groups of nodes, and the rigid
//! body motions of small clusters solved directly, so slender parts need no more steps than
//! compact ones.

use super::load::Fixed;
use super::quad::{Mesh, Shape};
use super::v3::*;
use super::{par, Ctl, Elastic, Limits, Phase, SolidError};
use crate::skyline::Skyline;

/// Nodes per cluster, and the largest number of clusters.
const CLUSTER: usize = 50;
const CLUSTERS: usize = 1200;
/// Groups of nodes swept on their own; fixed, so the thread count changes nothing.
const GROUPS: usize = 16;
/// Relative size of the forces left over at the end.
pub const TOLERANCE: f64 = 1e-9;
const STEPS: usize = 3000;
/// Cells per piece of the parallel assembly and pieces worked on at a time.
const PIECE: usize = 64;
const PIECES: usize = 64;

pub struct Answer {
    /// Displacement of every node.
    pub u: Vec<P3>,
    /// Force of the support on every held node, zero elsewhere.
    pub reaction: Vec<P3>,
    pub steps: usize,
    /// Bytes taken by the matrix, the factor and the vectors.
    pub memory: usize,
}

/// Nodes in clusters that are close in space: order and the ranges of the clusters.
fn clusters(x: &[P3]) -> (Vec<usize>, Vec<(usize, usize)>) {
    fn cut(x: &[P3], id: &mut [usize], from: usize, leaf: usize, out: &mut Vec<(usize, usize)>) {
        let n = id.len();
        if n <= leaf {
            out.push((from, from + n));
            return;
        }
        let p: Vec<P3> = id.iter().map(|&i| x[i]).collect();
        let (lo, hi) = bounds(&p);
        let k = super::bvh::longest(sub(hi, lo));
        id.sort_by(|&a, &b| x[a][k].total_cmp(&x[b][k]).then(a.cmp(&b)));
        let parts = n.div_ceil(leaf);
        let m = (n * (parts / 2)).div_ceil(parts);
        let (l, r) = id.split_at_mut(m);
        cut(x, l, from, leaf, out);
        cut(x, r, from + m, leaf, out);
    }
    let mut id: Vec<usize> = (0..x.len()).collect();
    let mut out = vec![];
    cut(x, &mut id, 0, CLUSTER.max(x.len().div_ceil(CLUSTERS)), &mut out);
    (id, out)
}

struct Matrix {
    n: usize,
    ptr: Vec<usize>,
    col: Vec<u32>,
    a: Vec<[f64; 9]>,
    threads: usize,
    /// Pieces of the vectors for the parallel product, in numbers (3 per node).
    cuts: Vec<usize>,
}

impl Matrix {
    fn slot(&self, i: usize, j: usize) -> usize {
        let r = self.ptr[i]..self.ptr[i + 1];
        r.start + self.col[r].partition_point(|&c| (c as usize) < j)
    }

    fn row_times(&self, i: usize, x: &[f64]) -> P3 {
        let mut s = [0.0; 3];
        for k in self.ptr[i]..self.ptr[i + 1] {
            let (a, j) = (&self.a[k], 3 * self.col[k] as usize);
            let v = &x[j..j + 3];
            for r in 0..3 {
                s[r] += a[3 * r] * v[0] + a[3 * r + 1] * v[1] + a[3 * r + 2] * v[2];
            }
        }
        s
    }

    fn times(&self, x: &[f64], y: &mut [f64]) {
        par::fill(self.threads, y, &self.cuts, |p, y| {
            let first = self.cuts[p] / 3;
            for (k, y) in y.chunks_exact_mut(3).enumerate() {
                y.copy_from_slice(&self.row_times(first + k, x));
            }
        });
    }

    /// Sum over fixed pieces, added up in order.
    fn dot(&self, x: &[f64], y: &[f64]) -> f64 {
        let part = |p: usize| {
            let r = self.cuts[p]..self.cuts[p + 1];
            x[r.clone()].iter().zip(&y[r]).map(|(a, b)| a * b).sum::<f64>()
        };
        par::map(self.threads, self.cuts.len() - 1, part).iter().sum()
    }
}

/// Stiffness of the cell by the four-point rule, 30 x 30 in rows; None for a folded cell.
fn cell_stiffness(x: &[P3; 10], mat: Elastic, shape: &[Shape; 4], out: &mut [f64]) -> bool {
    let la = mat.e * mat.nu / ((1.0 + mat.nu) * (1.0 - 2.0 * mat.nu));
    let mu = mat.e / (2.0 * (1.0 + mat.nu));
    out.fill(0.0);
    for s in shape {
        let (det, g) = s.slopes(x);
        if det.is_nan() || det <= 0.0 {
            return false;
        }
        let w = det / 24.0;
        for a in 0..10 {
            for b in 0..10 {
                let same = w * mu * dot(g[a], g[b]);
                for r in 0..3 {
                    for c in 0..3 {
                        let v = la * g[a][r] * g[b][c] + mu * g[a][c] * g[b][r];
                        let v = w * v + if r == c { same } else { 0.0 };
                        out[(3 * a + r) * 30 + 3 * b + c] += v;
                    }
                }
            }
        }
    }
    true
}

/// The held nodes stop every rigid motion: six independent motions meet a support.
fn holds(x: &[P3], fixed: &[Fixed]) -> bool {
    let (lo, hi) = bounds(x);
    let (c, size) = (lerp(lo, hi, 0.5), dist(lo, hi).max(f64::MIN_POSITIVE));
    let mut g = [[0.0f64; 6]; 6];
    for f in fixed {
        let r = motions(mul(sub(x[f.node], c), 1.0 / size))[f.axis];
        for i in 0..6 {
            for j in 0..6 {
                g[i][j] += r[i] * r[j];
            }
        }
    }
    let big = (0..6).map(|i| g[i][i]).fold(0.0, f64::max);
    let mut left = vec![0, 1, 2, 3, 4, 5];
    while !left.is_empty() {
        let k =
            (0..left.len()).max_by(|&a, &b| g[left[a]][left[a]].total_cmp(&g[left[b]][left[b]]));
        let p = left.remove(k.unwrap_or(0));
        if big <= 0.0 || g[p][p] <= 1e-9 * big {
            return false;
        }
        for &i in &left {
            let f = g[i][p] / g[p][p];
            for j in 0..6 {
                g[i][j] -= f * g[p][j];
            }
        }
    }
    true
}

/// Displacement of a point by the six rigid motions: three shifts, three turns.
fn motions([x, y, z]: P3) -> [[f64; 6]; 3] {
    [[1.0, 0.0, 0.0, 0.0, z, -y], [0.0, 1.0, 0.0, -z, 0.0, x], [0.0, 0.0, 1.0, y, -x, 0.0]]
}

/// Neighbours of every node, itself included, in rows.
fn pattern(n: usize, t: &[[usize; 10]]) -> (Vec<usize>, Vec<u32>) {
    let mut of = vec![vec![]; n];
    for (i, t) in t.iter().enumerate() {
        t.iter().for_each(|&v| of[v].push(i as u32));
    }
    let (mut ptr, mut col) = (vec![0], vec![]);
    let mut row: Vec<u32> = vec![];
    for of in of {
        row.clear();
        row.extend(of.iter().flat_map(|&i| t[i as usize]).map(|v| v as u32));
        row.sort_unstable();
        row.dedup();
        col.extend_from_slice(&row);
        ptr.push(col.len());
    }
    (ptr, col)
}

/// Inverse of the diagonal block of node `i` in the group `own`. Half the row sum of the
/// couplings to other groups is added: with it the sweeps are positive definite on any mesh.
fn damped_inverse(k: &Matrix, i: usize, own: std::ops::Range<usize>) -> [f64; 9] {
    let a = k.a[k.slot(i, i)];
    let mut m = [[a[0], a[1], a[2]], [a[3], a[4], a[5]], [a[6], a[7], a[8]]];
    for e in k.ptr[i]..k.ptr[i + 1] {
        if !own.contains(&(k.col[e] as usize)) {
            for (r, m) in m.iter_mut().enumerate() {
                m[r] += 0.5 * k.a[e][3 * r..3 * r + 3].iter().map(|v| v.abs()).sum::<f64>();
            }
        }
    }
    let (m, d) = adjugate(m);
    let mut o = [0.0; 9];
    (0..9).for_each(|q| o[q] = m[q / 3][q % 3] / d);
    o
}

struct Precond<'a> {
    k: &'a Matrix,
    /// Inverse of the diagonal blocks, damped by the couplings between groups.
    inv: Vec<[f64; 9]>,
    groups: Vec<usize>,
    /// Rigid motions of the clusters at each node, zero where it is held.
    modes: Vec<[[f64; 6]; 3]>,
    cluster: Vec<usize>,
    low: Skyline,
}

impl<'a> Precond<'a> {
    fn new(
        k: &'a Matrix,
        x: &[P3],
        fixed: &[bool],
        parts: &[(usize, usize)],
        room: usize,
    ) -> Result<Precond<'a>, SolidError> {
        let mut groups = vec![0];
        for g in 1..=GROUPS {
            let end = parts[(parts.len() * g).div_ceil(GROUPS) - 1].1;
            if end > groups[groups.len() - 1] {
                groups.push(end);
            }
        }
        let inv = groups
            .windows(2)
            .flat_map(|g| (g[0]..g[1]).map(move |i| damped_inverse(k, i, g[0]..g[1])))
            .collect();
        let mut modes = vec![[[0.0; 6]; 3]; k.n];
        let mut cluster = vec![0; k.n];
        for (g, &(l, h)) in parts.iter().enumerate() {
            let n = (h - l) as f64;
            let c = mul(x[l..h].iter().fold([0.0; 3], |s, &p| add(s, p)), 1.0 / n);
            let r = (x[l..h].iter().map(|&p| dist(p, c).powi(2)).sum::<f64>() / n).sqrt();
            let r = if r > 0.0 { r } else { 1.0 };
            for i in l..h {
                cluster[i] = g;
                modes[i] = motions(mul(sub(x[i], c), 1.0 / r));
                for q in 0..3 {
                    if fixed[3 * i + q] {
                        modes[i][q] = [0.0; 6];
                    }
                }
            }
        }
        let mut first: Vec<usize> = (0..6 * parts.len()).collect();
        for i in 0..k.n {
            for &j in &k.col[k.ptr[i]..k.ptr[i + 1]] {
                let (a, b) = (cluster[i], cluster[j as usize]);
                for q in 6 * a..6 * a + 6 {
                    first[q] = first[q].min(6 * b);
                }
            }
        }
        let need = first.iter().enumerate().map(|(i, &f)| (i - f + 1) * 8).sum::<usize>();
        if need > room {
            return Err(SolidError::Memory { need, limit: room });
        }
        let mut low = Skyline::new(first);
        for i in 0..k.n {
            for s in k.ptr[i]..k.ptr[i + 1] {
                let (j, a) = (k.col[s] as usize, &k.a[s]);
                let (ci, cj) = (cluster[i], cluster[j]);
                if cj > ci {
                    continue;
                }
                for p in 0..6 {
                    let mut left = [0.0; 3];
                    for r in 0..3 {
                        for (c, l) in left.iter_mut().enumerate() {
                            *l += modes[i][r][p] * a[3 * r + c];
                        }
                    }
                    let end = if ci == cj { p + 1 } else { 6 };
                    for q in 0..end {
                        let v = (0..3).map(|c| left[c] * modes[j][c][q]).sum();
                        low.add(6 * ci + p, 6 * cj + q, v);
                    }
                }
            }
        }
        // a held or very small cluster can lack some motions: its empty rows are kept solvable
        let top = (0..low.n()).map(|i| low.get(i, i)).fold(0.0, f64::max);
        for i in 0..low.n() {
            let d = low.get(i, i);
            low.add(i, i, if d <= 1e-12 * top { top } else { 1e-9 * d });
        }
        low.factor(1e-14).map_err(|_| SolidError::NotHeld)?;
        Ok(Precond { k, inv, groups, modes, cluster, low })
    }

    /// One Gauss-Seidel sweep from zero in every group, up or down.
    fn sweep(&self, r: &[f64], z: &mut [f64], up: bool) {
        let cuts: Vec<usize> = self.groups.iter().map(|g| 3 * g).collect();
        par::fill(self.k.threads, z, &cuts, |g, z| {
            let (l, h) = (self.groups[g], self.groups[g + 1]);
            for q in 0..h - l {
                let i = if up { l + q } else { h - 1 - q };
                let mut s = [r[3 * i], r[3 * i + 1], r[3 * i + 2]];
                for e in self.k.ptr[i]..self.k.ptr[i + 1] {
                    let j = self.k.col[e] as usize;
                    let out = if up { j >= i || j < l } else { j <= i || j >= h };
                    if out {
                        continue;
                    }
                    let (a, v) = (&self.k.a[e], &z[3 * (j - l)..3 * (j - l) + 3]);
                    for r in 0..3 {
                        s[r] -= a[3 * r] * v[0] + a[3 * r + 1] * v[1] + a[3 * r + 2] * v[2];
                    }
                }
                let d = &self.inv[i];
                for r in 0..3 {
                    z[3 * (i - l) + r] =
                        d[3 * r] * s[0] + d[3 * r + 1] * s[1] + d[3 * r + 2] * s[2];
                }
            }
        });
    }

    fn low_level(&self, r: &[f64], z: &mut [f64]) {
        let mut c = vec![0.0; self.low.n()];
        for (i, m) in self.modes.iter().enumerate() {
            for q in 0..3 {
                for p in 0..6 {
                    c[6 * self.cluster[i] + p] += m[q][p] * r[3 * i + q];
                }
            }
        }
        self.low.solve(&mut c);
        for (i, m) in self.modes.iter().enumerate() {
            for q in 0..3 {
                for p in 0..6 {
                    z[3 * i + q] += m[q][p] * c[6 * self.cluster[i] + p];
                }
            }
        }
    }

    fn apply(&self, r: &[f64], z: &mut [f64], w: &mut [f64], y: &mut [f64]) {
        let left = |z: &[f64], w: &mut [f64]| {
            self.k.times(z, w);
            w.iter_mut().zip(r).for_each(|(w, r)| *w = r - *w);
        };
        self.sweep(r, z, true);
        left(z, w);
        self.low_level(w, z);
        left(z, w);
        self.sweep(w, y, false);
        z.iter_mut().zip(y).for_each(|(z, y)| *z += *y);
    }
}

/// Displacements under the node forces `load` with the `fixed` nodes held.
pub fn solve(
    m: &Mesh,
    mat: Elastic,
    fixed: &[Fixed],
    load: &[P3],
    lim: Limits,
    ctl: &mut Ctl,
) -> Result<Answer, SolidError> {
    if !(mat.e.is_finite() && mat.e > 0.0) {
        return Err(SolidError::Value("stiffness E"));
    }
    if !(mat.nu > -1.0 && mat.nu < 0.4999) {
        return Err(SolidError::Value("Poisson's ratio"));
    }
    if !holds(&m.x, fixed) {
        return Err(SolidError::NotHeld);
    }
    ctl.step(Phase::Matrix, 0, 1)?;
    let n = m.x.len();
    let (id, parts) = clusters(&m.x);
    let mut pos = vec![0; n];
    id.iter().enumerate().for_each(|(i, &v)| pos[v] = i);
    let x: Vec<P3> = id.iter().map(|&v| m.x[v]).collect();
    let t: Vec<[usize; 10]> = m.t.iter().map(|t| t.map(|v| pos[v])).collect();
    let (ptr, col) = pattern(n, &t);
    // 76 bytes per block; vectors, diagonal and rigid motions take about 500 per node
    let need = 76 * col.len() + 500 * n + 7200 * PIECE * PIECES;
    if need > lim.memory {
        return Err(SolidError::Memory { need, limit: lim.memory });
    }
    let piece = n.div_ceil(64).max(1000);
    let cuts = (0..=n.div_ceil(piece)).map(|i| 3 * (i * piece).min(n)).collect();
    // starting threads costs more than a small product
    let threads = if n < 8000 { 1 } else { lim.threads.max(1) };
    let blocks = vec![[0.0; 9]; col.len()];
    let mut k = Matrix { n, ptr, col, a: blocks, threads, cuts };
    let shape = Shape::gauss();
    let pieces: Vec<&[[usize; 10]]> = t.chunks(PIECE).collect();
    for (w, lot) in pieces.chunks(PIECES).enumerate() {
        ctl.step(Phase::Matrix, w * PIECES, pieces.len())?;
        let made = par::map(lim.threads, lot.len(), |i| {
            let mut out = vec![0.0; 900 * lot[i].len()];
            let ok = lot[i]
                .iter()
                .zip(out.chunks_exact_mut(900))
                .all(|(t, o)| cell_stiffness(&t.map(|v| x[v]), mat, &shape, o));
            ok.then_some(out)
        });
        for (cells, made) in lot.iter().zip(made) {
            let made = made.ok_or(SolidError::NoMesh { at: x[cells[0][0]] })?;
            for (t, s) in cells.iter().zip(made.chunks_exact(900)) {
                for (a, &i) in t.iter().enumerate() {
                    for (b, &j) in t.iter().enumerate() {
                        let e = k.slot(i, j);
                        for r in 0..3 {
                            for c in 0..3 {
                                k.a[e][3 * r + c] += s[(3 * a + r) * 30 + 3 * b + c];
                            }
                        }
                    }
                }
            }
        }
    }
    let mut force = vec![0.0; 3 * n];
    for (v, f) in load.iter().enumerate() {
        force[3 * pos[v]..3 * pos[v] + 3].copy_from_slice(f);
    }
    let (mut held, mut given) = (vec![false; 3 * n], vec![0.0; 3 * n]);
    for f in fixed {
        held[3 * pos[f.node] + f.axis] = true;
        given[3 * pos[f.node] + f.axis] = f.value;
    }
    let mut b = vec![0.0; 3 * n];
    k.times(&given, &mut b);
    for i in 0..3 * n {
        b[i] = if held[i] { given[i] } else { force[i] - b[i] };
    }
    // the rows of held nodes give the support forces at the end
    let rows: Vec<(usize, Vec<[f64; 9]>)> = (0..n)
        .filter(|&i| held[3 * i..3 * i + 3].contains(&true))
        .map(|i| (i, k.a[k.ptr[i]..k.ptr[i + 1]].to_vec()))
        .collect();
    for i in 0..n {
        for e in k.ptr[i]..k.ptr[i + 1] {
            let j = k.col[e] as usize;
            for r in 0..3 {
                for c in 0..3 {
                    if held[3 * i + r] || held[3 * j + c] {
                        k.a[e][3 * r + c] = if i == j && r == c { 1.0 } else { 0.0 };
                    }
                }
            }
        }
    }
    let p = Precond::new(&k, &x, &held, &parts, lim.memory - need)?;
    let memory = need + 8 * p.low.profile();
    let (u, steps) = gradients(&k, &p, &b, ctl)?;
    let mut answer = Answer { u: vec![[0.0; 3]; n], reaction: vec![[0.0; 3]; n], steps, memory };
    for (i, &v) in id.iter().enumerate() {
        answer.u[v] = [u[3 * i], u[3 * i + 1], u[3 * i + 2]];
    }
    for (i, row) in rows {
        let mut s = [0.0; 3];
        for (a, &j) in row.iter().zip(&k.col[k.ptr[i]..k.ptr[i + 1]]) {
            let j = 3 * j as usize;
            for r in 0..3 {
                s[r] += (0..3).map(|c| a[3 * r + c] * u[j + c]).sum::<f64>();
            }
        }
        answer.reaction[id[i]] =
            [0, 1, 2].map(|r| if held[3 * i + r] { s[r] - force[3 * i + r] } else { 0.0 });
    }
    Ok(answer)
}

fn gradients(
    k: &Matrix,
    p: &Precond,
    b: &[f64],
    ctl: &mut Ctl,
) -> Result<(Vec<f64>, usize), SolidError> {
    let n = b.len();
    let (mut u, mut r) = (vec![0.0; n], b.to_vec());
    let (mut z, mut w, mut y, mut kd) = (vec![0.0; n], vec![0.0; n], vec![0.0; n], vec![0.0; n]);
    let goal = TOLERANCE * k.dot(b, b).sqrt();
    let start = k.dot(b, b).sqrt();
    if start == 0.0 {
        return Ok((u, 0));
    }
    p.apply(&r, &mut z, &mut w, &mut y);
    let mut d = z.clone();
    let mut rz = k.dot(&r, &z);
    for step in 1..=STEPS {
        k.times(&d, &mut kd);
        let a = rz / k.dot(&d, &kd);
        if !(a.is_finite() && a > 0.0) {
            return Err(SolidError::NoAnswer { steps: step });
        }
        for i in 0..n {
            u[i] += a * d[i];
            r[i] -= a * kd[i];
        }
        let left = k.dot(&r, &r).sqrt();
        if left <= goal {
            return Ok((u, step));
        }
        // share of the way on a logarithmic scale
        let share = (start / left).ln().max(0.0) / (start / goal).ln();
        ctl.step(Phase::Solve, (1000.0 * share) as usize, 1000)?;
        p.apply(&r, &mut z, &mut w, &mut y);
        let next = k.dot(&r, &z);
        let c = next / rz;
        rz = next;
        d.iter_mut().zip(&z).for_each(|(d, z)| *d = z + c * *d);
    }
    Err(SolidError::NoAnswer { steps: STEPS })
}
