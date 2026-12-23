// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Modal and response-spectrum checks against closed-form benchmarks (1 % or better).

use crate::*;
use std::f64::consts::PI;

const E: f64 = 210e9;
const G: f64 = 81e9;
const RHO: f64 = 7850.0;

#[track_caller]
fn close(got: f64, want: f64, tol: f64) {
    let err = (got - want).abs();
    // Captured: raw stderr cut into libtest's "test ... ok" lines and the CI parser lost other tests.
    let at = std::panic::Location::caller();
    let rel = err / want.abs();
    eprintln!("BENCH {}:{} got {got:.9e} want {want:.9e} rel {rel:.3e}", at.file(), at.line());
    assert!(err <= tol * want.abs(), "got {got}, want {want}, rel {}", err / want.abs());
}

/// Steel cantilever along X, fixed at x = 0, `n` elements.
fn cantilever(n: usize, l: f64) -> Frame {
    Frame {
        nodes: (0..=n).map(|i| [l * i as f64 / n as f64, 0.0, 0.0]).collect(),
        materials: vec![Material { e: E, g: G, density: RHO }],
        sections: vec![Section::new(5e-3, 8e-5, 2e-5, 1e-6)],
        members: (0..n).map(|i| Member::new(i, i + 1, 0, 0)).collect(),
        supports: vec![Support::fixed(0)],
        ..Frame::default()
    }
}

fn bend(beta: f64, i: f64, l: f64) -> f64 {
    beta * beta / (2.0 * PI) * (E * i / (RHO * 5e-3 * l.powi(4))).sqrt()
}

#[test]
fn modal_cantilever_matches_euler_bernoulli() {
    let l = 5.0;
    let fr = cantilever(20, l);
    let (b1, b2) = (1.875_104_068_711_961, 4.694_091_132_974_175);
    let torsion = (G * 1e-6 / (RHO * 1e-4)).sqrt() / (4.0 * l);
    let opt = ModalOptions { modes: 4, ..ModalOptions::default() };
    let r = modal(&fr, &Options::default(), &opt).unwrap();
    assert!(r.converged);
    assert_eq!(r.check, CHECK_NOTE);
    assert!(r.sturm.ok && r.sturm.below == 4, "{:?}", r.sturm);
    let f: Vec<f64> = r.modes.iter().map(|m| m.freq).collect();
    close(f[0], bend(b1, 2e-5, l), 1e-3);
    close(f[1], bend(b1, 8e-5, l), 1e-3);
    close(f[2], torsion, 1e-2);
    close(f[3], bend(b2, 2e-5, l), 1e-3);
    close(r.modes[0].period, 1.0 / f[0], 1e-12);
    // First mode moves along Y only, second along Z only.
    assert!(r.modes[0].ratio[1] > 0.5 && r.modes[0].ratio[2] < 1e-9);
    assert!(r.modes[1].ratio[2] > 0.5 && r.modes[1].ratio[1] < 1e-9);

    let lumped = ModalOptions { modes: 3, mass: MassModel::Lumped, ..ModalOptions::default() };
    let r = modal(&fr, &Options::default(), &lumped).unwrap();
    close(r.modes[0].freq, bend(b1, 2e-5, l), 1e-2);
    close(r.modes[1].freq, bend(b1, 8e-5, l), 1e-2);
    close(r.modes[2].freq, bend(b2, 2e-5, l), 1e-2);
}

/// Fixed-base frame in the X-Z plane: `storeys` levels of height `h`, bay `b`,
/// massless members, axially near-rigid, mass `m` per floor along X (half per node).
fn building(storeys: usize, h: f64, b: f64, ic: f64, ib: f64, m: f64) -> (Frame, ModalOptions) {
    let mut fr = Frame {
        materials: vec![Material { e: E, g: G, density: 0.0 }],
        sections: vec![Section::new(10.0, ic, ic, ic), Section::new(10.0, ib, ib, ib)],
        supports: vec![Support::fixed(0), Support::fixed(1)],
        ..Frame::default()
    };
    let mut node_mass = Vec::new();
    for s in 0..=storeys {
        let z = h * s as f64;
        fr.nodes.push([0.0, 0.0, z]);
        fr.nodes.push([b, 0.0, z]);
        if s > 0 {
            let (n0, n1) = (2 * s, 2 * s + 1);
            fr.members.push(Member::new(n0 - 2, n0, 0, 0));
            fr.members.push(Member::new(n1 - 2, n1, 0, 0));
            fr.members.push(Member::new(n0, n1, 0, 1));
            node_mass.push((n0, [m / 2.0, 0.0, 0.0]));
            node_mass.push((n1, [m / 2.0, 0.0, 0.0]));
        }
    }
    (fr, ModalOptions { modes: storeys, node_mass, ..ModalOptions::default() })
}

#[test]
fn modal_portal_frame_matches_slope_deflection() {
    let (h, b, ic, ib, m) = (3.0, 6.0, 1e-4, 2e-4, 1e4);
    let (fr, mut opt) = building(1, h, b, ic, ib, m);
    opt.modes = 1;
    let x = (ib / b) / (ic / h);
    let k = 24.0 * E * ic / h.powi(3) * (1.0 + 6.0 * x) / (4.0 + 6.0 * x);
    let r = modal(&fr, &Options::default(), &opt).unwrap();
    close(r.modes[0].omega, (k / m).sqrt(), 1e-3);
    close(r.total_mass[0], m, 1e-12);
    close(r.modes[0].ratio[0], 1.0, 1e-4);

    // The same mass from a gravity load case: nodal loads, then a beam line load.
    let g = 9.81;
    let mut fr2 = fr.clone();
    let p = [0.0, 0.0, -m / 2.0 * g, 0.0, 0.0, 0.0];
    let loads = vec![Load::Node { node: 2, f: p }, Load::Node { node: 3, f: p }];
    fr2.cases.push(LoadCase { name: "dead".into(), loads });
    fr2.cases.push(LoadCase {
        name: "floor".into(),
        loads: vec![Load::udl(2, [0.0, 0.0, -m * g / b], Axes::Global)],
    });
    for c in 0..2 {
        // Load mass also moves along Y and Z: take the mode that sways along X.
        let o = ModalOptions { modes: 3, mass_cases: vec![(c, 1.0)], g, ..ModalOptions::default() };
        let r2 = modal(&fr2, &Options::default(), &o).unwrap();
        close(r2.total_mass[0], m, 1e-12);
        let sway = r2.modes.iter().find(|x| x.ratio[0] > 0.5).unwrap();
        close(sway.omega, (k / m).sqrt(), 1e-3);
    }
}

#[test]
fn modal_shear_building_matches_closed_form() {
    let n = 3;
    let (h, m, ic) = (3.0, 2e4, 1e-4);
    let (fr, opt) = building(n, h, 6.0, ic, 1e4, m);
    let k = 24.0 * E * ic / h.powi(3);
    let r = modal(&fr, &Options::default(), &opt).unwrap();
    assert_eq!(r.modes.len(), n);
    assert!(r.sturm.ok && r.sturm.below == n, "{:?}", r.sturm);
    for (j, md) in r.modes.iter().enumerate() {
        let s = ((2 * j + 1) as f64 * PI / (2.0 * (2 * n + 1) as f64)).sin();
        close(md.omega, 2.0 * (k / m).sqrt() * s, 1e-3);
    }
    close(r.cum_ratio[0], 1.0, 1e-6);
    close(r.total_mass[0], n as f64 * m, 1e-12);
}

#[test]
fn spectra_follow_the_code_formulas() {
    // Arbitrary test values, not from any code; expectations from the shape formulas.
    let (s0, tb, tc, td, ag, beta) = (1.37, 0.11, 0.53, 1.9, 2.0, 0.17);
    let ec = |q: f64| Spectrum::Ec8 { s: s0, tb, tc, td, ag, q, damping: 0.05, beta };
    let el = ec(1.0);
    let top = 2.5 * ag * s0;
    close(el.sa(0.0), ag * s0, 1e-12);
    close(el.sa(0.3), top, 1e-12);
    close(el.sa(1.0), top * tc / 1.0, 1e-12);
    close(el.sa(4.0), top * tc * td / 16.0, 1e-12);
    let de = ec(4.0);
    close(de.sa(0.3), top / 4.0, 1e-12);
    close(de.sa(1.0), top / 4.0 * tc, 1e-12);
    close(de.sa(4.0), beta * ag, 1e-12);
    close(de.sa(0.0), ag * s0 * 2.0 / 3.0, 1e-12);
    let us = Spectrum::Asce7 { sds: 0.87, sd1: 0.41, tl: 7.3, r: 1.0, ie: 1.0, g: 9.81 };
    let (sds, sd1, tl) = (0.87, 0.41, 7.3);
    let t0 = 0.2 * sd1 / sds;
    close(us.sa(0.0), 0.4 * sds * 9.81, 1e-12);
    close(us.sa(0.5 * t0), sds * (0.4 + 0.3) * 9.81, 1e-12);
    close(us.sa(0.3), sds * 9.81, 1e-12);
    close(us.sa(1.2), sd1 / 1.2 * 9.81, 1e-12);
    close(us.sa(10.0), sd1 * tl / 100.0 * 9.81, 1e-12);
    let tab = Spectrum::Table(vec![(0.0, 1.0), (1.0, 3.0)]);
    close(tab.sa(0.5), 2.0, 1e-12);
    close(tab.sa(5.0), 3.0, 1e-12);
    close(cqc_rho(10.0, 10.0, 0.05), 1.0, 1e-12);
    assert!(cqc_rho(10.0, 30.0, 0.05) < 0.01);
}

#[test]
fn response_spectrum_portal_and_shear_building() {
    let (h, m, ic) = (3.0, 1e4, 1e-4);
    let (fr, mut opt) = building(1, h, 6.0, ic, 1e4, m);
    opt.modes = 1;
    let r = modal(&fr, &Options::default(), &opt).unwrap();
    // Arbitrary test values, not from any code.
    let sp = Spectrum::Ec8 { s: 1.21, tb: 0.13, tc: 0.47, td: 2.3, ag: 2.5, q: 1.0, damping: 0.05, beta: 0.17 };
    let ro = RsOptions { spectrum: sp.clone(), dir: 0, combination: Combination::Srss, damping: 0.05, scale: 1.0 };
    let rs = response_spectrum(&fr, &r, &ro).unwrap();
    let md = &r.modes[0];
    let sa = sp.sa(md.period);
    close(rs.base_shear, m * sa, 1e-6);
    assert_eq!(rs.storeys.len(), 1);
    close(rs.storeys[0].shear, m * sa, 1e-6);
    close(rs.storeys[0].drift, sa / (md.omega * md.omega), 1e-6);
    close(rs.storeys[0].drift_ratio, rs.storeys[0].drift / h, 1e-12);
    close(rs.disp[2][0], rs.storeys[0].drift, 1e-6);
    assert_eq!(rs.check, CHECK_NOTE);

    // Three storeys under a flat spectrum: SRSS of modal base shears, CQC close to it.
    let (fr, opt) = building(3, h, 6.0, ic, 1e4, m);
    let r = modal(&fr, &Options::default(), &opt).unwrap();
    let flat = Spectrum::Table(vec![(0.0, 2.0)]);
    let mut ro = RsOptions { spectrum: flat, ..ro };
    let rs = response_spectrum(&fr, &r, &ro).unwrap();
    let want = r.modes.iter().map(|x| (2.0 * x.eff_mass[0]).powi(2)).sum::<f64>().sqrt();
    close(rs.base_shear, want, 1e-9);
    assert_eq!(rs.storeys.len(), 3);
    close(rs.storeys[0].shear, rs.base_shear, 1e-9);
    assert!(rs.storeys[2].shear < rs.storeys[1].shear && rs.storeys[1].shear < rs.storeys[0].shear);
    ro.combination = Combination::Cqc;
    let cq = response_spectrum(&fr, &r, &ro).unwrap();
    close(cq.base_shear, rs.base_shear, 2e-2);
    ro.dir = 3;
    assert!(response_spectrum(&fr, &r, &ro).is_err());
}

#[test]
fn modal_refuses_a_massless_model() {
    let mut fr = cantilever(4, 2.0);
    fr.materials[0].density = 0.0;
    assert!(modal(&fr, &Options::default(), &ModalOptions::default()).is_err());
}

#[test]
fn an_upward_load_of_a_mass_case_takes_its_mass_away() {
    let fr = cantilever(4, 2.0);
    let kg = |up: f64| {
        let mut fr = fr.clone();
        let mut loads = vec![Load::udl(3, [0.0, 0.0, -1000.0], Axes::Global)];
        loads.push(Load::Point { member: 3, a: 0.25, f: [0.0, 0.0, up], m: [0.0; 3], axes: Axes::Global });
        fr.cases = vec![LoadCase { name: "slab".into(), loads }];
        let o = ModalOptions { modes: 1, mass_cases: vec![(0, 1.0)], g: 10.0, ..ModalOptions::default() };
        let r = modal(&fr, &Options::default(), &o).unwrap();
        (r.case_mass[0], r.total_mass[1])
    };
    let (full, open) = (kg(0.0), kg(200.0));
    close(full.0, 50.0, 1e-12);
    close(open.0, 30.0, 1e-12);
    close(full.1 - open.1, 20.0, 1e-9);
}
