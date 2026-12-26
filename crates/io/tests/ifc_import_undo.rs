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

/// Three rooms side by side and a level to put things on.
fn house() -> (Model, i64, Vec<i64>) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let wall_type = m.add_wall_type("W", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    let ends = [
        ((0.0, 0.0), (12.0, 0.0)),
        ((12.0, 0.0), (12.0, 4.0)),
        ((12.0, 4.0), (0.0, 4.0)),
        ((0.0, 4.0), (0.0, 0.0)),
        ((4.0, 0.0), (4.0, 4.0)),
        ((8.0, 0.0), (8.0, 4.0)),
    ];
    let walls = ends
        .iter()
        .map(|&(a, b)| {
            m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap()
        })
        .collect();
    (m, level, walls)
}

/// Reads `first`, then `second`, and takes both imports back. Redo reads the file again.
fn both_imports_undone(first: &str, second: &str, queries: &[&str]) {
    let mut m = Model::open(":memory:").unwrap();
    let empty = rows(&m, queries);
    import_ifc(&mut m, first.as_bytes()).unwrap();
    let read = rows(&m, queries);
    for q in queries {
        assert!(read.iter().any(|r| r.starts_with(q)), "the first file fills: {q}");
    }
    import_ifc(&mut m, second.as_bytes()).unwrap();
    let changed = rows(&m, queries);
    assert_ne!(changed, read, "the second file changes them");
    m.undo().unwrap();
    assert_eq!(rows(&m, queries), read, "the second import undone");
    import_ifc(&mut m, second.as_bytes()).unwrap();
    assert_eq!(rows(&m, queries), changed, "the second import redone");
    m.undo().unwrap();
    assert_eq!(rows(&m, queries), read, "and undone again");
    m.undo().unwrap();
    assert_eq!(rows(&m, queries), empty, "the first import undone");
    import_ifc(&mut m, first.as_bytes()).unwrap();
    assert_eq!(rows(&m, queries), read, "the first import redone");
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

const ZONES: [&str; 3] = ["SELECT id, name FROM zone", "SELECT room, zone FROM zone_room", LINKS];

fn zone(name: &str, rooms: &[i64]) -> ZoneSpec {
    ZoneSpec { name: name.into(), rooms: rooms.to_vec() }
}

/// The file with room A in the zone, and with the zone renamed and moved to room B.
fn zone_files() -> (String, String) {
    let (mut p, level, _) = house();
    let [a, b, _] = [("A", 2.0), ("B", 6.0), ("C", 10.0)].map(|(name, x)| {
        p.add_room(&RoomSpec { level, name: name.into(), number: name.into(), point: (x, 2.0), height: 2.7 }).unwrap()
    });
    let fire = p.add_zone(&zone("Fire 1", &[a])).unwrap();
    let first = export_ifc(&p).unwrap();
    p.update_zone(fire, &zone("Fire 2", &[b])).unwrap();
    (first, export_ifc(&p).unwrap())
}

#[test]
fn undo_of_an_import_brings_the_zone_and_its_rooms_back() {
    let (first, second) = zone_files();
    both_imports_undone(&first, &second, &ZONES);
}

#[test]
fn undo_of_an_import_keeps_zones_edited_or_made_by_hand() {
    let (first, second) = zone_files();
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, first.as_bytes()).unwrap();
    let read = rows(&m, &ZONES);
    let room = |m: &Model, name: &str| -> i64 {
        m.sql().query_row("SELECT id FROM room WHERE name=?1", [name], |r| r.get(0)).unwrap()
    };
    let [a, b, c] = ["A", "B", "C"].map(|n| room(&m, n));
    let fire: i64 = m.sql().query_row("SELECT id FROM zone", [], |r| r.get(0)).unwrap();
    m.update_zone(fire, &zone("Renamed here", &[a])).unwrap();
    // the second file takes room B out of the one, and knows nothing of the other
    m.add_zone(&zone("Made here", &[b])).unwrap();
    let apart = m.add_zone(&zone("Apart", &[c])).unwrap();
    let mine = rows(&m, &ZONES);
    let of = |m: &Model, room: i64| -> i64 {
        m.sql().query_row("SELECT zone FROM zone_room WHERE room=?1", [room], |r| r.get(0)).unwrap()
    };
    for round in 0..2 {
        import_ifc(&mut m, second.as_bytes()).unwrap();
        assert_eq!((of(&m, b), of(&m, c)), (fire, apart), "import {round}");
        m.undo().unwrap();
        assert_eq!(rows(&m, &ZONES), mine, "import {round} undone");
    }
    for _ in 0..3 {
        m.undo().unwrap();
    }
    assert_eq!(rows(&m, &ZONES), read, "the edits by hand undone too");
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
