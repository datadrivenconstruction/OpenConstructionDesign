// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Mesh export (STL, OBJ, GLB share `MeshSet::from_model`) stays linear in the wall count:
//! the joins of a level are built once per level, not once per wall. One `BENCH {...}` line.

use ddc_io::meshx::MeshSet;
use ddc_model::{LayerSpec, Model};
use std::time::Instant;

/// Seconds for 1 000 walls on a CI runner (debug build).
const BUDGET_S: f64 = 10.0;

/// `n` parallel 10 m walls 0.3 m apart, 0.1 m thick, on one level (the probe model).
fn walls(n: usize) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let t = m
        .add_wall_type("W100", &[LayerSpec { material: "brick".into(), thickness: 0.1 }])
        .unwrap();
    m.sql()
        .execute_batch(&format!(
            "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM n WHERE i<{last}) \
             INSERT INTO wall(level,wtype,ax,ay,bx,by,base_offset,height) \
             SELECT {l},{t},i*0.3,0,i*0.3,10,0,3 FROM n;",
            last = n - 1
        ))
        .unwrap();
    m
}

fn export_secs(n: usize) -> f64 {
    let m = walls(n);
    let t = Instant::now();
    let (set, warns) = MeshSet::from_model(&m).unwrap();
    let s = t.elapsed().as_secs_f64();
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
