// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Quality of the exchange IFC of authored models: the structural validator finds nothing in
//! IFC4, IFC4X3 and IFC2X3 files of a house and a nine-storey section, the validator catches
//! deliberate damage, the export is byte-identical twice, GlobalIds survive an edit, and the
//! file comes back through our import with the same counts and areas.

use std::collections::BTreeSet;

use ddc_io::ifc::{export_ifc_with, import_ifc, validate_ifc, IfcOptions, IfcSchema, RULES};
use ddc_model::{
    BeamJoin, BeamSpec, ColumnSpec, Just, LayerSpec, MemberShape, Model, OpeningSpec, RoofKind,
    RoofSpec, RoomSpec, SiteProps, SlabSpec, StairSpec, WallSpec,
};

const STAMP: &str = "2026-01-01T00:00:00";

fn opts(schema: IfcSchema) -> IfcOptions {
    IfcOptions {
        schema,
        timestamp: Some(STAMP.into()),
        ..Default::default()
    }
}

fn lay(material: &str, thickness: f64) -> LayerSpec {
    LayerSpec {
        material: material.into(),
        thickness,
    }
}

fn opening(kind: &str) -> OpeningSpec {
    OpeningSpec {
        along: 1.0,
        width: 0.9,
        sill: if kind == "door" { 0.0 } else { 0.9 },
        height: if kind == "door" { 2.1 } else { 1.2 },
        kind: kind.into(),
    }
}

/// A closed box of walls `w` x `d` on `level`; returns the wall ids.
fn walls(m: &mut Model, level: i64, wt: i64, w: f64, d: f64, h: f64) -> Vec<i64> {
    let p = [(0.0, 0.0), (w, 0.0), (w, d), (0.0, d)];
    (0..4)
        .map(|k| {
            m.add_wall(&WallSpec {
                a: p[k],
                b: p[(k + 1) % 4],
                level,
                base_offset: 0.0,
                height: h,
                wall_type: wt,
                offset0: None,
            })
            .unwrap()
        })
        .collect()
}

fn slab(m: &mut Model, level: i64, st: i64, w: f64, d: f64) {
    m.add_slab(&SlabSpec {
        level,
        slab_type: st,
        offset: 0.0,
        outer: vec![(0.0, 0.0), (w, 0.0), (w, d), (0.0, d)],
        holes: vec![],
    })
    .unwrap();
}

fn site() -> SiteProps {
    SiteProps {
        name: "Plot 7".into(),
        north_deg: 20.0,
        base: (691_000.0, 5_335_000.0, 520.0),
        latitude: 48.1,
        longitude: 11.6,
        crs_code: "EPSG:32632".into(),
        crs_name: "WGS 84 / UTM zone 32N".into(),
        crs_vertical: String::new(),
        scale: 1.0,
    }
}

fn house() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("Ground", 0.0).unwrap();
    let l2 = m.add_level("First", 3.2).unwrap();
    let wt = m
        .add_wall_type("Brick 300", &[lay("brick", 0.2), lay("insulation", 0.1)])
        .unwrap();
    let st = m
        .add_slab_type("Slab 250", &[lay("concrete", 0.25)])
        .unwrap();
    let w1 = walls(&mut m, l1, wt, 8.0, 6.0, 3.0);
    m.add_opening(w1[0], &opening("door")).unwrap();
    m.add_opening(w1[1], &opening("window")).unwrap();
    m.add_opening(w1[2], &opening("window")).unwrap();
    let w2 = walls(&mut m, l2, wt, 8.0, 6.0, 3.0);
    m.add_opening(w2[0], &opening("window")).unwrap();
    m.add_opening(w2[1], &opening("window")).unwrap();
    slab(&mut m, l1, st, 8.0, 6.0);
    slab(&mut m, l2, st, 8.0, 6.0);
    for (lv, name, no) in [(l1, "Living", "001"), (l2, "Bedroom", "101")] {
        m.add_room(&RoomSpec {
            level: lv,
            name: name.into(),
            number: no.into(),
            point: (4.0, 3.0),
            height: 3.0,
        })
        .unwrap();
    }
    let t = m
        .add_member_type("C30", &MemberShape::Rect { b: 0.3, h: 0.3 }, "concrete")
        .unwrap();
    m.add_column(&ColumnSpec {
        level: l1,
        top_level: Some(l2),
        member_type: t,
        structural: true,
        at: (2.0, 2.0),
        base_offset: 0.0,
        top_offset: 0.0,
        rotation: 0.0,
        top_at: None,
    })
    .unwrap();
    let bt = m
        .add_member_type("B30", &MemberShape::Rect { b: 0.2, h: 0.4 }, "concrete")
        .unwrap();
    m.add_beam(&BeamSpec {
        top_level: None,
        level: l2,
        member_type: bt,
        a: (0.0, 3.0, 3.0),
        b: (8.0, 3.0, 3.0),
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
    m.add_stair(&StairSpec::straight(l1, l2, (5.0, 1.0), 0.0))
        .unwrap();
    m.add_roof(&RoofSpec {
        level: l2,
        slab_type: st,
        offset: 3.0,
        overhang: 0.4,
        fascia: 0.0,
        kind: RoofKind::Footprint {
            ring: vec![(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)],
            slopes: vec![Some(30.0), None, Some(30.0), None],
            mansard: None,
        },
    })
    .unwrap();
    m.set_site(&site()).unwrap();
    m
}

/// Nine storeys of 3 m, a box of walls, a door and a window, a slab, a room and a column each.
fn section() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let wt = m
        .add_wall_type("Concrete 250", &[lay("concrete", 0.25)])
        .unwrap();
    let st = m
        .add_slab_type("Slab 220", &[lay("concrete", 0.22)])
        .unwrap();
    let ct = m
        .add_member_type("C40", &MemberShape::Rect { b: 0.4, h: 0.4 }, "concrete")
        .unwrap();
    for k in 0..9 {
        let lv = m.add_level(&format!("L{}", k + 1), 3.0 * k as f64).unwrap();
        let w = walls(&mut m, lv, wt, 12.0, 8.0, 2.9);
        m.add_opening(w[0], &opening("door")).unwrap();
        m.add_opening(w[2], &opening("window")).unwrap();
        slab(&mut m, lv, st, 12.0, 8.0);
        m.add_room(&RoomSpec {
            level: lv,
            name: "Office".into(),
            number: format!("{}01", k + 1),
            point: (6.0, 4.0),
            height: 2.9,
        })
        .unwrap();
        m.add_column(&ColumnSpec {
            level: lv,
            top_level: None,
            member_type: ct,
            structural: true,
            at: (3.0, 3.0),
            base_offset: 0.0,
            top_offset: 2.9,
            rotation: 0.0,
            top_at: None,
        })
        .unwrap();
    }
    m
}

fn count(t: &str, class: &str) -> usize {
    t.matches(&format!("={class}(")).count()
}

fn assert_clean(text: &str, what: &str) {
    let rep = validate_ifc(text.as_bytes());
    assert!(
        rep.is_clean(),
        "{what}: {} findings\n{}",
        rep.errors.len(),
        rep.brief(15)
    );
}

#[test]
fn the_house_validates_in_every_schema() {
    let m = house();
    for (schema, name) in [
        (IfcSchema::Ifc4, "IFC4"),
        (IfcSchema::Ifc4x3, "IFC4X3_ADD2"),
        (IfcSchema::Ifc2x3, "IFC2X3"),
    ] {
        let (t, _) = export_ifc_with(&m, &opts(schema)).unwrap();
        assert!(t.contains(&format!("FILE_SCHEMA(('{name}'))")), "{name}");
        assert!(t.contains(STAMP));
        assert_clean(&t, name);
    }
}

#[test]
fn the_nine_storey_section_validates() {
    let m = section();
    let (t, _) = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap();
    assert_eq!(count(&t, "IFCBUILDINGSTOREY"), 9);
    assert_eq!(count(&t, "IFCWALL"), 36);
    assert_clean(&t, "section");
    let (t3, _) = export_ifc_with(&m, &opts(IfcSchema::Ifc2x3)).unwrap();
    assert_clean(&t3, "section IFC2X3");
}

#[test]
fn types_psets_quantities_and_georeference_are_written() {
    let (t, _) = export_ifc_with(&house(), &opts(IfcSchema::Ifc4)).unwrap();
    for class in [
        "IFCWALLTYPE",
        "IFCSLABTYPE",
        "IFCDOORTYPE",
        "IFCWINDOWTYPE",
        "IFCCOLUMNTYPE",
        "IFCBEAMTYPE",
        "IFCRELDEFINESBYTYPE",
        "IFCMAPCONVERSION",
        "IFCPROJECTEDCRS",
        "IFCMATERIALLAYERSETUSAGE",
        "IFCRELVOIDSELEMENT",
        "IFCRELFILLSELEMENT",
    ] {
        assert!(count(&t, class) > 0, "{class}");
    }
    for name in [
        "Pset_WallCommon",
        "Pset_SlabCommon",
        "Pset_RoofCommon",
        "Pset_DoorCommon",
        "Pset_WindowCommon",
        "Pset_ColumnCommon",
        "Pset_BeamCommon",
        "Pset_SpaceCommon",
        "Qto_SpaceBaseQuantities",
        "Qto_ColumnBaseQuantities",
        "Qto_WallBaseQuantities",
    ] {
        assert!(t.contains(&format!("'{name}'")), "{name}");
    }
    assert!(t.contains("'EPSG:32632'"), "UTM zone 32 for longitude 11.6");
    assert!(t.contains("'LoadBearing'"));
    assert_eq!(
        count(&t, "IFCRELDEFINESBYTYPE"),
        count(&t, "IFCWALLTYPE")
            + count(&t, "IFCSLABTYPE")
            + count(&t, "IFCROOFTYPE")
            + count(&t, "IFCDOORTYPE")
            + count(&t, "IFCWINDOWTYPE")
            + count(&t, "IFCCOLUMNTYPE")
            + count(&t, "IFCBEAMTYPE")
    );
}

#[test]
fn output_is_byte_identical_with_a_fixed_stamp() {
    let m = house();
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc2x3, IfcSchema::Ifc4x3] {
        let a = export_ifc_with(&m, &opts(schema)).unwrap().0;
        let b = export_ifc_with(&m, &opts(schema)).unwrap().0;
        assert_eq!(a, b, "{schema:?}");
    }
}

fn rooted(t: &str, class: &str) -> BTreeSet<String> {
    t.lines()
        .filter(|l| l.contains(&format!("={class}(")))
        .filter_map(|l| l.split('(').nth(1)?.split(',').next().map(str::to_string))
        .collect()
}

#[test]
fn global_ids_survive_a_re_export_after_an_edit() {
    let mut m = house();
    let before = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap().0;
    let wall: i64 = m
        .sql()
        .query_row("SELECT min(id) FROM wall", [], |r| r.get(0))
        .unwrap();
    m.add_opening(
        wall,
        &OpeningSpec {
            along: 3.0,
            ..opening("window")
        },
    )
    .unwrap();
    let after = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap().0;
    for class in [
        "IFCWALL",
        "IFCSLAB",
        "IFCDOOR",
        "IFCWINDOW",
        "IFCSPACE",
        "IFCBUILDINGSTOREY",
        "IFCCOLUMN",
        "IFCWALLTYPE",
        "IFCDOORTYPE",
    ] {
        let (a, b) = (rooted(&before, class), rooted(&after, class));
        assert!(!a.is_empty(), "{class}");
        assert!(a.is_subset(&b), "{class}: ids changed by an unrelated edit");
    }
    assert_eq!(count(&after, "IFCWINDOW"), count(&before, "IFCWINDOW") + 1);
}

fn table_count(m: &Model, table: &str) -> i64 {
    m.sql()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

fn room_area(m: &Model) -> f64 {
    let ids: Vec<i64> = {
        let mut st = m.sql().prepare("SELECT id FROM room ORDER BY id").unwrap();
        let rows = st.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    ids.into_iter()
        .map(|id| m.room_quantities(id).unwrap().map_or(0.0, |q| q.area))
        .sum()
}

fn round_trip(src: &Model, schema: IfcSchema) {
    let (t, _) = export_ifc_with(src, &opts(schema)).unwrap();
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, t.as_bytes()).unwrap();
    for table in [
        "level", "wall", "opening", "slab", "room", "col", "beam", "stair", "roof",
    ] {
        assert_eq!(
            table_count(src, table),
            table_count(&back, table),
            "{schema:?}: {table}"
        );
    }
    let (a, b) = (room_area(src), room_area(&back));
    assert!(
        a > 0.0 && (a - b).abs() / a < 0.01,
        "{schema:?}: room area {a} vs {b}"
    );
    // the imported model exports the same classes
    let (t2, _) = export_ifc_with(&back, &opts(schema)).unwrap();
    for class in [
        "IFCBUILDINGSTOREY",
        "IFCWALL",
        "IFCSLAB",
        "IFCDOOR",
        "IFCWINDOW",
        "IFCSPACE",
        "IFCOPENINGELEMENT",
        "IFCCOLUMN",
        "IFCBEAM",
        "IFCROOF",
    ] {
        assert_eq!(count(&t, class), count(&t2, class), "{schema:?}: {class}");
    }
    assert_clean(&t2, "re-exported");
}

#[test]
fn the_house_round_trips_with_the_same_counts_and_areas() {
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc4x3, IfcSchema::Ifc2x3] {
        round_trip(&house(), schema);
    }
}

type Layers = Vec<(String, i64)>;

/// Wall types with their layers, wall length per level name, room area per room name; a wall
/// under a roof keeps its sloped top, so its height is not compared.
fn types_and_areas(m: &Model) -> (BTreeSet<(String, Layers)>, Layers, Layers, Vec<String>) {
    let mm = |v: f64| (v * 1000.0).round() as i64;
    let sql = m.sql();
    let mut types = BTreeSet::new();
    let mut st = sql.prepare("SELECT id, name FROM wall_type ORDER BY id").unwrap();
    let rows: Vec<(i64, String)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for (id, name) in rows {
        let mut ls = sql
            .prepare("SELECT material, thickness FROM wall_type_layer WHERE wtype=?1 ORDER BY pos")
            .unwrap();
        let layers = ls
            .query_map([id], |r| Ok((r.get::<_, String>(0)?, mm(r.get(1)?))))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        types.insert((name, layers));
    }
    let mut st = sql
        .prepare(
            "SELECT l.name, sum(sqrt((w.bx-w.ax)*(w.bx-w.ax)+(w.by-w.ay)*(w.by-w.ay)))
             FROM wall w JOIN level l ON l.id=w.level GROUP BY l.name ORDER BY l.name",
        )
        .unwrap();
    let walls = st
        .query_map([], |r| Ok((r.get::<_, String>(0)?, mm(r.get(1)?))))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut st = sql
        .prepare("SELECT r.id, l.name || '/' || r.name FROM room r JOIN level l ON l.id=r.level ORDER BY 2, 1").unwrap();
    let ids: Vec<(i64, String)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let rooms = ids
        .into_iter()
        .map(|(id, n)| (n, mm(m.room_quantities(id).unwrap().map_or(0.0, |q| q.area))))
        .collect();
    let mut st = sql
        .prepare(
            "SELECT l.name, t.name, sqrt((w.bx-w.ax)*(w.bx-w.ax)+(w.by-w.ay)*(w.by-w.ay))
             FROM wall w JOIN level l ON l.id=w.level JOIN wall_type t ON t.id=w.wtype",
        )
        .unwrap();
    let mut each: Vec<String> = st
        .query_map([], |r| {
            Ok(format!(
                "{} / {} / len {}",
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                mm(r.get(2)?)
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    each.sort();
    (types, walls, rooms, each)
}

#[test]
fn wall_types_with_their_layers_and_the_areas_survive_export_and_import() {
    let mut src = house();
    let top = src.add_level("Roof", 6.4).unwrap();
    let layers = [lay("gypsum", 0.0125), lay("air", 0.075), lay("gypsum", 0.0125)];
    let thin = src.add_wall_type("Partition 100", &layers).unwrap();
    let thick = src.add_wall_type("Concrete 400", &[lay("concrete", 0.4)]).unwrap();
    walls(&mut src, top, thin, 5.0, 4.0, 2.8);
    let attic = src.add_level("Attic", 9.6).unwrap();
    walls(&mut src, attic, thick, 3.0, 2.0, 2.8);
    let want = types_and_areas(&src);
    assert_eq!(want.0.len(), 3, "the source has three wall types in use");
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc4x3, IfcSchema::Ifc2x3] {
        let (t, _) = export_ifc_with(&src, &opts(schema)).unwrap();
        let mut back = Model::open(":memory:").unwrap();
        import_ifc(&mut back, t.as_bytes()).unwrap();
        let got = types_and_areas(&back);
        assert_eq!(got.0, want.0, "{schema:?}: wall types and layers");
        assert_eq!(got.3, want.3, "{schema:?}: each wall");
        assert_eq!(got.1, want.1, "{schema:?}: wall length per level");
        assert_eq!(got.2, want.2, "{schema:?}: room areas");
    }
}

/// The house the 1.7 release wrote: types, walls per level and rooms after export and import.
#[test]
fn the_release_house_keeps_wall_types_wall_volumes_and_room_areas() {
    let src_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../model/tests/data/golden/house_1.7.0.ddc.z");
    let packed = std::fs::read(&src_path).unwrap();
    let bytes = miniz_oxide::inflate::decompress_to_vec_zlib(&packed).expect("zlib");
    let p = std::env::temp_dir().join(format!("ddc_rt_house_{}.ddc", std::process::id()));
    std::fs::write(&p, bytes).unwrap();
    let src = Model::open(p.to_str().unwrap()).unwrap();
    let want = types_and_areas(&src);
    let vol = |m: &Model| -> Vec<String> {
        let mut st = m
            .sql()
            .prepare(
                "SELECT l.name, count(DISTINCT w.id), round(sum(q.volume), 1)
                 FROM wall w JOIN level l ON l.id=w.level LEFT JOIN wall_qty q ON q.wall=w.id
                 GROUP BY l.name ORDER BY l.name",
            )
            .unwrap();
        st.query_map([], |r| {
            Ok(format!(
                "{}: {} walls, {:?} m3",
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<f64>>(2)?
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    };
    let mut bad = vec![];
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc2x3] {
        let (t, _) = export_ifc_with(&src, &opts(schema)).unwrap();
        let mut back = Model::open(":memory:").unwrap();
        import_ifc(&mut back, t.as_bytes()).unwrap();
        let got = types_and_areas(&back);
        if got.0 != want.0 {
            bad.push(format!("{schema:?} wall types: {:?} vs {:?}", want.0, got.0));
        }
        if got.2 != want.2 {
            bad.push(format!("{schema:?} room areas: {:?} vs {:?}", want.2, got.2));
        }
        if vol(&back) != vol(&src) {
            bad.push(format!("{schema:?} walls per level: {:?} vs {:?}", vol(&src), vol(&back)));
        }
    }
    drop(src);
    let _ = std::fs::remove_file(&p);
    assert!(bad.is_empty(), "{}", bad.join("
"));
}

#[test]
fn the_section_round_trips() {
    round_trip(&section(), IfcSchema::Ifc4);
}

/// Inserts `line` before the end of the DATA section.
fn add_line(t: &str, line: &str) -> String {
    t.replacen("ENDSEC;\nEND-ISO", &format!("{line}\nENDSEC;\nEND-ISO"), 1)
}

fn first_line(t: &str, class: &str) -> String {
    t.lines()
        .find(|l| l.contains(&format!("={class}(")))
        .unwrap()
        .to_string()
}

fn rules_of(t: &str) -> BTreeSet<&'static str> {
    validate_ifc(t.as_bytes())
        .errors
        .iter()
        .map(|e| e.rule)
        .collect()
}

#[test]
fn the_validator_catches_damage() {
    let (t, _) = export_ifc_with(&house(), &opts(IfcSchema::Ifc4)).unwrap();
    assert_clean(&t, "base");
    let next = 900_000;

    // a second fill of the same opening
    let fill = first_line(&t, "IFCRELFILLSELEMENT");
    let body = fill.split_once('=').unwrap().1;
    let dup = add_line(&t, &format!("#{next}={body}"));
    assert!(
        rules_of(&dup).contains("opening-filled-once") || rules_of(&dup).contains("guid-unique")
    );

    // same GlobalId on two walls
    let wall = first_line(&t, "IFCWALL");
    let body = wall.split_once('=').unwrap().1;
    assert!(rules_of(&add_line(&t, &format!("#{next}={body}"))).contains("guid-unique"));

    // a GlobalId of the wrong length
    let g = rooted(&t, "IFCWALL").into_iter().next().unwrap();
    let bad = t.replacen(&g, "'tooshort'", 1);
    assert!(rules_of(&bad).contains("guid-format"));

    // a reference to nothing
    let dangling = add_line(&t, &format!("#{next}=IFCDIRECTION((0.,0.,#7777777));"));
    assert!(rules_of(&dangling).contains("ref-missing"));

    // a wall nobody contains
    let contain = first_line(&t, "IFCRELCONTAINEDINSPATIALSTRUCTURE");
    let cut = t.replacen(&format!("{contain}\n"), "", 1);
    assert!(rules_of(&cut).contains("element-contained"));

    // an opening that voids nothing
    let void = first_line(&t, "IFCRELVOIDSELEMENT");
    let cut = t.replacen(&format!("{void}\n"), "", 1);
    assert!(rules_of(&cut).contains("opening-voids-one"));

    // a unit that is not the metre
    let unit = t.replacen(".METRE.", ".FOOT.", 1);
    assert!(rules_of(&unit).contains("unit-length"));

    // a storey without elevation
    let sto = first_line(&t, "IFCBUILDINGSTOREY");
    let elev = sto
        .rsplit_once(',')
        .unwrap()
        .1
        .trim_end_matches(");")
        .to_string();
    let no_elev = t.replacen(&sto, &sto.replacen(&format!(",{elev});"), ",$);", 1), 1);
    assert!(rules_of(&no_elev).contains("storey-elevation"));
}

#[test]
fn rule_list_is_complete_and_unique() {
    let names: BTreeSet<_> = RULES.iter().map(|r| r.0).collect();
    assert_eq!(names.len(), RULES.len());
    assert!(RULES.len() >= 30);
}

#[test]
fn the_streamed_file_matches_the_in_memory_export() {
    let dir = std::env::temp_dir().join(format!("ifcq1-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let m = house();
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc4x3, IfcSchema::Ifc2x3] {
        let path = dir.join(format!("{schema:?}.ifc"));
        let stats =
            ddc_io::ifc::export_ifc_file_with(&m, &path, "model.ifc", None, &opts(schema)).unwrap();
        let file = std::fs::read_to_string(&path).unwrap();
        assert_eq!(stats.bytes, file.len() as u64);
        let side = format!("{schema:?}.ifc.");
        let left = std::fs::read_dir(&dir).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().starts_with(&side));
        assert!(!left, "a side file of {schema:?} is left");
        let (mem, _) = export_ifc_with(&m, &opts(schema)).unwrap();
        assert_clean(&file, "streamed");
        assert_eq!(file.lines().count(), mem.lines().count(), "{schema:?}");
        for class in [
            "IFCWALL",
            "IFCSLAB",
            "IFCDOOR",
            "IFCWINDOW",
            "IFCSPACE",
            "IFCRELDEFINESBYTYPE",
        ] {
            assert_eq!(
                count(&file, class),
                count(&mem, class),
                "{schema:?}: {class}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn load_bearing_integers_become_booleans_in_both_export_paths() {
    use rusqlite::types::Value;
    let mut m = house();
    let first = |m: &Model, t: &str| -> i64 {
        m.sql()
            .query_row(&format!("SELECT min(id) FROM {t}"), [], |r| r.get(0))
            .unwrap()
    };
    let (w, s) = (first(&m, "wall"), first(&m, "slab"));
    let props = [
        ("wall", w, "Pset_WallCommon.LoadBearing", Value::Integer(1)),
        (
            "wall",
            w,
            "Pset_WallCommon.FireRating",
            Value::Text("EI60".into()),
        ),
        ("slab", s, "Pset_SlabCommon.LoadBearing", Value::Integer(0)),
        (
            "slab",
            s,
            "Pset_SlabCommon.FireRating",
            Value::Text("REI90".into()),
        ),
    ];
    for (k, id, key, v) in props {
        m.set_prop(k, id, key, Some((v, ""))).unwrap();
    }
    let (mem, _) = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap();
    let dir = std::env::temp_dir().join(format!("ifcq1-lb-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("lb.ifc");
    ddc_io::ifc::export_ifc_file_with(&m, &p, "model.ifc", None, &opts(IfcSchema::Ifc4)).unwrap();
    let file = std::fs::read_to_string(&p).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    for t in [&mem, &file] {
        assert!(t.contains("'LoadBearing',$,IFCBOOLEAN(.T.)"), "wall");
        assert!(t.contains("'LoadBearing',$,IFCBOOLEAN(.F.)"), "slab");
        assert!(t.contains("'FireRating',$,IFCLABEL('EI60')"));
        assert!(t.contains("'FireRating',$,IFCLABEL('REI90')"));
        assert_clean(t, "load bearing");
    }
}

#[test]
fn map_conversion_is_written_only_when_the_crs_is_known() {
    let has = |m: &Model| {
        let t = export_ifc_with(m, &opts(IfcSchema::Ifc4)).unwrap().0;
        assert_clean(&t, "georeference");
        (count(&t, "IFCMAPCONVERSION"), count(&t, "IFCPROJECTEDCRS"))
    };
    let mut m = house();
    assert_eq!(has(&m), (1, 1));
    // latitude, longitude and a base point without a coordinate system: nothing is guessed
    m.set_site(&SiteProps {
        crs_code: String::new(),
        crs_name: String::new(),
        ..site()
    })
    .unwrap();
    assert_eq!(has(&m), (0, 0));
    // a stored coordinate system is written as it is, with the vertical datum
    m.set_site(&SiteProps {
        crs_code: "EPSG:25832".into(),
        crs_name: "ETRS89 / UTM zone 32N".into(),
        crs_vertical: "EPSG:5783".into(),
        latitude: 0.0,
        longitude: 0.0,
        ..site()
    })
    .unwrap();
    let t = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap().0;
    assert!(t.contains("IFCPROJECTEDCRS('EPSG:25832','ETRS89 / UTM zone 32N',$,'EPSG:5783',"));
    assert_eq!(has(&m), (1, 1));
    // no site at all
    let plain = Model::open(":memory:").unwrap();
    assert_eq!(has(&plain), (0, 0));
}

fn exported(m: &Model) -> String {
    export_ifc_with(m, &opts(IfcSchema::Ifc4)).unwrap().0
}

#[test]
fn coordinate_system_survives_export_and_import() {
    let m = house();
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, exported(&m).as_bytes()).unwrap();
    let s = back.site().unwrap();
    assert_eq!(s.crs_code, "EPSG:32632");
    assert_eq!(s.crs_name, "WGS 84 / UTM zone 32N");
    assert!((s.base.0 - 691_000.0).abs() < 1e-3 && (s.base.1 - 5_335_000.0).abs() < 1e-3);
    assert!((s.north_deg - 20.0).abs() < 1e-6, "{}", s.north_deg);
    // a file without a map conversion leaves the site without a coordinate system
    let mut plain = house();
    let no_crs = SiteProps {
        crs_code: String::new(),
        ..site()
    };
    plain.set_site(&no_crs).unwrap();
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, exported(&plain).as_bytes()).unwrap();
    assert_eq!(back.site().unwrap().crs_code, "");
    // an existing coordinate system is not overwritten by the file
    let mut keep = Model::open(":memory:").unwrap();
    let own = SiteProps {
        crs_code: "EPSG:2056".into(),
        ..Default::default()
    };
    keep.set_site(&own).unwrap();
    import_ifc(&mut keep, exported(&m).as_bytes()).unwrap();
    assert_eq!(keep.site().unwrap().crs_code, "EPSG:2056");
}

#[test]
fn ifc2x3_keeps_the_georeference_on_the_site_as_the_guide_for_ifc2x3_says() {
    let t = export_ifc_with(&house(), &opts(IfcSchema::Ifc2x3)).unwrap().0;
    assert!(!t.contains("IFCMAPCONVERSION(") && !t.contains("IFCPROJECTEDCRS("), "IFC4-only entities in IFC2X3");
    let site = attrs(&t, "IFCSITE");
    assert!(site[9].starts_with("(48,") && site[10].starts_with("(11,"), "RefLatitude/RefLongitude: {site:?}");
    assert_eq!(site[11], "520.", "RefElevation");
    let line_of = |id: &str| t.lines().find(|l| l.starts_with(&format!("{id}="))).unwrap_or_else(|| panic!("no {id}"));
    let site_id = t.lines().find(|l| l.contains("=IFCSITE(")).unwrap().split('=').next().unwrap().to_string();
    // property name -> value of one set, which must be related to the site
    let set = |name: &str| -> Vec<(String, String)> {
        let pset = t.lines().find(|l| l.contains("=IFCPROPERTYSET(") && l.contains(&format!("'{name}'"))).unwrap_or_else(|| panic!("no {name}"));
        let pid = pset.split('=').next().unwrap();
        let rel = t.lines().find(|l| l.contains("=IFCRELDEFINESBYPROPERTIES(") && l.trim_end().ends_with(&format!(",{pid});"))).unwrap();
        assert!(rel.contains(&format!("({site_id})")), "{name} is not on the site: {rel}");
        let ps = &pset[pset.rfind('(').unwrap() + 1..pset.rfind(')').unwrap() - 1];
        ps.split(',')
            .map(|id| {
                let a = attrs(line_of(id), "IFCPROPERTYSINGLEVALUE");
                (a[0].trim_matches('\'').to_string(), a[2].clone())
            })
            .collect()
    };
    let map = set("ePSet_MapConversion");
    let val = |s: &[(String, String)], n: &str| s.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone()).unwrap_or_else(|| panic!("no {n} in {s:?}"));
    assert_eq!(val(&map, "Eastings"), "IFCLENGTHMEASURE(691000.)");
    assert_eq!(val(&map, "Northings"), "IFCLENGTHMEASURE(5335000.)");
    assert_eq!(val(&map, "OrthogonalHeight"), "IFCLENGTHMEASURE(520.)");
    let num = |v: String| v[v.find('(').unwrap() + 1..v.len() - 1].parse::<f64>().unwrap();
    let a = 20f64.to_radians();
    assert!((num(val(&map, "XAxisAbscissa")) - a.cos()).abs() < 1e-6 && (num(val(&map, "XAxisOrdinate")) + a.sin()).abs() < 1e-6, "{map:?}");
    assert_eq!(num(val(&map, "Scale")), 1.0);
    let crs = set("ePSet_ProjectedCRS");
    assert_eq!(val(&crs, "Name"), "IFCLABEL('EPSG:32632')");
    assert_eq!(val(&crs, "Description"), "IFCTEXT('WGS 84 / UTM zone 32N')");
    assert_eq!(val(&crs, "MapUnit"), "IFCLABEL('METRE')");
}

/// Top-level attributes of the STEP line that holds `class`.
fn attrs(t: &str, class: &str) -> Vec<String> {
    let l = t
        .lines()
        .find(|l| l.contains(&format!("={class}(")))
        .unwrap_or_else(|| panic!("no {class}"));
    let body = &l[l.find('(').unwrap() + 1..l.rfind(')').unwrap()];
    let (mut out, mut depth, mut cur, mut quoted) = (vec![], 0, String::new(), false);
    for ch in body.chars() {
        match ch {
            '\'' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth -= 1,
            ',' if !quoted && depth == 0 => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(ch);
    }
    out.push(cur);
    out
}

fn house_with_grid_and_colour() -> Model {
    let mut m = house();
    m.add_grid(&ddc_model::GridSpec {
        name: None,
        a: (0.0, -1.0),
        b: (0.0, 7.0),
        bulge: 0.0,
        base_level: None,
        top_level: None,
        bubble_start: true,
        bubble_end: true,
    })
    .unwrap();
    m.set_material("brick", &ddc_model::MaterialSpec {
        name: "brick".into(),
        color: Some(0xAA5533),
        hatch: "none".into(),
        density: None,
        conductivity: None,
        specific_heat: None,
        note: String::new(),
    })
    .unwrap();
    m
}

#[test]
fn ifc2x3_project_and_grid_have_the_schema_attribute_counts() {
    let m = house_with_grid_and_colour();
    let t = export_ifc_with(&m, &opts(IfcSchema::Ifc2x3)).unwrap().0;
    let p = attrs(&t, "IFCPROJECT");
    assert_eq!(p.len(), 9, "{p:?}");
    assert!(p[7].starts_with("(#"), "contexts: {}", p[7]);
    let units = p[8].trim_start_matches('#');
    assert!(t.contains(&format!("#{units}=IFCUNITASSIGNMENT(")), "units: {}", p[8]);
    assert_eq!(attrs(&t, "IFCGRID").len(), 10);
    let t4 = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap().0;
    assert_eq!(attrs(&t4, "IFCPROJECT").len(), 9);
    assert_eq!(attrs(&t4, "IFCGRID").len(), 11);
    assert_clean(&t, "ifc2x3 grid");
}

#[test]
fn ifc2x3_styles_go_through_presentation_style_assignments() {
    let m = house_with_grid_and_colour();
    let t = export_ifc_with(&m, &opts(IfcSchema::Ifc2x3)).unwrap().0;
    assert!(count(&t, "IFCSTYLEDITEM") >= 1);
    for l in t.lines().filter(|l| l.contains("=IFCSTYLEDITEM(")) {
        let id = l.split("(($").next().and_then(|_| l.split("(#").nth(1));
        let id = id.and_then(|x| x.split(')').next()).unwrap();
        assert!(
            t.contains(&format!("#{id}=IFCPRESENTATIONSTYLEASSIGNMENT((#")),
            "{l}"
        );
    }
    let t4 = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap().0;
    assert_eq!(count(&t4, "IFCPRESENTATIONSTYLEASSIGNMENT"), 0);
}

#[test]
fn every_written_entity_is_in_the_schema_table() {
    let m = house_with_grid_and_colour();
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc4x3, IfcSchema::Ifc2x3] {
        let t = export_ifc_with(&m, &opts(schema)).unwrap().0;
        let rep = validate_ifc(t.as_bytes());
        let bad: Vec<_> = rep
            .errors
            .iter()
            .filter(|e| matches!(e.rule, "entity-known" | "arity" | "attr-type"))
            .collect();
        assert!(bad.is_empty(), "{schema:?}: {bad:?}");
    }
    // a class outside the table, and a class the schema lacks, are findings
    let t = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap().0;
    let at = t.rfind("ENDSEC;").unwrap();
    let odd = format!("{}#99999=IFCSURELYUNKNOWN(1);\n{}", &t[..at], &t[at..]);
    let rep = validate_ifc(odd.as_bytes());
    assert!(rep.errors.iter().any(|e| e.rule == "entity-known" && e.entity == 99999));
    let t2 = export_ifc_with(&m, &opts(IfcSchema::Ifc2x3)).unwrap().0;
    let at = t2.rfind("ENDSEC;").unwrap();
    let door = format!("{}#99998=IFCDOORTYPE($);\n{}", &t2[..at], &t2[at..]);
    let rep = validate_ifc(door.as_bytes());
    assert!(rep.errors.iter().any(|e| e.rule == "entity-known" && e.entity == 99998));
}

#[test]
fn type_ids_differ_between_projects() {
    let guids = |m: &Model| -> BTreeSet<String> {
        let t = export_ifc_with(m, &opts(IfcSchema::Ifc4)).unwrap().0;
        t.lines()
            .filter(|l| l.contains("=IFCWALLTYPE(") || l.contains("=IFCSLABTYPE("))
            .map(|l| l.split('\'').nth(1).unwrap().to_string())
            .collect()
    };
    let (a, b) = (house(), house());
    let ga = guids(&a);
    assert!(!ga.is_empty());
    assert_eq!(ga, guids(&a), "same project, same ids");
    assert!(ga.is_disjoint(&guids(&b)), "merged projects must not share type ids");
}

#[test]
fn standard_common_properties_use_their_defined_types() {
    use rusqlite::types::Value;
    let mut m = house();
    let w: i64 = m
        .sql()
        .query_row("SELECT min(id) FROM wall", [], |r| r.get(0))
        .unwrap();
    for (k, v) in [
        ("Pset_WallCommon.FireRating", Value::Text("EI60".into())),
        ("Pset_WallCommon.Reference", Value::Text("W-1".into())),
        ("Pset_WallCommon.Note", Value::Text("free text".into())),
    ] {
        m.set_prop("wall", w, k, Some((v, ""))).unwrap();
    }
    let t = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap().0;
    assert!(t.contains("IFCPROPERTYSINGLEVALUE('FireRating',$,IFCLABEL('EI60'),$)"));
    assert!(t.contains("IFCPROPERTYSINGLEVALUE('Reference',$,IFCIDENTIFIER('W-1'),$)"));
    assert!(t.contains("IFCPROPERTYSINGLEVALUE('Note',$,IFCTEXT('free text'),$)"));
}

#[test]
fn the_header_time_is_pinned_only_by_the_option() {
    let m = house();
    let a = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap().0;
    let b = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap().0;
    assert_eq!(a, b, "fixed time stamp: identical bytes");
    assert!(a.contains(&format!("'{STAMP}'")));
}

#[test]
fn attribute_kinds_are_checked_against_the_schema() {
    let m = house();
    let t = exported(&m);
    let at = t.rfind("ENDSEC;").unwrap();
    let with = |line: &str| format!("{}{line}\n{}", &t[..at], &t[at..]);
    let bad = |line: &str| {
        let rep = validate_ifc(with(line).as_bytes());
        rep.errors.iter().any(|e| e.rule == "attr-type" && e.entity == 99990)
    };
    assert!(!bad("#99990=IFCDIRECTION((0.,0.,1.));"));
    assert!(bad("#99990=IFCDIRECTION($);"), "$ in a required attribute");
    assert!(bad("#99990=IFCDIRECTION('x');"), "literal where a list is declared");
    assert!(bad("#99990=IFCCARTESIANPOINT((0,0,0));"), "integers where reals are declared");
    assert!(bad("#99990=IFCCARTESIANPOINT(#1);"), "reference where a list is declared");
    assert!(bad("#99990=IFCSIUNIT(.LENGTHUNIT.,.LENGTHUNIT.,$,.METRE.);"), "derived must be *");
    assert!(bad("#99990=IFCSIUNIT(*,.LENGTHUNIT.,$,.NOSUCHNAME.);"), "enumeration value");
    assert!(!bad("#99990=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);"));
}

fn house_with_zone_and_separator() -> Model {
    let mut m = house();
    let (level, room): (i64, i64) = {
        let sql = m.sql();
        (
            sql.query_row("SELECT min(id) FROM level", [], |r| r.get(0)).unwrap(),
            sql.query_row("SELECT min(id) FROM room", [], |r| r.get(0)).unwrap(),
        )
    };
    m.add_zone(&ddc_model::ZoneSpec {
        name: "Zone A".into(),
        rooms: vec![room],
    })
    .unwrap();
    m.add_room_sep(&ddc_model::SepSpec {
        level,
        a: (1.0, 1.0),
        b: (3.0, 1.0),
    })
    .unwrap();
    m
}

#[test]
fn group_assignments_leave_related_objects_type_empty_in_every_schema() {
    let m = house_with_zone_and_separator();
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc4x3, IfcSchema::Ifc2x3] {
        let t = export_ifc_with(&m, &opts(schema)).unwrap().0;
        let a = attrs(&t, "IFCRELASSIGNSTOGROUP");
        assert_eq!(a.len(), 7, "{schema:?}");
        assert_eq!(a[5], "$", "{schema:?}: RelatedObjectsType");
        assert_clean(&t, "group assignment");
    }
}

#[test]
fn doors_use_operation_types_that_exist_in_ifc4x3() {
    let m = house();
    let t = export_ifc_with(&m, &opts(IfcSchema::Ifc4x3)).unwrap().0;
    assert!(!t.contains("DOUBLE_PANEL"), "RC names are not in the released schema");
    let door = attrs(&t, "IFCDOOR");
    assert_eq!(door.len(), 13);
    assert!(door[11].starts_with(".SINGLE_SWING_"), "{}", door[11]);
    let ty = attrs(&t, "IFCDOORTYPE");
    assert_eq!(ty.len(), 13);
    assert_clean(&t, "ifc4x3 doors");
}

#[test]
fn virtual_elements_have_a_predefined_type_only_in_ifc4x3() {
    let m = house_with_zone_and_separator();
    let n = |schema| {
        let t = export_ifc_with(&m, &opts(schema)).unwrap().0;
        assert_clean(&t, "separator");
        attrs(&t, "IFCVIRTUALELEMENT").len()
    };
    assert_eq!(n(IfcSchema::Ifc4x3), 9);
    assert_eq!(n(IfcSchema::Ifc4), 8);
    assert_eq!(n(IfcSchema::Ifc2x3), 8);
}

/// Two columns and a beam between them with a stirrup set: bars and the analytical model.
fn frame_with_bars() -> Model {
    use ddc_model::{LoadCase, RebarHook, RebarLayout, RebarPath, RebarSetSpec};
    let mut m = Model::open(":memory:").unwrap();
    // a load case: the project has analysis input, so its analytical model is exported
    m.add_load_case(&LoadCase {
        id: 0,
        name: "G".into(),
        category: "permanent".into(),
        self_weight: true,
        note: String::new(),
        locked: false,
        src: "manual".into(),
    })
    .unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let l1 = m.add_level("L1", 3.0).unwrap();
    let ct = m
        .add_member_type("RC 400", &MemberShape::Rect { b: 0.4, h: 0.4 }, "Concrete")
        .unwrap();
    let bt = m
        .add_member_type("RC 300x500", &MemberShape::Rect { b: 0.3, h: 0.5 }, "Concrete")
        .unwrap();
    for x in [0.0, 6.0] {
        m.add_column(&ColumnSpec {
            level: l0,
            top_level: Some(l1),
            member_type: ct,
            structural: true,
            at: (x, 0.0),
            base_offset: 0.0,
            top_offset: 0.0,
            rotation: 0.0,
            top_at: None,
        })
        .unwrap();
    }
    let b = m
        .add_beam(&BeamSpec {
            top_level: None,
            level: l0,
            member_type: bt,
            a: (0.0, 0.0, 3.0),
            b: (6.0, 0.0, 3.0),
            bulge: 0.0,
            yjust: Just::Center,
            zjust: Just::Center,
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::Auto,
            join_end: BeamJoin::Auto,
        })
        .unwrap();
    let t8 = m
        .rebar_types()
        .unwrap()
        .into_iter()
        .find(|t| (t.d - 0.008).abs() < 1e-9)
        .unwrap();
    m.add_rebar_sets(&[RebarSetSpec {
        host_kind: "beam".into(),
        host: b,
        rtype: t8.id,
        layout: RebarLayout::Stirrup {
            rule: RebarPath::Fixed(4),
            hook: RebarHook::H135,
        },
        mark: Some("S1".into()),
    }])
    .unwrap();
    m
}

#[test]
fn reinforcement_and_analytical_model_are_translated_for_ifc2x3() {
    let m = frame_with_bars();
    let t4 = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap().0;
    let (t, warnings) = export_ifc_with(&m, &opts(IfcSchema::Ifc2x3)).unwrap();
    assert_clean(&t4, "frame ifc4");
    assert_clean(&t, "frame ifc2x3");
    for class in [
        "IFCREINFORCINGBAR",
        "IFCSTRUCTURALANALYSISMODEL",
        "IFCSTRUCTURALCURVEMEMBER",
        "IFCSTRUCTURALPOINTCONNECTION",
        "IFCRELCONNECTSSTRUCTURALMEMBER",
        "IFCBOUNDARYNODECONDITION",
        "IFCRELASSIGNSTOGROUP",
    ] {
        let n = count(&t4, class);
        assert!(n > 0, "{class} missing in IFC4");
        assert_eq!(count(&t, class), n, "{class}");
    }
    // the axis of each curve member is kept in a property set, not lost
    let members = count(&t, "IFCSTRUCTURALCURVEMEMBER");
    assert_eq!(t.matches("'DDC_StructuralMember'").count(), members);
    assert!(t.contains("'LocalAxisZ'"));
    // IfcBoundaryNodeCondition of IFC2X3: -1 is a fixed degree of freedom, 0 a free one
    let cond: Vec<&str> = t.lines().filter(|l| l.contains("=IFCBOUNDARYNODECONDITION(")).collect();
    assert!(cond.iter().any(|l| l.contains(",-1.,") || l.contains(",-1.)")), "{cond:?}");
    assert!(cond.iter().all(|l| !l.contains("IFCBOOLEAN")), "{cond:?}");
    assert!(warnings.iter().any(|w| w.contains("no axis")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("stiffness")), "{warnings:?}");
    // the shared placement of the analysis model goes to a property set, with a warning
    assert!(warnings.iter().any(|w| w.contains("shared placement")), "{warnings:?}");
    let model_sets = pset_props(&t, "DDC_AnalysisModel");
    assert_eq!(model_sets.len(), count(&t, "IFCSTRUCTURALANALYSISMODEL"));
    for n in ["LocationX", "LocationY", "LocationZ", "AxisZ", "RefDirectionX"] {
        assert!(model_sets[0].iter().any(|p| p == n), "{n} in {:?}", model_sets[0]);
    }
    // sweep of the bar: the representation type IFC2X3 knows
    assert!(t.contains("'SweptSolid'") && !t.contains("AdvancedSweptSolid"));
    assert_eq!(count(&t, "IFCSWEPTDISKSOLID"), count(&t4, "IFCSWEPTDISKSOLID"));
    assert_eq!(count(&t, "IFCINDEXEDPOLYCURVE"), 0);
}

/// Names of the properties of every property set called `set`.
fn pset_props(t: &str, set: &str) -> Vec<Vec<String>> {
    let by_id: std::collections::HashMap<&str, &str> =
        t.lines().filter_map(|l| l.split_once('=')).collect();
    t.lines()
        .filter(|l| l.contains("=IFCPROPERTYSET(") && l.contains(&format!(",'{set}',")))
        .map(|l| {
            let list = l.rsplit_once(",(").unwrap().1.trim_end_matches("));");
            list.split(',')
                .filter(|id| !id.is_empty())
                .map(|id| by_id[id].split('\'').nth(1).unwrap().to_string())
                .collect()
        })
        .collect()
}

#[test]
fn a_stored_set_takes_the_missing_common_properties_instead_of_blocking_them() {
    let mut m = house();
    let slab: i64 = m
        .sql()
        .query_row("SELECT min(id) FROM slab", [], |r| r.get(0))
        .unwrap();
    let fire = rusqlite::types::Value::Text("REI90".into());
    m.set_prop("slab", slab, "Pset_SlabCommon.FireRating", Some((fire, ""))).unwrap();
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc2x3] {
        let (t, _) = export_ifc_with(&m, &opts(schema)).unwrap();
        assert_clean(&t, "merged sets");
        let sets = pset_props(&t, "Pset_SlabCommon");
        let stored: Vec<_> = sets.iter().filter(|p| p.iter().any(|n| n == "FireRating")).collect();
        assert_eq!(stored.len(), 1, "{schema:?}: {sets:?}");
        assert!(stored[0].iter().any(|n| n == "IsExternal"), "{schema:?}: {stored:?}");
        for set in &sets {
            let names: BTreeSet<_> = set.iter().collect();
            assert_eq!(names.len(), set.len(), "{schema:?}: duplicate property in {set:?}");
        }
    }
}

fn quantity(t: &str, class: &str, name: &str) -> Vec<f64> {
    t.lines()
        .filter(|l| l.contains(&format!("{class}('{name}'")))
        .filter_map(|l| l.split(',').nth(3)?.trim_end_matches(';').trim_end_matches(')').parse::<f64>().ok())
        .collect()
}

fn model_with_roof_stair_ceiling_and_mep() -> Model {
    use ddc_model::{CeilingSpec, MepDomain, MepSection, MepShape, RunSpec, SystemKind};
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("Ground", 0.0).unwrap();
    let l2 = m.add_level("First", 3.2).unwrap();
    let st = m.add_slab_type("Slab 250", &[lay("concrete", 0.25)]).unwrap();
    m.add_roof(&RoofSpec {
        level: l2,
        slab_type: st,
        offset: 3.0,
        overhang: 0.4,
        fascia: 0.0,
        kind: RoofKind::Footprint {
            ring: vec![(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)],
            slopes: vec![Some(30.0), None, Some(30.0), None],
            mansard: None,
        },
    })
    .unwrap();
    m.add_stair(&StairSpec::straight(l1, l2, (5.0, 1.0), 0.0)).unwrap();
    m.add_ceiling(&CeilingSpec {
        level: l1,
        slab_type: st,
        height: 2.7,
        outer: vec![(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)],
        holes: vec![],
    })
    .unwrap();
    slab(&mut m, l1, st, 8.0, 6.0);
    // 0.6 m of rise at 1:12 over 7.2 m of run
    let mut ramp = ddc_model::RampSpec::new(l1, None, vec![(20.0, 5.0), (27.2, 5.0)]);
    ramp.top_offset = 0.6;
    m.add_ramp(&ramp).unwrap();
    let cw = m.add_mep_system("CW-1", SystemKind::ColdWater).unwrap();
    m.add_mep_run(
        &RunSpec::pipe(
            cw,
            l1,
            ddc_model::PipeMaterial::Copper,
            25,
            vec![(0.0, 2.0, 0.5), (8.0, 2.0, 0.5)],
        )
        .unwrap(),
    )
    .unwrap();
    let sa = m.add_mep_system("SA-1", SystemKind::SupplyAir).unwrap();
    m.add_mep_run(&RunSpec::new(
        sa,
        l1,
        MepSection::new(MepDomain::Duct, MepShape::Rect { w: 0.4, h: 0.2 }),
        vec![(0.0, 0.0, 2.7), (5.0, 0.0, 2.7)],
    ))
    .unwrap();
    m
}

#[test]
fn roofs_stairs_ceilings_and_mep_segments_carry_base_quantities() {
    let m = model_with_roof_stair_ceiling_and_mep();
    for (schema, name) in [
        (IfcSchema::Ifc4, "IFC4"),
        (IfcSchema::Ifc4x3, "IFC4X3"),
        (IfcSchema::Ifc2x3, "IFC2X3"),
    ] {
        let (t, _) = export_ifc_with(&m, &opts(schema)).unwrap();
        assert_clean(&t, name);
        for (set, class) in [
            ("Qto_RoofBaseQuantities", "IFCROOF"),
            ("Qto_StairFlightBaseQuantities", "IFCSTAIRFLIGHT"),
            ("Qto_CoveringBaseQuantities", "IFCCOVERING"),
            ("Qto_DuctSegmentBaseQuantities", "SEGMENT"),
        ] {
            assert!(sets_on(&t, qto(schema, set), class) > 0, "{name}: {set}");
        }
        let flights = count(&t, "IFCSTAIRFLIGHT");
        assert!(flights > 0, "{name}: the stair has flights");
        assert_eq!(sets_on(&t, qto(schema, "Qto_StairFlightBaseQuantities"), "IFCSTAIRFLIGHT"), flights, "{name}");
        assert!(quantity(&t, "IFCQUANTITYVOLUME", "NetVolume").iter().all(|v| *v > 0.0));
        let plan = quantity(&t, "IFCQUANTITYAREA", "ProjectedArea");
        assert_eq!(plan.len(), 1, "{name}");
        assert!(plan[0] > 47.0 && plan[0] < 61.0, "{name}: roof plan area {}", plan[0]);
        let gross = quantity(&t, "IFCQUANTITYAREA", "GrossArea");
        assert!(gross.iter().any(|a| (a - 12.0).abs() < 1e-6), "{name}: ceiling 4 x 3 m");
        assert!(gross.iter().any(|a| *a > plan[0] * 1.05), "{name}: sloped roof is larger than its plan");
        let len = quantity(&t, "IFCQUANTITYLENGTH", "Length");
        assert!(len.iter().any(|l| (l - 5.0).abs() < 1e-9), "{name}: duct length");
        let section = quantity(&t, "IFCQUANTITYAREA", "GrossCrossSectionArea");
        assert!(section.iter().any(|a| (a - 0.08).abs() < 1e-9), "{name}: duct 0.4 x 0.2");
    }
}

/// The quantity set name of `schema`: IFC2X3 has no Qto_ templates, every set is BaseQuantities.
fn qto(schema: IfcSchema, set: &str) -> &str {
    if matches!(schema, IfcSchema::Ifc2x3) {
        "BaseQuantities"
    } else {
        set
    }
}

/// Elements whose class line contains `class` that a property or quantity set named `set` is
/// assigned to.
fn sets_on(t: &str, set: &str, class: &str) -> usize {
    let line = |id: &str| t.lines().find(|l| l.starts_with(&format!("{id}="))).unwrap_or_default();
    let named = format!("'{set}'");
    t.lines()
        .filter(|l| l.contains("=IFCRELDEFINESBYPROPERTIES("))
        .filter_map(|l| {
            let body = l.trim_end_matches(");");
            let (objs, def) = body.rsplit_once(",")?;
            let objs = objs.rsplit_once("(")?.1.trim_end_matches(')');
            line(def).contains(&named).then(|| objs.split(',').filter(|o| line(o).contains(class)).count())
        })
        .sum()
}

fn line_of_class<'a>(t: &'a str, class: &str) -> &'a str {
    t.lines().find(|l| l.contains(&format!("={class}("))).unwrap_or_default()
}

fn property_metres(t: &str, name: &str) -> Vec<f64> {
    t.lines()
        .filter(|l| l.contains(&format!("IFCPROPERTYSINGLEVALUE('{name}',$,IFCPOSITIVELENGTHMEASURE(")))
        .filter_map(|l| l.split("MEASURE(").nth(1)?.split(')').next()?.parse::<f64>().ok())
        .collect()
}

#[test]
fn names_predefined_types_types_styles_and_standard_psets_of_the_export() {
    let m = model_with_roof_stair_ceiling_and_mep();
    for (schema, name) in [
        (IfcSchema::Ifc4, "IFC4"),
        (IfcSchema::Ifc4x3, "IFC4X3"),
        (IfcSchema::Ifc2x3, "IFC2X3"),
    ] {
        let (t, _) = export_ifc_with(&m, &opts(schema)).unwrap();
        assert_clean(&t, name);
        // names carry the type, the slab on the lowest level lies on the ground
        let floor: Vec<&str> = t
            .lines()
            .filter(|l| l.contains("=IFCSLAB(") && l.contains("'Floor:Slab 250:"))
            .collect();
        assert_eq!(floor.len(), 1, "{name}");
        assert!(floor[0].contains(".BASESLAB."), "{name}: {}", floor[0]);
        assert!(line_of_class(&t, "IFCROOF").contains("'Roof:Slab 250:"), "{name}");
        assert!(line_of_class(&t, "IFCCOVERING").contains("'Ceiling:Slab 250:"), "{name}");
        assert!(line_of_class(&t, "IFCROOF").contains(".GABLE_ROOF."), "{name}: two sloped sides");
        // ramp flights and pipes
        let flights = count(&t, "IFCRAMPFLIGHT");
        assert!(flights > 0, "{name}");
        assert_eq!(sets_on(&t, qto(schema, "Qto_RampFlightBaseQuantities"), "IFCRAMPFLIGHT"), flights, "{name}");
        let outer = property_metres(&t, "OuterDiameter");
        let inner = property_metres(&t, "InnerDiameter");
        assert_eq!((outer.len(), inner.len()), (1, 1), "{name}");
        assert!(outer[0] > 0.01 && outer[0] < 0.1 && inner[0] < outer[0], "{name}: {outer:?} {inner:?}");
        assert_eq!(property_metres(&t, "NominalDiameter"), vec![0.025], "{name}");
        assert_eq!(t.matches("'Pset_DistributionSystemCommon'").count(), 2, "{name}");
        // segment types
        let typed = if matches!(schema, IfcSchema::Ifc2x3) { 0 } else { 1 };
        assert_eq!(count(&t, "IFCDUCTSEGMENTTYPE"), typed, "{name}");
        assert_eq!(count(&t, "IFCPIPESEGMENTTYPE"), typed, "{name}");
        // display colours on the bodies of the segments, which have no material
        let styled = t.lines().filter(|l| l.contains("=IFCSTYLEDITEM(#")).count();
        assert_eq!(styled, if typed == 1 { 2 } else { 0 }, "{name}");
    }
}

fn type_of_class(t: &str, class: &str) -> Vec<String> {
    t.lines()
        .filter(|l| l.contains(&format!("={class}(")))
        .filter_map(|l| l.split('\'').nth(3).map(str::to_string))
        .collect()
}

#[test]
fn model_types_of_stairs_railings_ceilings_and_roofs_become_type_objects_and_joins_are_linked() {
    use ddc_model::{CeilingSpec, RailingHost, RailingSpec};
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("Ground", 0.0).unwrap();
    let l2 = m.add_level("First", 3.2).unwrap();
    let wt = m.add_wall_type("Brick 300", &[lay("brick", 0.3)]).unwrap();
    let st = m.add_slab_type("Slab 250", &[lay("concrete", 0.25)]).unwrap();
    let w = walls(&mut m, l1, wt, 8.0, 6.0, 3.0);
    let typed = m.elem_type_add("stair", "Main stair").unwrap();
    let s1 = m.add_stair(&StairSpec::straight(l1, l2, (12.0, 1.0), 0.0)).unwrap();
    m.set_elem_type("stair", s1, Some(typed)).unwrap();
    // a stair without a type gets no type object
    m.add_stair(&StairSpec::straight(l1, l2, (20.0, 1.0), 0.0)).unwrap();
    let glass = m.elem_type_add("railing", "Glass 1100").unwrap();
    let r1 = m
        .add_railing(&RailingSpec::new(l1, RailingHost::Path(vec![(0.0, 10.0, 0.0), (4.0, 10.0, 0.0)])))
        .unwrap();
    m.set_elem_type("railing", r1, Some(glass)).unwrap();
    m.add_ceiling(&CeilingSpec {
        level: l1,
        slab_type: st,
        height: 2.7,
        outer: vec![(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)],
        holes: vec![],
    })
    .unwrap();
    m.add_roof(&RoofSpec {
        level: l2,
        slab_type: st,
        offset: 3.0,
        overhang: 0.4,
        fascia: 0.0,
        kind: RoofKind::Footprint {
            ring: vec![(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)],
            slopes: vec![Some(30.0); 4],
            mansard: None,
        },
    })
    .unwrap();
    assert_eq!(w.len(), 4);
    for (schema, name) in [(IfcSchema::Ifc4, "IFC4"), (IfcSchema::Ifc4x3, "IFC4X3"), (IfcSchema::Ifc2x3, "IFC2X3")] {
        let (t, _) = export_ifc_with(&m, &opts(schema)).unwrap();
        assert_clean(&t, name);
        let legacy = schema == IfcSchema::Ifc2x3;
        assert_eq!(type_of_class(&t, "IFCCOVERINGTYPE"), vec!["Slab 250"], "{name}");
        assert_eq!(type_of_class(&t, "IFCRAILINGTYPE"), vec!["Glass 1100"], "{name}");
        if !legacy {
            assert_eq!(type_of_class(&t, "IFCSTAIRTYPE"), vec!["Main stair"], "{name}: one type for the typed stair only");
            assert_eq!(type_of_class(&t, "IFCROOFTYPE"), vec!["Slab 250"], "{name}");
        }
        // four walls of a closed box meet at four corners
        assert_eq!(count(&t, "IFCRELCONNECTSPATHELEMENTS"), 4, "{name}");
        assert!(t.contains(".ATEND.,.ATSTART.") || t.contains(".ATSTART.,.ATEND."), "{name}");
    }
}

fn georef_of(m: &Model) -> (SiteProps, (f64, f64)) {
    let s = m.site().unwrap();
    let axis = s.x_axis();
    (s, axis)
}

#[test]
fn georeference_survives_open_save_reopen() {
    let mut m = house();
    m.set_site(&SiteProps {
        scale: 0.9996,
        north_deg: 33.5,
        base: (691_234.567, 5_335_432.1, 519.25),
        crs_vertical: "EPSG:5783".into(),
        ..site()
    })
    .unwrap();
    let (want, want_axis) = georef_of(&m);
    let first = exported(&m);
    let mut opened = Model::open(":memory:").unwrap();
    import_ifc(&mut opened, first.as_bytes()).unwrap();
    // two more generations: save, reopen, save, reopen
    let second = exported(&opened);
    let mut reopened = Model::open(":memory:").unwrap();
    import_ifc(&mut reopened, second.as_bytes()).unwrap();
    for (what, back) in [("opened", &opened), ("reopened", &reopened)] {
        let (got, axis) = georef_of(back);
        let near = |a: f64, b: f64, tol: f64| assert!((a - b).abs() <= tol, "{what}: {a} != {b}");
        near(got.base.0, want.base.0, 1e-6);
        near(got.base.1, want.base.1, 1e-6);
        near(got.base.2, want.base.2, 1e-6);
        near(axis.0, want_axis.0, 1e-12);
        near(axis.1, want_axis.1, 1e-12);
        assert_eq!(got.scale, want.scale, "{what}: scale");
        assert_eq!(got.crs_code, want.crs_code, "{what}: CRS name");
        assert_eq!(got.crs_name, want.crs_name, "{what}: CRS description");
        assert_eq!(got.crs_vertical, want.crs_vertical, "{what}: vertical datum");
    }
    // the attributes of the file itself: eastings, northings, height, abscissa, ordinate, scale
    let (a, b) = (attrs(&first, "IFCMAPCONVERSION"), attrs(&second, "IFCMAPCONVERSION"));
    assert_eq!(a.len(), 8, "{a:?}");
    for i in 2..8 {
        let (x, y) = (a[i].parse::<f64>().unwrap(), b[i].parse::<f64>().unwrap());
        assert!((x - y).abs() <= 1e-9, "attribute {i}: {} vs {}", a[i], b[i]);
    }
    for (i, v) in [(2, 691_234.567), (3, 5_335_432.1), (4, 519.25)] {
        assert!((a[i].parse::<f64>().unwrap() - v).abs() <= 1e-6, "attribute {i}: {}", a[i]);
    }
    assert_eq!(a[7].parse::<f64>().unwrap(), 0.9996);
}

#[test]
fn a_crs_name_that_is_not_a_code_is_kept_and_written_back() {
    let mut m = house();
    m.set_site(&SiteProps {
        crs_code: String::new(),
        crs_name: "Gauss-Krueger zone 3".into(),
        ..site()
    })
    .unwrap();
    let t = exported(&m);
    assert!(t.contains("IFCPROJECTEDCRS('Gauss-Krueger zone 3',$,"), "{t}");
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, t.as_bytes()).unwrap();
    let s = back.site().unwrap();
    assert_eq!((s.crs_code.as_str(), s.crs_name.as_str()), ("", "Gauss-Krueger zone 3"));
    assert!((s.base.0 - 691_000.0).abs() < 1e-3 && (s.north_deg - 20.0).abs() < 1e-6);
    assert!(exported(&back).contains("IFCPROJECTEDCRS('Gauss-Krueger zone 3',$,"));
}

#[test]
fn a_file_without_a_georeference_stays_without_one() {
    let mut m = house();
    m.set_site(&SiteProps {
        crs_code: String::new(),
        crs_name: String::new(),
        ..site()
    })
    .unwrap();
    let t = exported(&m);
    assert_eq!((count(&t, "IFCMAPCONVERSION"), count(&t, "IFCPROJECTEDCRS")), (0, 0));
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, t.as_bytes()).unwrap();
    let s = back.site().unwrap();
    assert_eq!((s.crs_code.as_str(), s.crs_name.as_str(), s.crs_vertical.as_str()), ("", "", ""));
    // true north is no georeference: it is read all the same
    assert_eq!((s.base, s.scale), ((0.0, 0.0, 0.0), 1.0));
    assert!((s.north_deg - 20.0).abs() < 1e-6, "{}", s.north_deg);
    let again = exported(&back);
    assert_eq!((count(&again, "IFCMAPCONVERSION"), count(&again, "IFCPROJECTEDCRS")), (0, 0));
}

#[test]
fn true_north_without_a_coordinate_system_is_only_named_to_a_project_in_use() {
    let mut m = house();
    m.set_site(&SiteProps { crs_code: String::new(), crs_name: String::new(), ..site() }).unwrap();
    let mut used = house();
    used.set_site(&SiteProps { north_deg: 5.0, ..Default::default() }).unwrap();
    let report = import_ifc(&mut used, exported(&m).as_bytes()).unwrap();
    assert_eq!(used.site().unwrap().north_deg, 5.0);
    assert!(report.warnings.iter().any(|w| w.contains("20")), "{:?}", report.warnings);
}

/// Geometry of a model in metres, rounded to a tenth of a millimetre, as sorted text rows.
fn geometry_rows(m: &Model) -> Vec<String> {
    let q = |what: &str, sql: &str| -> Vec<String> {
        let mut st = m.sql().prepare(sql).unwrap();
        let n = st.column_count();
        let mut rows: Vec<String> = st
            .query_map([], |r| {
                Ok((0..n)
                    .map(|i| match r.get_ref(i).unwrap() {
                        rusqlite::types::ValueRef::Real(v) => format!("{:.4}", v),
                        rusqlite::types::ValueRef::Integer(v) => v.to_string(),
                        rusqlite::types::ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
                        _ => String::new(),
                    })
                    .collect::<Vec<_>>()
                    .join(" "))
            })
            .unwrap()
            .map(|r| format!("{what}: {}", r.unwrap()))
            .collect();
        rows.sort();
        rows
    };
    let mut out = q("level", "SELECT name, elevation FROM level");
    out.extend(q("wall", "SELECT ax, ay, bx, by, base_offset, height FROM wall"));
    out.extend(q("opening", "SELECT along, width, sill, height, kind FROM opening"));
    out.extend(q("slab", "SELECT x, y FROM slab_vertex"));
    out.push(format!("room area: {:.3}", room_area(m)));
    out
}

#[test]
fn a_project_in_another_length_unit_has_the_same_geometry_after_import() {
    use ddc_io::ifc::LengthUnit;
    let src = house();
    let metres = {
        let (t, _) = export_ifc_with(&src, &opts(IfcSchema::Ifc4)).unwrap();
        let mut back = Model::open(":memory:").unwrap();
        import_ifc(&mut back, t.as_bytes()).unwrap();
        geometry_rows(&back)
    };
    let mut bad = vec![];
    for (unit, declared) in [
        (LengthUnit::Millimetre, ".MILLI.,.METRE."),
        (LengthUnit::Centimetre, ".CENTI.,.METRE."),
        (LengthUnit::Foot, "'FOOT'"),
        (LengthUnit::Inch, "'INCH'"),
    ] {
        for schema in [IfcSchema::Ifc4x3, IfcSchema::Ifc4, IfcSchema::Ifc2x3] {
            let o = IfcOptions { length_unit: Some(unit), ..opts(schema) };
            let (t, notes) = export_ifc_with(&src, &o).unwrap();
            if let Some(n) = notes.iter().find(|n| n.contains("length unit")) {
                bad.push(format!("{unit:?} {schema:?}: {n}"));
                continue;
            }
            if !t.contains(declared) {
                bad.push(format!("{unit:?} {schema:?}: the unit {declared} is not declared"));
            }
            let mut back = Model::open(":memory:").unwrap();
            import_ifc(&mut back, t.as_bytes()).unwrap();
            let got = geometry_rows(&back);
            if got != metres {
                let diff: Vec<_> = got.iter().zip(&metres).filter(|(a, b)| a != b).take(4).collect();
                bad.push(format!("{unit:?} {schema:?}: geometry differs: {diff:?} ({} vs {} rows)", got.len(), metres.len()));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn the_metre_export_is_unchanged_by_the_length_unit_option() {
    use ddc_io::ifc::LengthUnit;
    let src = house();
    for schema in [IfcSchema::Ifc4x3, IfcSchema::Ifc4, IfcSchema::Ifc2x3] {
        let (plain, n1) = export_ifc_with(&src, &opts(schema)).unwrap();
        let (metre, n2) = export_ifc_with(&src, &IfcOptions { length_unit: Some(LengthUnit::Metre), ..opts(schema) }).unwrap();
        assert!(plain == metre && n1 == n2, "{schema:?}: the metre option changed the file");
        assert!(plain.contains("IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.)"), "{schema:?}");
        let (mm, _) = export_ifc_with(&src, &IfcOptions { length_unit: Some(LengthUnit::Millimetre), ..opts(schema) }).unwrap();
        // the unit assignment names the new unit and the metre stays only for named quantities
        let assign = mm.lines().find(|l| l.contains("IFCUNITASSIGNMENT(")).unwrap();
        let id = |needle: &str| mm.lines().find(|l| l.contains(needle)).and_then(|l| l.split('=').next()).unwrap().to_string();
        let milli = id("IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.)");
        assert!(assign.contains(&format!("{milli},")) || assign.contains(&format!("{milli})")), "{schema:?}: {assign}");
        assert!(!assign.contains(&format!("{},", id("IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.)"))), "{schema:?}: {assign}");
    }
}

#[test]
fn the_export_takes_the_project_length_unit_unless_one_is_asked_for() {
    use ddc_io::ifc::LengthUnit;
    let mut src = house();
    let metres = export_ifc_with(&src, &opts(IfcSchema::Ifc4)).unwrap().0;
    src.set_project_length_unit(Some("mm")).unwrap();
    let (t, notes) = export_ifc_with(&src, &opts(IfcSchema::Ifc4)).unwrap();
    assert!(t.contains("IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.)"), "{notes:?}");
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, t.as_bytes()).unwrap();
    let mut m0 = Model::open(":memory:").unwrap();
    import_ifc(&mut m0, metres.as_bytes()).unwrap();
    assert_eq!(geometry_rows(&back), geometry_rows(&m0));
    // an explicit unit wins over the project's
    let (t, _) = export_ifc_with(&src, &IfcOptions { length_unit: Some(LengthUnit::Metre), ..opts(IfcSchema::Ifc4) }).unwrap();
    assert!(t.contains("IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.)") && !t.contains(".MILLI.,.METRE."));
}

#[test]
fn the_header_names_the_project_and_the_software_version() {
    let mut m = Model::open(":memory:").unwrap();
    m.add_level("L0", 0.0).unwrap();
    let mut info = m.project_info().unwrap();
    info.name = "Haus Muster".into();
    m.set_project_info(&info).unwrap();
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc2x3, IfcSchema::Ifc4x3] {
        let (t, _) = export_ifc_with(&m, &opts(schema)).unwrap();
        let line = t.lines().find(|l| l.starts_with("FILE_NAME")).unwrap();
        assert!(line.contains("'Haus Muster.ifc'"), "{schema:?}: {line}");
        let app = format!("'OpenConstructionDesign {}'", env!("CARGO_PKG_VERSION"));
        assert!(line.contains(&app), "{schema:?}: {line}");
    }
    let (t, _) = export_ifc_with(&m, &opts(IfcSchema::Ifc2x3)).unwrap();
    let version = format!("'{}','OpenConstructionDesign'", env!("CARGO_PKG_VERSION"));
    assert!(t.contains(&version), "owner history application lacks the version");
}

#[test]
fn walls_carry_the_nine_base_quantities_the_author_and_the_built_in_classification() {
    let mut m = house();
    let mut info = m.project_info().unwrap();
    info.author = "Erika Muster".into();
    info.organization = "Muster Planung".into();
    m.set_project_info(&info).unwrap();
    let walls_in_ifc4 = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap().0.matches("'Qto_WallBaseQuantities'").count();
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc4x3, IfcSchema::Ifc2x3] {
        let (t, _) = export_ifc_with(&m, &opts(schema)).unwrap();
        // IFC2X3 has no Qto_ templates: its quantity sets are named BaseQuantities, on every kind of element
        let sets = walls_in_ifc4;
        let set = if matches!(schema, IfcSchema::Ifc2x3) { "'BaseQuantities'" } else { "'Qto_WallBaseQuantities'" };
        assert!(sets > 0 && t.matches(set).count() >= sets, "{schema:?}: no wall quantities");
        for q in [
            "Length", "Width", "Height", "GrossFootprintArea", "NetFootprintArea", "GrossSideArea",
            "NetSideArea", "GrossVolume", "NetVolume",
        ] {
            let named = t.matches(&format!(",'{q}',")).count() + t.matches(&format!("('{q}',")).count();
            assert!(named >= sets, "{schema:?}: {q} is written {named} times for {sets} walls");
        }
        let line = t.lines().find(|l| l.starts_with("FILE_NAME")).unwrap();
        assert!(line.contains("('Erika Muster')") && line.contains("('Muster Planung')"), "{schema:?}: {line}");
        let walls_coded = ["'330'", "'340'"].iter().any(|c| t.contains(&format!("IFCCLASSIFICATIONREFERENCE($,{c}")));
        assert!(walls_coded, "{schema:?}: walls have no DIN 276 group");
        for code in ["'350'", "'Ss_25'", "'Ss_30'"] {
            assert!(t.contains(&format!("IFCCLASSIFICATIONREFERENCE($,{code}")), "{schema:?}: no {code}");
        }
        assert!(t.contains("'DIN 276'") && t.contains("'Uniclass 2015'"), "{schema:?}");
        assert!(count(&t, "IFCRELASSOCIATESCLASSIFICATION") >= 4, "{schema:?}");
    }
}

/// Names of the quantities of the first set called `set`.
fn quantity_names(t: &str, set: &str) -> Vec<String> {
    let mut out = vec![];
    if let Some(l) = t.lines().find(|l| l.contains("=IFCELEMENTQUANTITY(") && l.contains(&format!("'{set}'"))) {
        for id in l.split('#').skip(1) {
            let id: String = id.chars().take_while(char::is_ascii_digit).collect();
            let Some(q) = t.lines().find(|x| x.starts_with(&format!("#{id}=IFCQUANTITY"))) else { continue };
            let n = q.split('\'').nth(1).unwrap_or_default().to_string();
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

#[test]
fn slab_column_and_beam_quantities_carry_the_standard_names() {
    use ddc_model::{BeamJoin, BeamSpec, ColumnSpec, Just, MemberShape};
    let mut m = house();
    let ids: Vec<i64> = {
        let mut st = m.sql().prepare("SELECT id FROM level ORDER BY elevation").unwrap();
        st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    };
    let col = m.add_member_type("Q-C30", &MemberShape::Rect { b: 0.3, h: 0.4 }, "concrete").unwrap();
    m.add_column(&ColumnSpec {
        level: ids[0],
        top_level: Some(ids[1]),
        member_type: col,
        structural: true,
        at: (1.0, 1.0),
        base_offset: 0.0,
        top_offset: 0.0,
        rotation: 0.0,
        top_at: None,
    })
    .unwrap();
    let bm = m.add_member_type("Q-B20", &MemberShape::Rect { b: 0.2, h: 0.4 }, "concrete").unwrap();
    m.add_beam(&BeamSpec {
        level: ids[0],
        member_type: bm,
        a: (0.0, 0.0, 3.0),
        b: (4.0, 0.0, 3.0),
        bulge: 0.0,
        yjust: Just::Center,
        zjust: Just::Pos,
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.0,
        join_start: BeamJoin::Auto,
        join_end: BeamJoin::Butt,
        top_level: None,
    })
    .unwrap();
    let (t, _) = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap();
    let want: [(&str, &[&str]); 3] = [
        (
            "Qto_SlabBaseQuantities",
            &["Width", "Length", "Perimeter", "GrossArea", "NetArea", "GrossVolume", "NetVolume"],
        ),
        (
            "Qto_ColumnBaseQuantities",
            &["Length", "CrossSectionArea", "GrossSurfaceArea", "NetSurfaceArea", "GrossVolume", "NetVolume"],
        ),
        (
            "Qto_BeamBaseQuantities",
            &["Length", "CrossSectionArea", "GrossSurfaceArea", "NetSurfaceArea", "GrossVolume", "NetVolume"],
        ),
    ];
    let mut bad = vec![];
    for (set, names) in want {
        let got = quantity_names(&t, set);
        for n in names {
            if !got.iter().any(|g| g == n) {
                bad.push(format!("{set}: no {n} (has {got:?})"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn the_built_in_classification_comes_back_on_the_elements() {
    let src = house();
    let codes = |m: &Model, kind: &str| -> BTreeSet<(String, String)> {
        let mut st = m
            .sql()
            .prepare("SELECT key, value FROM prop WHERE kind=?1 AND key LIKE 'Classification.%'")
            .unwrap();
        st.query_map([kind], |r| {
            let v: String = r.get::<_, rusqlite::types::Value>(1).map(|v| match v {
                rusqlite::types::Value::Text(t) => t,
                _ => String::new(),
            })?;
            // the importer reads `<code> <name>`: the code is the first word
            Ok((r.get::<_, String>(0)?, v.split_whitespace().next().unwrap_or_default().to_string()))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    };
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc2x3] {
        let (t, _) = export_ifc_with(&src, &opts(schema)).unwrap();
        let mut back = Model::open(":memory:").unwrap();
        import_ifc(&mut back, t.as_bytes()).unwrap();
        let walls = codes(&back, "wall");
        let slabs = codes(&back, "slab");
        assert!(walls.contains(&("Classification.Uniclass 2015".into(), "Ss_25".into())), "{schema:?} walls: {walls:?}");
        assert!(
            walls.iter().any(|(k, c)| k == "Classification.DIN 276" && (c == "330" || c == "340")),
            "{schema:?} walls: {walls:?}"
        );
        assert!(slabs.contains(&("Classification.DIN 276".into(), "350".into())), "{schema:?} slabs: {slabs:?}");
        assert!(slabs.contains(&("Classification.Uniclass 2015".into(), "Ss_30".into())), "{schema:?} slabs: {slabs:?}");
        // a second export gives the same codes and no property set of its own for them
        let (t2, _) = export_ifc_with(&back, &opts(schema)).unwrap();
        let mut again = Model::open(":memory:").unwrap();
        import_ifc(&mut again, t2.as_bytes()).unwrap();
        for kind in ["wall", "slab", "roof"] {
            assert_eq!(codes(&again, kind), codes(&back, kind), "{schema:?} {kind}");
        }
        assert!(!t2.contains("'Classification'"), "{schema:?}: classification went out as a property set");
    }
}

#[test]
fn a_classification_set_on_an_element_replaces_the_built_in_code_of_its_system() {
    let mut m = house();
    let w: i64 = m.sql().query_row("SELECT MIN(id) FROM wall", [], |r| r.get(0)).unwrap();
    let v = rusqlite::types::Value::Text("999 Custom group".into());
    m.set_prop("wall", w, "Classification.DIN 276", Some((v, ""))).unwrap();
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc2x3] {
        let (t, _) = export_ifc_with(&m, &opts(schema)).unwrap();
        assert!(t.contains("IFCCLASSIFICATIONREFERENCE($,'999','Custom group'"), "{schema:?}: the element's own code");
        // one DIN 276 reference per element: the DIN relations name each wall once
        let mut seen = std::collections::BTreeMap::<String, usize>::new();
        for l in t.lines().filter(|l| l.contains("IFCRELASSOCIATESCLASSIFICATION(")) {
            let din = ["'330'", "'340'", "'350'", "'360'", "'999'"].iter().any(|c| {
                let id = l.rsplit(',').next().unwrap_or("").trim_end_matches(");").trim_start_matches('#').to_string();
                t.lines().any(|x| x.starts_with(&format!("#{id}=IFCCLASSIFICATIONREFERENCE(")) && x.contains(c))
            });
            if din {
                let objs = l.split_once(",(#").map_or("", |x| x.1).split_once("),#").map_or("", |x| x.0);
                for o in objs.split(',') {
                    *seen.entry(o.trim_start_matches('#').to_string()).or_default() += 1;
                }
            }
        }
        assert!(!seen.is_empty() && seen.values().all(|&n| n == 1), "{schema:?}: {seen:?}");
    }
}

/// Doors and windows keep their type through export and import: IfcDoorType / IfcWindowType
/// (IfcDoorStyle / IfcWindowStyle in IFC2X3) with IfcRelDefinesByType, read back by name.
#[test]
fn opening_etype_door_and_window_types_round_trip() {
    use ddc_model::{DoorWindowTypeSpec, LayerSpec, OpeningSpec, Swing, WallSpec};
    let mut src = Model::open(":memory:").unwrap();
    let lv = src.add_level("L1", 0.0).unwrap();
    let wt = src.add_wall_type("W200", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let w = src
        .add_wall(&WallSpec { a: (0.0, 0.0), b: (8.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
        .unwrap();
    let o = |kind: &str, along: f64, sill: f64| OpeningSpec { along, width: 0.9, sill, height: 1.2, kind: kind.into() };
    let d = src.add_opening_with(w, &o("door", 1.0, 0.0), Swing::default()).unwrap();
    let win = src.add_opening_with(w, &o("window", 4.0, 0.9), Swing::default()).unwrap();
    let t = |kind: &str, name: &str| DoorWindowTypeSpec { kind: kind.into(), name: name.into(), material: None, prefix: None };
    src.type_openings(&[(d, t("door", "Interior Oak")), (win, t("window", "Double Casement"))]).unwrap();
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc2x3] {
        let (text, _) = export_ifc_with(&src, &opts(schema)).unwrap();
        let (dt, wt) = if matches!(schema, IfcSchema::Ifc2x3) { ("=IFCDOORSTYLE(", "=IFCWINDOWSTYLE(") } else { ("=IFCDOORTYPE(", "=IFCWINDOWTYPE(") };
        let named = |cls: &str, name: &str| text.lines().filter(|l| l.contains(cls) && l.contains(&format!("'{name}'"))).count();
        assert_eq!(named(dt, "Interior Oak"), 1, "{schema:?}: one door type named as the model's");
        assert_eq!(named(wt, "Double Casement"), 1, "{schema:?}: one window type named as the model's");
        let mut back = Model::open(":memory:").unwrap();
        import_ifc(&mut back, text.as_bytes()).unwrap();
        let mut got: Vec<(String, String)> = {
            let mut st = back.sql().prepare("SELECT o.kind, t.name FROM opening o JOIN elem_type t ON t.id=o.etype").unwrap();
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
            v
        };
        got.sort();
        assert_eq!(
            got,
            vec![("door".to_string(), "Interior Oak".to_string()), ("window".to_string(), "Double Casement".to_string())],
            "{schema:?}: types read back"
        );
    }
}

/// Two measured points of the house, the second one 20 mm off.
fn surveyed(edit: &ddc_model::GeoEdit) -> (Model, Vec<ddc_model::SurveyPoint>) {
    let mut m = house();
    let truth = SiteProps { north_deg: -12.5, ..site() };
    let pt = |name: &str, at: (f64, f64, f64), de: f64| {
        let q = truth.to_map(at);
        let r = |v: f64| (v * 1000.0).round() / 1000.0;
        ddc_model::SurveyPoint { name: name.into(), at, real: (r(q.0 + de), r(q.1), r(q.2)) }
    };
    let points = vec![pt("SP 1", (0.0, 0.0, 0.0), 0.0), pt("", (8.0, 6.0, 3.2), 0.02)];
    m.set_survey(&points, edit).unwrap();
    (m, points)
}

fn near3(a: (f64, f64, f64), b: (f64, f64, f64), what: &str) {
    let d = (a.0 - b.0).abs().max((a.1 - b.1).abs()).max((a.2 - b.2).abs());
    assert!(d < 1e-6, "{what}: {a:?} / {b:?}");
}

#[test]
fn survey_points_and_georeference_come_back_in_every_schema_and_unit() {
    use ddc_io::ifc::LengthUnit;
    let edit = ddc_model::GeoEdit { scale: Some(0.9996), ..Default::default() };
    let (m, points) = surveyed(&edit);
    let want = m.site().unwrap();
    for schema in [IfcSchema::Ifc2x3, IfcSchema::Ifc4, IfcSchema::Ifc4x3] {
        for unit in [LengthUnit::Metre, LengthUnit::Millimetre] {
            let what = format!("{schema:?} {unit:?}");
            let o = IfcOptions { length_unit: Some(unit), ..opts(schema) };
            let first = export_ifc_with(&m, &o).unwrap().0;
            assert_eq!(count_text(&first, "'DDC_SurveyPoints'"), 1, "{what}");
            let mut back = Model::open(":memory:").unwrap();
            import_ifc(&mut back, first.as_bytes()).unwrap();
            // and once more: nothing doubles or drifts
            let second = export_ifc_with(&back, &o).unwrap().0;
            assert_eq!(count_text(&second, "'DDC_SurveyPoints'"), 1, "{what}");
            assert_eq!(count_text(&second, "'ePSet_MapConversion'"), usize::from(schema == IfcSchema::Ifc2x3), "{what}");
            let mut again = Model::open(":memory:").unwrap();
            import_ifc(&mut again, second.as_bytes()).unwrap();
            for b in [&back, &again] {
                let s = b.site().unwrap();
                near3(s.base, want.base, &what);
                assert!((s.north_deg - want.north_deg).abs() < 1e-9 && (s.scale - 0.9996).abs() < 1e-9, "{what}: {s:?}");
                assert_eq!((&s.crs_code, &s.crs_name), (&want.crs_code, &want.crs_name), "{what}");
                let got = b.survey_points().unwrap();
                assert_eq!(got.len(), 2, "{what}");
                for (g, p) in got.iter().zip(&points) {
                    assert_eq!(g.name, p.name, "{what}");
                    near3(g.at, p.at, &what);
                    near3(g.real, p.real, &what);
                }
            }
        }
    }
}

fn count_text(t: &str, s: &str) -> usize {
    t.matches(s).count()
}

#[test]
fn survey_points_of_a_file_need_its_georeference_and_undo_with_the_import() {
    let (m, _) = surveyed(&ddc_model::GeoEdit::default());
    let t = exported(&m);
    // a project with a site of its own keeps it, and points of another site do not join it
    let mut own = Model::open(":memory:").unwrap();
    own.set_site(&SiteProps { crs_code: "EPSG:2056".into(), base: (2_600_000.0, 1_200_000.0, 500.0), ..Default::default() }).unwrap();
    let said = |r: &ddc_io::ifc::ImportReport| -> Vec<String> {
        r.warnings.iter().filter(|w| w.starts_with("Survey point")).cloned().collect()
    };
    let q = own.site().unwrap().to_map((0.0, 0.0, 0.0));
    let p = m.site().unwrap().to_map((0.0, 0.0, 0.0));
    let dist = (q.0 - p.0).hypot(q.1 - p.1).hypot(q.2 - p.2);
    let notes = said(&import_ifc(&mut own, t.as_bytes()).unwrap());
    assert!(own.survey_points().unwrap().is_empty());
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(notes[0].contains("SP 1") && notes[0].contains(&format!("{:.0}", dist.trunc())), "{notes:?} {dist}");
    // the same georeference with points of its own: they stay and that is said
    let mut kept = Model::open(":memory:").unwrap();
    kept.set_site(&m.site().unwrap()).unwrap();
    let one = ddc_model::SurveyPoint { name: "Mine".into(), at: (1.0, 1.0, 0.0), real: m.site().unwrap().to_map((1.0, 1.0, 0.0)) };
    kept.set_survey(std::slice::from_ref(&one), &ddc_model::GeoEdit::default()).unwrap();
    assert_eq!(said(&import_ifc(&mut kept, t.as_bytes()).unwrap()).len(), 2);
    assert_eq!(kept.survey_points().unwrap(), [one]);
    let mut fresh = Model::open(":memory:").unwrap();
    assert!(said(&import_ifc(&mut fresh, t.as_bytes()).unwrap()).is_empty());
    assert_eq!(fresh.survey_points().unwrap().len(), 2);
    fresh.undo().unwrap();
    assert!(fresh.survey_points().unwrap().is_empty());
    assert_eq!(fresh.site().unwrap(), SiteProps::default());
}

#[test]
fn a_map_conversion_reads_the_same_whether_its_scale_holds_the_unit_or_not() {
    use ddc_io::ifc::LengthUnit;
    let (m, _) = surveyed(&ddc_model::GeoEdit::default());
    let o = IfcOptions { length_unit: Some(LengthUnit::Millimetre), ..opts(IfcSchema::Ifc4) };
    let t = export_ifc_with(&m, &o).unwrap().0;
    let line = t.lines().find(|l| l.contains("=IFCMAPCONVERSION(")).unwrap();
    let (head, _) = line.rsplit_once(',').unwrap();
    for scale in ["0.001", "1.", "$"] {
        let file = t.replace(line, &format!("{head},{scale});"));
        let mut back = Model::open(":memory:").unwrap();
        import_ifc(&mut back, file.as_bytes()).unwrap();
        let s = back.site().unwrap();
        assert_eq!(s.scale, 1.0, "scale {scale}");
        near3(s.base, m.site().unwrap().base, scale);
    }
}
