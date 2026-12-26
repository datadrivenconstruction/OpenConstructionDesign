// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The families `exchange_ifc.rs` has no fixture for: each row is in the file or listed as not
//! written, and after the import something stands for it or the report names a skipped class.

use ddc_io::ifc::{export_ifc_file, import_ifc};
use ddc_model::{
    BraceSpec, FootingSpec, FootingStep, LayerSpec, Model, RaftSpec, RoofKind, RoofSpec,
    SkylightSpec, StripFootingSpec, TopoSpec, TrussChord, TrussSpec, TrussWeb,
};

type Build = fn(&mut Model, i64);

fn footing(m: &mut Model, level: i64) {
    m.add_footing(&FootingSpec {
        level,
        column: None,
        at: (1.0, 2.0),
        rotation: 0.0,
        round: false,
        steps: vec![FootingStep { w: 1.5, l: 1.2, h: 0.4 }],
        top_offset: 0.0,
        material: "concrete".into(),
    })
    .unwrap();
}

fn strip(m: &mut Model, level: i64) {
    m.add_strip_footings(&[StripFootingSpec {
        level,
        wall: None,
        a: (0.0, 0.0),
        b: (6.0, 0.0),
        bulge: 0.0,
        width: 0.6,
        depth: 0.3,
        ecc: 0.0,
        top_offset: 0.0,
        material: "concrete".into(),
    }])
    .unwrap();
}

fn raft(m: &mut Model, level: i64) {
    m.add_raft(&RaftSpec {
        level,
        ring: vec![(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)],
        thickness: 0.3,
        edge_width: 0.6,
        edge_depth: 0.3,
        top_offset: 0.0,
        material: "concrete".into(),
    })
    .unwrap();
}

fn brace(m: &mut Model, level: i64) {
    let member_type = m.add_catalog_member_type("L 100x100x10").unwrap();
    m.add_brace(&BraceSpec {
        level,
        member_type,
        a: (0.0, 0.0, 0.0),
        b: (4.0, 0.0, 3.0),
        start: None,
        end: None,
        rotation: 0.0,
    })
    .unwrap();
}

fn truss(m: &mut Model, level: i64) {
    let chord_type = m.add_catalog_member_type("SHS 200x200x10").unwrap();
    let web_type = m.add_catalog_member_type("L 100x100x10").unwrap();
    m.add_truss(&TrussSpec {
        level,
        web: TrussWeb::Warren,
        chord: TrussChord::Flat,
        a: (0.0, 0.0, 6.0),
        b: (12.0, 0.0, 6.0),
        height: 1.5,
        heel: 0.0,
        panels: 6,
        chord_type,
        web_type,
    })
    .unwrap();
}

fn terrain(m: &mut Model, _level: i64) {
    let points = (0..30)
        .map(|k| {
            let (x, y) = ((k / 5) as f64 * 4.0, (k % 5) as f64 * 5.0);
            (x, y, 100.0 + 0.05 * x + 0.02 * y)
        })
        .collect();
    m.add_toposolid(&TopoSpec {
        name: "Ground".into(),
        thickness: 1.5,
        material: "earth".into(),
        points,
        breaklines: vec![],
        boundary: vec![],
    })
    .unwrap();
}

fn roof(m: &mut Model, level: i64) -> i64 {
    let layers = [LayerSpec {
        material: "deck".into(),
        thickness: 0.2,
    }];
    let slab_type = m.add_slab_type("Roof 200", &layers).unwrap();
    m.add_roof(&RoofSpec {
        level,
        slab_type,
        offset: 3.0,
        overhang: 0.5,
        fascia: 0.0,
        kind: RoofKind::Footprint {
            ring: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)],
            slopes: vec![Some(30.0); 4],
            mansard: None,
        },
    })
    .unwrap()
}

fn skylight(m: &mut Model, level: i64) {
    let roof = roof(m, level);
    m.add_skylight(&SkylightSpec {
        roof,
        center: (5.0, 1.0),
        width: 1.0,
        length: 1.2,
        curb: 0.15,
    })
    .unwrap();
}

fn soffit(m: &mut Model, level: i64) {
    let roof = roof(m, level);
    m.add_soffit(roof, 0.2, 0.02, Some("timber")).unwrap();
}

const CASES: &[(&str, Build)] = &[
    ("iso_footing", footing),
    ("strip_footing", strip),
    ("raft", raft),
    ("brace", brace),
    ("truss", truss),
    ("toposolid", terrain),
    ("skylight", skylight),
    ("soffit", soffit),
];

const TABLES: [&str; 19] = [
    "wall", "slab", "roof", "col", "beam", "ceiling", "opening", "room", "mesh", "solid", "comp",
    "iso_footing", "strip_footing", "raft", "brace", "truss", "toposolid", "soffit", "skylight",
];

/// Rows of `table`; a table this model never made has none.
fn rows(m: &Model, table: &str) -> i64 {
    m.sql()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap_or(0)
}

fn all(m: &Model) -> Vec<(&'static str, i64)> {
    TABLES
        .iter()
        .map(|t| (*t, rows(m, t)))
        .filter(|x| x.1 > 0)
        .collect()
}

#[test]
fn no_family_vanishes_without_a_line_in_a_report() {
    let dir = std::env::temp_dir().join(format!("ddc-ifc-accounted-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut lost = vec![];
    for &(table, build) in CASES {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        build(&mut m, level);
        let n = rows(&m, table) as u64;
        assert!(n > 0, "{table}: the fixture built no row");

        let path = dir.join(format!("{table}.ifc"));
        let stats = export_ifc_file(&m, &path, "out.ifc", None).unwrap();
        let written = stats.written.get(table).copied().unwrap_or(0);
        let listed = stats.not_written.iter().filter(|x| x.table == table).count() as u64;
        if written + listed != n {
            lost.push(format!("{table}: export wrote {written}, listed {listed} of {n}"));
        }

        let mut back = Model::open(":memory:").unwrap();
        let rep = import_ifc(&mut back, &std::fs::read(&path).unwrap()).unwrap();
        let (a, b) = (all(&m), all(&back));
        let total = |v: &[(&str, i64)]| v.iter().map(|x| x.1).sum::<i64>();
        if written > 0 && total(&b) < total(&a) && rep.skipped.is_empty() {
            lost.push(format!(
                "{table}: {a:?} came back as {b:?}; warnings {:?}",
                rep.warnings
            ));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(lost.is_empty(), "{}", lost.join("\n"));
}
