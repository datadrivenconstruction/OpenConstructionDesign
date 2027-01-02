// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the program keeps of an element as a property of its own goes through IFC and back: the room
//! switch of a column, the tile grid of a ceiling.

use ddc_io::ifc::{export_ifc_with, import_ifc, IfcOptions, IfcSchema};
use ddc_model::{standard_member_type, CeilingGrid, CeilingSpec, ColumnSpec, LayerSpec, Model, RoomSpec, WallSpec};

const SCHEMAS: [IfcSchema; 2] = [IfcSchema::Ifc4, IfcSchema::Ifc2x3];

fn text(m: &Model, schema: IfcSchema) -> String {
    let opts = IfcOptions { schema, timestamp: Some("2026-01-01T00:00:00".into()), ..Default::default() };
    export_ifc_with(m, &opts).unwrap().0
}

fn read(text: &str) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, text.as_bytes()).unwrap();
    m
}

fn lay(material: &str, thickness: f64) -> LayerSpec {
    LayerSpec { material: material.into(), thickness }
}

fn level_with_room(m: &mut Model) -> i64 {
    let level = m.add_level("L1", 0.0).unwrap();
    let wall_type = m.add_wall_type("W", &[lay("Brick", 0.2)]).unwrap();
    let p = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    for i in 0..4 {
        let s = WallSpec { level, wall_type, a: p[i], b: p[(i + 1) % 4], base_offset: 0.0, height: 3.0, offset0: None };
        m.add_wall(&s).unwrap();
    }
    m.add_room(&RoomSpec { level, name: "Hall".into(), number: "1".into(), point: (3.0, 2.0), height: 3.0 }).unwrap();
    level
}

/// A room with a column that takes its section off it at x = 1.5 and one that does not at x = 4.5.
fn hall() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let level = level_with_room(&mut m);
    let (name, shape, material) = standard_member_type();
    let member_type = m.add_member_type(name, &shape, material).unwrap();
    let at = |x: f64| ColumnSpec {
        level,
        top_level: None,
        member_type,
        structural: true,
        at: (x, 1.0),
        base_offset: 0.0,
        top_offset: 3.0,
        rotation: 0.0,
        top_at: None,
    };
    m.add_room_columns(&[at(1.5)]).unwrap();
    m.add_column(&at(4.5)).unwrap();
    m
}

/// Column id and its switch, by place.
fn switches(m: &Model) -> Vec<(i64, bool)> {
    let mut st = m.sql().prepare("SELECT id FROM col ORDER BY x").unwrap();
    let ids: Vec<i64> = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    ids.into_iter().map(|id| (id, m.column_limits_rooms(id).unwrap())).collect()
}

fn on(m: &Model) -> Vec<bool> {
    switches(m).into_iter().map(|s| s.1).collect()
}

fn area(m: &Model) -> f64 {
    let id: i64 = m.sql().query_row("SELECT id FROM room", [], |r| r.get(0)).unwrap();
    m.room_quantities(id).unwrap().unwrap().area
}

fn no_changes(m: &Model) {
    let key = m.sources().unwrap().remove(0).source;
    let left = m.local_changes(&key, false).unwrap();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_column_that_limits_rooms_still_does_after_a_trip() {
    for schema in SCHEMAS {
        let m = hall();
        assert_eq!(on(&m), [true, false]);
        let t = text(&m, schema);
        let mut back = read(&t);
        assert_eq!(on(&back), [true, false], "{schema:?}");
        assert!((area(&back) - area(&m)).abs() < 1e-6, "{schema:?}: {} and {}", area(&back), area(&m));
        no_changes(&back);
        import_ifc(&mut back, t.as_bytes()).unwrap();
        assert_eq!(on(&back), [true, false], "{schema:?}: the same file again");
        assert!((area(&back) - area(&m)).abs() < 1e-6, "{schema:?}: the same file again");
        no_changes(&back);
    }
}

#[test]
fn a_room_switch_changed_here_stays_and_one_changed_in_the_file_comes() {
    let mut m = hall();
    let t = text(&m, IfcSchema::Ifc4);
    let mut back = read(&t);
    let first = switches(&back)[0].0;
    back.set_column_limits_rooms(first, false).unwrap();
    import_ifc(&mut back, t.as_bytes()).unwrap();
    assert_eq!(on(&back), [false, false], "switched off here");

    let mut other = read(&t);
    let second = switches(&m)[1].0;
    m.set_column_limits_rooms(second, true).unwrap();
    import_ifc(&mut other, text(&m, IfcSchema::Ifc4).as_bytes()).unwrap();
    assert_eq!(on(&other), [true, true], "switched on in the file");
    assert!((area(&other) - area(&m)).abs() < 1e-6);
}

#[test]
fn columns_of_a_file_without_the_switch_limit_no_room() {
    let mut m = hall();
    let first = switches(&m)[0].0;
    let with = area(&m);
    m.set_column_limits_rooms(first, false).unwrap();
    let t = text(&m, IfcSchema::Ifc4);
    let silent = t.replace("'DDC_Column'", "'Other'");
    let back = read(&silent);
    assert_eq!(on(&back), [false, false]);
    assert!(area(&back) > with + 0.01);
}

#[test]
fn the_tile_grid_of_a_ceiling_comes_back() {
    for schema in SCHEMAS {
        let mut m = Model::open(":memory:").unwrap();
        let level = level_with_room(&mut m);
        let slab_type = m.add_slab_type("Ceiling", &[lay("Mineral board", 0.02)]).unwrap();
        let outer = vec![(0.1, 0.1), (5.9, 0.1), (5.9, 3.9), (0.1, 3.9)];
        let id = m.add_ceiling(&CeilingSpec { level, slab_type, height: 2.7, outer, holes: vec![] }).unwrap();
        let grid = CeilingGrid { module: (0.6, 1.2), origin: (0.25, 0.4), angle: 30.0 };
        m.set_ceiling_grid(id, Some(&grid)).unwrap();
        let t = text(&m, schema);
        let mut back = read(&t);
        let there: i64 = back.sql().query_row("SELECT id FROM ceiling", [], |r| r.get(0)).unwrap();
        assert_eq!(back.ceiling_grid(there).unwrap(), Some(grid), "{schema:?}");
        let (a, b) = (m.ceiling_tiles(id).unwrap().unwrap(), back.ceiling_tiles(there).unwrap().unwrap());
        assert_eq!((a.full, a.cut), (b.full, b.cut), "{schema:?}");
        no_changes(&back);
        // another module set here stays when the file is read again
        let mine = CeilingGrid { module: (0.6, 0.6), ..grid };
        back.set_ceiling_grid(there, Some(&mine)).unwrap();
        import_ifc(&mut back, t.as_bytes()).unwrap();
        assert_eq!(back.ceiling_grid(there).unwrap(), Some(mine), "{schema:?}: changed here");
    }
}
