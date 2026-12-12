// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Open and save of a generated large model scale about linearly: a model 4x as big may take
//! well under 16x (quadratic) the time. The check is a ratio of the best of three runs, never an
//! absolute time, so a slow machine does not fail it.

use std::path::PathBuf;
use std::time::Duration;
use web_time::Instant;

use ddc_model::{LayerSpec, Model, OpeningSpec, Swing, WallSpec};

const SMALL: usize = 5_000;
const BIG: usize = 20_000;
/// Linear is 4, quadratic is 16; the cut sits between them with room for cache and disk noise.
const MAX_RATIO: f64 = 9.0;
/// A step faster than this is timer noise: the small side is not allowed below it.
const FLOOR: Duration = Duration::from_millis(3);
const REPEATS: usize = 3;

fn scratch(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("ddc_big_time_{}_{tag}.ddc", std::process::id()))
}

/// `walls` walls on one level, a door in every fifth and a window in every tenth.
fn generated(walls: usize) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L0", 0.0).unwrap();
    let wt = m.add_wall_type("W", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    let specs: Vec<WallSpec> = (0..walls)
        .map(|i| {
            let (x, y) = ((i % 200) as f64 * 5.0, (i / 200) as f64 * 5.0);
            WallSpec { a: (x, y), b: (x + 4.0, y), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None }
        })
        .collect();
    let ids = m.add_walls(&specs).unwrap();
    let mut ops = vec![];
    for (i, w) in ids.iter().enumerate() {
        if i % 5 == 0 {
            let o = OpeningSpec { along: 1.5, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
            ops.push((*w, o, Swing::default()));
        } else if i % 10 == 3 {
            let o = OpeningSpec { along: 2.0, width: 1.2, sill: 0.9, height: 1.2, kind: "window".into() };
            ops.push((*w, o, Swing::default()));
        }
    }
    m.add_openings_with(&ops).unwrap();
    m
}

fn best<F: FnMut()>(mut f: F) -> Duration {
    (0..REPEATS)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed()
        })
        .min()
        .unwrap()
}

/// (save, open) best times for a generated model of `walls` walls.
fn measure(walls: usize, tag: &str) -> (Duration, Duration) {
    let m = generated(walls);
    let path = scratch(tag);
    let save = best(|| {
        let _ = std::fs::remove_file(&path);
        m.save_project_to(&path, &mut |_, _| Ok(())).unwrap();
    });
    let open = best(|| {
        let o = Model::open(path.to_str().unwrap()).unwrap();
        drop(o);
    });
    let _ = std::fs::remove_file(&path);
    (save, open)
}

fn check(step: &str, small: Duration, big: Duration) {
    let ratio = big.as_secs_f64() / small.max(FLOOR).as_secs_f64();
    println!("BENCH {{\"test\":\"big_model_time\",\"step\":\"{step}\",\"small_ms\":{},\"big_ms\":{},\"ratio\":{ratio:.2}}}", small.as_millis(), big.as_millis());
    assert!(
        ratio < MAX_RATIO,
        "{step}: {SMALL} walls {small:?}, {BIG} walls {big:?}, ratio {ratio:.1} (linear 4, limit {MAX_RATIO})"
    );
}

#[test]
fn open_and_save_of_a_large_model_scale_linearly() {
    let (save_s, open_s) = measure(SMALL, "s");
    let (save_b, open_b) = measure(BIG, "b");
    check("save", save_s, save_b);
    check("open", open_s, open_b);
}
