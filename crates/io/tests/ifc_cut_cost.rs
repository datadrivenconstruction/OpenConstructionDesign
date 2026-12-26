// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Time of the check of cuts on many joined walls and columns. Red on purpose, never merge.
use ddc_model::{ColumnSpec, LayerSpec, MemberShape, Model, WallSpec};
use std::time::Instant;

#[test]
fn cost_of_the_check_of_cuts() {
    let mut out = vec![];
    for n in [250usize, 500, 1000, 2000] {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let wall_type = m.add_wall_type("W", &[LayerSpec { material: "concrete".into(), thickness: 0.3 }]).unwrap();
        let member_type = m.add_member_type("C", &MemberShape::Rect { b: 0.4, h: 0.4 }, "concrete").unwrap();
        let at = |i: usize| ((i % 40) as f64 * 8.0, (i / 40) as f64 * 5.0);
        let walls: Vec<WallSpec> = (0..n)
            .map(|i| at(i))
            .map(|(x, y)| WallSpec { a: (x, y), b: (x + 6.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
            .collect();
        let cols: Vec<ColumnSpec> = (0..n)
            .map(|i| at(i))
            .map(|(x, y)| ColumnSpec {
                level,
                top_level: None,
                member_type,
                structural: true,
                at: (x + 3.0, y),
                base_offset: 0.0,
                top_offset: 3.0,
                rotation: 0.0,
                top_at: None,
            })
            .collect();
        let w = m.add_walls(&walls).unwrap();
        let c = m.add_columns(&cols).unwrap();
        for (w, c) in w.iter().zip(&c).skip(1) {
            m.sql().execute("INSERT INTO geom_join(winner_kind,winner,loser_kind,loser) VALUES ('col',?1,'wall',?2)", [c, w]).unwrap();
        }
        let mut t = Instant::now();
        let mut lap = || {
            let s = t.elapsed().as_secs_f64();
            t = Instant::now();
            s
        };
        lap();
        m.join_geometry(("col", c[0]), ("wall", w[0])).unwrap();
        let join = lap();
        let named = m.cut_by_joins().unwrap().len();
        let kept = lap();
        m.sql().execute("DELETE FROM join_cache WHERE kind<>'levels'", []).unwrap();
        lap();
        let again = m.cut_by_joins().unwrap().len();
        let bare = lap();
        ddc_io::ifc::export_ifc_with_warnings(&m).unwrap();
        let export = lap();
        out.push(format!("COST n {n} | first quantities {join:.3} s | check, shares kept {kept:.3} s | check, no shares {bare:.3} s | export with the check {export:.3} s | named {named} {again}"));
    }
    panic!("\n{}", out.join("\n"));
}
