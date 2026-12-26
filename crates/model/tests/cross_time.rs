// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe, not for merge: time of adding a wall among 400 others.

use ddc_model::{LayerSpec, Model, WallSpec};
use std::time::Instant;

type Seg = ((f64, f64), (f64, f64));

fn grid() -> Vec<Seg> {
    let along = (0..20).map(|i| ((0.0, 3.0 * i as f64), (60.0, 3.0 * i as f64)));
    along.chain((0..20).map(|i| ((1.5 + 3.0 * i as f64, -1.5), (1.5 + 3.0 * i as f64, 58.5)))).collect()
}

fn single(cross: bool) -> Vec<Seg> {
    let mut out = vec![];
    for i in 0..200 {
        let (x, y) = (8.0 * (i % 20) as f64, 8.0 * (i / 20) as f64);
        let dx = if cross { 2.0 } else { 5.0 };
        out.push(((x, y), (x + 4.0, y)));
        out.push(((x + dx, y - 2.0), (x + dx, y + 2.0)));
    }
    out
}

#[test]
fn adding_a_wall_among_many() {
    for (name, segs, last) in [
        ("grid of 40, each crosses 20", grid(), ((0.0, 28.5), (60.0, 28.5))),
        ("200 crosses", single(true), ((41.0, 38.0), (41.0, 42.0))),
        ("400 walls, no cross", single(false), ((41.0, 41.0), (41.0, 43.0))),
    ] {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L0", 0.0).unwrap();
        let layers = [("Plaster", 0.02), ("Brick", 0.2), ("Plaster", 0.02)];
        let layers = layers.map(|(n, t)| LayerSpec { material: n.into(), thickness: t });
        let wall_type = m.add_wall_type("W", &layers).unwrap();
        let spec = |(a, b): Seg| WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        let t = Instant::now();
        for s in &segs {
            m.add_wall(&spec(*s)).unwrap();
        }
        let all = t.elapsed().as_secs_f64() * 1e3;
        let mut one: Vec<f64> = (0..21)
            .map(|_| {
                let t = Instant::now();
                m.add_wall(&spec(last)).unwrap();
                let d = t.elapsed().as_secs_f64() * 1e3;
                m.undo().unwrap();
                d
            })
            .collect();
        one.sort_by(f64::total_cmp);
        println!("TIME {name}: all {all:.1} ms, one more {:.2} ms (min {:.2}, max {:.2})", one[10], one[0], one[20]);
    }
}
