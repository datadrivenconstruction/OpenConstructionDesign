// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::csg::Body;
use crate::mass;
use crate::math::{v3, Tol};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

const TOL: f64 = 1e-6;

/// Section regions, their exact area against `want` (<0.5 %), every loop closed, `arcs` arcs at least.
fn check(b: &Body, pl: &Plane, want: f64, arcs: usize) -> Vec<CurveRegion> {
    let regs = section(&b.to_mesh(), pl, TOL);
    assert!(!regs.is_empty(), "no section");
    let area: f64 = regs.iter().map(CurveRegion::area).sum();
    assert!((area - want).abs() / want < 0.005, "area {area} vs {want}");
    let mut n = 0;
    for r in &regs {
        for l in std::iter::once(&r.outer).chain(&r.holes) {
            assert!(l.is_closed(1e-9), "open loop {l:?}");
            n += l.arcs().count();
        }
    }
    assert!(n >= arcs, "{n} arcs, want >= {arcs}");
    regs
}

fn circle(c: V2, r: f64, n: usize) -> Vec<V2> {
    (0..n).map(|i| c + v2((TAU * i as f64 / n as f64).cos(), (TAU * i as f64 / n as f64).sin()) * r).collect()
}

#[test]
fn pipe_ring_is_two_circles() {
    let (ri, ro) = (0.045, 0.05);
    let b = mass::revolve(&[v2(ri, 0.0), v2(ro, 0.0), v2(ro, 1.0), v2(ri, 1.0)], TAU, 24);
    let regs = check(&b, &Plane::horizontal(0.5), PI * (ro * ro - ri * ri), 4);
    assert_eq!(regs.len(), 1);
    assert_eq!(regs[0].holes.len(), 1);
    for l in [&regs[0].outer, &regs[0].holes[0]] {
        for p in l.arcs() {
            let (c, r) = p.arc().unwrap();
            assert!(c.len() < 1e-9 && ((r - ro).abs() < 1e-9 || (r - ri).abs() < 1e-9), "{c:?} {r}");
        }
    }
    // the inscribed polygon misses the arcs' segments; the outline does not
    let poly = mesh_ops::section(&b.to_mesh(), &Plane::horizontal(0.5), TOL).area();
    assert!(poly < PI * (ro * ro - ri * ri) * 0.995);
}

#[test]
fn flange_with_four_bolt_voids() {
    let (ri, ro, rb, pc) = (0.06, 0.15, 0.009, 0.11);
    let mut b = mass::revolve(&[v2(ri, 0.0), v2(ro, 0.0), v2(ro, 0.02), v2(ri, 0.02)], TAU, 48);
    for k in 0..4 {
        let a = FRAC_PI_2 * k as f64 + PI / 4.0;
        b = b.subtract(&mass::cylinder(v2(pc * a.cos(), pc * a.sin()), rb, -0.01, 0.04, 16), Tol::default());
    }
    let want = PI * (ro * ro - ri * ri) - 4.0 * PI * rb * rb;
    let regs = check(&b, &Plane::horizontal(0.01), want, 12);
    assert_eq!(regs.iter().map(|r| r.holes.len()).sum::<usize>(), 5);
}

#[test]
fn swept_round_rail_cut_across() {
    let r = 0.1; // round(0.2m)
    let b = mass::sweep(&circle(v2(0.0, 0.0), r, 32), &[v3(0.0, 0.0, 0.0), v3(2.0, 0.0, 0.0)]).unwrap();
    let pl = Plane::new(v3(1.0, 0.0, 0.0), v3(1.0, 0.0, 0.0)).unwrap();
    let regs = check(&b, &pl, PI * r * r, 2);
    for p in regs[0].outer.arcs() {
        assert!((p.arc().unwrap().1 - r).abs() < 1e-9);
    }
}

#[test]
fn rounded_rect_bracket_keeps_lines_and_corner_arcs() {
    let (w, h, r, seg) = (0.3, 0.12, 0.02, 6);
    let mut ring = vec![];
    for (k, (cx, cy)) in [(w / 2.0 - r, h / 2.0 - r), (r - w / 2.0, h / 2.0 - r), (r - w / 2.0, r - h / 2.0), (w / 2.0 - r, r - h / 2.0)]
        .into_iter()
        .enumerate()
    {
        for i in 0..=seg {
            let a = FRAC_PI_2 * (k as f64 + i as f64 / seg as f64);
            ring.push(v2(cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    let b = mass::extrude(&ring, 0.0, 0.5);
    let want = w * h - (4.0 - PI) * r * r;
    let regs = check(&b, &Plane::horizontal(0.25), want, 4);
    let o = &regs[0].outer;
    assert_eq!(o.arcs().count(), 4, "{o:?}");
    assert_eq!(o.pieces.len(), 8, "four lines, four corner arcs");
    for p in o.arcs() {
        assert!((p.arc().unwrap().1 - r).abs() < 1e-9 && (p.sweep().abs() - FRAC_PI_2).abs() < 1e-9);
    }
}

#[test]
fn revolved_shade_cut_across_axis() {
    // conical shell: radius shrinks with height
    let prof = [v2(0.10, 0.0), v2(0.12, 0.0), v2(0.07, 0.2), v2(0.05, 0.2)];
    let b = mass::revolve(&prof, TAU, 36);
    let (ro, ri) = (0.095, 0.075);
    check(&b, &Plane::horizontal(0.1), PI * (ro * ro - ri * ri), 4);
}

#[test]
fn polygons_keep_their_corners() {
    for n in [4, 6, 8] {
        let l = recover_arcs(&circle(v2(0.0, 0.0), 1.0, n), TOL);
        assert_eq!(l.arcs().count(), 0, "{n}-gon");
        assert_eq!(l.pieces.len(), n);
    }
    assert!(recover_arcs(&[], TOL).pieces.is_empty());
}

#[test]
fn polygon_from_arcs_stays_within_chord() {
    let l = recover_arcs(&circle(v2(1.0, 2.0), 0.5, 24), TOL);
    assert!(l.is_closed(1e-12) && l.arcs().count() == 2);
    let pts = l.polygon(1e-4);
    assert!(pts.iter().all(|p| ((*p - v2(1.0, 2.0)).len() - 0.5).abs() < 1e-9));
    assert!((polygon_area(&pts) - PI * 0.25).abs() < 1e-3);
}
