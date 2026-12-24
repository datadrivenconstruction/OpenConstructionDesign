// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Answers against closed solutions. Each test names its source and the error it allows, and
//! writes one line `solid | case | theory | value | error` to the log.

use std::f64::consts::PI;
use std::io::Write;
use std::time::Instant;

use super::load::{fixed_nodes, node_forces, resultant, Fixed};
use super::mesher::{mesh, Density};
use super::quad::{Mesh, Shape};
use super::shapes::*;
use super::stress::{field, Field};
use super::study::{range, REFINE, WIDEN};
use super::system::{solve, Answer};
use super::v3::*;
use super::*;

/// Goes past the capture of the test runner, so the numbers of a green run can be read.
fn line(case: &str, theory: f64, value: f64) -> f64 {
    let off = value / theory - 1.0;
    let _ = writeln!(
        std::io::stderr(),
        "solid | {case} | {theory:.5} | {value:.5} | {:+.2} %",
        100.0 * off
    );
    off.abs()
}

fn note(m: &Mesh, a: &Answer, t: Instant) {
    let _ = writeln!(
        std::io::stderr(),
        "solid | {} cells, {} nodes, {} steps, {} MB, {:.2} s",
        m.t.len(),
        m.x.len(),
        a.steps,
        a.memory >> 20,
        t.elapsed().as_secs_f64()
    );
}

fn made(b: &Body, h: f64, level: i32) -> Mesh {
    let d = Density::new(h).scaled(REFINE.powi(level));
    Mesh::curved(b, &mesh(b, d, 100_000, &mut Ctl::default()).expect("a mesh"))
}

fn solved(m: &Mesh, mat: Elastic, fixed: &[Fixed], load: &[P3]) -> (Answer, Field) {
    let t = Instant::now();
    let a = solve(m, mat, fixed, load, Limits::default(), &mut Ctl::default()).expect("an answer");
    let f = field(m, mat, &a.u, 4);
    note(m, &a, t);
    (a, f)
}

/// Holds the nodes nearest to three points just enough to stop every rigid motion.
fn afloat(m: &Mesh, at: [(P3, &[usize]); 3]) -> Vec<Fixed> {
    let near = |p: P3| {
        (0..m.x.len()).min_by(|&a, &b| dist(m.x[a], p).total_cmp(&dist(m.x[b], p))).expect("nodes")
    };
    at.iter()
        .flat_map(|&(p, axes)| {
            let node = near(p);
            axes.iter().map(move |&axis| Fixed { node, axis, value: 0.0 })
        })
        .collect()
}

fn part<'a>(body: &'a Body, e: f64, nu: f64, hold: P3, loads: Vec<Load>) -> Task<'a> {
    Task {
        body,
        hold: vec![Hold::fixed(body.face_at(hold).0)],
        loads,
        e: Some(e),
        nu: Some(nu),
        density: Some(7850.0),
        yield_stress: Some(200.0),
        h: None,
        meshes: 3,
        limits: Limits::default(),
    }
}

/// Moves every point of a box askew without leaving the box faces' neighbourhood.
fn askew(size: P3, k: f64) -> impl Fn(P3) -> P3 {
    move |p| {
        let s = [0, 1, 2].map(|a| (PI * p[a] / size[a]).sin());
        let c = [0, 1, 2].map(|a| (2.3 * p[a] / size[a]).cos());
        add(p, [k * size[0] * s[0] * c[1], k * size[1] * s[1] * c[2], k * size[2] * s[2] * c[0]])
    }
}

/// Patch test (Irons): a linear displacement on the skin gives the same linear displacement and
/// one constant stress inside, on any mesh. Error: that of the solver only.
#[test]
fn patch_a_constant_stress_is_met_on_a_skew_mesh_and_on_our_own() {
    let g = [[1e-3, 4e-4, -2e-4], [-3e-4, 5e-4, 6e-4], [7e-4, -1e-4, -8e-4]];
    let mat = Elastic { e: 1000.0, nu: 0.3 };
    let (la, mu) = (mat.e * 0.3 / (1.3 * 0.4), mat.e / 2.6);
    let p = la * (g[0][0] + g[1][1] + g[2][2]);
    let want = [
        p + 2.0 * mu * g[0][0],
        p + 2.0 * mu * g[1][1],
        p + 2.0 * mu * g[2][2],
        mu * (g[0][1] + g[1][0]),
        mu * (g[1][2] + g[2][1]),
        mu * (g[0][2] + g[2][0]),
    ];
    let size = [3.0, 2.0, 2.0];
    let own = made(&prism(&rect(0.0, 0.0, 3.0, 2.0), None, 2.0), 0.8, 0);
    for (name, m) in [("skew", blocks(size, [3, 3, 2], askew(size, 0.08))), ("own", own)] {
        let exact = |x: P3| g.map(|r| dot(r, x));
        let mut skin: Vec<usize> = m.skin.iter().flat_map(|s| s.v).collect();
        skin.sort_unstable();
        skin.dedup();
        assert!(skin.len() < m.x.len(), "{name}: no node inside");
        let fixed: Vec<Fixed> = skin
            .iter()
            .flat_map(|&n| {
                let u = exact(m.x[n]);
                [0, 1, 2].map(|k| Fixed { node: n, axis: k, value: u[k] })
            })
            .collect();
        let (a, f) = solved(&m, mat, &fixed, &vec![[0.0; 3]; m.x.len()]);
        let u = m.x.iter().zip(&a.u).map(|(&x, &u)| dist(u, exact(x))).fold(0.0, f64::max);
        assert!(u < 1e-8, "{name}: displacement off by {u}");
        let top = want.iter().fold(0.0f64, |m, s| m.max(s.abs()));
        let s = f.s.iter().flat_map(|s| [0, 1, 2, 3, 4, 5].map(|c| (s[c] - want[c]).abs()));
        let s = s.fold(0.0, f64::max) / top;
        assert!(s < 1e-5, "{name}: stress off by {s}");
        assert!(f.error < 1e-5, "{name}: {}", f.error);
    }
}

/// u = grad f with a harmonic f solves the equations of elasticity without body force. With f of
/// degree four the quadratic cells can not hold it, so the error must fall with the order of
/// the method: three for displacements, two for the energy norm.
#[test]
fn convergence_has_the_order_of_the_method_and_the_estimate_follows_the_true_error() {
    let exact = |[x, y, z]: P3| {
        [
            4.0 * x.powi(3) - 12.0 * x * y * y,
            4.0 * y.powi(3) - 12.0 * x * x * y + 12.0 * y * y * z - 4.0 * z.powi(3),
            4.0 * y.powi(3) - 12.0 * y * z * z,
        ]
    };
    let slope = |[x, y, z]: P3| {
        let (xx, xy) = (12.0 * (x * x - y * y), -24.0 * x * y);
        let (yz, zz) = (12.0 * (y * y - z * z), -24.0 * y * z);
        [[xx, xy, 0.0], [xy, -xx - zz, yz], [0.0, yz, zz]]
    };
    let mat = Elastic { e: 1.0, nu: 0.3 };
    let (la, mu) = (0.3 / (1.3 * 0.4), 1.0 / 2.6);
    let size = [1.0, 1.0, 1.0];
    let mut old: Option<(f64, f64, f64)> = None;
    for n in [2, 4, 8] {
        let m = blocks(size, [n; 3], askew(size, 0.05));
        let mut fixed = vec![];
        for s in &m.skin {
            for v in s.v {
                let u = exact(m.x[v]);
                fixed.extend([0, 1, 2].map(|k| Fixed { node: v, axis: k, value: u[k] }));
            }
        }
        let (a, f) = solved(&m, mat, &fixed, &vec![[0.0; 3]; m.x.len()]);
        let u = m.x.iter().zip(&a.u).map(|(&x, &u)| dist(u, exact(x))).fold(0.0, f64::max);
        let (mut off, mut all) = (0.0f64, 0.0f64);
        let energy = |h: [P3; 3]| {
            let mut e = la * (h[0][0] + h[1][1] + h[2][2]).powi(2);
            for r in 0..3 {
                for c in 0..3 {
                    e += 2.0 * mu * (0.5 * (h[r][c] + h[c][r])).powi(2);
                }
            }
            e
        };
        // eight points between the four of the rule and the corners see the whole cell
        let look: Vec<Shape> = (0..4)
            .flat_map(|i| {
                [0.08, 0.2].map(|w| {
                    Shape::at([0, 1, 2, 3].map(|k| if k == i { 1.0 - 3.0 * w } else { w }))
                })
            })
            .collect();
        for t in &m.t {
            let x = m.cell(t);
            for s in &look {
                let (det, g) = s.slopes(&x);
                let at = (0..10).fold([0.0; 3], |p, k| add(p, mul(x[k], s.n[k])));
                let want = slope(at);
                let mut h = want.map(|r| mul(r, -1.0));
                for (g, &v) in g.iter().zip(t) {
                    for (h, u) in h.iter_mut().zip(a.u[v]) {
                        *h = add(*h, mul(*g, u));
                    }
                }
                off += det * energy(h);
                all += det * energy(want);
            }
        }
        let error = (off / all).sqrt();
        line(&format!("energy error, estimate against true, {n} cells a side"), error, f.error);
        assert!((0.3..3.0).contains(&(f.error / error)), "estimate {} true {error}", f.error);
        assert!(WIDEN * f.error >= error, "estimate {} true {error}", f.error);
        if let Some((u0, e0, f0)) = old {
            assert!(u0 / u > 5.5, "displacement error {u0} to {u}");
            assert!(e0 / error > 3.0, "energy error {e0} to {error}");
            assert!(f0 / f.error > 3.0, "estimate {f0} to {}", f.error);
        }
        old = Some((u, error, f.error));
    }
}

const END: P3 = [0.0, 0.0, -20.0];

fn cantilever(l: f64, nu: f64, h: f64) -> Report {
    let b = prism(&rect(0.0, 0.0, l, 12.0), None, 6.0);
    let at = [l, 6.0, 3.0];
    let load = Load::Wrench { face: b.face_at(at).0, at, force: END, moment: [0.0; 3] };
    let mut t = part(&b, 69e3, nu, [0.0, 6.0, 3.0], vec![load]);
    t.h = Some(h);
    study(&t, &mut Ctl::default()).expect("an answer")
}

/// Bending, E I w'' = P (l - x) (Euler, Bernoulli), turns the end by P l^2 / (2 E I); shear only
/// adds drop, 6 P l / (5 G A) from its energy (Castigliano). Edge: `w` and half height x turn.
fn tip_edge(l: f64, w: f64) -> f64 {
    w.hypot(3.0 * 20.0 * l * l / (2.0 * 69e3 * 216.0))
}

/// How far the end face goes down: only the part across the beam, as the beam formulas mean it.
fn drop_of_end(r: &Report, l: f64) -> f64 {
    let end = r.mesh.x.iter().zip(&r.u).filter(|(x, _)| x[0] > l - 1e-9);
    end.map(|(_, u)| -u[2]).fold(0.0, f64::max)
}

/// Beam theory: w = P l^3 / (3 E I) + 6 P l / (5 G A), close for Poisson's ratio 0, where the
/// clamp does not hinder any cross strain. Allowed: 0.1 %. The range speaks of the mesh, not of
/// the beam formula: the range of coarser meshes has to hold the answer of the fine one.
///
/// Its width is 2 * [`WIDEN`] * error. The strain x z of the beam is linear within a cell but for a
/// rest of about s^2 / (2 l t) of the energy norm, s the edge, t = 6 the height. Edges of 3.4 and
/// 3.9 mm (mean square, finest mesh of 6 and 9 mm) give 1.6 and 2.1 % for 60 mm, a width of 5 and
/// 7 %. Allowed is less, 3 and 4 %. The mesh of 9 mm misses that with 4.12 %: open, see WIDEN.
#[test]
fn cantilever_without_cross_strain_is_a_beam_with_shear() {
    let (e, i, a) = (69e3, 216.0, 72.0);
    for l in [60.0f64, 72.0] {
        let w = 20.0 * l.powi(3) / (3.0 * e * i) + 1.2 * 20.0 * l / (e / 2.0 * a);
        let want = tip_edge(l, w);
        let r = cantilever(l, 0.0, 3.0);
        let off = line(&format!("cantilever {l} mm, nu 0, drop"), w, drop_of_end(&r, l));
        assert!(off < 1e-3, "drop {w}");
        let off = line(&format!("cantilever {l} mm, nu 0, deflection"), want, r.deflection.value);
        assert!(off < 1e-3, "{want}: {:?}", r.deflection);
        let (d, near) = (r.deflection, 1e-4 * want);
        assert!(d.lo - near <= want && want <= d.hi + near, "{want}: {d:?}");
        let fine = r.deflection.value;
        for (h, wide) in [(6.0, 0.03), (9.0, 0.04)] {
            let c = cantilever(l, 0.0, h).deflection;
            assert!(c.settled && c.lo <= fine && fine <= c.hi, "{fine} at {h} mm: {c:?}");
            line(&format!("cantilever {l} mm, nu 0, {h} mm mesh, high end"), fine, c.hi);
            assert!(c.hi - c.lo < wide * fine, "{l} mm, {h} mm mesh, too wide: {c:?}");
        }
    }
}

/// Hooke's law alone: a bar on three sliding faces under tension has the same stress everywhere,
/// stretches by s l / E and gets thinner by nu s b / E. Exact, allowed: the solver's 1e-6.
#[test]
fn free_tension_stretches_and_thins_by_hookes_law() {
    let (l, w, h, e, nu, s) = (60.0, 12.0, 6.0, 200e3, 0.3, 100.0);
    let b = prism(&rect(0.0, 0.0, l, w), None, h);
    let face = |p: P3| b.face_at(p).0;
    let end = face([l, w / 2.0, h / 2.0]);
    let load = Load::Force { face: end, total: [s * w * h, 0.0, 0.0] };
    let mut t = part(&b, e, nu, [0.0, w / 2.0, h / 2.0], vec![load]);
    t.hold = vec![
        Hold { face: face([0.0, w / 2.0, h / 2.0]), axes: [true, false, false] },
        Hold { face: face([l / 2.0, 0.0, h / 2.0]), axes: [false, true, false] },
        Hold { face: face([l / 2.0, w / 2.0, 0.0]), axes: [false, false, true] },
    ];
    let r = study(&t, &mut Ctl::default()).expect("an answer");
    let far = |k: usize, at: f64| {
        let side = r.mesh.x.iter().zip(&r.u).filter(move |(x, _)| x[k] > at - 1e-9);
        side.map(|(_, u)| u[k])
            .fold((f64::INFINITY, f64::NEG_INFINITY), |m, u| (m.0.min(u), m.1.max(u)))
    };
    for (case, k, at, want) in [
        ("free tension, 1e3 x stretch", 0, l, s * l / e),
        ("free tension, 1e3 x way across the width", 1, w, -nu * s * w / e),
        ("free tension, 1e3 x way across the height", 2, h, -nu * s * h / e),
    ] {
        let (lo, hi) = far(k, at);
        assert!(line(case, 1e3 * want, 1e3 * lo) < 1e-6);
        assert!(line(case, 1e3 * want, 1e3 * hi) < 1e-6);
    }
    for (vm, main) in r.vm.iter().zip(&r.main) {
        assert!((vm / s - 1.0).abs() < 1e-6, "{vm}");
        assert!((main / s - 1.0).abs() < 1e-6, "{main}");
    }
    assert!(line("free tension, stress", s, r.stress.value) < 1e-6);
    within("free tension", &r, (s / e * l.hypot(nu * w).hypot(nu * h), s));
}

/// The ranges hold the exact largest movement and equivalent stress.
fn within(case: &str, r: &Report, exact: (f64, f64)) {
    for (what, r, want) in [("movement", r.deflection, exact.0), ("stress", r.stress, exact.1)] {
        line(&format!("{case}, {what}, low end"), want, r.lo);
        line(&format!("{case}, {what}, high end"), want, r.hi);
        assert!(r.lo <= want && want <= r.hi, "{case}, {what}: {want} is not in {r:?}");
    }
}

/// Coulomb's torsion as in `round_bar_twists_as_in_theory`: the rim moves by T l r / (G J), its
/// equivalent stress is sqrt(3) T r / J.
#[test]
fn ranges_hold_the_exact_answer_of_a_twisted_round_bar() {
    let b = prism(&circle(5.0, 48), None, 40.0);
    let at = [0.0, 0.0, 40.0];
    let moment = [0.0, 0.0, 1e4];
    let j = PI * 625.0 / 2.0;
    let exact = (1e4 * 40.0 * 5.0 / (200e3 / 2.6 * j), 3f64.sqrt() * 1e4 * 5.0 / j);
    for h in [3.0, 4.0, 5.0, 6.0] {
        let load = Load::Wrench { face: b.face_at(at).0, at, force: [0.0; 3], moment };
        let mut t = part(&b, 200e3, 0.3, [0.0; 3], vec![load]);
        t.h = Some(h);
        let r = study(&t, &mut Ctl::default()).expect("an answer");
        within(&format!("twisted bar, {h} mm"), &r, exact);
    }
}

/// Lame's thick tube between two smooth planes, a quarter of it on its planes of symmetry. With
/// A = p a^2 / (b^2 - a^2), C = A b^2: radial A - C / r^2, hoop A + C / r^2, along 2 nu A, and the
/// radius a grows by (1 + nu) / E ((1 - 2 nu) A a + C / a).
#[test]
fn ranges_hold_the_exact_answer_of_a_tube_under_pressure() {
    let (e, nu, p, a, b, h): (f64, f64, f64, f64, f64, f64) = (200e3, 0.3, 100.0, 10.0, 20.0, 10.0);
    let arc = |r: f64, i: usize| {
        let w = PI / 2.0 * i as f64 / 12.0;
        [r * w.cos(), r * w.sin()]
    };
    let ring: Outline =
        (0..=12).map(|i| arc(b, i)).chain((0..=12).rev().map(|i| arc(a, i))).collect();
    let body = prism(&ring, None, h);
    let face = |p: P3| body.face_at(p).0;
    let (mid, slant) = (h / 2.0, 0.5f64.sqrt());
    let inner = face([a * slant, a * slant, mid]);
    let hold = [([15.0, 0.0, mid], 1), ([0.0, 15.0, mid], 0)];
    let ends = [0.0, h].map(|z| ([15.0 * slant, 15.0 * slant, z], 2));
    let (k, c) = (p * a * a / (b * b - a * a), p * a * a / (b * b - a * a) * b * b);
    let grow = (1.0 + nu) / e * ((1.0 - 2.0 * nu) * k * a + c / a);
    let (sr, sh, sz) = (k - c / (a * a), k + c / (a * a), 2.0 * nu * k);
    let vm = (0.5 * ((sr - sh).powi(2) + (sh - sz).powi(2) + (sz - sr).powi(2))).sqrt();
    for size in [4.0, 5.0, 6.0] {
        let load = Load::Pressure { face: inner, value: p };
        let mut t = part(&body, e, nu, [15.0, 0.0, mid], vec![load]);
        t.hold = hold
            .iter()
            .chain(&ends)
            .map(|&(at, axis)| Hold { face: face(at), axes: [0, 1, 2].map(|k| k == axis) })
            .collect();
        t.h = Some(size);
        let r = study(&t, &mut Ctl::default()).expect("an answer");
        within(&format!("quarter of a tube, {size} mm"), &r, (grow, vm));
    }
}

/// Lame's hollow ball, on which the rule for the movement was chosen: the inside grows by
/// a p q / E ((1 - 2 nu) + (1 + nu) b^3 / (2 a^3)) with q = a^3 / (b^3 - a^3), and the equivalent
/// stress there is 1.5 p b^3 / (b^3 - a^3). The whole inside moves alike, so the largest node is
/// the one with the largest local error.
#[test]
fn ranges_hold_the_exact_answer_of_a_hollow_ball() {
    let (e, nu, p, a, b): (f64, f64, f64, f64, f64) = (200e3, 0.3, 100.0, 10.0, 20.0);
    let body = ball_eighth(a, b, 10);
    let whole = PI / 6.0 * (b.powi(3) - a.powi(3));
    assert!((body.volume / whole - 1.0).abs() < 0.02, "{} of {whole}", body.volume);
    let shell = b.powi(3) - a.powi(3);
    let q = a.powi(3) / shell;
    let grow = a * p * q / e * ((1.0 - 2.0 * nu) + (1.0 + nu) * (b / a).powi(3) / 2.0);
    let vm = 1.5 * p * b.powi(3) / shell;
    let face = |p: P3| body.face_at(p).0;
    let (m, r) = (15.0 * 0.5f64.sqrt(), a / 3f64.sqrt());
    let sides = [[0.0, m, m], [m, 0.0, m], [m, m, 0.0]];
    for size in [4.0, 5.0, 6.0, 8.0] {
        let load = Load::Pressure { face: face([r; 3]), value: p };
        let mut t = part(&body, e, nu, sides[0], vec![load]);
        t.hold = (0..3)
            .map(|k| Hold { face: face(sides[k]), axes: [0, 1, 2].map(|i| i == k) })
            .collect();
        t.h = Some(size);
        let r = study(&t, &mut Ctl::default()).expect("an answer");
        within(&format!("hollow ball, {size} mm"), &r, (grow, vm));
        assert!(!r.endless_peak, "planes of symmetry are no sharp edges");
    }
}

/// A case on which nothing was chosen: a thick plate, a = 20 by b = 40 by t = 5 mm, 10 MPa on top,
/// its sides free to turn but not to sink or slide along themselves. The exact answer in space is
/// a series over sin(m pi x / a) sin(n pi y / b), m and n odd, every term from Love's function
/// Z = (A + B z) cosh g z + (C + D z) sinh g z: largest movement 0.00833325 mm on the middle line,
/// largest equivalent stress 86.2567 MPa in the middle of the lower side. A quarter is modelled.
#[test]
fn ranges_hold_the_exact_answer_of_a_thick_plate_under_pressure() {
    let b = prism(&rect(0.0, 0.0, 10.0, 20.0), None, 5.0);
    let face = |p: P3| b.face_at(p).0;
    let hold = [
        ([0.0, 10.0, 2.5], [true, false, false]),
        ([5.0, 0.0, 2.5], [false, true, false]),
        ([10.0, 10.0, 2.5], [false, true, true]),
        ([5.0, 20.0, 2.5], [true, false, true]),
    ];
    for size in [2.0, 2.5, 3.0, 4.0, 5.0] {
        let load = Load::Pressure { face: face([5.0, 10.0, 5.0]), value: 10.0 };
        let mut t = part(&b, 200e3, 0.3, hold[0].0, vec![load]);
        t.hold = hold.iter().map(|&(at, axes)| Hold { face: face(at), axes }).collect();
        t.h = Some(size);
        let r = study(&t, &mut Ctl::default()).expect("an answer");
        within(&format!("thick plate, {size} mm"), &r, (0.008_333_25, 86.2567));
        assert!(!r.endless_peak, "gliding sides are no sharp edges");
    }
}

/// A round bar on a full clamp in torsion has the same stress along its whole rim: whichever node
/// is the largest, no place of endless stress is reported.
#[test]
fn an_even_stress_along_a_clamp_is_no_endless_peak() {
    let b = prism(&circle(5.0, 48), None, 40.0);
    let at = [0.0, 0.0, 40.0];
    let load = Load::Wrench { face: b.face_at(at).0, at, force: [0.0; 3], moment: [0.0, 0.0, 1e4] };
    let mut t = part(&b, 200e3, 0.3, [0.0; 3], vec![load]);
    t.h = Some(4.0);
    let r = study(&t, &mut Ctl::default()).expect("an answer");
    let edge: Vec<f64> = r.levels.iter().map(|l| l.edge_stress.expect("a rim").0).collect();
    assert!(!r.endless_peak, "{edge:?} against {:?}", r.stress);
    assert_eq!(r.edge_peak, edge[2] > r.stress.value, "never silent: {edge:?}");
}

/// Slender beam theory: 0.0966 mm, 16.67 MPa at the clamp, 1.728 times the deflection at 1.2
/// times the length. A full clamp hinders the cross strain and makes the part a little stiffer:
/// allowed 1.5 % for the deflection, 0.3 % for the ratio, 2 % for the stress along the beam.
#[test]
fn cantilever_follows_the_beam_and_its_clamp_has_no_finite_peak() {
    let (a, b) = (cantilever(60.0, 0.33, 3.0), cantilever(72.0, 0.33, 3.0));
    let (short, long) = (drop_of_end(&a, 60.0), drop_of_end(&b, 72.0));
    assert!(line("cantilever 60 mm, nu 0.33, drop", 0.096_618, short) < 0.015);
    assert!(line("cantilever 72 to 60 mm, drop", 1.728, long / short) < 0.003);
    let bend = |l: f64| tip_edge(l, 20.0 * l.powi(3) / (3.0 * 69e3 * 216.0));
    let off = line("cantilever 60 mm, nu 0.33, deflection", bend(60.0), a.deflection.value);
    assert!(off < 0.015, "{:?}", a.deflection);
    let off = line(
        "cantilever 72 to 60 mm",
        bend(72.0) / bend(60.0),
        b.deflection.value / a.deflection.value,
    );
    assert!(off < 0.003);
    let (mut lo, mut hi) = (f64::INFINITY, 0.0f64);
    for (x, vm) in a.mesh.x.iter().zip(&a.vm) {
        if x[2] > 6.0 - 1e-9 && (12.0..48.0).contains(&x[0]) {
            let q = vm / (20.0 * (60.0 - x[0]) * 3.0 / 216.0);
            (lo, hi) = (lo.min(q), hi.max(q));
        }
    }
    line("cantilever surface stress over beam, least", 1.0, lo);
    line("cantilever surface stress over beam, most", 1.0, hi);
    assert!(lo > 0.98 && hi < 1.02, "{lo} to {hi}");
    let at = a.levels.last().expect("levels").stress_at;
    let beam = 20.0 * (60.0 - at[0]) * 3.0 / 216.0;
    line("cantilever peak away from the clamp", beam, a.stress.value);
    assert!(at[0] >= a.blind - 1e-9 && a.stress.lo < 16.67, "{:?} at {at:?}", a.stress);
    assert!((a.safety.value - 200.0 / a.stress.value).abs() < 1e-9);
    assert!(a.safety.lo < a.safety.value && a.safety.value < a.safety.hi);
    assert!(a.balance.off < 1e-6, "{:?}", a.balance);
    assert!(dist(a.balance.reaction, [0.0, 0.0, 20.0]) < 1e-5);
}

/// A coarse mesh of leaning cells: two over the width, one over the height, ten along the part.
/// Allowed: 2 %.
#[test]
fn cantilever_on_a_coarse_skew_mesh_stays_close() {
    let size = [60.0, 12.0, 6.0];
    let lean = |p: P3| {
        let s = (PI * p[0] / 60.0).sin();
        add(p, [3.0 * s * (p[1] - 6.0) / 6.0 + 2.0 * s * (p[2] - 3.0) / 3.0, 0.0, 0.0])
    };
    let m = blocks(size, [10, 2, 1], lean);
    let mat = Elastic { e: 69e3, nu: 0.0 };
    let load = [Load::Force { face: X1, total: END }];
    let load = node_forces(&m, &load, None).expect("forces");
    let (a, f) = solved(&m, mat, &fixed_nodes(&m, &[Hold::fixed(X0)]), &load);
    let tip = m.x.iter().zip(&a.u).filter(|(x, _)| x[0] > 60.0 - 1e-9).map(|(_, u)| -u[2]);
    let off = line("cantilever, coarse skew mesh, deflection", 0.097_198, tip.fold(0.0, f64::max));
    assert!(off < 0.02, "off by {off}, estimate {}", f.error);
}

/// Hole of 10 mm in a strip of 50 mm under tension. Finite width: Heywood's fit to Howland's
/// series, K = (2 + (1 - d/b)^3) / (1 - d/b) = 3.14 on the gross stress, itself good to about
/// 1 %. Poisson's ratio 0 makes the thick plate a plane problem. Allowed: 2 %.
#[test]
fn plate_with_a_hole_has_the_known_peak() {
    let b = prism(&rect(-50.0, -25.0, 50.0, 25.0), Some(&circle(5.0, 48)), 5.0);
    let want = (2.0 + 0.8f64.powi(3)) / 0.8;
    let mut peak = vec![];
    let mut error = 0.0;
    for level in 0..3 {
        let m = made(&b, 8.0, level);
        let ends = [-50.0, 50.0].map(|x| b.face_at([x, 0.0, 2.5]).0);
        let loads = ends.map(|face| Load::Pressure { face, value: -100.0 });
        let load = node_forces(&m, &loads, None).expect("forces");
        let hold: [(P3, &[usize]); 3] = [
            ([-50.0, -25.0, 0.0], &[0, 1, 2]),
            ([-50.0, 25.0, 0.0], &[0, 2]),
            ([50.0, -25.0, 0.0], &[2]),
        ];
        let (_, f) = solved(&m, Elastic { e: 200e3, nu: 0.0 }, &afloat(&m, hold), &load);
        peak.push(f.s.iter().map(|s| s[0]).fold(0.0, f64::max) / 100.0);
        line(&format!("plate with a hole, mesh {}", level + 1), want, peak[level as usize]);
        error = f.error;
    }
    assert!((peak[2] / want - 1.0).abs() < 0.02, "{peak:?}, wanted {want}");
    let r = range(&peak, error);
    assert!(r.lo < 1.01 * want && r.hi > 0.99 * want, "{r:?}, wanted {want}");
}

/// Thick tube held between two smooth planes, inner pressure (Lame): hoop stress
/// p (b^2 + a^2) / (b^2 - a^2) inside, 2 p a^2 / (b^2 - a^2) outside, and the work of the
/// pressure. Allowed: 1 % on average, 4 % at a single node, 0.5 % for the work.
#[test]
fn thick_tube_under_pressure_follows_lame() {
    let b = prism(&circle(20.0, 64), Some(&circle(10.0, 48)), 10.0);
    let m = made(&b, 5.0, 2);
    let [z0, z1] = [0.0, 10.0].map(|z| b.face_at([15.0, 0.0, z]).0);
    let inner = b.face_at([10.0, 0.0, 5.0]).0;
    let flat = [z0, z1].map(|face| Hold { face, axes: [false, false, true] });
    let mut fixed = fixed_nodes(&m, &flat);
    let hold: [(P3, &[usize]); 3] =
        [([20.0, 0.0, 0.0], &[0, 1]), ([-20.0, 0.0, 0.0], &[1]), ([20.0, 0.0, 0.0], &[])];
    fixed.extend(afloat(&m, hold));
    let load = [Load::Pressure { face: inner, value: 100.0 }];
    let load = node_forces(&m, &load, None).expect("forces");
    let (_, f) = solved(&m, Elastic { e: 200e3, nu: 0.3 }, &fixed, &load);
    for (r, want) in [(10.0f64, 500.0 / 3.0), (20.0, 200.0 / 3.0)] {
        let hoop: Vec<f64> =
            m.x.iter()
                .zip(&f.s)
                .filter(|(x, _)| (x[0].hypot(x[1]) - r).abs() < 0.005 * r)
                .map(|(x, s)| {
                    let (c, d) = (x[0] / r, x[1] / r);
                    s[0] * d * d + s[1] * c * c - 2.0 * s[3] * c * d
                })
                .collect();
        let mean = hoop.iter().sum::<f64>() / hoop.len() as f64;
        let off = line(&format!("tube, hoop stress at radius {r}, mean"), want, mean);
        let worst = hoop.iter().map(|h| (h / want - 1.0).abs()).fold(0.0, f64::max);
        line(&format!("tube, hoop stress at radius {r}, worst node"), want, want * (1.0 + worst));
        assert!(off < 0.01 && worst < 0.04, "mean off {off}, worst {worst}");
    }
    let widen = 100.0 * 10.0 * 1.3 / 200e3 / 300.0 * (0.4 * 100.0 + 400.0);
    let work = 0.5 * 100.0 * widen * 2.0 * PI * 10.0 * 10.0;
    assert!(line("tube, work of the pressure", work, f.energy) < 0.005);
}

/// Round bar in torsion (Coulomb): twist T l / (G J), shear T r / J. Plane sections stay plane,
/// so the clamp changes nothing. Allowed: 0.3 % for the twist, 3 % for the shear at a node.
#[test]
fn round_bar_twists_as_in_theory() {
    let b = prism(&circle(5.0, 48), None, 40.0);
    let m = made(&b, 3.0, 1);
    let (low, top) = (b.face_at([0.0; 3]).0, b.face_at([0.0, 0.0, 40.0]).0);
    let load = [Load::Wrench {
        face: top,
        at: [0.0, 0.0, 40.0],
        force: [0.0; 3],
        moment: [0.0, 0.0, 1e4],
    }];
    let load = node_forces(&m, &load, None).expect("forces");
    let mat = Elastic { e: 200e3, nu: 0.3 };
    let (a, f) = solved(&m, mat, &fixed_nodes(&m, &[Hold::fixed(low)]), &load);
    let j = PI * 625.0 / 2.0;
    let rim = |x: &P3| x[0].hypot(x[1]) > 4.9;
    let turn: Vec<f64> =
        m.x.iter()
            .zip(&a.u)
            .filter(|(x, _)| rim(x) && x[2] > 40.0 - 1e-9)
            .map(|(x, u)| (x[0] * u[1] - x[1] * u[0]) / (x[0] * x[0] + x[1] * x[1]))
            .collect();
    let want = 1e4 * 40.0 / (200e3 / 2.6 * j);
    let turn = turn.iter().sum::<f64>() / turn.len() as f64;
    assert!(line("round bar, twist in 1/1000", 1e3 * want, 1e3 * turn) < 0.003);
    let shear = m.x.iter().zip(&f.vm).filter(|(x, _)| rim(x) && (10.0..30.0).contains(&x[2]));
    let q = shear.map(|(x, v)| v / 3f64.sqrt() / (1e4 * x[0].hypot(x[1]) / j));
    let (lo, hi) = q.fold((f64::INFINITY, 0.0f64), |(l, h), q| (l.min(q), h.max(q)));
    line("round bar, shear over theory, least", 1.0, lo);
    line("round bar, shear over theory, most", 1.0, hi);
    assert!(lo > 0.97 && hi < 1.03, "{lo} to {hi}");
}

/// Bar hanging under its own weight, Poisson's ratio 0: stress d g l at the top, longer by
/// d g l^2 / (2 E). SI units. Quadratic cells hold this answer exactly.
#[test]
fn own_weight_stretches_a_hanging_bar() {
    let b = prism(&rect(0.0, 0.0, 0.3, 0.2), None, 2.0);
    let load = Load::Weight { g: [0.0, 0.0, -9.81] };
    let mut t = part(&b, 200e9, 0.0, [0.15, 0.1, 2.0], vec![load]);
    t.meshes = 2;
    let r = study(&t, &mut Ctl::default()).expect("an answer");
    let pull = 7850.0 * 9.81;
    assert!(line("hanging bar, support force", pull * 0.12, r.balance.reaction[2]) < 1e-6);
    let long = pull * 4.0 / 400e9;
    assert!(line("hanging bar, 1e6 x stretch", 1e6 * long, 1e6 * r.deflection.value) < 1e-5);
    let at = r.levels[1].stress_at[2];
    assert!(line("hanging bar, stress", pull * at, r.stress.value) < 1e-4);
}

/// Reentrant right angle: linear elasticity has no finite stress there (Williams: it grows with
/// r^-0.455). Every finer mesh shows more, so the peak is reported apart and never as a result.
#[test]
fn a_sharp_inner_corner_has_no_peak_to_report() {
    let l = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 8.0], [8.0, 8.0], [8.0, 40.0], [0.0, 40.0]];
    let b = prism(&l, None, 15.0);
    let end = b.face_at([40.0, 4.0, 7.5]).0;
    let load = Load::Force { face: end, total: [0.0, -200.0, 0.0] };
    let mut t = part(&b, 200e3, 0.3, [4.0, 40.0, 7.5], vec![load]);
    t.h = Some(5.0);
    let r = study(&t, &mut Ctl::default()).expect("an answer");
    let peak: Vec<f64> = r.levels.iter().map(|l| l.edge_stress.expect("a corner").0).collect();
    for w in peak.windows(2) {
        line("inner corner, finer against coarser mesh", REFINE.powf(-0.455), w[1] / w[0]);
        assert!(w[1] > 1.05 * w[0], "{peak:?}");
    }
    assert!(r.endless_peak && r.stress.value < peak[2]);
    let (p, _) = r.levels[2].edge_stress.map(|e| (e.1, e.0)).expect("a corner");
    assert!((p[0] - 8.0).hypot(p[1] - 8.0) < 1.0, "peak at {p:?}");
    let s: Vec<f64> = r.levels.iter().map(|l| l.stress).collect();
    assert!((s[2] / s[1] - 1.0).abs() < 0.05, "away from the corner: {s:?}");
}

/// Groundwork for the way from the frame to the part: the end forces of a member, turned from its
/// own axes to the global ones, act on a block; the support answers with the same force and moment.
#[test]
fn end_forces_of_a_frame_member_are_in_balance_on_a_part() {
    let mut fr = crate::Frame {
        nodes: vec![[0.0, 0.0, 0.0], [0.0, 3.0, 0.5], [2.0, 3.0, 0.5]],
        materials: vec![crate::Material { e: 210e9, g: 81e9, density: 7850.0 }],
        sections: vec![crate::Section::new(5e-3, 8e-5, 2e-5, 1e-6)],
        ..crate::Frame::default()
    };
    fr.members.push(crate::Member::new(0, 1, 0, 0));
    fr.members.push(crate::Member::new(1, 2, 0, 0));
    fr.supports.push(crate::Support::fixed(0));
    let w = crate::Load::udl(1, [300.0, 200.0, -4000.0], crate::Axes::Global);
    fr.cases.push(crate::LoadCase { name: "load".into(), loads: vec![w] });
    let s = crate::solve(&fr, &crate::Options::default()).expect("a frame");
    let e = s.cases[0].end_forces[0][0];
    let along = sub(fr.nodes[1], fr.nodes[0]);
    let axes = crate::element::axes(unit(along), fr.members[0].orient).expect("axes");
    // the node pulls on the member with `e`, the member on the part with the opposite
    let turn = |v: [f64; 3]| (0..3).fold([0.0; 3], |s, k| add(s, mul(axes[k], -v[k])));
    let (force, moment) = (turn([e[0], e[1], e[2]]), turn([e[3], e[4], e[5]]));
    assert!(dist(force, [600.0, 400.0, -8000.0]) < 1e-4, "{force:?}");
    assert!(dist(moment, cross([1.0, 3.0, 0.5], force)) < 1e-3, "{moment:?}");

    let b = prism(&rect(-0.1, -0.1, 0.1, 0.1), None, 0.05);
    let at = [0.0, 0.0, 0.05];
    let load = Load::Wrench { face: b.face_at(at).0, at, force, moment };
    let mut t = part(&b, 210e9, 0.3, [0.0, 0.0, 0.0], vec![load]);
    t.meshes = 2;
    t.yield_stress = Some(235e6);
    let r = study(&t, &mut Ctl::default()).expect("an answer");
    let force_off = len(add(r.balance.reaction, force)) / len(force);
    let nodes = node_forces(&r.mesh, &t.loads, None).expect("forces");
    let (f, m) = resultant(&r.mesh.x, &nodes, at);
    assert!(dist(f, force) < 1e-9 * len(force), "{f:?} for {force:?}");
    assert!(dist(m, moment) < 1e-9 * len(moment), "{m:?} for {moment:?}");
    assert!(force_off < 1e-6 && r.balance.off < 1e-6, "{:?}", r.balance);
    line("frame member on a part, support force", len(force), len(r.balance.reaction));
    let back = len(r.balance.reaction_moment);
    line("frame member on a part, support moment", len(r.balance.moment), back);
}
