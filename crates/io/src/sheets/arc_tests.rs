// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! True arcs on sheets: a tessellated round cut outline becomes arcs, and every output keeps them.
use super::*;
use std::f64::consts::{FRAC_PI_2, TAU};

fn ring(c: [f64; 2], r: f64, n: usize) -> Vec<[f64; 2]> {
    (0..n).map(|i| [c[0] + r * (TAU * i as f64 / n as f64).cos(), c[1] + r * (TAU * i as f64 / n as f64).sin()]).collect()
}

fn outline(r: Vec<[f64; 2]>) -> Vec<Mark> {
    let mut out = vec![];
    Pen { out: &mut out, vp: None }.outline(r, 0.5, CUT);
    out.into_iter().map(|m| m.1).collect()
}

fn sheet(marks: Vec<Mark>) -> SheetDrawing {
    SheetDrawing { width: 200.0, height: 100.0, marks: marks.into_iter().map(|m| (None, m)).collect(), transforms: vec![], logo: None, links: vec![] }
}

#[test]
fn round_outline_is_drawn_with_arcs_and_a_square_stays_a_polyline() {
    let m = outline(ring([50.0, 40.0], 10.0, 32));
    let arcs: Vec<_> = m.iter().filter(|m| matches!(m, Mark::Arc { .. })).collect();
    assert!(!arcs.is_empty() && m.iter().all(|m| matches!(m, Mark::Arc { .. })), "{m:?}");
    let sweep: f64 = arcs.iter().map(|m| if let Mark::Arc { c, r, a0, a1, .. } = m {
        assert!((c[0] - 50.0).abs() < 1e-9 && (c[1] - 40.0).abs() < 1e-9 && (r - 10.0).abs() < 1e-9);
        a1 - a0
    } else { 0.0 }).sum();
    assert!((sweep - 360.0).abs() < 1e-6, "{sweep}");
    let sq = outline(vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
    assert!(matches!(sq.as_slice(), [Mark::Line { closed: true, .. }]));
}

#[test]
fn bulge_gives_the_arc_on_either_side() {
    // a quarter circle about the origin from (1, 0) to (0, 1), counter-clockwise and back
    let b = (FRAC_PI_2 / 4.0).tan();
    for (a, z, bulge) in [([1.0, 0.0], [0.0, 1.0], b), ([0.0, 1.0], [1.0, 0.0], -b)] {
        let Some(Mark::Arc { c, r, a0, a1, .. }) = Mark::arc_bulge(a, z, bulge, 0.3, CUT) else { panic!() };
        assert!(c[0].abs() < 1e-12 && c[1].abs() < 1e-12 && (r - 1.0).abs() < 1e-12);
        assert!(a0.abs() < 1e-9 && (a1 - 90.0).abs() < 1e-9, "{a0} {a1}");
    }
    assert!(Mark::arc_bulge([0.0, 0.0], [1.0, 0.0], 0.0, 0.3, CUT).is_none());
}

#[test]
fn dxf_pdf_and_svg_keep_the_arcs() {
    let s = sheet(outline(ring([50.0, 40.0], 10.0, 32)));
    let n = s.marks.len();
    let dxf = crate::dxf::write_string(&s.to_dxf());
    assert!(dxf.matches("\nARC\n").count() >= n, "{}", &dxf[..dxf.len().min(2000)]);
    let ps = s.to_pdf_sheet();
    assert_eq!(ps.items.iter().filter(|i| matches!(i, crate::pdf::Item::Arc { .. })).count(), n);
    assert!(s.to_pdf().is_ok());
    let svg = crate::svg::write(&ps, &crate::svg::Options::default()).unwrap();
    assert!(svg.matches(" A10 10 0 0 0 ").count() >= n, "{svg}");
}
