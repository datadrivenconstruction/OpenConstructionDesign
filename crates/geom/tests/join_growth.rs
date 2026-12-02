// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Auto-join of many walls with stacked slabs: coplanar faces and offsets near the tolerance.
//! Each slab join must take about the same time and add only a bounded number of faces.

use ddc_geom::csg::{Body, BoolOp};
use ddc_geom::csg_check::routed_boolean;
use ddc_geom::mass::extrude;
use ddc_geom::{v2, Tol};
use std::time::Instant;

const TOL: Tol = Tol {
    length: 1e-6,
    angle: 1e-9,
};

fn wall(x0: f64, y0: f64, x1: f64, y1: f64, z0: f64, h: f64) -> Body {
    let (c, s) = (0.3f64.cos(), 0.3f64.sin());
    let r = |x: f64, y: f64| v2(x * c - y * s, x * s + y * c);
    extrude(&[r(x0, y0), r(x1, y0), r(x1, y1), r(x0, y1)], z0, h)
}

#[test]
fn walls_slabs_join_stays_bounded() {
    let mut walls = Body::default();
    for i in 0..24 {
        let (x, e) = (i as f64, i as f64 * 3e-7);
        walls = walls.union(&wall(x + e, 0.0, x + 0.2 + e, 10.0, 0.0, 3.0 + e), TOL);
        walls = walls.union(&wall(0.0, x - e, 12.0, x + 0.2 - e, 0.0, 3.0), TOL);
    }
    let base = walls.polys.len();
    let mut out = walls;
    let (mut prev, mut worst) = (out.polys.len(), 0usize);
    let t = Instant::now();
    for lvl in 0..12 {
        let z = lvl as f64 * 3.0 + 2.8 + 1e-7 * lvl as f64;
        let slab = wall(-0.1, -0.1, 12.1, 10.1, z, 0.2);
        out = routed_boolean(&out, &slab, BoolOp::Subtract, TOL).0;
        out = routed_boolean(&out, &slab, BoolOp::Union, TOL).0;
        worst = worst.max(out.polys.len().saturating_sub(prev));
        prev = out.polys.len();
    }
    let el = t.elapsed();
    assert!(
        worst <= base / 2,
        "a slab join added {worst} faces to {base}"
    );
    assert!(el.as_secs_f64() < 30.0, "24 slab joins took {el:?}");
}
