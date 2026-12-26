// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe, not for merge: time of moving one wall and all walls of a level of 1,200.

use ddc_model::{LayerSpec, Model, Target, WallSpec};
use std::time::Instant;

type Seg = ((f64, f64), (f64, f64));

/// `n` pairs of walls, 8 m apart.
fn pairs(n: usize, cross: bool) -> Vec<Seg> {
    let mut out = vec![];
    for i in 0..n {
        let (x, y) = (8.0 * (i % 30) as f64, 8.0 * (i / 30) as f64);
        let dx = if cross { 2.0 } else { 5.0 };
        out.push(((x, y), (x + 4.0, y)));
        out.push(((x + dx, y - 2.0), (x + dx, y + 2.0)));
    }
    out
}

/// 60 grids of 10 by 10 walls, each wall crosses 10.
fn grids() -> Vec<Seg> {
    let mut out = vec![];
    for g in 0..60 {
        let (x, y) = (40.0 * (g % 10) as f64, 40.0 * (g / 10) as f64);
        for i in 0..10 {
            let d = 3.0 * i as f64;
            out.push(((x, y + d), (x + 30.0, y + d)));
            out.push(((x + 1.5 + d, y - 1.5), (x + 1.5 + d, y + 28.5)));
        }
    }
    out
}

fn times(m: &mut Model, ts: &[Target], n: usize) -> Vec<f64> {
    let mut out: Vec<f64> = (0..n)
        .map(|_| {
            let t = Instant::now();
            m.move_elements(ts, (0.05, 0.0)).unwrap();
            let d = t.elapsed().as_secs_f64() * 1e3;
            m.undo().unwrap();
            d
        })
        .collect();
    out.sort_by(f64::total_cmp);
    out
}

#[test]
fn moving_one_wall_and_all_walls() {
    for (name, segs) in [("no cross", pairs(600, false)), ("600 crosses", pairs(600, true)), ("grids, 6000 crosses", grids())] {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L0", 0.0).unwrap();
        let layers = [("Plaster", 0.02), ("Brick", 0.2), ("Plaster", 0.02)];
        let layers = layers.map(|(n, t)| LayerSpec { material: n.into(), thickness: t });
        let wall_type = m.add_wall_type("W", &layers).unwrap();
        let t = Instant::now();
        let ids: Vec<i64> = segs
            .iter()
            .map(|&(a, b)| m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap())
            .collect();
        let made = t.elapsed().as_secs_f64() * 1e3;
        let all: Vec<Target> = ids.iter().map(|&i| Target::Wall(i)).collect();
        let one = times(&mut m, &all[601..602], 21);
        let every = times(&mut m, &all, 7);
        println!(
            "TIME {name}, {} walls: made {made:.0} ms; one {:.2} ms ({:.2} to {:.2}); all {:.1} ms ({:.1} to {:.1})",
            ids.len(), one[10], one[0], one[20], every[3], every[0], every[6]
        );
    }
}
