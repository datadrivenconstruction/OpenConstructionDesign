// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Property tests for booleans. A small deterministic generator makes boxes and prisms on a
//! coarse grid (so faces touch and coincide often), rotations, nested and disjoint pairs.
//! Checked for both kernels (planar BSP and the mesh path): results validate, the volume
//! identities hold, and the two kernels agree. Case count: `OCD_FUZZ_CASES` (default is small).

use ddc_geom::csg::{Body, BodyError, BoolOp, Poly};
use ddc_geom::csg2::boolean_bodies;
use ddc_geom::csg_check::{checked_boolean, mesh_first_boolean, BoolReason};
use ddc_geom::mass::{cuboid, extrude};
use ddc_geom::{v2, v3, Tol, V3};

const TOL: Tol = Tol {
    length: 1e-6,
    angle: 1e-9,
};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    /// A grid value in 0.5 m steps.
    fn grid(&mut self, lo: i64, hi: i64) -> f64 {
        (lo + self.below((hi - lo + 1) as u64) as i64) as f64 * 0.5
    }
}

fn cases(default: usize) -> usize {
    std::env::var("OCD_FUZZ_CASES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

fn rotate_pt(p: V3, k: V3, ang: f64) -> V3 {
    let (s, c) = ang.sin_cos();
    let kxp = k.cross(p);
    let kdp = k.dot(p);
    v3(
        p.x * c + kxp.x * s + k.x * kdp * (1.0 - c),
        p.y * c + kxp.y * s + k.y * kdp * (1.0 - c),
        p.z * c + kxp.z * s + k.z * kdp * (1.0 - c),
    )
}

fn rotated(b: &Body, axis: V3, ang: f64) -> Body {
    let n = axis.len();
    let axis = v3(axis.x / n, axis.y / n, axis.z / n);
    Body {
        polys: b
            .polys
            .iter()
            .map(|p| {
                let pts = p.pts.iter().map(|q| rotate_pt(*q, axis, ang)).collect();
                Poly::new(pts, p.tag).expect("rotation keeps faces planar")
            })
            .collect(),
    }
}

fn box_at(r: &mut Rng) -> Body {
    let lo = v3(r.grid(0, 6), r.grid(0, 6), r.grid(0, 6));
    let hi = v3(
        lo.x + r.grid(1, 6),
        lo.y + r.grid(1, 6),
        lo.z + r.grid(1, 6),
    );
    cuboid(lo, hi)
}

/// Convex plan prism: triangle, trapezoid or hexagon on the grid.
fn prism_at(r: &mut Rng) -> Body {
    let (ox, oy, z0) = (r.grid(0, 6), r.grid(0, 6), r.grid(0, 6));
    let w = r.grid(2, 6);
    let ring = match r.below(3) {
        0 => vec![v2(ox, oy), v2(ox + w, oy), v2(ox, oy + w)],
        1 => vec![
            v2(ox, oy),
            v2(ox + w, oy),
            v2(ox + w - 0.5, oy + w),
            v2(ox + 0.5, oy + w),
        ],
        _ => {
            let h = w / 2.0;
            vec![
                v2(ox + h, oy),
                v2(ox + w, oy + h / 2.0),
                v2(ox + w, oy + h * 1.5),
                v2(ox + h, oy + w),
                v2(ox, oy + h * 1.5),
                v2(ox, oy + h / 2.0),
            ]
        }
    };
    extrude(&ring, z0, r.grid(1, 6))
}

fn solid_at(r: &mut Rng) -> Body {
    if r.below(2) == 0 {
        box_at(r)
    } else {
        prism_at(r)
    }
}

fn rand_axis(r: &mut Rng) -> V3 {
    loop {
        let v = v3(r.unit() - 0.5, r.unit() - 0.5, r.unit() - 0.5);
        if v.len() > 0.1 {
            return v;
        }
    }
}

/// One random pair and a label of how it was made.
fn pair(r: &mut Rng) -> (Body, Body, &'static str) {
    match r.below(7) {
        0 => (solid_at(r), solid_at(r), "grid pair"),
        1 => {
            let (a, b) = (solid_at(r), solid_at(r));
            (a, b.translated(v3(20.0, 0.0, 0.0)), "disjoint")
        }
        2 => {
            let a = cuboid(v3(0.0, 0.0, 0.0), v3(8.0, 8.0, 8.0));
            let lo = v3(r.grid(1, 6), r.grid(1, 6), r.grid(1, 6));
            let b = cuboid(lo, v3(lo.x + 1.0, lo.y + 1.0, lo.z + 1.0));
            (a, b, "nested")
        }
        3 => {
            // b sits on top of a; the sides may line up
            let lo = v3(r.grid(0, 6), r.grid(0, 6), r.grid(0, 6));
            let hi = v3(
                lo.x + r.grid(2, 6),
                lo.y + r.grid(2, 6),
                lo.z + r.grid(1, 6),
            );
            let a = cuboid(lo, hi);
            let x = lo.x + r.grid(-1, 1);
            let y = lo.y + r.grid(-1, 1);
            let b = cuboid(
                v3(x, y, hi.z),
                v3(x + r.grid(2, 6), y + r.grid(2, 6), hi.z + r.grid(1, 4)),
            );
            (a, b, "face contact")
        }
        4 => {
            // same footprint, other heights: several coplanar faces
            let a = box_at(r);
            let (lo, hi) = a.bbox().unwrap();
            let z0 = lo.z + r.grid(0, 2);
            let b = cuboid(v3(lo.x, lo.y, z0), v3(hi.x, hi.y, z0 + r.grid(1, 8)));
            (a, b, "coplanar sides")
        }
        5 => {
            let (a, b) = (solid_at(r), solid_at(r));
            let (ax, an) = (rand_axis(r), r.unit() * std::f64::consts::TAU);
            (a, rotated(&b, ax, an), "rotated b")
        }
        _ => {
            // both turned alike: coplanar faces stay coplanar only up to rounding
            let (a, b) = (solid_at(r), solid_at(r));
            let (ax, an) = (rand_axis(r), r.unit() * std::f64::consts::TAU);
            (rotated(&a, ax, an), rotated(&b, ax, an), "common turn")
        }
    }
}

fn volume_of(b: &Body) -> f64 {
    if b.is_empty() {
        0.0
    } else {
        b.volume().abs()
    }
}

type Kernel = fn(&Body, &Body, BoolOp) -> Option<Body>;

fn planar(a: &Body, b: &Body, op: BoolOp) -> Option<Body> {
    Some(a.boolean(b, op, TOL))
}

fn mesh(a: &Body, b: &Body, op: BoolOp) -> Option<Body> {
    boolean_bodies(a, b, op, TOL).ok()
}

const OPS: [BoolOp; 3] = [BoolOp::Union, BoolOp::Subtract, BoolOp::Intersect];

/// Failures of one kernel on one pair: both volume identities and manifoldness. A result with
/// two parts joined by one edge has the right volume but is not a manifold; it is accepted
/// when the identities hold (KERNEL.md section 3.4).
fn check_kernel(
    name: &str,
    run: Kernel,
    a: &Body,
    b: &Body,
    out: &mut Vec<String>,
) -> Option<[f64; 3]> {
    let (va, vb) = (volume_of(a), volume_of(b));
    let mut res: Vec<Body> = vec![];
    for op in OPS {
        res.push(run(a, b, op)?);
    }
    let v = [volume_of(&res[0]), volume_of(&res[1]), volume_of(&res[2])];
    let eps = 1e-7 * (va + vb) + 1e-6;
    let mut exact = true;
    if (v[0] + v[2] - va - vb).abs() > eps {
        exact = false;
        out.push(format!(
            "{name}: union {} + common {} != {va} + {vb}",
            v[0], v[2]
        ));
    }
    if (v[1] - (va - v[2])).abs() > eps {
        exact = false;
        out.push(format!("{name}: subtract {} != {va} - {}", v[1], v[2]));
    }
    for (op, r) in OPS.iter().zip(&res) {
        if volume_of(r) <= 1e-6 {
            continue;
        }
        match r.validate(TOL) {
            Ok(()) => {}
            Err(BodyError::NonManifold(..)) if exact => {}
            Err(e) => out.push(format!("{name}: {} result invalid: {e}", op.name())),
        }
    }
    Some(v)
}

/// Pairs where the mesh path may refuse: rotated alike, so touching faces are equal only up to
/// rounding and the exact predicates see slivers (`mesh_path_rotated_near_contact_case_42`).
fn mesh_may_refuse(kind: &str) -> bool {
    kind == "common turn"
}

fn check_pair(a: &Body, b: &Body, kind: &str) -> Vec<String> {
    let mut out = vec![];
    let p = check_kernel("bsp", planar, a, b, &mut out);
    let m = check_kernel("mesh", mesh, a, b, &mut out);
    if m.is_none() && !mesh_may_refuse(kind) {
        out.push("mesh: refused an exact grid pair".to_string());
    }
    if p.is_none() {
        out.push("bsp: refused".to_string());
    }
    if let (Some(p), Some(m)) = (p, m) {
        let eps = 1e-7 * (volume_of(a) + volume_of(b)) + 1e-6;
        for (i, op) in OPS.iter().enumerate() {
            if (p[i] - m[i]).abs() > eps {
                out.push(format!(
                    "kernels differ on {}: bsp {} mesh {}",
                    op.name(),
                    p[i],
                    m[i]
                ));
            }
        }
    }
    out
}

/// Cases of the main run (seed `MAIN_SEED`) with an open defect. Each has its own ignored
/// test; the loop skips them so that long runs can still look for other failures.
const KNOWN_BAD: [usize; 1] = [1780];
const MAIN_SEED: u64 = 0xB001EA11;

fn replay(n: usize) -> (Body, Body) {
    let mut r = Rng(MAIN_SEED);
    let (mut a, mut b) = (Body::default(), Body::default());
    for _ in 0..=n {
        (a, b, _) = pair(&mut r);
    }
    (a, b)
}

#[test]
fn volume_identities_and_kernel_agreement() {
    let n = cases(120);
    let mut r = Rng(MAIN_SEED);
    let mut bad = vec![];
    for i in 0..n {
        let (a, b, kind) = pair(&mut r);
        if KNOWN_BAD.contains(&i) {
            continue;
        }
        let f = check_pair(&a, &b, kind);
        if !f.is_empty() {
            bad.push(format!("case {i} ({kind}): {}", f.join("; ")));
        }
    }
    assert!(
        bad.is_empty(),
        "{} of {n} cases failed:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

#[test]
fn checked_boolean_gives_a_valid_body_or_a_reason() {
    let n = cases(120);
    let mut r = Rng(0xC4EC4ED);
    for i in 0..n {
        let (a, b, kind) = pair(&mut r);
        for op in OPS {
            match checked_boolean(&a, &b, op, TOL) {
                Ok(out) => {
                    assert!(
                        out.validate(TOL).is_ok(),
                        "case {i} ({kind}) {}: invalid body",
                        op.name()
                    );
                    assert!(
                        out.volume().abs() > 1e-9,
                        "case {i} ({kind}) {}: empty body",
                        op.name()
                    );
                }
                Err(BoolReason::OpenOperand { .. }) => {
                    panic!("case {i} ({kind}): generated operand is not closed")
                }
                Err(e) => assert!(!e.to_string().is_empty()),
            }
        }
    }
}

#[test]
fn self_identities() {
    let mut r = Rng(5);
    for _ in 0..cases(40) {
        let a = solid_at(&mut r);
        let va = volume_of(&a);
        let u = a.boolean(&a, BoolOp::Union, TOL);
        let i = a.boolean(&a, BoolOp::Intersect, TOL);
        let s = a.boolean(&a, BoolOp::Subtract, TOL);
        assert!((volume_of(&u) - va).abs() < 1e-6, "union with itself");
        assert!((volume_of(&i) - va).abs() < 1e-6, "common with itself");
        assert!(volume_of(&s) < 1e-6, "subtract itself");
    }
}

/// Two boxes that share one edge only: the planar path answers, the mesh path refuses the pair
/// (its result would not be closed). The checked entry point still gives the right volumes.
#[test]
fn edge_contact_through_the_checked_entry() {
    let a = cuboid(v3(0.0, 0.0, 0.0), v3(1.0, 1.0, 1.0));
    let b = cuboid(v3(1.0, 1.0, 0.0), v3(2.0, 2.0, 1.0));
    let s = checked_boolean(&a, &b, BoolOp::Subtract, TOL).expect("a minus b is a");
    assert!((s.volume() - 1.0).abs() < 1e-9);
    assert!(matches!(
        checked_boolean(&a, &b, BoolOp::Intersect, TOL),
        Err(BoolReason::EmptyResult { .. })
    ));
    assert!(matches!(
        checked_boolean(&a, &b, BoolOp::Union, TOL),
        Err(BoolReason::InvalidResult { .. })
    ));
}

#[test]
fn mesh_path_handles_exact_edge_contact() {
    let a = cuboid(v3(0.0, 0.0, 0.0), v3(1.0, 1.0, 1.0));
    let b = cuboid(v3(1.0, 1.0, 0.0), v3(2.0, 2.0, 1.0));
    let s = boolean_bodies(&a, &b, BoolOp::Subtract, TOL).unwrap();
    assert!((s.volume() - 1.0).abs() < 1e-9);
    assert!(volume_of(&boolean_bodies(&a, &b, BoolOp::Intersect, TOL).unwrap()) < 1e-9);
}

/// Case 42 of the main run: a box and a prism, turned together by one rotation, touch along
/// an edge only up to rounding. The mesh path sees real slivers and answers `OpenResult` for
/// all three operations, though the planar path (and so the routed one) copes.
#[test]
#[ignore = "mesh path refuses rotated near-contact with OpenResult (sliver patches classified from rounded centroids)"]
fn mesh_path_rotated_near_contact_case_42() {
    let (a, b) = replay(42);
    for op in OPS {
        assert!(boolean_bodies(&a, &b, op, TOL).is_ok(), "{}", op.name());
    }
}

/// The mesh route checks its result like the checked entry: a pair it gets wrong still comes
/// back closed with consistent volumes (through the planar path if need be).
#[test]
fn mesh_route_never_returns_an_open_or_wrong_body() {
    for n in [1780, 2019, 42] {
        let (a, b) = replay(n);
        let v: Vec<f64> = OPS
            .iter()
            .map(|&op| {
                let (out, _, _) = mesh_first_boolean(&a, &b, op, TOL);
                assert!(
                    out.is_empty() || out.check_closed(TOL).is_ok(),
                    "case {n} {}",
                    op.name()
                );
                volume_of(&out)
            })
            .collect();
        let (va, vb) = (volume_of(&a), volume_of(&b));
        assert!((v[0] + v[2] - va - vb).abs() < 1e-6, "case {n}: {v:?}");
        assert!((v[1] - (va - v[2])).abs() < 1e-6, "case {n}: {v:?}");
    }
}

/// Case 2019 of the main run (two bodies turned alike): a split point on an edge that lies in
/// the other face up to rounding had a filtered 0 / 0 position (NaN), so faces were dropped.
#[test]
fn mesh_path_rotated_pair_case_2019() {
    let (a, b) = replay(2019);
    let v = OPS.map(|op| {
        let r = boolean_bodies(&a, &b, op, TOL).unwrap_or_else(|e| panic!("{}: {e}", op.name()));
        assert!(r.check_closed(TOL).is_ok(), "{} open", op.name());
        volume_of(&r)
    });
    let (va, vb) = (volume_of(&a), volume_of(&b));
    assert!((v[0] + v[2] - va - vb).abs() < 1e-6, "{v:?}");
    assert!((v[1] - (va - v[2])).abs() < 1e-6, "{v:?}");
}

/// Case 1780 of the main run (two bodies turned alike): faces coplanar up to rounding leave a
/// wedge far thinner than f64 spacing. Patches without an input vertex off the other surface
/// are classified from a rounded centroid, so the two sides of the wedge get opposite classes
/// and the mesh path answers `OpenResult` (case 42 is the same defect).
#[test]
#[ignore = "mesh path refuses rotated pair 1780 with OpenResult (csg2 near-coplanar slivers)"]
fn mesh_path_rotated_pair_open_result() {
    for n in KNOWN_BAD {
        let (a, b) = replay(n);
        let u = boolean_bodies(&a, &b, BoolOp::Union, TOL).expect("union");
        let i = boolean_bodies(&a, &b, BoolOp::Intersect, TOL).expect("common");
        assert!(
            u.check_closed(TOL).is_ok(),
            "case {n}: union has open edges"
        );
        let want = volume_of(&a) + volume_of(&b) - volume_of(&i);
        assert!(
            (volume_of(&u) - want).abs() < 1e-6,
            "case {n}: {} vs {want}",
            volume_of(&u)
        );
    }
}
