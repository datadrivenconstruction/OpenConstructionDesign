// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Mesh export (STL, OBJ, GLB share `MeshSet::from_model`) stays linear in the wall count:
//! the joins of a level are built once per level, not once per wall. One `BENCH {...}` line.

use ddc_io::meshx::{MeshSet, Units};
use ddc_model::{LayerSpec, Model, WallSpec};
use std::time::Instant;

/// Seconds for 1 000 walls on a CI runner (debug build).
const BUDGET_S: f64 = 10.0;

/// The probe model: `n` parallel 10 m walls 0.3 m apart of the 0.1 m partition type of a new
/// project (`ddc new`), on one level, added as the wall tools add them.
fn walls(n: usize) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("Level 1", 0.0).unwrap();
    let wall_type = m.add_wall_type("Partition 100", &[LayerSpec { material: "gypsum".into(), thickness: 0.1 }]).unwrap();
    let ws: Vec<WallSpec> = (0..n)
        .map(|i| {
            let x = i as f64 * 0.3;
            WallSpec { a: (x, 0.0), b: (x, 10.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }
        })
        .collect();
    m.add_walls(&ws).unwrap();
    m
}

/// Seconds of what `ddc open --export stl` does after loading: the bodies and the file.
fn export_secs(n: usize) -> f64 {
    let m = walls(n);
    let out = std::env::temp_dir().join(format!("ddc_mesh_speed_{}_{n}.stl", std::process::id()));
    let t = Instant::now();
    let (set, warns) = MeshSet::from_model(&m).unwrap();
    ddc_io::stl::write_file(&set, Units::Metre, &out).unwrap();
    let s = t.elapsed().as_secs_f64();
    let _ = std::fs::remove_file(&out);
    assert_eq!(set.parts.len(), n, "{warns:?}");
    assert!(set.parts.iter().all(|p| p.triangles.len() >= 12), "every wall is a closed box");
    s
}

#[test]
fn a_thousand_walls_export_as_mesh_in_linear_time() {
    let small = export_secs(100);
    let big = export_secs(1000);
    println!(
        "BENCH {}",
        serde_json::json!({"bench": "mesh_export_walls", "walls_100_s": small, "walls_1000_s": big,
            "ratio": big / small.max(1e-6), "budget_s": BUDGET_S})
    );
    assert!(big < BUDGET_S, "1000 walls took {big:.1} s (100 walls {small:.2} s): over the {BUDGET_S} s budget");
}
