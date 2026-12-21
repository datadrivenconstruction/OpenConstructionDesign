// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! GlobalIds survive IFC -> .ddc -> IFC: every id of the source file, the project's included,
//! is written again after the model went through a saved project file.

use std::collections::BTreeMap;

use ddc_io::ifc::{export_ifc_with, import_ifc, IfcOptions, IfcSchema};
use ddc_model::{
    BeamJoin, BeamSpec, ColumnSpec, Just, LayerSpec, MemberShape, Model, OpeningSpec, RoofKind,
    RoofSpec, RoomSpec, SlabSpec, StairSpec, WallSpec,
};

fn lay(material: &str, thickness: f64) -> LayerSpec {
    LayerSpec {
        material: material.into(),
        thickness,
    }
}

fn source() -> Model {
    filled(Model::open(":memory:").unwrap())
}

fn filled(mut m: Model) -> Model {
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

/// Rows of a live session are numbered in blocks per participant: a long one passes 32 bits.
#[test]
fn numbers_above_32_bits_leave_and_come_back() {
    let mut m = Model::open(":memory:").unwrap();
    m.sql()
        .execute(
            "INSERT INTO meta(key,value) SELECT 'live:high',json_group_object(name,5000000000) \
             FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite%'",
            [],
        )
        .unwrap();
    m.live_watch(Some(7)).unwrap();
    let (m, small) = (filled(m), source());
    let list = |m: &Model, t: &str| -> Vec<i64> {
        let mut st = m.sql().prepare(&format!("SELECT id FROM {t} ORDER BY id")).unwrap();
        let v = st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
        v
    };
    for t in ["level", "wall", "opening", "slab", "col", "beam", "stair", "roof", "room"] {
        let l = list(&m, t);
        assert!(!l.is_empty() && l.iter().all(|i| *i > i64::from(u32::MAX) && ddc_model::live_rows::participant_of(*i) == 7), "{t}: {l:?}");
    }
    let (text, _) = export_ifc_with(&m, &opts(IfcSchema::Ifc4)).unwrap();
    ddc_io::ifc::check_step(&text).unwrap();
    let (plain, _) = export_ifc_with(&small, &opts(IfcSchema::Ifc4)).unwrap();
    let classes = |t: &str| {
        let mut v: Vec<String> = ids(t).0.into_values().collect();
        v.sort();
        v
    };
    assert_eq!(classes(&text), classes(&plain), "the same elements, each with a GlobalId of its own");
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, text.as_bytes()).unwrap();
    assert_eq!(list(&back, "wall").len(), 4);

    let path = std::env::temp_dir().join(format!("ddc_big_numbers_{}.xlsx", std::process::id()));
    ddc_io::xlsx::export_xlsx(&m, &path).unwrap();
    let book = ddc_io::xlsx::book_info(&path).unwrap().unwrap();
    let mut walls = book.ids.walls;
    walls.sort_unstable();
    assert_eq!(walls, list(&m, "wall"));
    let mut m = m;
    let before = m.content_hash().unwrap();
    ddc_io::xlsx::import_xlsx(&mut m, &path).unwrap();
    assert_eq!(m.content_hash().unwrap(), before, "an unchanged book changes nothing");
    let _ = std::fs::remove_file(&path);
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
