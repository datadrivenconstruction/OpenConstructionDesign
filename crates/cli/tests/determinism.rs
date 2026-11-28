// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Same script, same bodies: the repository examples are built twice in one process and the
//! body hashes must match; the small one is also pinned to a stored hash.
//! A pinned hash changed on purpose: run with `--nocapture`, copy the printed value here.

use std::path::Path;

use ddc_io::meshx::MeshSet;
use ddc_model::Model;
use ddc_ops::{Cat, Ref};
use ddc_script::{GeoScript, RunOpts, Sandbox};

/// Vertices on a 1 micrometre grid, triangles rotated to start at their smallest vertex
/// (winding kept) and sorted, parts sorted by key. Stable across runs and index order.
fn body_hash(m: &Model) -> u64 {
    let (set, _) = MeshSet::from_model(m).unwrap();
    let q = |p: [f64; 3]| p.map(|c| (c * 1e6).round() as i64);
    let mut parts: Vec<_> = set.parts.iter().collect();
    parts.sort_by(|a, b| a.key.cmp(&b.key));
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h = (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for p in parts {
        eat(p.key.as_bytes());
        eat(p.category.as_bytes());
        let mut tris: Vec<[[i64; 3]; 3]> = p
            .triangles
            .iter()
            .map(|t| {
                let v = t.map(|i| q(p.positions[i as usize]));
                let k = (0..3).min_by_key(|&k| v[k]).unwrap();
                [v[k], v[(k + 1) % 3], v[(k + 2) % 3]]
            })
            .collect();
        tris.sort();
        for t in tris.iter().flatten().flatten() {
            eat(&t.to_le_bytes());
        }
    }
    h
}

fn build(example: &str) -> u64 {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(example);
    let text = std::fs::read_to_string(&path).unwrap();
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("Level 1", 0.0).unwrap();
    let opts = RunOpts::new(Ref::id(Cat::Level, level), serde_json::json!({}));
    let run = Sandbox
        .run(&text, &opts)
        .unwrap_or_else(|e| panic!("{example}: {e}"));
    m.apply_envelope(&run.env)
        .unwrap_or_else(|e| panic!("{example}: {e}"));
    let set = MeshSet::from_model(&m).unwrap().0;
    assert!(set.triangle_count() > 0, "{example} made no bodies");
    body_hash(&m)
}

#[test]
fn examples_build_the_same_bodies_twice() {
    for ex in ["small_house.lua", "lattice_tower.lua"] {
        assert_eq!(build(ex), build(ex), "{ex}");
    }
}

#[test]
fn small_house_bodies_match_the_stored_hash() {
    let h = build("small_house.lua");
    println!("small_house body hash: {h:#018x}");
    assert_eq!(
        h, 0xbcdb_11de_9705_6222,
        "bodies of examples/small_house.lua changed"
    );
}
