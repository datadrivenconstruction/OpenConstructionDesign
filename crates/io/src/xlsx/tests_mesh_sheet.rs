// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Imported meshes and typed solids reach the book with their quantities.
use std::path::Path;

use calamine::{open_workbook, Reader, Xlsx};
use ddc_geom::gsolid::{Form, Frame, Section};
use ddc_geom::mesh::Mesh;
use ddc_geom::{v2, v3};
use ddc_model::Model;

use super::tests::tmp;
use super::*;

fn cube(side: f64) -> Mesh {
    let s = side;
    let positions = vec![
        v3(0.0, 0.0, 0.0),
        v3(s, 0.0, 0.0),
        v3(s, s, 0.0),
        v3(0.0, s, 0.0),
        v3(0.0, 0.0, s),
        v3(s, 0.0, s),
        v3(s, s, s),
        v3(0.0, s, s),
    ];
    let triangles = vec![
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ];
    let face_of = vec![0; triangles.len()];
    Mesh {
        positions,
        triangles,
        face_of,
    }
}

fn model() -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let l1 = m.add_level("L1", 0.0).unwrap();
    let (pb, ib) = ddc_model::mesh_blobs(&cube(2.0));
    m.sql()
        .execute(
            "INSERT INTO mesh(level,category,name,positions,indices) VALUES(?1,'IfcBuildingElementProxy','proxy',?2,?3)",
            rusqlite::params![l1, pb, ib],
        )
        .unwrap();
    m.add_solid(&ddc_model::SolidSpec {
        level: l1,
        name: "block".into(),
        void: false,
        material: "Concrete".into(),
        frame: Frame::default(),
        form: Form::Extrusion {
            profile: Section::polygon(vec![v2(0.0, 0.0), v2(2.0, 0.0), v2(2.0, 3.0), v2(0.0, 3.0)]),
            start: 0.0,
            end: 1.0,
        },
        ifc: None,
    })
    .unwrap();
    m
}

fn rows(p: &Path, sheet: &str) -> Vec<Vec<String>> {
    let mut wb: Xlsx<_> = open_workbook(p).unwrap();
    wb.worksheet_range(sheet)
        .unwrap_or_else(|e| panic!("sheet {sheet}: {e}"))
        .rows()
        .map(|r| r.iter().map(|d| d.to_string()).collect())
        .collect()
}

fn num(s: &str) -> f64 {
    s.parse().unwrap_or_else(|_| panic!("not a number: {s:?}"))
}

#[test]
fn imported_mesh_is_a_row_with_area_and_volume() {
    let m = model();
    let p = tmp("mesh_sheet");
    export_xlsx(&m, &p).unwrap();
    let r = rows(&p, "Meshes");
    let head = &r[0];
    let at = |k: &str| {
        head.iter()
            .position(|h| h.starts_with(k))
            .unwrap_or_else(|| panic!("{k}: {head:?}"))
    };
    assert_eq!(r.len(), 2, "{r:?}");
    assert_eq!(r[1][at("category")], "IfcBuildingElementProxy");
    assert_eq!(num(&r[1][at("triangles")]), 12.0);
    assert!((num(&r[1][at("area")]) - 24.0).abs() < 1e-9);
    assert!((num(&r[1][at("volume")]) - 8.0).abs() < 1e-9);
}

#[test]
fn summary_counts_solids_and_meshes() {
    let m = model();
    let p = tmp("mesh_summary");
    export_xlsx(&m, &p).unwrap();
    let r = rows(&p, SUMMARY);
    let row = |cat: &str| {
        r.iter()
            .find(|x| x[0] == cat)
            .unwrap_or_else(|| panic!("{cat}: {r:?}"))
    };
    let s = row("solid");
    assert_eq!((s[1].as_str(), num(&s[3])), ("Concrete", 1.0));
    assert!((num(&s[5]) - 6.0).abs() < 1e-9, "{s:?}");
    let q = row("mesh");
    assert_eq!(q[1], "IfcBuildingElementProxy");
    assert!((num(&q[5]) - 8.0).abs() < 1e-9, "{q:?}");
}

#[test]
fn book_with_meshes_reads_back_without_refusals() {
    let mut m = model();
    let p = tmp("mesh_back");
    export_xlsx(&m, &p).unwrap();
    let o = ImportOptions {
        apply: false,
        delete_missing: false,
        new_params: false,
    };
    let rep = import_xlsx_with(&mut m, &p, o).unwrap();
    assert!(rep.rejected.is_empty(), "{:?}", rep.rejected);
}

/// The queries join the bodies as `mesh_body::JOIN` does, and a mesh on a shared body gives the
/// same triangles, area and volume as one with its own bytes.
#[test]
fn a_shared_mesh_has_the_row_and_the_totals_of_a_plain_one() {
    use ddc_model::mesh_body::{is_shared, Bodies, IDX_BYTES, JOIN};
    let sheet = PARAM_SHEETS.iter().find(|s| s.sheet == MESHES).unwrap().sql;
    let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").replace(", ", ",");
    for sql in [sheet, super::export::SUMMARY_SQL] {
        assert!(flat(sql).contains(&flat(JOIN)), "{sql}");
    }
    assert!(flat(sheet).contains(&flat(IDX_BYTES)));

    let m = model();
    let c = cube(2.0);
    let world: Vec<[f64; 3]> = c.positions.iter().map(|p| [p.x + 5.0, p.y, p.z]).collect();
    let idx: Vec<u32> = c.triangles.iter().flatten().copied().collect();
    let mut bodies = Bodies::default();
    let (pb, ib) = bodies.values(m.sql(), None, None, &world, &idx).unwrap();
    m.sql()
        .execute(
            "INSERT INTO mesh(level,category,name,positions,indices) \
             SELECT level,category,name,?1,?2 FROM mesh",
            rusqlite::params![pb, ib],
        )
        .unwrap();
    let id = m.sql().last_insert_rowid();
    bodies.wrote(id);
    // the second copy of the shape puts the row on a shared body
    bodies.values(m.sql(), None, None, &world, &idx).unwrap();
    let (pb, ib): (Vec<u8>, Vec<u8>) = m
        .sql()
        .query_row("SELECT positions, indices FROM mesh WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert!(is_shared(&pb) && is_shared(&ib));
    let p = tmp("mesh_sheet_shared");
    export_xlsx(&m, &p).unwrap();
    let r = rows(&p, "Meshes");
    assert_eq!(r.len(), 3, "{r:?}");
    for k in ["triangles", "area", "volume"] {
        let at = r[0].iter().position(|h| h.starts_with(k)).unwrap();
        assert!((num(&r[1][at]) - num(&r[2][at])).abs() < 1e-6, "{k}: {r:?}");
        assert!(num(&r[2][at]) > 0.0, "{k}");
    }
}
