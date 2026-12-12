// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A synthetic model of 10 000 walls and 2 000 doors, built in memory, is saved to the native
//! format and opened again. The times are printed as one `BENCH {...}` line; the bound is a budget
//! for the whole round trip, not a tight race.

use std::path::PathBuf;
use std::time::Instant;

use ddc_model::{LayerSpec, Model, OpeningSpec, Swing, WallSpec};

const WALLS: usize = 10_000;
const DOORS: usize = 2_000;
/// Budget for save + open together, in milliseconds: about 3x the slower CI machine (Windows,
/// debug build) measured at 415 ms; a guard against a quadratic pass, not a tight race.
const BUDGET_MS: u128 = 1_250;

fn scratch(tag: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("ddc_big_io_{}_{tag}.ddc", std::process::id()));
    p
}

#[test]
fn big_model_save_and_open_stay_within_the_budget() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    let wt = m
        .add_wall_type("W", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }])
        .unwrap();
    let t = Instant::now();
    let specs: Vec<WallSpec> = (0..WALLS)
        .map(|i| {
            let (x, y) = ((i % 100) as f64 * 5.0, (i / 100) as f64 * 5.0);
            WallSpec { a: (x, y), b: (x + 4.0, y), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None }
        })
        .collect();
    let walls = m.add_walls(&specs).unwrap();
    let doors: Vec<(i64, OpeningSpec, Swing)> = (0..DOORS)
        .map(|i| {
            let o = OpeningSpec { along: 1.5, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
            (walls[i * (WALLS / DOORS)], o, Swing::default())
        })
        .collect();
    m.add_openings_with(&doors).unwrap();
    let build_ms = t.elapsed().as_millis();

    let path = scratch("a");
    let (mut steps, mut last) = (0u32, (0u64, 0u64));
    let t = Instant::now();
    m.save_project_to(&path, &mut |done, total| {
        steps += 1;
        last = (done, total);
        Ok(())
    })
    .unwrap();
    let save_ms = t.elapsed().as_millis();
    let bytes = std::fs::metadata(&path).unwrap().len();

    let t = Instant::now();
    let opened = Model::open(path.to_str().unwrap()).unwrap();
    let open_ms = t.elapsed().as_millis();
    drop(opened);
    let _ = std::fs::remove_file(&path);

    println!(
        "BENCH {{\"test\":\"big_model_io\",\"walls\":{WALLS},\"doors\":{DOORS},\"build_ms\":{build_ms},\"save_ms\":{save_ms},\"open_ms\":{open_ms},\"bytes\":{bytes},\"save_steps\":{steps},\"os\":\"{}\"}}",
        std::env::consts::OS
    );
    assert!(steps > 0 && last.0 <= last.1, "save reports its progress");
    assert!(save_ms + open_ms < BUDGET_MS, "build {build_ms} ms, save {save_ms} ms + open {open_ms} ms over the {BUDGET_MS} ms budget");
}
