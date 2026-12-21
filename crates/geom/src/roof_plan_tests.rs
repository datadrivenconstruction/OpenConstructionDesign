// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Multi-wing plans (L, U, T, corner notch), hip and gable, with and without overhang:
//! closed body, full cover of the offset outline, joined lines, true slopes.

use crate::pm::Pm;
use super::*;

fn pts(p: &[(f64, f64)]) -> Vec<V2> {
    p.iter().map(|&(x, y)| v2(x, y)).collect()
}

fn l_plan() -> Vec<V2> {
    pts(&[
        (0.0, 0.0),
        (10.0, 0.0),
        (10.0, 6.0),
        (6.0, 6.0),
        (6.0, 12.0),
        (0.0, 12.0),
    ])
}
fn u_plan() -> Vec<V2> {
    pts(&[
        (0.0, 0.0),
        (12.0, 0.0),
        (12.0, 10.0),
        (8.0, 10.0),
        (8.0, 4.0),
        (4.0, 4.0),
        (4.0, 10.0),
        (0.0, 10.0),
    ])
}
fn t_plan() -> Vec<V2> {
    pts(&[
        (4.0, 0.0),
        (8.0, 0.0),
        (8.0, 6.0),
        (12.0, 6.0),
        (12.0, 10.0),
        (0.0, 10.0),
        (0.0, 6.0),
        (4.0, 6.0),
    ])
}
fn notch_plan() -> Vec<V2> {
    pts(&[
        (0.0, 0.0),
        (10.0, 0.0),
        (10.0, 6.0),
        (7.0, 6.0),
        (7.0, 8.0),
        (0.0, 8.0),
    ])
}

/// Point inside the outline offset outward by `o` (axis-parallel plan, mitred corners).
fn inside_offset(ring: &[V2], o: f64, p: V2) -> bool {
    // distance to the outline in the L∞ sense along with the even-odd test
    let n = ring.len();
    let mut inside = false;
    let mut d = f64::MAX;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y) {
            inside = !inside;
        }
        let cx = p.x.clamp(a.x.min(b.x), a.x.max(b.x));
        let cy = p.y.clamp(a.y.min(b.y), a.y.max(b.y));
        d = d.min((p.x - cx).abs().max((p.y - cy).abs()));
    }
    inside || d < o
}

fn check(name: &str, ring: Vec<V2>, gables: &[usize], deg: f64, o: f64) {
    let n = ring.len();
    let slopes: Vec<Option<f64>> = (0..n)
        .map(|i| (!gables.contains(&i)).then_some(deg))
        .collect();
    check_s(name, ring, slopes, o, true);
}

/// `uniform`: all sloped edges share one angle (overhang is then the same on every edge).
fn check_s(name: &str, ring: Vec<V2>, slopes: Vec<Option<f64>>, o: f64, uniform: bool) {
    let n = ring.len();
    let deg = slopes.iter().flatten().cloned().fold(0.0, f64::max);
    let r = Footprint {
        ring: ring.clone(),
        slopes: slopes.clone(),
        base_z: 3.0,
        overhang: o,
        mansard: None,
    }
    .build()
    .unwrap_or_else(|e| panic!("{name}: {e:?}"));
    let what = format!("{name} {deg}° o={o}");
    // body closed
    let m = r.mesh(0.2);
    assert!(m.is_watertight(), "{what}: body not closed");
    let qa = r.quantities().area;
    assert!(
        (m.volume() - qa * 0.2).abs() < 1e-6 * qa,
        "{what}: body volume {} vs {}",
        m.volume(),
        qa * 0.2
    );
    // slopes and planarity
    for f in &r.faces {
        let c = slopes[f.edge.min(n - 1)].unwrap_or(deg).to_radians().cos_p();
        let nn = newell(&f.pts);
        let k = nn.z.abs() / nn.len();
        if f.sloped {
            assert!(
                (k - c).abs() < 1e-6,
                "{what}: face {} slope cos {k} vs {c}",
                f.edge
            );
            for p in &f.pts {
                let z = plane_z(f, v2(p.x, p.y));
                assert!((z - p.z).abs() < 1e-6, "{what}: face {} not planar", f.edge);
                assert!(p.z >= r.eave_z - 1e-9, "{what}: below eaves");
            }
        } else {
            assert!(k < 1e-6, "{what}: gable not vertical");
        }
    }
    // cover: plan area equals the offset outline (orthogonal: A + P·o + 4o²), every point covered
    let a = poly::area(&ring).abs();
    let per: f64 = (0..n).map(|i| (ring[(i + 1) % n] - ring[i]).len()).sum();
    let q = r.quantities();
    let want = a + per * o + 4.0 * o * o;
    assert!(
        !uniform || (q.plan_area - want).abs() < 1e-6,
        "{what}: plan {} vs {want}",
        q.plan_area
    );
    let (x0, x1) = ring
        .iter()
        .fold((f64::MAX, f64::MIN), |s, p| (s.0.min(p.x), s.1.max(p.x)));
    let (y0, y1) = ring
        .iter()
        .fold((f64::MAX, f64::MIN), |s, p| (s.0.min(p.y), s.1.max(p.y)));
    let steps = 60;
    for i in 0..=steps {
        for j in 0..=steps {
            let p = v2(
                x0 - o + 0.013 + (x1 - x0 + 2.0 * o - 0.026) * i as f64 / steps as f64,
                y0 - o + 0.017 + (y1 - y0 + 2.0 * o - 0.034) * j as f64 / steps as f64,
            );
            if inside_offset(&ring, o - 0.03, p) {
                assert!(r.top_at(p).is_some(), "{what}: hole at {p:?}");
            }
        }
    }
    // lines meet: every point above the eaves joins at least three roof lines
    let key = |p: V3| {
        (
            (p.x * 1e6).round() as i64,
            (p.y * 1e6).round() as i64,
            (p.z * 1e6).round() as i64,
        )
    };
    let mut deg_of: HashMap<_, usize> = HashMap::new();
    for l in &r.lines {
        *deg_of.entry(key(l.a)).or_default() += 1;
        *deg_of.entry(key(l.b)).or_default() += 1;
    }
    for (k, d) in &deg_of {
        if (k.2 as f64) * 1e-6 > r.eave_z + 1e-6 {
            assert!(*d >= 3, "{what}: loose line end at {k:?} ({d} lines)");
        }
    }
    assert!(q.ridge > 0.0, "{what}: no ridge");
}

#[test]
fn multi_wing_hip_roofs() {
    for o in [0.0, 0.6] {
        for deg in [30.0, 45.0] {
            check("L", l_plan(), &[], deg, o);
            check("U", u_plan(), &[], deg, o);
            check("T", t_plan(), &[], deg, o);
            check("notch", notch_plan(), &[], deg, o);
        }
    }
}

#[test]
fn multi_wing_gable_roofs() {
    for o in [0.0, 0.6] {
        for deg in [30.0, 45.0] {
            check("L", l_plan(), &[1, 4], deg, o);
            check("U", u_plan(), &[2, 6], deg, o);
            check("T", t_plan(), &[0, 3, 5], deg, o);
            check("notch", notch_plan(), &[5], deg, o);
        }
    }
}

#[test]
fn multi_wing_reversed_winding() {
    for o in [0.0, 0.6] {
        let mut r = u_plan();
        r.reverse();
        check("U cw", r, &[], 35.0, o);
    }
}

#[test]
fn multi_wing_mixed_slopes_and_unequal_wings() {
    // wing ends steeper than the main slopes, gable on the narrow end of a notched plan
    let mut s = vec![Some(30.0); 6];
    s[1] = Some(50.0);
    s[4] = Some(50.0);
    check_s("L mixed", l_plan(), s, 0.0, false);
    check("notch narrow gable", notch_plan(), &[1], 35.0, 0.0);
    check("notch narrow gable", notch_plan(), &[1], 35.0, 0.6);
    check("notch both gables", notch_plan(), &[1, 5], 35.0, 0.0);
    let mut s = vec![Some(40.0); 8];
    s[0] = Some(25.0);
    check_s("T mixed", t_plan(), s, 0.0, false);
}
