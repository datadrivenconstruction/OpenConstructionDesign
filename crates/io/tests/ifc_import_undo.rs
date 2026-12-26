// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One undo takes an import back whole, the first of a file and the one of its changed version.

use ddc_io::ifc::{export_ifc, import_ifc};
use ddc_model::{
    LayerSpec, MepDomain, MepSection, MepShape, Model, OpeningSpec, RoomSpec, RunSpec, SystemKind, WallSpec, ZoneSpec,
};
use rusqlite::types::Value;

const LINKS: &str = "SELECT source, guid, kind, ref FROM ext_ref";

fn rows(m: &Model, queries: &[&str]) -> Vec<String> {
    let mut out = vec![];
    for q in queries {
        let mut st = m.sql().prepare(q).unwrap();
        let n = st.column_count();
        let v = st.query_map([], |r| (0..n).map(|i| r.get::<_, Value>(i)).collect::<Result<Vec<_>, _>>()).unwrap();
        out.extend(v.map(|r| format!("{q}: {:?}", r.unwrap())));
    }
    out.sort();
    out
}

/// Two rooms side by side and a level to put things on.
fn house() -> (Model, i64, Vec<i64>) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let wall_type = m.add_wall_type("W", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    let ends = [
        ((0.0, 0.0), (8.0, 0.0)),
        ((8.0, 0.0), (8.0, 4.0)),
        ((8.0, 4.0), (0.0, 4.0)),
        ((0.0, 4.0), (0.0, 0.0)),
        ((4.0, 0.0), (4.0, 4.0)),
    ];
    let walls = ends
        .iter()
        .map(|&(a, b)| {
            m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap()
        })
        .collect();
    (m, level, walls)
}

/// Reads `first`, then `second`, and takes both imports back.
fn both_imports_undone(first: &str, second: &str, queries: &[&str]) {
    let mut m = Model::open(":memory:").unwrap();
    let empty = rows(&m, queries);
    import_ifc(&mut m, first.as_bytes()).unwrap();
    let read = rows(&m, queries);
    for q in queries {
        assert!(read.iter().any(|r| r.starts_with(q)), "the first file fills: {q}");
    }
    import_ifc(&mut m, second.as_bytes()).unwrap();
    assert_ne!(rows(&m, queries), read, "the second file changes them");
    m.undo().unwrap();
    assert_eq!(rows(&m, queries), read, "the second import undone");
    m.undo().unwrap();
    assert_eq!(rows(&m, queries), empty, "the first import undone");
}

#[test]
fn undo_of_an_import_brings_the_system_and_its_link_back() {
    let (mut p, level, _) = house();
    let sys = p.add_mep_system("CW-1", SystemKind::ColdWater).unwrap();
    let pipe = MepSection::new(MepDomain::Pipe, MepShape::Round { d: 0.025 });
    p.add_mep_run(&RunSpec::new(sys, level, pipe, vec![(1.0, 1.0, 2.5), (3.0, 1.0, 2.5)])).unwrap();
    let first = export_ifc(&p).unwrap();
    p.sql().execute("UPDATE mep_system SET name='CW-2' WHERE id=?1", [sys]).unwrap();
    let second = export_ifc(&p).unwrap();
    both_imports_undone(&first, &second, &["SELECT id, name, kind FROM mep_system", "SELECT id, system FROM mep_run", LINKS]);
}

#[test]
fn undo_of_an_import_brings_the_zone_and_its_rooms_back() {
    let (mut p, level, _) = house();
    let [a, b] = [("A", 2.0), ("B", 6.0)].map(|(name, x)| {
        p.add_room(&RoomSpec { level, name: name.into(), number: name.into(), point: (x, 2.0), height: 2.7 }).unwrap()
    });
    let zone = p.add_zone(&ZoneSpec { name: "Fire 1".into(), rooms: vec![a] }).unwrap();
    let first = export_ifc(&p).unwrap();
    p.update_zone(zone, &ZoneSpec { name: "Fire 2".into(), rooms: vec![b] }).unwrap();
    let second = export_ifc(&p).unwrap();
    both_imports_undone(&first, &second, &["SELECT id, name FROM zone", "SELECT room, zone FROM zone_room", LINKS]);
}

#[test]
fn undo_of_an_import_brings_the_door_and_window_links_back() {
    let (mut p, _, walls) = house();
    for (wall, kind, sill, height) in [(walls[0], "door", 0.0, 2.1), (walls[2], "window", 0.9, 1.2)] {
        p.add_opening(wall, &OpeningSpec { along: 1.0, width: 0.9, sill, height, kind: kind.into() }).unwrap();
    }
    let first = export_ifc(&p).unwrap();
    p.sql().execute("UPDATE opening SET width=1.1", []).unwrap();
    let second = export_ifc(&p).unwrap();
    let fills = "SELECT guid, ref FROM ext_ref WHERE kind='opening_fill'";
    both_imports_undone(&first, &second, &["SELECT id, wall, along, width FROM opening", fills, LINKS]);
}
