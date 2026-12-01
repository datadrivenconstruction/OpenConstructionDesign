// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A placed door: edit its family in place (every door of the family and its opening follow),
//! and swap its type to a type of another door family.

use ddc_geom::component::gen::{door, DoorKind};
use ddc_model::{LayerSpec, Lod, Model, Swing, WallSpec};

struct Fx {
    m: Model,
    wall: i64,
    /// (opening, component) of two doors of the same type.
    d1: (i64, i64),
    d2: (i64, i64),
    single: i64,
}

fn fx() -> Fx {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let wt = m
        .add_wall_type("W200", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }])
        .unwrap();
    let wall = m
        .add_wall(&WallSpec {
            a: (0.0, 0.0),
            b: (8.0, 0.0),
            level,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: Some(0.0),
        })
        .unwrap();
    let f = m.load_family(&door(DoorKind::Single)).unwrap();
    let single = m.comp_type_id(f, "900 x 2100").unwrap().unwrap();
    let d1 = m.add_opening_component(wall, single, 2.0, Swing::default()).unwrap();
    let d2 = m.add_opening_component(wall, single, 5.5, Swing::default()).unwrap();
    Fx { m, wall, d1, d2, single }
}

/// Opening rows of the wall: (along, width, sill, height, kind).
fn openings(m: &Model, wall: i64) -> Vec<(f64, f64, f64, f64, String)> {
    let mut st = m
        .sql()
        .prepare("SELECT along, width, sill, height, kind FROM opening WHERE wall=?1 ORDER BY id")
        .unwrap();
    st.query_map([wall], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn wall_volume(m: &Model, wall: i64) -> f64 {
    m.sql()
        .query_row("SELECT SUM(volume) FROM wall_qty WHERE wall=?1", [wall], |r| r.get(0))
        .unwrap()
}

/// Triangle count and volume of the built door.
fn built(m: &Model, comp: i64) -> (usize, f64) {
    let (_, _, b) = m.component_built(comp, Lod::Medium).unwrap();
    (b.mesh.triangles.len(), b.volume)
}

fn family_of(m: &Model, comp: i64) -> i64 {
    let ct = m.component(comp).unwrap().ctype;
    m.sql().query_row("SELECT family FROM comp_type WHERE id=?1", [ct], |r| r.get(0)).unwrap()
}

fn def_of(m: &Model, family: i64) -> String {
    m.sql().query_row("SELECT def FROM comp_family WHERE id=?1", [family], |r| r.get(0)).unwrap()
}

#[test]
fn door_edit_in_place_reaches_every_door_and_keeps_the_cut() {
    let Fx { mut m, wall, d1, d2, .. } = fx();
    let fam = family_of(&m, d1.1);
    let (op0, vol0) = (openings(&m, wall), wall_volume(&m, wall));
    let (b1, b2, def0) = (built(&m, d1.1), built(&m, d2.1), def_of(&m, fam));
    let top = m.op_top().unwrap();

    // cancel path: delete a part, cancel, nothing changed
    let ses = m
        .family_edit_begin(d1.1)
        .unwrap_or_else(|e| panic!("begin on a placed door: {e}"));
    assert!(!ses.members.is_empty());
    let victim = ses.members.iter().find(|x| x.0 == "solid").copied().unwrap_or(ses.members[0]);
    match victim.0 {
        "solid" => m.delete_solid(victim.1).unwrap(),
        "mass" => m.delete_mass(victim.1).unwrap(),
        "mesh" => m.delete_mesh(victim.1).unwrap(),
        _ => m.delete_component(victim.1).unwrap(),
    }
    m.family_edit_cancel(&ses).unwrap();
    assert_eq!(m.op_top().unwrap(), top, "(d) cancel returns to the journal mark");
    assert_eq!(def_of(&m, fam), def0, "(d) definition unchanged");
    assert_eq!((built(&m, d1.1), built(&m, d2.1)), (b1, b2), "(d) doors unchanged");
    assert_eq!(openings(&m, wall), op0);

    // finish path
    let ses = m.family_edit_begin(d1.1).unwrap();
    match victim.0 {
        "solid" => m.delete_solid(victim.1).unwrap(),
        "mass" => m.delete_mass(victim.1).unwrap(),
        "mesh" => m.delete_mesh(victim.1).unwrap(),
        _ => m.delete_component(victim.1).unwrap(),
    }
    let mark = m.op_top().unwrap();
    m.family_edit_finish(&ses, &[]).unwrap();
    assert_eq!(m.op_top().unwrap(), mark + 1, "finishing is one undo step");
    let (a1, a2) = (built(&m, d1.1), built(&m, d2.1));
    assert_ne!(a1, b1, "(a) door 1 rebuilt with the change");
    assert_ne!(a2, b2, "(a) door 2 of the family follows the change");
    assert_eq!(openings(&m, wall), op0, "(b) openings keep their cut size");
    assert!((wall_volume(&m, wall) - vol0).abs() < 1e-9, "(b) wall holes unchanged");
    assert_eq!(m.opening_component(d1.0).unwrap(), Some(d1.1));
    assert_eq!(m.opening_component(d2.0).unwrap(), Some(d2.1));

    // one undo restores the original exactly
    m.undo().unwrap();
    assert_eq!(m.op_top().unwrap(), mark, "(c) one undo");
    assert_eq!(def_of(&m, fam), def0, "(c) definition restored");
    assert_eq!((built(&m, d1.1), built(&m, d2.1)), (b1, b2), "(c) both doors restored");
    assert_eq!(openings(&m, wall), op0);
    assert!((wall_volume(&m, wall) - vol0).abs() < 1e-9);
}

#[test]
fn door_type_swap_to_another_family_follows_the_new_type() {
    let Fx { mut m, wall, d1, d2, single, .. } = fx();
    let f2 = m.load_family(&door(DoorKind::Sliding)).unwrap();
    let big = m.comp_type_id(f2, "2400 x 2200").unwrap().unwrap();
    let (fam0, op0, vol0) = (family_of(&m, d1.1), openings(&m, wall), wall_volume(&m, wall));
    let (b1, b2) = (built(&m, d1.1), built(&m, d2.1));

    m.set_opening_component_type(d1.0, big).unwrap();
    assert_eq!(m.component(d1.1).unwrap().ctype, big);
    assert_ne!(family_of(&m, d1.1), fam0, "the instance is of the other family");
    assert_eq!(family_of(&m, d2.1), fam0, "the other door keeps its family");
    let o = openings(&m, wall);
    assert!((o[0].1 - 2.4).abs() < 1e-9 && (o[0].3 - 2.2).abs() < 1e-9, "cut follows Width/Height: {o:?}");
    assert_eq!(o[1], op0[1]);
    assert!(wall_volume(&m, wall) < vol0 - 0.6, "the hole grew by 0.68 m3");
    assert_ne!(built(&m, d1.1), b1);
    assert_eq!(built(&m, d2.1), b2);

    m.undo().unwrap();
    assert_eq!(m.component(d1.1).unwrap().ctype, single);
    assert_eq!(family_of(&m, d1.1), fam0);
    assert_eq!(openings(&m, wall), op0);
    assert!((wall_volume(&m, wall) - vol0).abs() < 1e-9);
    assert_eq!((built(&m, d1.1), built(&m, d2.1)), (b1, b2));
}
