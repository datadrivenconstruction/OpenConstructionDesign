// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Time of the check of cuts on one slab with many elements that only stand on it. Red on
//! purpose, never merge.
use ddc_model::{ColumnSpec, LayerSpec, MemberShape, Model, SlabSpec, WallSpec};
use std::time::Instant;

#[test]
fn cost_of_the_check_of_touching_elements() {
    let mut out = vec![];
    for n in [125usize, 250, 500, 1000] {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let lay = |t: f64| [LayerSpec { material: "concrete".into(), thickness: t }];
        let wall_type = m.add_wall_type("W", &lay(0.3)).unwrap();
        let slab_type = m.add_slab_type("S", &lay(0.2)).unwrap();
        let member_type = m.add_member_type("C", &MemberShape::Rect { b: 0.4, h: 0.4 }, "concrete").unwrap();
        let outer = vec![(-1.0, -1.0), (330.0, -1.0), (330.0, 140.0), (-1.0, 140.0)];
        let s = m.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer, holes: vec![] }).unwrap();
        let at = |i: usize| ((i % 40) as f64 * 8.0, (i / 40) as f64 * 5.0);
        let walls: Vec<WallSpec> = (0..n / 2)
            .map(|i| at(i))
            .map(|(x, y)| WallSpec { a: (x, y), b: (x + 6.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
            .collect();
        let cols: Vec<ColumnSpec> = (0..n - n / 2)
            .map(|i| at(i))
            .map(|(x, y)| ColumnSpec {
                level,
                top_level: None,
                member_type,
                structural: true,
                at: (x + 3.0, y + 2.5),
                base_offset: 0.0,
                top_offset: 3.0,
                rotation: 0.0,
                top_at: None,
            })
            .collect();
        let w = m.add_walls(&walls).unwrap();
        let c = m.add_columns(&cols).unwrap();
        for (k, i) in w.iter().map(|i| ("wall", i)).chain(c.iter().map(|i| ("col", i))) {
            m.sql().execute("INSERT INTO geom_join(winner_kind,winner,loser_kind,loser) VALUES (?1,?2,'slab',?3)", (k, i, s)).unwrap();
        }
        let t = Instant::now();
        let named = m.cut_by_joins().unwrap().len();
        out.push(format!("COST n {n} on one slab | check {:.3} s | named {named}", t.elapsed().as_secs_f64()));
    }
    panic!("\n{}", out.join("\n"));
}
