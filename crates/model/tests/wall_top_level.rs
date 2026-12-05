// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Walls drawn up to the next level are bound to it: a level move re-heights them, an explicit
//! height becomes the top offset, and walls of another height stay unconnected.

use ddc_model::{ConstraintKind, Edit, LayerSpec, Model, WallSpec};

fn model() -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let t = m.add_wall_type("W", &[LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    (m, lv, t)
}

fn wall(m: &mut Model, lv: i64, t: i64, a: (f64, f64), b: (f64, f64)) -> i64 {
    m.add_wall(&WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None }).unwrap()
}

#[test]
fn drawn_walls_up_to_the_next_level_follow_it_and_others_keep_their_height() {
    let (mut m, l1, t) = model();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let l3 = m.add_level("L3", 6.0).unwrap();
    let spec = |level: i64, a: (f64, f64), b: (f64, f64), height: f64| WallSpec {
        a,
        b,
        level,
        base_offset: 0.0,
        height,
        wall_type: t,
        offset0: None,
    };
    let up = m
        .add_walls_bound(
            &[spec(l1, (0.0, 0.0), (4.0, 0.0), 3.0), spec(l1, (0.0, 2.0), (4.0, 2.0), 1.1)],
            &[],
        )
        .unwrap();
    let upper = m.add_arc_wall_bound(&spec(l2, (0.0, 0.0), (4.0, 0.0), 3.0), 0.0).unwrap();
    let free = wall(&mut m, l1, t, (0.0, 4.0), (4.0, 4.0));
    let h = |m: &Model, w: i64| -> f64 {
        m.sql().query_row("SELECT height FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap()
    };
    let tops = |m: &Model| -> Vec<(i64, i64)> {
        m.constraints()
            .unwrap()
            .into_iter()
            .filter(|(_, s)| s.kind == ConstraintKind::TopToLevel)
            .map(|(_, s)| (s.walls[0], s.walls[1]))
            .collect()
    };
    assert_eq!(tops(&m), vec![(up[0], l2), (upper, l3)], "a parapet and a plain add stay unconnected");
    m.update_level(l2, "L2", 3.3).unwrap();
    assert!((h(&m, up[0]) - 3.3).abs() < 1e-9, "no gap under the moved level");
    assert!((h(&m, upper) - 2.7).abs() < 1e-9, "the storey above still reaches L3");
    assert_eq!((h(&m, up[1]), h(&m, free)), (1.1, 3.0));
    m.undo().unwrap();
    assert_eq!((h(&m, up[0]), h(&m, upper)), (3.0, 3.0));
    // an explicit height becomes the top offset and survives the next level move
    let w = spec(l1, (0.0, 0.0), (4.0, 0.0), 2.8);
    m.apply_edits(&[Edit::Wall { id: up[0], spec: w, bulge: 0.0 }]).unwrap();
    m.update_level(l2, "L2", 3.5).unwrap();
    assert!((h(&m, up[0]) - 3.3).abs() < 1e-9, "offset -0.2 kept: {}", h(&m, up[0]));
    // undo of the add drops the rules with the walls
    m.undo().unwrap();
    m.undo().unwrap();
    m.undo().unwrap();
    m.undo().unwrap();
    assert_eq!(tops(&m), vec![(up[0], l2)]);
    m.undo().unwrap();
    assert!(tops(&m).is_empty());
}
