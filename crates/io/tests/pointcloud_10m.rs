// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Own test binary: the 10M-point run must not compete for CPU with the timed library tests.
use ddc_io::pointcloud::{Aabb, Octree};

/// 10 million synthetic scan points (four walls, floor, ceiling): octree build and a budgeted
/// node choice must stay usable. Debug build on CI; the timings go to the log.
#[test]
fn ten_million_points_build_and_select_in_time() {
    let n = 10_000_000usize;
    let mut s: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut rnd = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 40) as f32 / (1u64 << 24) as f32
    };
    let mut pts = Vec::with_capacity(n);
    for i in 0..n {
        let (a, b) = (rnd(), rnd());
        pts.push(match i % 6 {
            0 => [a * 30.0, 0.0, b * 3.0],
            1 => [a * 30.0, 20.0, b * 3.0],
            2 => [0.0, a * 20.0, b * 3.0],
            3 => [30.0, a * 20.0, b * 3.0],
            4 => [a * 30.0, b * 20.0, 0.0],
            _ => [a * 30.0, b * 20.0, 3.0],
        });
    }
    let t = std::time::Instant::now();
    let tree = Octree::build(&pts, 65_536);
    let build = t.elapsed();
    assert_eq!(tree.order.len(), n);
    let t = std::time::Instant::now();
    let sel = tree.select([15.0, 10.0, 1.6], 2_000_000, None);
    let pick = t.elapsed();
    let bx = Aabb {
        min: [0.0, 0.0, 1.0],
        max: [30.0, 20.0, 1.3],
    };
    let cut = tree.select_clipped(&pts, [15.0, 10.0, 1.6], 2_000_000, Some(&bx));
    let drawn = tree.visible(&cut, &pts, Some(&bx)).count();
    eprintln!(
        "pointcloud 10M: build {:.2} s, {} nodes; select {:.3} ms, {} nodes, {} points; clipped {} points",
        build.as_secs_f64(),
        tree.nodes.len(),
        pick.as_secs_f64() * 1e3,
        sel.nodes.len(),
        sel.points,
        cut.points
    );
    assert!(
        sel.points <= 2_000_000 && sel.points > 1_000_000,
        "{}",
        sel.points
    );
    // the budget goes to points inside the box: every charged point is drawn
    assert_eq!(drawn, cut.points);
    assert!(cut.points < sel.points, "{} of {}", cut.points, sel.points);
    assert!(pick.as_millis() < 200, "select {pick:?}");
    assert!(build.as_secs() < 240, "build {build:?}");
}
