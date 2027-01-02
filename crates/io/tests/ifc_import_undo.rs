// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One undo takes an import back whole, the first of a file and the one of its changed version.

use std::collections::BTreeMap;

use ddc_geom::component::gen::{window, WindowKind};
use ddc_geom::mesh::Mesh;
use ddc_io::ifc::{export_ifc, export_ifc_with, import_ifc, import_plan, plan_bytes, IfcOptions};
use ddc_model::source::Policy;
use ddc_model::{
    BeamJoin, BeamSpec, BraceSpec, CeilingSpec, CircuitDevice, CircuitKind, CircuitSpec, ColumnSpec, CompHost, CompSpec,
    CurtainSpec, DeviceSpec, FootingSpec, FootingStep, Form, GridLines, GridSpec, Just, LayerSpec, MassSpec, MemberShape,
    MepDomain, MepSection, MepShape, MeshScope, Model, MullionSection, OpeningSpec, RailingHost, RailingSpec, RampSpec, RoofKind,
    RoofSpec, RoomSpec, RunSpec, SepSpec, SlabSpec, SolidForm, SolidFrame, SolidSection, SolidSpec, StairSpec,
    StripFootingSpec, Swing, SystemKind, WallSpec, ZoneSpec,
};
use rusqlite::types::Value;

const LINKS: &str = "SELECT source, guid, kind, ref FROM ext_ref";

fn rows(m: &Model, queries: &[&str]) -> Vec<String> {
    let mut out = vec![];
    for q in queries {
        let mut st = match m.sql().prepare(q) {
            Ok(st) => st,
            // some tables are made with their first row
            Err(e) if e.to_string().contains("no such table") => continue,
            Err(e) => panic!("{q}: {e}"),
        };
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
    // the second file has room B in another zone too, which is a question, and knows nothing of C
    let made = m.add_zone(&zone("Made here", &[b])).unwrap();
    let apart = m.add_zone(&zone("Apart", &[c])).unwrap();
    let mine = rows(&m, &ZONES);
    let of = |m: &Model, room: i64| -> i64 {
        m.sql().query_row("SELECT zone FROM zone_room WHERE room=?1", [room], |r| r.get(0)).unwrap()
    };
    for round in 0..2 {
        import_ifc(&mut m, second.as_bytes()).unwrap();
        assert_eq!((of(&m, b), of(&m, c)), (made, apart), "import {round}");
        // the room in two zones and the zone with two names
        assert_eq!(m.conflicts(None).unwrap().len(), 2, "import {round}");
        let left: i64 = m.sql().query_row("SELECT count(*) FROM zone_room WHERE room=?1", [a], |r| r.get(0)).unwrap();
        assert_eq!(left, 0, "import {round}: only the file took room A out");
        m.undo().unwrap();
        assert_eq!(rows(&m, &ZONES), mine, "import {round} undone");
    }
    for _ in 0..3 {
        m.undo().unwrap();
    }
    assert_eq!(rows(&m, &ZONES), read, "the edits by hand undone too");
}

/// The same file read again changes nothing: its note holds no image of the properties as they stand,
/// and taking it back leaves every row as it was.
#[test]
fn a_file_read_again_notes_no_unchanged_property() {
    const WALLS: &str = "SELECT * FROM wall";
    let (p, _, walls) = house();
    p.sql().execute("INSERT INTO prop(kind,ref,key,value,unit) VALUES ('wall',?1,'FireRating','EI 60','')", [walls[0]]).unwrap();
    let file = export_ifc(&p).unwrap();
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, file.as_bytes()).unwrap();
    let queries = [WALLS, "SELECT * FROM level", "SELECT kind, ref, key, value, unit FROM prop", LINKS];
    let read = rows(&m, &queries);
    assert!(read.iter().any(|r| r.contains("EI 60")), "the property came with the file");
    import_ifc(&mut m, file.as_bytes()).unwrap();
    assert_eq!(rows(&m, &queries), read, "the same file changes nothing");
    let note: String = m.sql().query_row("SELECT inv FROM op ORDER BY seq DESC LIMIT 1", [], |r| r.get(0)).unwrap();
    eprintln!("note of the second read: {} bytes", note.len());
    assert!(!note.contains("INSERT OR REPLACE INTO prop(rowid"), "{note}");
    m.undo().unwrap();
    assert_eq!(rows(&m, &queries), read, "the second read undone");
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

fn ring(x: f64, y: f64, w: f64, d: f64) -> Vec<(f64, f64)> {
    vec![(x, y), (x + w, y), (x + w, y + d), (x, y + d)]
}

/// 0.4 m up along its path.
fn ramp_on(level: i64, path: Vec<(f64, f64)>) -> RampSpec {
    RampSpec { top_offset: 0.4, ..RampSpec::new(level, None, path) }
}

fn sql(m: &Model, text: &str) {
    m.sql().execute_batch(text).unwrap();
}

fn count(m: &Model, table: &str) -> i64 {
    m.sql().query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
}

fn ids(m: &Model, table: &str) -> Vec<i64> {
    let mut st = m.sql().prepare(&format!("SELECT id FROM {table} ORDER BY id")).unwrap();
    let ids = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    ids
}

/// What another program adds: the function of wall layers and a system no row here stands for.
fn foreign(text: &str, system: &str) -> String {
    let layers: String = text
        .lines()
        .map(|l| if l.contains("=IFCMATERIALLAYER(") { l.replace(",$,$,$);", ",$,'LoadBearing',$);") } else { l.to_string() } + "\n")
        .collect();
    assert_ne!(layers.lines().collect::<Vec<_>>(), text.lines().collect::<Vec<_>>(), "layers of the fixture");
    let line = format!("#999001=IFCDISTRIBUTIONSYSTEM('0ForeignSystem00000001',$,'{system}',$,$,$,.NOTDEFINED.);");
    let all = layers.replacen("ENDSEC;\nEND-ISO", &format!("{line}\nENDSEC;\nEND-ISO"), 1);
    assert_ne!(all, layers, "end of the fixture");
    all
}

/// A file with every kind of element, and the file after a change of each.
fn every_kind() -> (String, String) {
    let (mut p, level, walls) = house();
    let top = p.add_level("L2", 3.0).unwrap();
    let slab_type = p.add_slab_type("S", &[LayerSpec { material: "Concrete".into(), thickness: 0.25 }]).unwrap();
    let slab = p
        .add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer: ring(0.0, 0.0, 12.0, 4.0), holes: vec![] })
        .unwrap();
    p.add_opening(walls[2], &OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() }).unwrap();
    let family = p.load_family(&window(WindowKind::Fixed)).unwrap();
    let ctype = p.comp_types(family).unwrap()[0].0;
    p.add_opening_component(walls[0], ctype, 2.0, Swing::default()).unwrap();
    let rooms = [2.0, 6.0].map(|x| {
        p.add_room(&RoomSpec { level, name: format!("R{x}"), number: format!("{x}"), point: (x, 2.0), height: 2.7 }).unwrap()
    });
    p.add_room_sep(&SepSpec { level, a: (8.0, 2.0), b: (12.0, 2.0) }).unwrap();
    let zone = p.add_zone(&ZoneSpec { name: "Fire 1".into(), rooms: vec![rooms[0]] }).unwrap();
    let member_type = p.add_member_type("M", &MemberShape::Rect { b: 0.2, h: 0.3 }, "concrete").unwrap();
    p.add_column(&ColumnSpec {
        level,
        top_level: Some(top),
        member_type,
        structural: true,
        at: (20.0, 0.0),
        base_offset: 0.0,
        top_offset: 0.0,
        rotation: 0.0,
        top_at: None,
    })
    .unwrap();
    p.add_beam(&BeamSpec {
        level,
        top_level: None,
        member_type,
        a: (20.0, 0.0, 3.0),
        b: (26.0, 0.0, 3.0),
        bulge: 0.0,
        yjust: Just::Center,
        zjust: Just::Pos,
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::Auto,
        join_end: BeamJoin::Butt,
    })
    .unwrap();
    let brace = BraceSpec {
        level,
        member_type,
        a: (20.0, 2.0, 0.0),
        b: (24.0, 2.0, 3.0),
        start: None,
        end: None,
        rotation: 0.0,
    };
    p.add_brace(&brace).unwrap();
    p.add_roof(&RoofSpec {
        level: top,
        slab_type,
        offset: 3.0,
        overhang: 0.3,
        fascia: 0.0,
        kind: RoofKind::Footprint {
            ring: ring(0.0, 0.0, 12.0, 4.0),
            slopes: vec![Some(30.0), None, Some(30.0), None],
            mansard: None,
        },
    })
    .unwrap();
    p.add_ceiling(&CeilingSpec { level, slab_type, height: 2.7, outer: ring(0.0, 0.0, 4.0, 4.0), holes: vec![] }).unwrap();
    let section = MullionSection::Rect { w: 0.05, d: 0.1 };
    p.add_curtain_wall(&CurtainSpec {
        level,
        name: "CW".into(),
        a: (0.0, 10.0),
        b: (4.0, 10.0),
        bulge: 0.0,
        base_offset: 0.0,
        height: 3.0,
        u: GridLines::Spacing(1.0),
        v: GridLines::Spacing(1.5),
        interior: section,
        border: section,
        lines: Default::default(),
        top: vec![],
    })
    .unwrap();
    p.add_grid(&GridSpec {
        name: Some("A".into()),
        a: (0.0, -2.0),
        b: (10.0, -2.0),
        bulge: 0.0,
        base_level: None,
        top_level: None,
        bubble_start: true,
        bubble_end: false,
    })
    .unwrap();
    let stair = p.add_stair(&StairSpec::straight(level, top, (30.0, 0.0), 0.0)).unwrap();
    p.add_stair_railings(stair, &RailingSpec::new(level, RailingHost::Path(vec![]))).unwrap();
    p.add_railing(&RailingSpec::new(level, RailingHost::Path(vec![(0.0, 15.0, 0.0), (4.0, 15.0, 0.0)]))).unwrap();
    let mut ramp = ramp_on(level, vec![(0.0, 20.0), (6.0, 20.0)]);
    let ramp_id = p.add_ramp(&ramp).unwrap();
    let ramp_type = p.elem_type_add("ramp", "Ramp A").unwrap();
    p.set_elem_type("ramp", ramp_id, Some(ramp_type)).unwrap();
    let mut pad = FootingSpec {
        level,
        column: None,
        at: (40.0, 0.0),
        rotation: 0.0,
        round: false,
        steps: vec![FootingStep { w: 1.2, l: 1.4, h: 0.5 }],
        top_offset: 0.0,
        material: "Concrete".into(),
    };
    let pad_id = p.add_footing(&pad).unwrap();
    let mut strip = StripFootingSpec {
        level,
        wall: None,
        a: (40.0, 5.0),
        b: (46.0, 5.0),
        bulge: 0.0,
        width: 0.6,
        depth: 0.4,
        ecc: 0.0,
        top_offset: 0.0,
        material: "Concrete".into(),
    };
    let strip_id = p.add_strip_footings(&[strip.clone()]).unwrap()[0];
    let square = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(x, y)| ddc_geom::v2(x, y)).to_vec();
    p.add_solid(&SolidSpec {
        level,
        name: "body".into(),
        void: false,
        material: "oak".into(),
        ifc: None,
        frame: SolidFrame::default(),
        form: SolidForm::Extrusion { profile: SolidSection::polygon(square), start: 0.0, end: 2.0 },
    })
    .unwrap();
    let corners = [(50.0, 0.0, 0.0), (51.0, 0.0, 0.0), (50.0, 1.0, 0.0), (50.2, 0.2, 1.3)];
    let tetra = Mesh {
        positions: corners.map(|(x, y, z)| ddc_geom::v3(x, y, z)).to_vec(),
        triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]],
        face_of: vec![0, 1, 2, 3],
    };
    let mesh = p.add_mesh(Some(level), "generic", "tetra", &tetra).unwrap();
    p.set_mesh_material(MeshScope::Element, &[mesh.to_string()], Some("oak")).unwrap();
    let block = |name: &str, x: f64, h: f64| {
        let form = Form::Cuboid { lo: (x, 0.0, 0.0), hi: (x + 2.0, 3.0, h) };
        MassSpec { level, name: name.into(), void: false, inplace: false, form }
    };
    let mass = p.add_mass(&block("Block", 80.0, 4.0)).unwrap();
    let power = p.add_mep_system("PW-1", SystemKind::Power).unwrap();
    let pipe = MepSection::new(MepDomain::Conduit, MepShape::Round { d: 0.025 });
    p.add_mep_run(&RunSpec::new(power, level, pipe, vec![(0.0, 3.0, 2.8), (6.0, 3.0, 2.8)])).unwrap();
    let [panel, socket] = [("Distribution Board", "400x600", 5.0), ("Socket Outlet", "Single", 7.0)].map(|(family, ty, x)| {
        let mut place = CompSpec::at(level, 0, x, 0.0);
        place.host = CompHost::Wall(walls[0]);
        place.at.2 = 1.2;
        let device = DeviceSpec { family: family.into(), ty: ty.into(), place, system: None, flow: None };
        p.mep_place(&device).unwrap().comp
    });
    let load = CircuitDevice { comp: socket, connector: "Power".into(), load: Some(300.0) };
    let mut circuit = CircuitSpec::new(panel, CircuitKind::Power, vec![load]);
    circuit.number = 1;
    circuit.name = "Sockets".into();
    circuit.system = Some(power);
    p.add_circuit(&circuit).unwrap();
    let first = foreign(&export_ifc(&p).unwrap(), "Plant 1");

    let mut s = p.stair(stair).unwrap();
    s.width += 0.1;
    p.update_stair(stair, &s).unwrap();
    for r in ids(&p, "railing") {
        let mut s = p.railing(r).unwrap();
        s.height += 0.1;
        p.update_railing(r, &s).unwrap();
    }
    ramp.width += 0.2;
    p.update_ramp(ramp_id, &ramp).unwrap();
    let other = p.elem_type_add("ramp", "Ramp B").unwrap();
    p.set_elem_type("ramp", ramp_id, Some(other)).unwrap();
    pad.at.0 += 1.0;
    p.update_footing(pad_id, &pad).unwrap();
    strip.width += 0.2;
    p.update_strip_footing(strip_id, &strip).unwrap();
    let old: i64 = p.sql().query_row("SELECT id FROM brace", [], |r| r.get(0)).unwrap();
    p.update_brace(old, &BraceSpec { b: (24.0, 2.0, 2.5), ..brace.clone() }).unwrap();
    p.update_zone(zone, &ZoneSpec { name: "Fire 2".into(), rooms: vec![rooms[1]] }).unwrap();
    p.set_slab_boundary(slab, &ring(0.0, 0.0, 12.5, 4.0), &[]).unwrap();
    p.update_mass(mass, &block("Tower", 80.0, 5.0)).unwrap();
    // a second one of each kind that got one, and an element that goes
    p.add_mass(&block("Annex", 90.0, 3.0)).unwrap();
    p.add_stair(&StairSpec::straight(level, top, (35.0, 0.0), 0.0)).unwrap();
    p.add_railing(&RailingSpec::new(level, RailingHost::Path(vec![(0.0, 17.0, 0.0), (4.0, 17.0, 0.0)]))).unwrap();
    p.add_ramp(&ramp_on(level, vec![(0.0, 25.0), (6.0, 25.0)])).unwrap();
    pad.at.1 += 10.0;
    p.add_footing(&pad).unwrap();
    (strip.a.1, strip.b.1) = (15.0, 15.0);
    p.add_strip_footings(&[strip]).unwrap();
    p.add_brace(&BraceSpec { a: (20.0, 5.0, 0.0), b: (24.0, 5.0, 3.0), ..brace }).unwrap();
    p.add_opening_component(walls[0], ctype, 10.0, Swing::default()).unwrap();
    let column: i64 = p.sql().query_row("SELECT id FROM col", [], |r| r.get(0)).unwrap();
    p.delete_column(column).unwrap();
    // another build-up of the walls is another wall type of the project that reads the file
    sql(&p, "UPDATE wall_type_layer SET thickness=0.3");
    (first, foreign(&export_ifc(&p).unwrap(), "Plant 2"))
}

/// Both imports of [`every_kind`] undone and redone, looking at `table` alone.
fn table_undone(table: &str) {
    let (first, second) = every_kind();
    both_imports_undone(&first, &second, &[&format!("SELECT * FROM {table}")]);
}

macro_rules! undone {
    ($($name:ident $table:literal)*) => { $(
        #[test]
        fn $name() {
            table_undone($table);
        }
    )* };
}

undone! {
    undo_of_an_import_takes_stairs_back "stair"
    undo_of_an_import_takes_railings_back "railing"
    undo_of_an_import_takes_railing_paths_back "railing_vertex"
    undo_of_an_import_takes_ramps_back "ramp"
    undo_of_an_import_takes_pad_footings_back "iso_footing"
    undo_of_an_import_takes_strip_footings_back "strip_footing"
    undo_of_an_import_takes_braces_back "brace"
    undo_of_an_import_takes_type_names_back "elem_type"
    undo_of_an_import_takes_masses_back "mass"
    undo_of_an_import_takes_layer_functions_back "wall_layer_flag"
    undo_of_an_import_takes_part_ids_back "ext_part"
    undo_of_an_import_takes_foreign_entities_back "ifc_foreign"
    undo_of_an_import_takes_filled_openings_back "opening_comp"
}

#[test]
fn an_import_after_an_undo_doubles_nothing() {
    let (first, _) = every_kind();
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, first.as_bytes()).unwrap();
    m.undo().unwrap();
    import_ifc(&mut m, first.as_bytes()).unwrap();
    let one = [
        "stair", "ramp", "iso_footing", "strip_footing", "brace", "col", "beam", "slab", "ceiling", "roof", "curtain_wall", "mass",
    ];
    assert_eq!(one.map(|t| (t, count(&m, t))), one.map(|t| (t, 1)));
    assert_eq!((count(&m, "wall"), count(&m, "railing")), (6, 3));
}

fn text(m: &Model) -> String {
    let opt = IfcOptions { timestamp: Some("2026-01-01T00:00:00".into()), ..Default::default() };
    export_ifc_with(m, &opt).unwrap().0
}

#[test]
fn the_export_after_an_undone_import_is_the_one_before() {
    let (first, second) = every_kind();
    let (mut m, ..) = house();
    let own = text(&m);
    import_ifc(&mut m, first.as_bytes()).unwrap();
    let read = text(&m);
    assert!(read.contains("'Plant 1'"), "the foreign system is written back");
    import_ifc(&mut m, second.as_bytes()).unwrap();
    assert!(text(&m).contains("'Plant 2'"));
    m.undo().unwrap();
    assert!(text(&m) == read, "the export after the second import undone");
    m.undo().unwrap();
    assert!(text(&m) == own, "the export after both imports undone");
}

/// The newest import taken back as a step alone, and that undone: the project is the one before,
/// its export too, and one more import of the file makes no second level, type or material.
#[test]
fn an_import_taken_back_alone_and_brought_back_leaves_the_project_as_it_was() {
    let (first, second) = every_kind();
    let mut m = Model::open(":memory:").unwrap();
    let shared = ["level", "wall_type", "wall_type_layer", "slab_type", "slab_type_layer", "member_type", "comp_type", "material"];
    let shared = shared.map(|t| format!("SELECT * FROM {t}"));
    let shared: Vec<&str> = shared.iter().map(String::as_str).collect();
    for file in [&first, &second] {
        let without = project(&m);
        import_ifc(&mut m, file.as_bytes()).unwrap();
        let (with, export, types) = (project(&m), text(&m), rows(&m, &shared));
        let key: String = m.sql().query_row("SELECT source FROM ext_ref LIMIT 1", [], |r| r.get(0)).unwrap();
        assert_eq!(m.shared_rows_changed(&key).unwrap(), Some(false));
        let step: i64 = m.sql().query_row("SELECT max(seq) FROM op", [], |r| r.get(0)).unwrap();
        m.revert_op(step).unwrap();
        same(&project(&m), &without, "the import taken back alone");
        m.undo().unwrap();
        same(&project(&m), &with, "and brought back");
        assert!(text(&m) == export, "the export is the one before");
        assert_eq!(m.shared_rows_changed(&key).unwrap(), Some(false));
        import_ifc(&mut m, file.as_bytes()).unwrap();
        assert_eq!(rows(&m, &shared), types, "imported once more");
        m.undo().unwrap();
    }
}

/// A changed build-up gets a type of its own; the same file read again uses that one.
#[test]
fn a_changed_type_is_made_once_however_often_its_file_is_read() {
    let (mut p, level, _) = house();
    let slab_type = p.add_slab_type("S", &[LayerSpec { material: "Concrete".into(), thickness: 0.25 }]).unwrap();
    p.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer: ring(0.0, 0.0, 12.0, 4.0), holes: vec![] }).unwrap();
    let first = export_ifc(&p).unwrap();
    sql(&p, "UPDATE wall_type_layer SET thickness=0.3; UPDATE slab_type_layer SET thickness=0.3");
    let second = export_ifc(&p).unwrap();
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, first.as_bytes()).unwrap();
    let old = (count(&m, "wall_type"), count(&m, "slab_type"));
    import_ifc(&mut m, second.as_bytes()).unwrap();
    let types = ["SELECT * FROM wall_type", "SELECT * FROM slab_type", "SELECT id, wtype FROM wall", "SELECT id, stype FROM slab"];
    let once = rows(&m, &types);
    assert_eq!((count(&m, "wall_type"), count(&m, "slab_type")), (old.0 + 1, old.1 + 1));
    for _ in 0..2 {
        import_ifc(&mut m, second.as_bytes()).unwrap();
        assert_eq!(rows(&m, &types), once);
    }
}

/// What was set here on an imported railing outlives another import, and its undo.
#[test]
fn another_import_keeps_the_own_properties_and_the_phase_of_a_railing() {
    let (mut p, level, _) = house();
    p.add_railing(&RailingSpec::new(level, RailingHost::Path(vec![(0.0, 15.0, 0.0), (4.0, 15.0, 0.0)]))).unwrap();
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, export_ifc(&p).unwrap().as_bytes()).unwrap();
    let rail = ids(&m, "railing")[0];
    // not the phase new elements get
    let phase: i64 = m.sql().query_row("SELECT min(id) FROM phase", [], |r| r.get(0)).unwrap();
    sql(&m, &format!("INSERT OR REPLACE INTO elem_phase(kind,ref,created,demolished) VALUES ('railing',{rail},{phase},NULL)"));
    sql(&m, &format!("INSERT INTO prop(kind,ref,key,value,unit) VALUES ('railing',{rail},'Note','keep','')"));
    let own = |m: &Model| {
        let prop = format!("SELECT value FROM prop WHERE kind='railing' AND ref={rail} AND key='Note'");
        let phase = format!("SELECT created, demolished FROM elem_phase WHERE kind='railing' AND ref={rail}");
        rows(m, &[&prop, &phase])
    };
    let was = own(&m);
    assert_eq!(was.len(), 2);
    p.add_railing(&RailingSpec::new(level, RailingHost::Path(vec![(0.0, 17.0, 0.0), (4.0, 17.0, 0.0)]))).unwrap();
    import_ifc(&mut m, export_ifc(&p).unwrap().as_bytes()).unwrap();
    assert_eq!((own(&m), count(&m, "railing")), (was.clone(), 2));
    m.undo().unwrap();
    assert_eq!((own(&m), count(&m, "railing")), (was, 1));
}

/// The path of one older railing gets a point in the second file, that of the other loses one.
#[test]
fn undo_of_an_import_brings_the_old_path_of_a_railing_back() {
    let (mut p, level, _) = house();
    let [short, long] = [vec![(0.0, 15.0, 0.0), (4.0, 15.0, 0.0)], vec![(0.0, 17.0, 0.0), (4.0, 17.0, 0.0), (4.0, 19.0, 0.0)]];
    let [a, b] = [&short, &long].map(|path| p.add_railing(&RailingSpec::new(level, RailingHost::Path(path.clone()))).unwrap());
    let first = export_ifc(&p).unwrap();
    p.set_railing_path(a, &[(0.0, 15.5, 0.0), (4.0, 15.5, 0.0), (4.0, 16.5, 0.0)]).unwrap();
    p.set_railing_path(b, &[(0.0, 17.5, 0.0), (4.0, 17.5, 0.0)]).unwrap();
    let second = export_ifc(&p).unwrap();
    both_imports_undone(&first, &second, &["SELECT * FROM railing", "SELECT railing, idx, x, y, z FROM railing_vertex"]);
}

/// With the first railing deleted here, the longer path of the other one is written on the ids
/// that delete left free, all of them below the highest id there was.
#[test]
fn undo_of_an_import_takes_a_path_on_free_ids_back() {
    let (mut p, level, _) = house();
    let [gone, kept] = [ring(0.0, 15.0, 4.0, 2.0), vec![(0.0, 20.0), (4.0, 20.0)]].map(|path| {
        let path = path.into_iter().map(|(x, y)| (x, y, 0.0)).collect();
        p.add_railing(&RailingSpec::new(level, RailingHost::Path(path))).unwrap()
    });
    let first = export_ifc(&p).unwrap();
    p.delete_railing(gone).unwrap();
    p.set_railing_path(kept, &[(0.0, 20.5, 0.0), (4.0, 20.5, 0.0), (4.0, 21.5, 0.0)]).unwrap();
    let second = export_ifc(&p).unwrap();

    let path = ["SELECT railing, idx, x, y, z FROM railing_vertex"];
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, first.as_bytes()).unwrap();
    let old = ids(&m, "railing")[0];
    m.delete_railing(old).unwrap();
    let was = rows(&m, &path);
    assert_eq!(was.len(), 2);
    import_ifc(&mut m, second.as_bytes()).unwrap();
    assert_eq!(rows(&m, &path).len(), 3, "the second file gives the path a point");
    m.undo().unwrap();
    assert_eq!(rows(&m, &path), was, "the second import undone");
}

/// Every table the import writes by parent, its rows in reverse with free ids between them: what
/// is deleted first stood last, so new rows get ids below the highest one.
#[test]
fn undo_of_an_import_takes_rows_on_free_ids_back() {
    const TABLES: [&str; 8] = [
        "ceiling_vertex", "curtain_panel", "ext_part", "ifc_foreign", "prop", "railing_vertex", "roof_vertex", "slab_vertex",
    ];
    let (first, second) = every_kind();
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, first.as_bytes()).unwrap();
    let wall = *ids(&m, "wall").last().unwrap();
    m.delete_wall(wall).unwrap();
    for t in TABLES {
        let n = count(&m, t);
        assert!(n > 0, "the first file fills {t}");
        sql(&m, &format!("UPDATE {t} SET rowid=-rowid; UPDATE {t} SET rowid=({n}+1+rowid)*10+1000"));
    }
    let read = |m: &Model| TABLES.map(|t| rows(m, &[&format!("SELECT rowid, * FROM {t}")]));
    let stand = |m: &Model| TABLES.map(|t| rows(m, &[&format!("SELECT rowid FROM {t}")]));
    let (was, all, old) = (read(&m), project(&m), stand(&m));
    let top = TABLES.map(|t| m.sql().query_row(&format!("SELECT max(rowid) FROM {t}"), [], |r| r.get::<_, i64>(0)).unwrap());
    import_ifc(&mut m, second.as_bytes()).unwrap();
    let (new, two) = (stand(&m), untimed(&m));
    let hit = (0..TABLES.len())
        .filter(|&i| {
            let below = rows(&m, &[&format!("SELECT rowid FROM {} WHERE rowid<={}", TABLES[i], top[i])]).len();
            below > new[i].iter().filter(|r| old[i].contains(r)).count()
        })
        .count();
    assert!(hit > 1, "the second import writes on free ids of {hit} tables");
    m.undo().unwrap();
    let now = read(&m);
    let left: Vec<String> = (0..TABLES.len())
        .filter(|&i| now[i] != was[i])
        .map(|i| format!("{}: {} rows, {} before", TABLES[i], now[i].len(), was[i].len()))
        .collect();
    assert!(left.is_empty(), "not as before the import: {left:#?}");
    same(&project(&m), &all, "the second import undone");
    import_ifc(&mut m, second.as_bytes()).unwrap();
    same(&untimed(&m), &two, "the second import redone");
}

/// The railing put on a slab edge here is on it again after the undo, and on none that had none.
#[test]
fn undo_of_an_import_brings_the_edge_of_a_railing_back() {
    let (first, second) = every_kind();
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, first.as_bytes()).unwrap();
    let slab: i64 = m.sql().query_row("SELECT id FROM slab", [], |r| r.get(0)).unwrap();
    let rail: i64 = m.sql().query_row("SELECT id FROM railing WHERE stair IS NULL", [], |r| r.get(0)).unwrap();
    let edge = m.railing_edge("slab", slab, 0, None).unwrap();
    m.set_railing_host(rail, edge).unwrap();
    let on_edge = ["SELECT * FROM railing_host", "SELECT * FROM railing", "SELECT * FROM railing_vertex"];
    let mine = rows(&m, &on_edge);
    assert_eq!(count(&m, "railing_host"), 1);
    import_ifc(&mut m, second.as_bytes()).unwrap();
    m.undo().unwrap();
    assert_eq!(rows(&m, &on_edge), mine);
}

/// A pinned railing keeps its edge: no other host here, and another import passes it by.
#[test]
fn a_pinned_railing_on_a_floor_edge_stays_there() {
    let (first, _) = every_kind();
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, first.as_bytes()).unwrap();
    let slab = ids(&m, "slab")[0];
    let rail: i64 = m.sql().query_row("SELECT id FROM railing WHERE stair IS NULL", [], |r| r.get(0)).unwrap();
    let edge = m.railing_edge("slab", slab, 0, None).unwrap();
    m.set_railing_host(rail, edge).unwrap();
    m.pin(&[("railing", rail)]).unwrap();
    let queries = [
        format!("SELECT * FROM railing_host WHERE railing={rail}"),
        format!("SELECT * FROM railing WHERE id={rail}"),
        format!("SELECT * FROM railing_vertex WHERE railing={rail}"),
        "SELECT * FROM el_pin".to_string(),
    ];
    let queries: Vec<&str> = queries.iter().map(String::as_str).collect();
    let was = rows(&m, &queries);
    let other = m.railing_edge("slab", slab, 0, Some([(0.0, 0.0), (6.0, 0.0)])).unwrap();
    for host in [RailingHost::Path(vec![]), other] {
        let e = m.set_railing_host(rail, host).unwrap_err().to_string();
        assert!(e.contains("pinned"), "{e}");
        assert_eq!(rows(&m, &queries), was);
    }
    let r = import_ifc(&mut m, first.as_bytes()).unwrap();
    assert_eq!(rows(&m, &queries), was);
    assert!(r.warnings.iter().any(|w| w.contains("pinned")), "{:?}", r.warnings);
}

/// The window of an older opening gets its component only with the second file.
#[test]
fn undo_of_an_import_leaves_no_component_on_an_older_opening() {
    let (mut p, _, walls) = house();
    let family = p.load_family(&window(WindowKind::Fixed)).unwrap();
    let ctype = p.comp_types(family).unwrap()[0].0;
    let (opening, comp) = p.add_opening_component(walls[0], ctype, 2.0, Swing::default()).unwrap();
    p.add_opening_component(walls[0], ctype, 6.0, Swing::default()).unwrap();
    let second = export_ifc(&p).unwrap();
    sql(&p, &format!("DELETE FROM opening_comp WHERE opening={opening}; DELETE FROM comp WHERE id={comp}"));
    let first = export_ifc(&p).unwrap();
    both_imports_undone(&first, &second, &["SELECT opening, comp FROM opening_comp"]);
}

/// An older roof gets its arc only with the second file.
#[test]
fn undo_of_an_import_leaves_no_arc_on_an_older_roof() {
    let (mut p, level, _) = house();
    let slab_type = p.add_slab_type("S", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    let [roof, other] = [0.0, 20.0].map(|x| {
        let kind = RoofKind::Extrusion { a: (x, 0.0), b: (x, 8.0), profile: vec![(0.0, 0.0), (8.0, 0.0)], depth: 10.0 };
        p.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap()
    });
    p.set_roof_arcs(other, &[-0.5], 0.0).unwrap();
    let first = export_ifc(&p).unwrap();
    p.set_roof_arcs(roof, &[-0.5], 0.0).unwrap();
    both_imports_undone(&first, &export_ifc(&p).unwrap(), &["SELECT * FROM roof_ext"]);
}

/// Up to 2.1.2 an undone import left the layer functions of its wall types behind.
#[test]
fn a_new_wall_type_takes_no_layer_functions_left_under_its_id() {
    let (first, _) = every_kind();
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, first.as_bytes()).unwrap();
    let next = ids(&m, "wall_type").last().unwrap() + 1;
    sql(&m, &format!("INSERT INTO wall_layer_flag(wtype,pos,core,function,function_guess) VALUES ({next},0,1,'structure','')"));
    let id = m.add_wall_type("Plain", &[LayerSpec { material: "Gypsum".into(), thickness: 0.1 }]).unwrap();
    assert_eq!(id, next);
    assert_eq!(count(&m, &format!("wall_layer_flag WHERE wtype={next}")), 0);
}

/// Damaged files give two zones one GlobalId.
#[test]
fn undo_of_an_import_takes_two_zones_of_one_id_back() {
    let (mut p, level, _) = house();
    for (k, x) in [2.0, 6.0].into_iter().enumerate() {
        let room = p.add_room(&RoomSpec { level, name: format!("R{k}"), number: format!("{k}"), point: (x, 2.0), height: 2.7 }).unwrap();
        p.add_zone(&zone(&format!("Fire {k}"), &[room])).unwrap();
    }
    let file = export_ifc(&p).unwrap();
    let guids: Vec<&str> =
        file.lines().filter_map(|l| l.split_once("=IFCZONE('")).filter_map(|(_, r)| r.split('\'').next()).collect();
    assert_eq!(guids.len(), 2);
    let file = file.replace(guids[1], guids[0]);
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, file.as_bytes()).unwrap();
    assert!(count(&m, "zone_room") > 0);
    m.undo().unwrap();
    assert_eq!((count(&m, "zone"), count(&m, "zone_room")), (0, 0));
}

/// Tables an undone import may leave changed, each with the reason.
const NOT_CONTENT: &[(&str, &str)] = &[("op", "the undo log itself")];

/// The second an import ran: undo brings it back, a redo reads the file later. Left out of the
/// comparison with a redo alone; the rows still count.
const RUN_AT: &[(&str, &str)] = &[("src_batch", "at"), ("src_file", "first_import"), ("src_file", "imported_at")];

/// Rows of every table of the project but [`NOT_CONTENT`]; an empty table is as good as none.
fn project(m: &Model) -> BTreeMap<String, Vec<String>> {
    project_but(m, &[])
}

/// [`project`] for the comparison of an import with its redo.
fn untimed(m: &Model) -> BTreeMap<String, Vec<String>> {
    project_but(m, RUN_AT)
}

fn project_but(m: &Model, skip: &[(&str, &str)]) -> BTreeMap<String, Vec<String>> {
    let tables: Vec<String> = m
        .sql()
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    tables
        .into_iter()
        .filter(|t| !NOT_CONTENT.iter().any(|n| n.0 == t))
        .map(|t| {
            let mut st = m.sql().prepare("SELECT name FROM pragma_table_info(?1)").unwrap();
            let names = st.query_map([&t], |r| r.get::<_, String>(0)).unwrap().map(|c| c.unwrap());
            let cols: Vec<String> = names
                .filter(|c| !skip.iter().any(|n| n.0 == t && n.1 == c))
                .map(|c| format!("\"{c}\""))
                .collect();
            let all = rows(m, &[&format!("SELECT {} FROM \"{t}\"", cols.join(","))]);
            (t, all)
        })
        .filter(|(_, rows)| !rows.is_empty())
        .collect()
}

fn changes(now: &BTreeMap<String, Vec<String>>, was: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    let mut left = vec![];
    let tables: std::collections::BTreeSet<&String> = now.keys().chain(was.keys()).collect();
    for t in tables {
        let none = vec![];
        let (n, w) = (now.get(t).unwrap_or(&none), was.get(t).unwrap_or(&none));
        if n != w {
            let cut = |r: Option<&String>| r.map_or("-".into(), |r| r.chars().take(300).collect::<String>());
            let more = cut(n.iter().find(|r| !w.contains(r)));
            let less = cut(w.iter().find(|r| !n.contains(r)));
            left.push(format!("{t} ({} rows, were {}): now {more}; was {less}", n.len(), w.len()));
        }
    }
    left
}

#[track_caller]
fn same(now: &BTreeMap<String, Vec<String>>, was: &BTreeMap<String, Vec<String>>, what: &str) {
    let left = changes(now, was);
    assert!(left.is_empty(), "{what}:\n{}", left.join("\n"));
}

/// The file of [`every_kind`] fills these tables, so [`undo_of_an_import_leaves_no_trace`] sees them.
const FILLED: [&str; 39] = [
    "level", "wall_type", "wall_type_layer", "wall_layer_flag", "wall", "opening", "opening_comp", "slab_type",
    "slab_type_layer", "slab", "slab_vertex", "room", "room_sep", "zone", "zone_room", "mesh", "mesh_material", "ext_ref",
    "ext_part", "ifc_foreign", "curtain_wall", "grid", "comp", "member_type", "col", "beam", "brace", "roof", "mep_system",
    "mep_run", "ceiling", "solid", "stair", "railing", "ramp", "iso_footing", "strip_footing", "elem_type",
    "mass",
];

/// One undo leaves every table of the project as it was, whatever an import writes.
#[test]
fn undo_of_an_import_leaves_no_trace() {
    let (first, second) = every_kind();
    let policy = Policy { delete_removed: true, allow_mass_change: true };
    let read = |m: &mut Model, file: &str| import_plan(m, plan_bytes(file.as_bytes()).unwrap(), policy).unwrap();
    let mut m = Model::open(":memory:").unwrap();
    let empty = project(&m);
    read(&mut m, &first);
    let (mut one, one_read) = (project(&m), untimed(&m));
    let missing: Vec<&str> = FILLED.into_iter().filter(|t| !one.contains_key(*t)).collect();
    assert!(missing.is_empty(), "the first file fills no {missing:?}");
    m.undo().unwrap();
    same(&project(&m), &empty, "the first import undone");
    read(&mut m, &first);
    same(&untimed(&m), &one_read, "the first import redone");
    one = project(&m);
    read(&mut m, &second);
    let two = untimed(&m);
    let masses = rows(&m, &["SELECT name FROM mass"]);
    assert!(masses.len() == 2 && masses[1].contains("Tower"), "the second file changes the first mass: {masses:?}");
    m.undo().unwrap();
    same(&project(&m), &one, "the second import undone");
    read(&mut m, &second);
    same(&untimed(&m), &two, "the second import redone");
}

/// What the imports kept of the base rows they changed: element, field, value before and now.
fn kept(m: &Model) -> Vec<String> {
    const Q: &str = "SELECT p.batch, p.kind, p.guid, (SELECT ref FROM ext_ref e WHERE e.source=p.source AND e.guid=p.guid), \
        p.vals, b.vals, p.ifc_guid, b.ifc_guid, p.kind IS NOT b.kind, \
        (SELECT keys FROM src_shape WHERE id=p.shape), (SELECT keys FROM src_shape WHERE id=b.shape), p.hashes, b.hashes \
        FROM src_base_prev p LEFT JOIN src_base b ON b.id=p.id ORDER BY p.batch, p.id";
    let mut st = m.sql().prepare(Q).unwrap();
    let hashed = |keys: Option<String>, blob: Option<Vec<u8>>| -> BTreeMap<String, Vec<u8>> {
        let (keys, blob) = (keys.unwrap_or_default(), blob.unwrap_or_default());
        let names = keys.trim_matches(['[', ']']).split(',').map(|k| k.trim_matches('"').to_string());
        let all = names.zip(blob.chunks(8).map(<[u8]>::to_vec)).collect();
        all
    };
    let all = st.query_map([], |r| {
        let (was, now) = (hashed(r.get(9)?, r.get(11)?), hashed(r.get(10)?, r.get(12)?));
        let mut fields: Vec<&String> = was.keys().chain(now.keys()).filter(|k| was.get(*k) != now.get(*k)).collect();
        fields.sort();
        fields.dedup();
        let fields: Vec<String> = fields.iter().map(|k| format!("{k}: {:02x?} -> {:02x?}", was.get(*k), now.get(*k))).collect();
        let text = |i: usize| r.get::<_, Option<String>>(i);
        Ok(format!(
            "src_base_prev batch {} {} {} row {:?}: values {:?} -> {:?}; ifc {:?} -> {:?}; other kind {}; hashed {fields:?}",
            r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<i64>>(3)?,
            text(4)?, text(5)?, text(6)?, text(7)?, r.get::<_, bool>(8)?,
        ))
    })
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap();
    all
}

/// One file read again leaves as many rows in every table as read once; undo of each reading, and
/// the same reading after it, give the tables of that moment.
#[test]
fn a_file_read_three_times_makes_every_element_once() {
    // the record of the imports themselves: one row for each
    const PER_IMPORT: [&str; 1] = ["src_batch"];
    const READINGS: usize = 3;
    let counts = |m: &Model| -> BTreeMap<String, usize> {
        let mut all = project(m);
        all.retain(|t, _| !PER_IMPORT.contains(&t.as_str()));
        all.into_iter().map(|(t, rows)| (t, rows.len())).collect()
    };
    let (first, second) = every_kind();
    let mut wrong: Vec<String> = vec![];
    for (what, file) in [("first", first), ("second", second)] {
        let mut m = Model::open(":memory:").unwrap();
        let mut states = vec![(project(&m), untimed(&m))];
        let mut once = BTreeMap::new();
        for n in 1..=READINGS {
            import_ifc(&mut m, file.as_bytes()).unwrap();
            let now = counts(&m);
            if n == 1 {
                let missing: Vec<&str> = FILLED.into_iter().filter(|t| what == "first" && !now.contains_key(*t)).collect();
                assert!(missing.is_empty(), "the file fills no {missing:?}");
                once = now;
            } else {
                let tables: std::collections::BTreeSet<&String> = now.keys().chain(once.keys()).collect();
                let rows = |c: &BTreeMap<String, usize>, t: &String| c.get(t).copied().unwrap_or(0);
                for t in tables.into_iter().filter(|t| rows(&now, t) != rows(&once, t)) {
                    wrong.push(format!("the {what} file, read {n} times: {t} has {} rows, {} once", rows(&now, t), rows(&once, t)));
                }
                wrong.extend(kept(&m).into_iter().map(|k| format!("the {what} file, read {n} times: {k}")));
            }
            states.push((project(&m), untimed(&m)));
        }
        for n in (1..=READINGS).rev() {
            m.undo().unwrap();
            let undone = changes(&project(&m), &states[n - 1].0);
            wrong.extend(undone.into_iter().map(|c| format!("the {what} file, reading {n} undone: {c}")));
            import_ifc(&mut m, file.as_bytes()).unwrap();
            let redone = changes(&untimed(&m), &states[n].1);
            wrong.extend(redone.into_iter().map(|c| format!("the {what} file, reading {n} redone: {c}")));
            m.undo().unwrap();
        }
        let grown: Vec<usize> = (0..6)
            .map(|_| {
                import_ifc(&mut m, file.as_bytes()).unwrap();
                kept(&m).len()
            })
            .collect();
        if grown.iter().any(|&n| n > 0) {
            wrong.push(format!("the {what} file, rows of src_base_prev after each of six readings: {grown:?}"));
        }
    }
    assert!(wrong.is_empty(), "{} differences:\n{}", wrong.len(), wrong.join("\n"));
}

/// Elements drawn before an import, between two of them and edited since stay as they are.
#[test]
fn undo_of_an_import_keeps_what_was_drawn_or_edited_here() {
    let (first, second) = every_kind();
    let (mut m, level, _) = house();
    let draw = |m: &mut Model, y: f64| {
        let top: i64 = m.sql().query_row("SELECT max(id) FROM level", [], |r| r.get(0)).unwrap();
        if top != level {
            m.add_stair(&StairSpec::straight(level, top, (60.0, y), 0.0)).unwrap();
        }
        m.add_railing(&RailingSpec::new(level, RailingHost::Path(vec![(60.0, y, 0.0), (64.0, y, 0.0)]))).unwrap();
        m.add_ramp(&ramp_on(level, vec![(70.0, y), (76.0, y)])).unwrap();
    };
    draw(&mut m, 0.0);
    let own = project(&m);
    import_ifc(&mut m, first.as_bytes()).unwrap();
    draw(&mut m, 30.0);
    for id in ids(&m, "stair") {
        let mut s = m.stair(id).unwrap();
        s.width += 0.3;
        m.update_stair(id, &s).unwrap();
    }
    let edited = project(&m);
    import_ifc(&mut m, second.as_bytes()).unwrap();
    m.undo().unwrap();
    same(&project(&m), &edited, "the second import undone");
    let import: i64 = m.sql().query_row("SELECT seq FROM op WHERE kind='wall_import_ifc'", [], |r| r.get(0)).unwrap();
    assert!(m.revert_op(import).is_err(), "not alone: elements drawn since stand above its mark");
    same(&project(&m), &edited, "and nothing has gone");
    while m.sql().query_row("SELECT max(seq) FROM op", [], |r| r.get::<_, i64>(0)).unwrap() >= import {
        m.undo().unwrap();
    }
    same(&project(&m), &own, "all undone down to the first import");
}

/// Import, re-import, save, close, open again: each import is still one undo.
#[test]
fn both_imports_are_still_undone_after_a_save_and_a_reopen() {
    let (mut p, level, _) = house();
    let sys = p.add_mep_system("CW-1", SystemKind::ColdWater).unwrap();
    let pipe = MepSection::new(MepDomain::Pipe, MepShape::Round { d: 0.025 });
    p.add_mep_run(&RunSpec::new(sys, level, pipe, vec![(1.0, 1.0, 2.5), (3.0, 1.0, 2.5)])).unwrap();
    let first = export_ifc(&p).unwrap();
    p.sql().execute("UPDATE mep_system SET name='CW-2' WHERE id=?1", [sys]).unwrap();
    let second = export_ifc(&p).unwrap();
    let queries = ["SELECT id, name, kind FROM mep_system", "SELECT id, system FROM mep_run"];
    let d = std::env::temp_dir().join(format!("ddc-io-undo-saved-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let file = d.join("saved.ddc");
    let mut m = Model::open(":memory:").unwrap();
    let empty = rows(&m, &queries);
    import_ifc(&mut m, first.as_bytes()).unwrap();
    let read = rows(&m, &queries);
    import_ifc(&mut m, second.as_bytes()).unwrap();
    m.save_project_to(&file, &mut |_, _| Ok(())).unwrap();
    drop(m);
    let mut m = Model::open(file.to_str().unwrap()).unwrap();
    m.undo().unwrap();
    assert_eq!(rows(&m, &queries), read, "the re-import undone");
    m.undo().unwrap();
    assert_eq!(rows(&m, &queries), empty, "the import undone");
    drop(m);
    let _ = std::fs::remove_dir_all(d);
}
