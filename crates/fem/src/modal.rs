// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Free vibration and response-spectrum analysis of the frame model.
//!
//! - Mass: member density (consistent or lumped), extra nodal masses, and gravity loads of
//!   chosen load cases turned into mass (load along -Z divided by g, times a factor).
//! - Eigen-solver: subspace iteration on K phi = w^2 M phi with the profile LDL^T of K,
//!   Rayleigh-Ritz by two Jacobi rotations sweeps (stable for a singular M).
//! - Modes are mass-normalized: phi^T M phi = 1. Participation per global direction X, Y, Z.
//! - Response spectrum: one direction per run, SRSS or CQC, storeys from node heights.
//! - Every result carries `CHECK_NOTE`: it must be checked by a qualified engineer.

use crate::element::{self as el, M12};
use crate::solve::{assemble, NONE};
use crate::{Axes, FemError, Frame, Load, Options};

/// Shown with every modal and seismic result.
pub const CHECK_NOTE: &str = "Check by a qualified engineer before use.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MassModel {
    Consistent,
    /// Half the member mass to each end node, translations only.
    Lumped,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModalOptions {
    /// Number of modes wanted (fewer come back when the mass has fewer DOFs).
    pub modes: usize,
    pub mass: MassModel,
    /// Extra translational mass per node: (node, [mx, my, mz]).
    pub node_mass: Vec<(usize, [f64; 3])>,
    /// Load cases whose gravity (-Z) loads become mass: (case, factor), e.g. (dead, 1.0).
    pub mass_cases: Vec<(usize, f64)>,
    /// Gravity for `mass_cases`, in the model's units.
    pub g: f64,
    /// Relative change of every wanted eigenvalue that ends the iteration.
    pub tol: f64,
    pub max_iter: usize,
}

impl Default for ModalOptions {
    fn default() -> Self {
        ModalOptions {
            modes: 12,
            mass: MassModel::Consistent,
            node_mass: Vec::new(),
            mass_cases: Vec::new(),
            g: 9.81,
            tol: 1e-10,
            max_iter: 200,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mode {
    /// Circular frequency (rad per time unit), frequency (Hz) and period.
    pub omega: f64,
    pub freq: f64,
    pub period: f64,
    /// Mass-normalized shape per node: ux, uy, uz, rx, ry, rz (0 on fixed DOFs).
    pub shape: Vec<[f64; 6]>,
    /// M * shape, translational part per node (inertia force pattern).
    pub mass_shape: Vec<[f64; 3]>,
    /// Participation factor and effective mass per direction X, Y, Z.
    pub gamma: [f64; 3],
    pub eff_mass: [f64; 3],
    /// Effective mass / total free mass per direction (0 when that mass is 0).
    pub ratio: [f64; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModalResult {
    pub modes: Vec<Mode>,
    /// Mass that can move along X, Y, Z (fixed DOFs excluded).
    pub total_mass: [f64; 3],
    /// Sum of `ratio` over the returned modes.
    pub cum_ratio: [f64; 3],
    pub iterations: usize,
    pub converged: bool,
    /// Sturm sequence check that no mode below the last returned one was missed.
    pub sturm: Sturm,
    pub check: &'static str,
}

/// Count of eigenvalues below `shift` (negative pivots of K - shift M) against the modes found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sturm {
    pub shift: f64,
    pub below: usize,
    pub found: usize,
    pub ok: bool,
}

fn sturm_check(asm: &crate::solve::Asm, mass: &Mass, lam: &[f64], p: usize) -> Result<Sturm, FemError> {
    let want = p.min(lam.len());
    if want == 0 {
        return Ok(Sturm::default());
    }
    let mut shift = lam[want - 1] * (1.0 + 1e-6) + 1e-12;
    for _ in 0..4 {
        let mut k = asm.kraw.clone();
        for (i, d) in mass.diag.iter().enumerate() {
            if *d != 0.0 {
                k.add(i, i, -shift * d);
            }
        }
        for (q, m) in &mass.blocks {
            for a in 0..12 {
                for b in 0..12 {
                    if q[a] != NONE && q[b] != NONE && q[b] <= q[a] && m[a][b] != 0.0 {
                        k.add(q[a], q[b], -shift * m[a][b]);
                    }
                }
            }
        }
        if let Some(below) = k.negative_pivots() {
            // Ritz values at or below the shift: equal (multiple) roots past mode p count too.
            let found = lam.iter().filter(|&&l| l <= shift).count();
            return Ok(Sturm { shift, below, found, ok: below <= found });
        }
        shift *= 1.0 + 1e-4;
    }
    Err(FemError::Input("Sturm check: K - shift M stays singular".into()))
}

/// Global mass on the free equations: a diagonal plus element blocks.
struct Mass {
    diag: Vec<f64>,
    blocks: Vec<([usize; 12], M12)>,
}

impl Mass {
    fn mul(&self, x: &[f64]) -> Vec<f64> {
        let mut y: Vec<f64> = self.diag.iter().zip(x).map(|(d, v)| d * v).collect();
        for (q, m) in &self.blocks {
            for a in 0..12 {
                if q[a] == NONE {
                    continue;
                }
                let mut s = 0.0;
                for b in 0..12 {
                    if q[b] != NONE {
                        s += m[a][b] * x[q[b]];
                    }
                }
                y[q[a]] += s;
            }
        }
        y
    }

    fn diagonal(&self) -> Vec<f64> {
        let mut d = self.diag.clone();
        for (q, m) in &self.blocks {
            for a in 0..12 {
                if q[a] != NONE {
                    d[q[a]] += m[a][a];
                }
            }
        }
        d
    }
}

fn bad(s: &str) -> FemError {
    FemError::Input(s.to_string())
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Cyclic Jacobi for a small symmetric matrix: eigenvalues and eigenvectors (columns of v).
fn jacobi(mut a: Vec<Vec<f64>>) -> (Vec<f64>, Vec<Vec<f64>>) {
    let n = a.len();
    let mut v = vec![vec![0.0; n]; n];
    for (i, r) in v.iter_mut().enumerate() {
        r[i] = 1.0;
    }
    for _ in 0..100 {
        let mut off = 0.0;
        let mut tot = 0.0;
        for i in 0..n {
            for j in 0..n {
                tot += a[i][j] * a[i][j];
                if i != j {
                    off += a[i][j] * a[i][j];
                }
            }
        }
        if off <= 1e-30 * tot || tot == 0.0 {
            break;
        }
        for p in 0..n {
            for q in p + 1..n {
                if a[p][q] == 0.0 {
                    continue;
                }
                let th = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
                let t = th.signum() / (th.abs() + (th * th + 1.0).sqrt());
                let t = if th == 0.0 { 1.0 } else { t };
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for k in 0..n {
                    let (akp, akq) = (a[k][p], a[k][q]);
                    a[k][p] = c * akp - s * akq;
                    a[k][q] = s * akp + c * akq;
                }
                for k in 0..n {
                    let (apk, aqk) = (a[p][k], a[q][k]);
                    a[p][k] = c * apk - s * aqk;
                    a[q][k] = s * apk + c * aqk;
                }
                for r in v.iter_mut() {
                    let (vp, vq) = (r[p], r[q]);
                    r[p] = c * vp - s * vq;
                    r[q] = s * vp + c * vq;
                }
            }
        }
    }
    ((0..n).map(|i| a[i][i]).collect(), v)
}

/// Kr q = lambda Mr q with Kr positive semidefinite and Mr possibly singular.
/// Returns (lambda ascending, Q columns) with Q^T Mr Q = I; directions without mass are dropped.
fn reduced(kr: &[Vec<f64>], mr: &[Vec<f64>]) -> (Vec<f64>, Vec<Vec<f64>>) {
    let n = kr.len();
    let (kl, kv) = jacobi(kr.to_vec());
    let kmax = kl.iter().fold(0.0f64, |m, &x| m.max(x));
    let keep: Vec<usize> = (0..n).filter(|&i| kl[i] > 1e-12 * kmax).collect();
    // B = V_k Lambda_k^-1/2, then C = B^T Mr B has eigenvalues mu = 1 / lambda.
    let b: Vec<Vec<f64>> =
        (0..n).map(|r| keep.iter().map(|&i| kv[r][i] / kl[i].sqrt()).collect()).collect();
    let m = keep.len();
    let mut c = vec![vec![0.0; m]; m];
    for i in 0..m {
        for j in 0..m {
            let mut s = 0.0;
            for r in 0..n {
                for t in 0..n {
                    s += b[r][i] * mr[r][t] * b[t][j];
                }
            }
            c[i][j] = s;
        }
    }
    for i in 0..m {
        for j in 0..i {
            let s = 0.5 * (c[i][j] + c[j][i]);
            c[i][j] = s;
            c[j][i] = s;
        }
    }
    let (mu, w) = jacobi(c);
    let mumax = mu.iter().fold(0.0f64, |a, &x| a.max(x));
    let mut idx: Vec<usize> = (0..m).filter(|&i| mu[i] > 1e-12 * mumax).collect();
    idx.sort_by(|&x, &y| mu[y].total_cmp(&mu[x]));
    let lam: Vec<f64> = idx.iter().map(|&i| 1.0 / mu[i]).collect();
    let q: Vec<Vec<f64>> = idx
        .iter()
        .map(|&i| {
            let s = 1.0 / mu[i].sqrt();
            (0..n).map(|r| s * (0..m).map(|k| b[r][k] * w[k][i]).sum::<f64>()).collect()
        })
        .collect();
    (lam, q)
}

fn build_mass(fr: &Frame, mo: &ModalOptions, els: &[crate::solve::Elem], eq: &[usize]) -> Result<Mass, FemError> {
    let neq = eq.iter().filter(|&&q| q != NONE).count();
    let mut diag = vec![0.0; neq];
    let mut blocks = Vec::new();
    let nn = fr.nodes.len();
    let mut node = vec![[0.0f64; 3]; nn];
    for e in els {
        let lumped = mo.mass == MassModel::Lumped || e.rel.iter().any(|&r| r);
        if e.rho_a == 0.0 && e.rho_ip == 0.0 {
            continue;
        }
        if lumped {
            let h = 0.5 * e.rho_a * e.l;
            for &n in &e.nodes {
                for d in 0..3 {
                    node[n][d] += h;
                }
            }
            continue;
        }
        let mg = el::tkt(&e.t, &el::m_local(e.l, e.rho_a, e.rho_ip));
        let mut q = [NONE; 12];
        for (k, qk) in q.iter_mut().enumerate() {
            *qk = eq[e.gdof(k)];
        }
        blocks.push((q, mg));
    }
    for &(n, m) in &mo.node_mass {
        if n >= nn || m.iter().any(|v| !v.is_finite() || *v < 0.0) {
            return Err(bad("node mass refers to a missing node or is negative"));
        }
        for d in 0..3 {
            node[n][d] += m[d];
        }
    }
    if !mo.mass_cases.is_empty() && !(mo.g > 0.0 && mo.g.is_finite()) {
        return Err(bad("gravity for load masses must be positive"));
    }
    for &(c, factor) in &mo.mass_cases {
        let case = fr.cases.get(c).ok_or_else(|| bad("mass case refers to a missing case"))?;
        let k = factor / mo.g;
        // Global Z of a vector given in the member's local or the global axes.
        let gz = |e: &crate::solve::Elem, v: [f64; 3], axes: Axes| match axes {
            Axes::Global => v[2],
            Axes::Local => (0..3).map(|i| v[i] * e.rot[i][2]).sum(),
        };
        for ld in &case.loads {
            let mut put = |n: usize, w: f64| {
                let m = (-w * k).max(0.0);
                for d in 0..3 {
                    node[n][d] += m;
                }
            };
            match ld {
                Load::Node { node: n, f } => put(*n, f[2]),
                Load::Point { member, a, f, axes, .. } => {
                    let e = &els[*member];
                    let t = (a / e.l).clamp(0.0, 1.0);
                    let w = gz(e, *f, *axes);
                    put(e.nodes[0], w * (1.0 - t));
                    put(e.nodes[1], w * t);
                }
                Load::Dist { member, a, b, w1, w2, axes } => {
                    let e = &els[*member];
                    let (a, b) = (a.clamp(0.0, e.l), b.min(e.l));
                    let len = (b - a).max(0.0);
                    let (p, r) = (gz(e, *w1, *axes), gz(e, *w2, *axes));
                    let w = 0.5 * (p + r) * len;
                    let xc = if (p + r).abs() > 1e-300 {
                        a + len * (p + 2.0 * r) / (3.0 * (p + r))
                    } else {
                        a + 0.5 * len
                    };
                    let t = (xc / e.l).clamp(0.0, 1.0);
                    put(e.nodes[0], w * (1.0 - t));
                    put(e.nodes[1], w * t);
                }
                // Member weight is already in the density mass.
                Load::SelfWeight { .. } => {}
            }
        }
    }
    for (n, m) in node.iter().enumerate() {
        for d in 0..3 {
            let q = eq[6 * n + d];
            if q != NONE {
                diag[q] += m[d];
            }
        }
    }
    Ok(Mass { diag, blocks })
}

/// First `modes` natural modes of the frame (static `Options` give shear and pivot tolerance).
pub fn modal(fr: &Frame, opt: &Options, mo: &ModalOptions) -> Result<ModalResult, FemError> {
    if mo.modes == 0 {
        return Err(bad("ask for at least one mode"));
    }
    let asm = assemble(fr, opt, true)?;
    let neq = asm.kdiag.len();
    let mass = build_mass(fr, mo, &asm.els, &asm.eq)?;
    let md = mass.diagonal();
    let massive: Vec<usize> = (0..neq).filter(|&i| md[i] > 0.0).collect();
    if massive.is_empty() {
        return Err(bad("the model has no mass on free DOFs: give a density, node masses or mass cases"));
    }
    let p = mo.modes.min(massive.len());
    let mut q = (2 * p).max(p + 8).min(massive.len());

    // Starting vectors: the mass diagonal, then seeded pseudo-random vectors on the massive
    // DOFs (unit vectors at nearby DOFs become nearly parallel after one solve).
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut random = || -> Vec<f64> {
        md.iter()
            .map(|&m| {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let r = (seed >> 11) as f64 / (1u64 << 53) as f64 - 0.5;
                if m > 0.0 {
                    r
                } else {
                    0.0
                }
            })
            .collect()
    };
    let mut lam: Vec<f64> = Vec::new();
    let mut x: Vec<Vec<f64>> = Vec::new();
    let mut converged = false;
    let mut iterations = 0;
    let mut sturm = Sturm::default();
    // A Sturm count above the modes found means the subspace missed one: retry larger.
    for _attempt in 0..3 {
        x = vec![md.clone()];
        while x.len() < q {
            x.push(random());
        }

        let mut lam_old: Vec<f64> = Vec::new();
        converged = false;
        while iterations < mo.max_iter {
            iterations += 1;
            let y: Vec<Vec<f64>> = x.iter().map(|v| mass.mul(v)).collect();
            let xb: Vec<Vec<f64>> = y
                .iter()
                .map(|v| {
                    let mut s = v.clone();
                    asm.sky.solve(&mut s);
                    s
                })
                .collect();
            let mut xb = xb;
            let mut y = y;
            let mut mxb: Vec<Vec<f64>> = xb.iter().map(|v| mass.mul(v)).collect();
            // Unit M-norm columns: otherwise their scales spread over many decades and the
            // reduced problem drops real directions as numerically null.
            for k in 0..xb.len() {
                let s = dot(&xb[k], &mxb[k]).sqrt();
                if s > 0.0 && s.is_finite() {
                    for v in [&mut xb[k], &mut y[k], &mut mxb[k]] {
                        v.iter_mut().for_each(|a| *a /= s);
                    }
                }
            }
            let n = xb.len();
            let mut kr = vec![vec![0.0; n]; n];
            let mut mr = vec![vec![0.0; n]; n];
            for i in 0..n {
                for j in 0..=i {
                    let k = 0.5 * (dot(&xb[i], &y[j]) + dot(&xb[j], &y[i]));
                    let m = dot(&xb[i], &mxb[j]);
                    kr[i][j] = k;
                    kr[j][i] = k;
                    mr[i][j] = m;
                    mr[j][i] = m;
                }
            }
            let (l, qm) = reduced(&kr, &mr);
            if l.is_empty() {
                return Err(bad("modal analysis found no mode with mass"));
            }
            x = qm
                .iter()
                .map(|c| {
                    let mut v = vec![0.0; neq];
                    for (k, ck) in c.iter().enumerate() {
                        for (vi, xi) in v.iter_mut().zip(&xb[k]) {
                            *vi += ck * xi;
                        }
                    }
                    v
                })
                .collect();
            // Refill directions dropped as dependent so the subspace keeps its size.
            while x.len() < q {
                x.push(random());
            }
            lam = l;
            let want = p.min(lam.len());
            if lam_old.len() >= want
                && (0..want).all(|i| (lam[i] - lam_old[i]).abs() <= mo.tol * lam[i].abs())
            {
                converged = true;
                break;
            }
            lam_old = lam.clone();
        }
        sturm = sturm_check(&asm, &mass, &lam, p)?;
        if sturm.ok || q >= massive.len() {
            break;
        }
        q = (2 * q).min(massive.len());
    }

    let nn = fr.nodes.len();
    let mut total = [0.0; 3];
    let mut infl = vec![vec![0.0; neq]; 3];
    for n in 0..nn {
        for d in 0..3 {
            let qd = asm.eq[6 * n + d];
            if qd != NONE {
                infl[d][qd] = 1.0;
            }
        }
    }
    for d in 0..3 {
        total[d] = dot(&infl[d], &mass.mul(&infl[d]));
    }
    let mut modes = Vec::new();
    for (i, v) in x.iter().enumerate().take(p.min(lam.len())) {
        let mv = mass.mul(v);
        let s = dot(v, &mv).sqrt();
        let phi: Vec<f64> = v.iter().map(|a| a / s).collect();
        let mphi: Vec<f64> = mv.iter().map(|a| a / s).collect();
        let mut gamma = [0.0; 3];
        let mut eff = [0.0; 3];
        let mut ratio = [0.0; 3];
        for d in 0..3 {
            gamma[d] = dot(&infl[d], &mphi);
            eff[d] = gamma[d] * gamma[d];
            ratio[d] = if total[d] > 0.0 { eff[d] / total[d] } else { 0.0 };
        }
        let mut shape = vec![[0.0; 6]; nn];
        let mut mass_shape = vec![[0.0; 3]; nn];
        for n in 0..nn {
            for d in 0..6 {
                let qd = asm.eq[6 * n + d];
                if qd != NONE {
                    shape[n][d] = phi[qd];
                    if d < 3 {
                        mass_shape[n][d] = mphi[qd];
                    }
                }
            }
        }
        let omega = lam[i].max(0.0).sqrt();
        let freq = omega / (2.0 * std::f64::consts::PI);
        let period = if freq > 0.0 { 1.0 / freq } else { f64::INFINITY };
        modes.push(Mode { omega, freq, period, shape, mass_shape, gamma, eff_mass: eff, ratio });
    }
    let mut cum = [0.0; 3];
    for m in &modes {
        for d in 0..3 {
            cum[d] += m.ratio[d];
        }
    }
    Ok(ModalResult {
        modes,
        total_mass: total,
        cum_ratio: cum,
        iterations,
        converged,
        sturm,
        check: CHECK_NOTE,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoilClass {
    A,
    B,
    C,
    D,
    E,
}

/// Acceleration spectra; results in the units of `ag` (EN 1998-1) or of `g` (ASCE 7).
#[derive(Clone, Debug, PartialEq)]
pub enum Spectrum {
    /// EN 1998-1 3.2.2 shape with soil factor `s` and corner periods; design spectrum with
    /// behaviour factor `q` (`q` <= 1 gives the elastic one with damping ratio `damping`),
    /// lower bound `beta` * ag. National annexes may change s, tb, tc, td: pass theirs.
    Ec8 { s: f64, tb: f64, tc: f64, td: f64, ag: f64, q: f64, damping: f64, beta: f64 },
    /// ASCE 7 11.4.6: SDS, SD1 in g, long period TL, divided by R / Ie.
    Asce7 { sds: f64, sd1: f64, tl: f64, r: f64, ie: f64, g: f64 },
    /// (period, acceleration) points, linear between them, constant outside.
    Table(Vec<(f64, f64)>),
}

impl Spectrum {
    /// EN 1998-1 Table 3.2 / 3.3: S, TB, TC, TD.
    pub fn ec8_params(kind: u8, soil: SoilClass) -> [f64; 4] {
        use SoilClass::*;
        match (kind, soil) {
            (2, A) => [1.0, 0.05, 0.25, 1.2],
            (2, B) => [1.35, 0.05, 0.25, 1.2],
            (2, C) => [1.5, 0.10, 0.25, 1.2],
            (2, D) => [1.8, 0.10, 0.30, 1.2],
            (2, E) => [1.6, 0.05, 0.25, 1.2],
            (_, A) => [1.0, 0.15, 0.4, 2.0],
            (_, B) => [1.2, 0.15, 0.5, 2.0],
            (_, C) => [1.15, 0.20, 0.6, 2.0],
            (_, D) => [1.35, 0.20, 0.8, 2.0],
            (_, E) => [1.4, 0.15, 0.5, 2.0],
        }
    }

    /// EN 1998-1 shape with the recommended values of Table 3.2 (type 1) or 3.3 (type 2).
    pub fn ec8(kind: u8, soil: SoilClass, ag: f64, q: f64, damping: f64) -> Spectrum {
        let [s, tb, tc, td] = Spectrum::ec8_params(kind, soil);
        Spectrum::Ec8 { s, tb, tc, td, ag, q, damping, beta: 0.2 }
    }

    /// Spectral acceleration at period `t`.
    pub fn sa(&self, t: f64) -> f64 {
        let t = t.max(0.0);
        match self {
            Spectrum::Ec8 { s, tb, tc, td, ag, q, damping, beta } => {
                let (s, tb, tc, td) = (*s, *tb, *tc, *td);
                if *q <= 1.0 {
                    let eta = (10.0 / (5.0 + 100.0 * damping)).sqrt().max(0.55);
                    let top = ag * s * eta * 2.5;
                    if t <= tb {
                        ag * s * (1.0 + t / tb * (eta * 2.5 - 1.0))
                    } else if t <= tc {
                        top
                    } else if t <= td {
                        top * tc / t
                    } else {
                        top * tc * td / (t * t)
                    }
                } else {
                    let top = ag * s * 2.5 / q;
                    let floor = beta * ag;
                    if t <= tb {
                        ag * s * (2.0 / 3.0 + t / tb * (2.5 / q - 2.0 / 3.0))
                    } else if t <= tc {
                        top
                    } else if t <= td {
                        (top * tc / t).max(floor)
                    } else {
                        (top * tc * td / (t * t)).max(floor)
                    }
                }
            }
            Spectrum::Asce7 { sds, sd1, tl, r, ie, g } => {
                let ts = sd1 / sds;
                let t0 = 0.2 * ts;
                let sa = if t < t0 {
                    sds * (0.4 + 0.6 * t / t0)
                } else if t <= ts {
                    *sds
                } else if t <= *tl {
                    sd1 / t
                } else {
                    sd1 * tl / (t * t)
                };
                sa * g * ie / r
            }
            Spectrum::Table(pts) => {
                let Some(first) = pts.first() else { return 0.0 };
                if t <= first.0 {
                    return first.1;
                }
                for w in pts.windows(2) {
                    let ((t1, a1), (t2, a2)) = (w[0], w[1]);
                    if t <= t2 {
                        let f = if t2 > t1 { (t - t1) / (t2 - t1) } else { 1.0 };
                        return a1 + f * (a2 - a1);
                    }
                }
                pts[pts.len() - 1].1
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combination {
    Srss,
    /// Complete quadratic combination with equal modal damping.
    Cqc,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RsOptions {
    pub spectrum: Spectrum,
    /// Excitation direction: 0 = X, 1 = Y, 2 = Z.
    pub dir: usize,
    pub combination: Combination,
    /// Modal damping ratio for CQC.
    pub damping: f64,
    /// Factor on the spectrum (e.g. importance factor).
    pub scale: f64,
}

/// One storey between two successive node heights.
#[derive(Clone, Debug, PartialEq)]
pub struct Storey {
    pub z_bottom: f64,
    pub z_top: f64,
    /// Combined shear in the storey: sum of inertia forces of nodes at or above `z_top`.
    pub shear: f64,
    /// Combined mean displacement of the top level along `dir`.
    pub disp: f64,
    /// Combined inter-storey drift and drift / height.
    pub drift: f64,
    pub drift_ratio: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RsResult {
    pub dir: usize,
    /// Per mode: spectral acceleration and base shear (signed).
    pub modal_sa: Vec<f64>,
    pub modal_base_shear: Vec<f64>,
    pub base_shear: f64,
    /// Combined peak displacements per node (absolute values).
    pub disp: Vec<[f64; 6]>,
    pub storeys: Vec<Storey>,
    pub check: &'static str,
}

/// Correlation of modes i, j (Der Kiureghian, equal damping `z`).
pub fn cqc_rho(wi: f64, wj: f64, z: f64) -> f64 {
    if wi <= 0.0 || wj <= 0.0 {
        return if wi == wj { 1.0 } else { 0.0 };
    }
    let r = wj / wi;
    let num = 8.0 * z * z * (1.0 + r) * r.powf(1.5);
    let den = (1.0 - r * r).powi(2) + 4.0 * z * z * r * (1.0 + r).powi(2);
    if den <= 0.0 {
        1.0
    } else {
        num / den
    }
}

fn combine(v: &[f64], w: &[f64], c: Combination, z: f64) -> f64 {
    let s = match c {
        Combination::Srss => v.iter().map(|x| x * x).sum::<f64>(),
        Combination::Cqc => {
            let mut s = 0.0;
            for i in 0..v.len() {
                for j in 0..v.len() {
                    s += cqc_rho(w[i], w[j], z) * v[i] * v[j];
                }
            }
            s
        }
    };
    s.max(0.0).sqrt()
}

/// Response-spectrum analysis along one direction over the modes of `modal`.
pub fn response_spectrum(fr: &Frame, mr: &ModalResult, ro: &RsOptions) -> Result<RsResult, FemError> {
    if ro.dir > 2 {
        return Err(bad("direction must be 0 (X), 1 (Y) or 2 (Z)"));
    }
    if !(ro.damping >= 0.0 && ro.damping < 1.0 && ro.scale.is_finite()) {
        return Err(bad("damping must lie in [0, 1) and the scale must be finite"));
    }
    let d = ro.dir;
    let nn = fr.nodes.len();
    let w: Vec<f64> = mr.modes.iter().map(|m| m.omega).collect();
    let mut modal_sa = Vec::new();
    let mut vb = Vec::new();
    // Per mode: displacement factor Gamma * Sa / w^2 and force factor Gamma * Sa.
    let mut fu = Vec::new();
    let mut ff = Vec::new();
    for m in &mr.modes {
        let sa = ro.scale * ro.spectrum.sa(m.period);
        modal_sa.push(sa);
        vb.push(m.gamma[d] * m.gamma[d] * sa);
        ff.push(m.gamma[d] * sa);
        fu.push(if m.omega > 0.0 { m.gamma[d] * sa / (m.omega * m.omega) } else { 0.0 });
    }
    let comb = |v: &[f64]| combine(v, &w, ro.combination, ro.damping);
    let base_shear = comb(&vb);
    let mut disp = vec![[0.0; 6]; nn];
    for (n, dn) in disp.iter_mut().enumerate() {
        for k in 0..6 {
            let v: Vec<f64> = mr.modes.iter().zip(&fu).map(|(m, f)| f * m.shape[n][k]).collect();
            dn[k] = comb(&v);
        }
    }

    let mut zs: Vec<f64> = fr.nodes.iter().map(|p| p[2]).collect();
    zs.sort_by(f64::total_cmp);
    let span = zs.last().copied().unwrap_or(0.0) - zs.first().copied().unwrap_or(0.0);
    let tol = 1e-6 * (span.abs() + 1.0);
    let mut levels: Vec<f64> = Vec::new();
    for z in zs {
        match levels.last() {
            Some(&l) if z - l <= tol => {}
            _ => levels.push(z),
        }
    }
    let level_of = |z: f64| levels.iter().position(|&l| (z - l).abs() <= tol).unwrap_or(0);
    let nl = levels.len();
    let mut count = vec![0usize; nl];
    for p in &fr.nodes {
        count[level_of(p[2])] += 1;
    }
    // Per mode: mean level displacement and level inertia force along `dir`.
    let mut lu = vec![vec![0.0; nl]; mr.modes.len()];
    let mut lf = vec![vec![0.0; nl]; mr.modes.len()];
    for (k, m) in mr.modes.iter().enumerate() {
        for (n, p) in fr.nodes.iter().enumerate() {
            let l = level_of(p[2]);
            lu[k][l] += fu[k] * m.shape[n][d] / count[l] as f64;
            lf[k][l] += ff[k] * m.mass_shape[n][d];
        }
    }
    let mut storeys = Vec::new();
    for l in 1..nl {
        let shear: Vec<f64> = lf.iter().map(|f| f[l..].iter().sum::<f64>()).collect();
        let top: Vec<f64> = lu.iter().map(|u| u[l]).collect();
        let drift: Vec<f64> = lu.iter().map(|u| u[l] - u[l - 1]).collect();
        let h = levels[l] - levels[l - 1];
        let dr = comb(&drift);
        storeys.push(Storey {
            z_bottom: levels[l - 1],
            z_top: levels[l],
            shear: comb(&shear),
            disp: comb(&top),
            drift: dr,
            drift_ratio: dr / h,
        });
    }
    Ok(RsResult {
        dir: d,
        modal_sa,
        modal_base_shear: vb,
        base_shear,
        disp,
        storeys,
        check: CHECK_NOTE,
    })
}
