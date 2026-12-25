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

/// Two walls 10 x 3 m, one with a window of 1.8 m2 and one trimmed to a gable: 28.2 + 42.5 m2.
#[test]
fn summary_gives_walls_their_side_area_and_the_import_agrees() {
    use ddc_model::{LayerSpec, OpeningSpec, WallSpec};
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let wall_type = m.add_wall_type("W", &[LayerSpec { material: "Masonry".into(), thickness: 0.2 }]).unwrap();
    let mut wall = |y: f64, height: f64| {
        let s = WallSpec { a: (0.0, y), b: (10.0, y), level, base_offset: 0.0, height, wall_type, offset0: None };
        m.add_wall(&s).unwrap()
    };
    let (plain, gable) = (wall(0.0, 3.0), wall(9.0, 6.0));
    let win = OpeningSpec { along: 4.0, width: 1.5, sill: 0.9, height: 1.2, kind: "window".into() };
    m.add_opening(plain, &win).unwrap();
    m.set_wall_top_profile(gable, Some(&[(0.0, 3.0), (5.0, 5.5), (10.0, 3.0)])).unwrap();
    let p = tmp("wall_summary");
    export_xlsx(&m, &p).unwrap();
    let r = rows(&p, SUMMARY);
    let w: Vec<_> = r.iter().filter(|x| x[0] == "wall").collect();
    assert_eq!(w.len(), 1, "{r:?}");
    assert_eq!((w[0][1].as_str(), w[0][2].as_str(), num(&w[0][3])), ("W", "L1", 2.0));
    assert!((num(&w[0][4]) - 70.7).abs() < 1e-6, "{:?}", w[0]);
    assert!((num(&w[0][5]) - 14.14).abs() < 1e-6, "{:?}", w[0]);
    let o = ImportOptions { apply: false, delete_missing: false, new_params: false };
    let rep = import_xlsx_with(&mut m, &p, o).unwrap();
    assert!(rep.ignored.iter().all(|i| i.sheet != SUMMARY), "{:?}", rep.ignored);
}
