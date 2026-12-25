// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe, not for merge: fails on purpose and prints a hash of every exported file.

use ddc_io::ifc::{export_ifc_with, IfcOptions, IfcSchema};
use ddc_model::{LayerSpec, Model, OpeningSpec, RoofKind, RoofSpec, WallSpec};

fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

/// The text with every random id replaced by the number of its first use.
fn plain(t: &str) -> String {
    let mut seen = std::collections::HashMap::new();
    t.split('\'')
        .map(|s| {
            let id = s.len() == 22 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$');
            let n = seen.len();
            if id { format!("id{}", seen.entry(s.to_owned()).or_insert(n)) } else { s.to_owned() }
        })
        .collect::<Vec<_>>()
        .join("'")
}

/// Straight and arc walls of one and three layers, with openings, hand tops and a node of three.
fn model(layers: usize, roof: bool) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
    let all = [layer("Brick", 0.24), layer("Mineral wool", 0.12), layer("Plaster", 0.02)];
    let wall_type = m.add_wall_type("W", &all[..layers]).unwrap();
    let spec = |a, b| WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let ids = m
        .add_walls(&[
            spec((0.0, 0.0), (10.0, 0.0)),
            spec((10.0, 0.0), (10.0, 8.0)),
            spec((10.0, 8.0), (0.0, 8.0)),
            spec((0.0, 8.0), (0.0, 0.0)),
            spec((5.0, 4.0), (8.0, 4.0)),
            spec((5.0, 4.0), (3.0, 6.0)),
            spec((5.0, 4.0), (3.0, 2.0)),
        ])
        .unwrap();
    let arc = m.add_arc_wall(&spec((20.0, 0.0), (26.0, 0.0)), 0.3).unwrap();
    let tall = m.add_arc_wall(&spec((20.0, 10.0), (26.0, 10.0)), -0.2).unwrap();
    let len = m.wall_length(tall).unwrap();
    m.set_wall_top_profile(tall, Some(&[(0.0, 2.5), (len / 2.0, 4.0), (len, 2.5)])).unwrap();
    for w in [ids[0], arc] {
        let o = OpeningSpec { along: 2.0, width: 1.0, sill: 0.9, height: 1.2, kind: "window".into() };
        m.add_opening(w, &o).unwrap();
    }
    if roof {
        let slab_type = m.add_slab_type("Roof", &[layer("Tiles", 0.05), layer("Rafters", 0.15)]).unwrap();
        let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
        let kind = RoofKind::Footprint { ring, slopes: vec![Some(30.0); 4], mansard: None };
        m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.4, fascia: 0.0, kind }).unwrap();
    }
    m
}

#[test]
fn print_the_hash_of_every_file() {
    let mut out = String::new();
    for roof in [false, true] {
        for layers in 1..=3 {
            for schema in [IfcSchema::Ifc2x3, IfcSchema::default()] {
                let opts = IfcOptions { schema, timestamp: Some("2026-01-01T00:00:00".into()), ..Default::default() };
                let (t, _) = export_ifc_with(&model(layers, roof), &opts).unwrap();
                let t = plain(&t);
                let (u, _) = export_ifc_with(&model(layers, roof), &opts).unwrap();
                let u = plain(&u);
                out += &format!("HASH roof={roof} layers={layers} {:?} {:016x} bytes={} repeat={}\n", opts.schema, hash(&t), t.len(), t == u);
            }
        }
    }
    panic!("\n{out}");
}
