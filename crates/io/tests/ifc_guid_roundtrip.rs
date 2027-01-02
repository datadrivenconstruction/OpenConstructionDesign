// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! GlobalIds survive IFC -> .ddc -> IFC: every id of the source file, the project's included,
//! is written again after the model went through a saved project file.

use std::collections::BTreeMap;

use ddc_geom::mesh::Mesh;
use ddc_geom::{v2, v3};
use ddc_io::ifc::patch::{check_patched, patch_file};
use ddc_io::ifc::{export_ifc_with, import_ifc, import_ifc_file, IfcOptions, IfcSchema};
use ddc_model::{
    BeamJoin, BeamSpec, BraceSpec, CeilingSpec, ColumnSpec, CompSpec, CurtainSpec, FootingSpec, FootingStep, Form, GridLines,
    GridSpec, Just, LayerSpec, MassSpec, MemberShape, MepDomain, MepSection, MepShape, Model, MullionSection, OpeningSpec,
    RailingHost, RailingSpec, RampSpec, RoofKind, RoofSpec, RoomSpec, RunSpec, SepSpec, SlabSpec, SolidForm, SolidFrame,
    SolidSection, SolidSpec, StairSpec, StripFootingSpec, SystemKind, WallSpec, ZoneSpec,
};

fn lay(material: &str, thickness: f64) -> LayerSpec {
    LayerSpec {
        material: material.into(),
        thickness,
    }
}

fn source() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let l2 = m.add_level("L2", 3.5).unwrap();
    let wt = m.add_wall_type("W200", &[lay("brick", 0.2)]).unwrap();
    let st = m.add_slab_type("S250", &[lay("concrete", 0.25)]).unwrap();
    let p = [(0.0, 0.0), (5.0, 0.0), (5.0, 4.0), (0.0, 4.0)];
    let w: Vec<i64> = (0..4)
        .map(|k| {
            m.add_wall(&WallSpec {
                a: p[k],
                b: p[(k + 1) % 4],
                level: l1,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            })
            .unwrap()
        })
        .collect();
    for (i, kind) in ["door", "window"].into_iter().enumerate() {
        m.add_opening(
            w[i],
            &OpeningSpec {
                along: 1.0,
                width: 0.9,
                sill: if i == 0 { 0.0 } else { 0.9 },
                height: if i == 0 { 2.1 } else { 1.2 },
                kind: kind.into(),
            },
        )
        .unwrap();
    }
    m.add_slab(&SlabSpec {
        level: l1,
        slab_type: st,
        offset: 0.0,
        outer: p.to_vec(),
        holes: vec![],
    })
    .unwrap();
    let ct = m
        .add_member_type("C30", &MemberShape::Rect { b: 0.3, h: 0.4 }, "concrete")
        .unwrap();
    m.add_column(&ColumnSpec {
        level: l1,
        top_level: Some(l2),
        member_type: ct,
        structural: true,
        at: (1.0, 1.0),
        base_offset: 0.0,
        top_offset: -0.4,
        rotation: 0.3,
        top_at: None,
    })
    .unwrap();
    let bt = m
        .add_member_type(
            "I300",
            &MemberShape::I { h: 0.3, b: 0.15, tw: 0.007, tf: 0.01 },
            "steel",
        )
        .unwrap();
    m.add_beam(&BeamSpec {
        top_level: None,
        level: l1,
        member_type: bt,
        a: (0.0, 0.0, 3.0),
        b: (4.0, 0.5, 3.0),
        bulge: 0.0,
        yjust: Just::Center,
        zjust: Just::Pos,
        rotation: 0.0,
        start_ext: 0.0,
        end_ext: 0.1,
        join_start: BeamJoin::Auto,
        join_end: BeamJoin::Butt,
    })
    .unwrap();
    m.add_stair(&StairSpec::straight(l1, l2, (6.0, 0.0), 0.0)).unwrap();
    m.add_roof(&RoofSpec {
        level: l1,
        slab_type: st,
        offset: 3.0,
        overhang: 0.3,
        fascia: 0.0,
        kind: RoofKind::Footprint {
            ring: p.to_vec(),
            slopes: vec![Some(30.0), None, Some(30.0), None],
            mansard: None,
        },
    })
    .unwrap();
    m.add_room(&RoomSpec {
        level: l1,
        name: "Hall".into(),
        number: "1".into(),
        point: (2.0, 2.0),
        height: 3.0,
    })
    .unwrap();
    m
}

fn opts(schema: IfcSchema) -> IfcOptions {
    IfcOptions {
        schema,
        timestamp: Some("2026-01-01T00:00:00".into()),
        ..Default::default()
    }
}

/// GlobalIds (first attribute, 22 characters) of every rooted entity, with the project's apart.
fn ids(text: &str) -> (BTreeMap<String, String>, String) {
    let mut all = BTreeMap::new();
    let mut project = String::new();
    for line in text.lines() {
        let Some((_, rest)) = line.split_once('=') else { continue };
        let Some((class, args)) = rest.trim().split_once("('") else { continue };
        let Some((g, _)) = args.split_once('\'') else { continue };
        if g.len() == 22 && class.starts_with("IFC") {
            if class == "IFCPROJECT" {
                project = g.to_string();
            }
            all.insert(g.to_string(), class.to_string());
        }
    }
    (all, project)
}

/// Elements and spatial structure. Relationships and property sets only carry the ids of what
/// they link, and element types are derived from the elements, not read back by id.
fn is_product(class: &str) -> bool {
    !(class.starts_with("IFCREL")
        || class.ends_with("TYPE")
        || class.ends_with("STYLE")
        || class.starts_with("IFCPROPERTY")
        || class.starts_with("IFCELEMENTQUANTITY")
        || class.starts_with("IFCOWNERHISTORY"))
}

/// The same file with every GlobalId replaced by one the exporter would never generate, as a
/// file from another tool has.
fn foreign(text: &str) -> String {
    const A: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz_$";
    let (all, _) = ids(text);
    let mut out = text.to_string();
    for (n, g) in all.keys().enumerate() {
        let mut x = 0x9E37_79B9_7F4A_7C15u64 ^ (n as u64 + 1).wrapping_mul(0xD6E8_FEB8_6659_FD93);
        let mut id = String::new();
        for k in 0..22 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let m = if k == 0 { 4 } else { 64 };
            id.push(A[(x % m) as usize] as char);
        }
        out = out.replace(&format!("'{g}'"), &format!("'{id}'"));
    }
    out
}

fn chain(schema: IfcSchema) {
    let (first, _) = export_ifc_with(&source(), &opts(schema)).unwrap();
    let first = foreign(&first);
    let (want, want_project) = ids(&first);
    assert!(want.values().filter(|c| is_product(c)).count() > 10 && !want_project.is_empty(), "{schema:?}: fixture too small");

    // a model with rows of its own: row ids differ from the source model's
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("Pre", 0.0).unwrap();
    let wt = m.add_wall_type("Pre", &[lay("x", 0.1)]).unwrap();
    m.add_wall(&WallSpec {
        a: (20.0, 0.0),
        b: (25.0, 0.0),
        level: l,
        base_offset: 0.0,
        height: 3.0,
        wall_type: wt,
        offset0: None,
    })
    .unwrap();
    import_ifc(&mut m, first.as_bytes()).unwrap();

    let dir = std::env::temp_dir().join(format!("ddc_guid_rt_{schema:?}_{}_{:?}", std::process::id(), std::thread::current().id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ddc = dir.join("p.ddc");
    m.snapshot_to(&ddc).unwrap();
    let back = Model::open_snapshot(&ddc, &dir.join("work.ddc")).unwrap();

    let (second, warnings) = export_ifc_with(&back, &opts(schema)).unwrap();
    assert!(
        !warnings.iter().any(|w| w.contains("GlobalId")),
        "{schema:?}: {warnings:?}"
    );
    let (got, got_project) = ids(&second);
    let missing: Vec<_> = want
        .iter()
        .filter(|(_, c)| is_product(c))
        .filter(|(g, c)| got.get(*g) != Some(*c))
        .collect();
    assert!(missing.is_empty(), "{schema:?}: GlobalIds lost: {missing:?}");
    assert_eq!(got_project, want_project, "{schema:?}: project GlobalId");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn global_ids_survive_ifc4() {
    chain(IfcSchema::Ifc4);
}

#[test]
fn global_ids_survive_ifc2x3() {
    chain(IfcSchema::Ifc2x3);
}

#[test]
fn global_ids_survive_stair_flights() {
    // the fixture's stair is written with its flights, stringers and landings as aggregated parts
    let (text, _) = export_ifc_with(&source(), &opts(IfcSchema::Ifc4)).unwrap();
    let (all, _) = ids(&text);
    assert!(all.values().any(|c| c == "IFCSTAIRFLIGHT"), "fixture has no stair flights");
    chain(IfcSchema::Ifc4);
}

/// Every link kind the importer makes. `ifc::export::guids` holds the importer against its own list.
const KINDS: [&str; 29] = [
    "beam", "brace", "building", "ceiling", "col", "comp", "curtain_wall", "grid", "iso_footing", "level", "mass",
    "mep_run", "mep_system", "mesh", "opening", "opening_fill", "project", "railing", "ramp", "roof", "room", "room_sep",
    "site", "slab", "solid", "stair", "strip_footing", "wall", "zone",
];

/// `source` with one of each other kind, clear of each other in plan.
fn every_kind() -> Model {
    let mut m = source();
    let one = |m: &Model, q: &str| m.sql().query_row(q, [], |r| r.get::<_, i64>(0)).unwrap();
    let level = one(&m, "SELECT id FROM level ORDER BY elevation LIMIT 1");
    let slab_type = one(&m, "SELECT id FROM slab_type");
    let member_type = one(&m, "SELECT id FROM member_type ORDER BY id LIMIT 1");
    let room = one(&m, "SELECT id FROM room");
    m.add_wall_type("Spare", &[lay("brick", 0.3)]).unwrap();
    let outer = vec![(0.5, 0.5), (4.5, 0.5), (4.5, 3.5), (0.5, 3.5)];
    m.add_ceiling(&CeilingSpec { level, slab_type, height: 2.6, outer, holes: vec![] }).unwrap();
    m.add_room_sep(&SepSpec { level, a: (2.5, 0.0), b: (2.5, 4.0) }).unwrap();
    m.add_grid(&GridSpec::line("A", (0.0, -2.0), (10.0, -2.0))).unwrap();
    m.add_zone(&ZoneSpec { name: "Fire 1".into(), rooms: vec![room] }).unwrap();
    m.add_railing(&RailingSpec::new(level, RailingHost::Path(vec![(0.0, 15.0, 0.0), (4.0, 15.0, 0.0)]))).unwrap();
    let mid = m.add_level("Mid", 0.5).unwrap();
    m.add_ramp(&RampSpec::new(level, Some(mid), vec![(0.0, 20.0), (12.0, 20.0)])).unwrap();
    let section = MullionSection::Rect { w: 0.05, d: 0.1 };
    m.add_curtain_wall(&CurtainSpec {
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
    m.add_footing(&FootingSpec {
        level,
        column: None,
        at: (40.0, 0.0),
        rotation: 0.0,
        round: false,
        steps: vec![FootingStep { w: 1.2, l: 1.4, h: 0.5 }],
        top_offset: 0.0,
        material: "concrete".into(),
    })
    .unwrap();
    m.add_strip_footings(&[StripFootingSpec {
        level,
        wall: None,
        a: (40.0, 5.0),
        b: (46.0, 5.0),
        bulge: 0.0,
        width: 0.6,
        depth: 0.4,
        ecc: 0.0,
        top_offset: 0.0,
        material: "concrete".into(),
    }])
    .unwrap();
    let (a, b) = ((20.0, 0.0, 0.0), (24.0, 0.0, 3.0));
    m.add_brace(&BraceSpec { level, member_type, a, b, start: None, end: None, rotation: 0.0 }).unwrap();
    let square = vec![v2(60.0, 0.0), v2(61.0, 0.0), v2(61.0, 1.0), v2(60.0, 1.0)];
    m.add_solid(&SolidSpec {
        level,
        name: "Block".into(),
        void: false,
        material: "oak".into(),
        ifc: None,
        frame: SolidFrame::default(),
        form: SolidForm::Extrusion { profile: SolidSection::polygon(square), start: 0.0, end: 2.0 },
    })
    .unwrap();
    let corners = [(50.0, 0.0, 0.0), (51.0, 0.0, 0.0), (50.0, 1.0, 0.0), (50.2, 0.2, 1.3)];
    let tetra = Mesh {
        positions: corners.map(|(x, y, z)| v3(x, y, z)).to_vec(),
        triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]],
        face_of: vec![0, 1, 2, 3],
    };
    m.add_mesh(Some(level), "generic", "tetra", &tetra).unwrap();
    let form = Form::Cuboid { lo: (80.0, 0.0, 0.0), hi: (82.0, 3.0, 4.0) };
    m.add_mass(&MassSpec { level, name: "Tower".into(), void: false, inplace: false, form }).unwrap();
    let system = m.add_mep_system("CW-1", SystemKind::ColdWater).unwrap();
    let pipe = MepSection::new(MepDomain::Pipe, MepShape::Round { d: 0.025 });
    m.add_mep_run(&RunSpec::new(system, level, pipe, vec![(1.0, 1.0, 2.5), (3.0, 1.0, 2.5)])).unwrap();
    let family = "family Post\ncategory generic\nhost none\ntype \"A\"\nextrude Post rect(0, 0, 100mm, 100mm) z(0, 500mm)\n";
    let family = m.load_family(family).unwrap();
    let ctype = m.comp_types(family).unwrap()[0].0;
    m.add_component(&CompSpec::at(level, ctype, 30.0, 10.0)).unwrap();
    m
}

fn every_kind_keeps_its_id(schema: IfcSchema) {
    let (first, _) = export_ifc_with(&every_kind(), &opts(schema)).unwrap();
    let first = foreign(&first);
    let mut m = Model::open(":memory:").unwrap();
    import_ifc(&mut m, first.as_bytes()).unwrap();
    let links: Vec<(String, String)> = {
        let mut st = m.sql().prepare("SELECT kind, guid FROM ext_ref ORDER BY kind, guid").unwrap();
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        rows.map(|r| r.unwrap()).collect()
    };
    let absent: Vec<&str> = KINDS.into_iter().filter(|k| !links.iter().any(|l| l.0 == *k)).collect();
    assert!(absent.is_empty(), "{schema:?}: not read back as their kind: {absent:?}");

    let (second, _) = export_ifc_with(&m, &opts(schema)).unwrap();
    let ((want, _), (got, _)) = (ids(&first), ids(&second));
    // a link that names an extra piece (`g#1`, `g~1`) is no GlobalId of the file
    let lost: Vec<_> = links.iter().filter(|(_, g)| want.contains_key(g) && got.get(g) != want.get(g)).collect();
    assert!(lost.is_empty(), "{schema:?}: GlobalIds lost: {lost:?}");
    let spare = |t: &str| {
        let line = t.lines().find(|l| l.contains("IFCWALLTYPE('") && l.contains("'Spare'")).map(str::to_string);
        line.and_then(|l| l.split('\'').nth(1).map(str::to_string))
    };
    assert!(spare(&first).is_some(), "{schema:?}: the type no wall uses is not in the file");
    assert_eq!(spare(&second), spare(&first), "{schema:?}: a wall type no wall uses");
}

#[test]
fn every_imported_kind_keeps_its_id_ifc4() {
    every_kind_keeps_its_id(IfcSchema::Ifc4);
}

#[test]
fn every_imported_kind_keeps_its_id_ifc2x3() {
    every_kind_keeps_its_id(IfcSchema::Ifc2x3);
}

#[test]
fn an_edited_footing_is_written_into_its_source() {
    let dir = std::env::temp_dir().join(format!("ddc_guid_pad_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (src, out) = (dir.join("a.ifc"), dir.join("out.ifc"));
    let text = foreign(&export_ifc_with(&every_kind(), &opts(IfcSchema::Ifc4)).unwrap().0);
    std::fs::write(&src, &text).unwrap();
    let mut m = Model::open(dir.join("w.ddc").to_str().unwrap()).unwrap();
    import_ifc_file(&mut m, &src).unwrap();
    let key = m.sources().unwrap().remove(0).source;
    let pad = |m: &Model| m.sql().query_row("SELECT id FROM iso_footing", [], |r| r.get::<_, i64>(0)).unwrap();
    let guid = |m: &Model| {
        m.sql().query_row("SELECT guid FROM ext_ref WHERE kind='iso_footing'", [], |r| r.get::<_, String>(0)).unwrap()
    };
    let id = pad(&m);
    let mut spec = m.footing(id).unwrap();
    spec.at.0 += 1.0;
    m.update_footing(id, &spec).unwrap();

    let p = patch_file(&m, &key, &src, &out, None).unwrap();
    assert!(p.edited == 1 && p.will_not.is_empty(), "{} {:?}", p.edited, p.will_not);
    if let Some(e) = &p.expect {
        check_patched(&out, e, None).unwrap();
    }
    let mut back = Model::open(":memory:").unwrap();
    import_ifc_file(&mut back, &out).unwrap();
    let x = back.footing(pad(&back)).unwrap().at.0;
    assert!((x - 41.0).abs() < 1e-6, "{x}");
    assert_eq!(guid(&back), guid(&m));
    let _ = std::fs::remove_dir_all(&dir);
}
