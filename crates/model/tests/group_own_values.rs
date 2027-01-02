// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A group edit carries only the edited values: a sill set in one instance stays.

use ddc_model::{LayerSpec, Model, OpeningSpec, WallSpec};

fn value(m: &Model, sql: &str, id: i64) -> f64 {
    m.sql().query_row(sql, [id], |r| r.get(0)).unwrap()
}

fn member(m: &Model, inst: i64, kind: &str) -> i64 {
    m.group_members(inst).unwrap().iter().find(|x| x.0 == kind).unwrap().1
}

#[test]
fn a_sill_of_its_own_survives_an_edit_of_something_else() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let layer = LayerSpec {
        material: "Concrete".into(),
        thickness: 0.2,
    };
    let wall_type = m.add_wall_type("W", &[layer]).unwrap();
    let wall = m
        .add_wall(&WallSpec {
            a: (0.0, 0.0),
            b: (6.0, 0.0),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: None,
        })
        .unwrap();
    let window = m
        .add_opening(
            wall,
            &OpeningSpec {
                along: 2.0,
                width: 1.2,
                sill: 0.9,
                height: 1.4,
                kind: "window".into(),
            },
        )
        .unwrap();
    let (group, first) = m.group_create("Bay", &[("wall", wall), ("opening", window)]).unwrap();
    let second = m.group_place(group, level, 3.0, 8.0).unwrap();
    let (w2, o2) = (member(&m, second, "wall"), member(&m, second, "opening"));
    let set = |m: &Model, sql: &str| m.sql().execute(sql, []).unwrap();
    set(&m, &format!("UPDATE opening SET sill=0.5 WHERE id={o2}"));
    set(&m, &format!("UPDATE wall SET height=3.4 WHERE id={wall}"));
    m.group_finish_edit(first, &[], &[]).unwrap();
    assert_eq!(value(&m, "SELECT height FROM wall WHERE id=?1", w2), 3.4);
    assert_eq!(value(&m, "SELECT sill FROM opening WHERE id=?1", o2), 0.5);
    set(&m, &format!("UPDATE opening SET sill=1.1 WHERE id={window}"));
    m.group_finish_edit(first, &[], &[]).unwrap();
    assert_eq!(value(&m, "SELECT sill FROM opening WHERE id=?1", o2), 1.1);
}
