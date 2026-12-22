// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The quantities a file states for a mesh go when its shape changes, and undo brings them back.

use ddc_geom::mesh::Mesh;
use ddc_geom::mesh_ops::{Affine, Plane};
use ddc_geom::v3;
use ddc_model::{mesh_blobs, Model};

const SET: [&str; 3] = ["IFC.QuantitySets", "Qto_X.NetArea", "Qto_X.NetVolume"];

/// A unit cube at x = `at`, with a property of its own and a quantity set of the file.
fn cube(m: &mut Model, at: f64) -> i64 {
    let p = |x: f64, y: f64, z: f64| v3(x + at, y, z);
    let mesh = Mesh {
        positions: vec![
            p(0.0, 0.0, 0.0),
            p(1.0, 0.0, 0.0),
            p(1.0, 1.0, 0.0),
            p(0.0, 1.0, 0.0),
            p(0.0, 0.0, 1.0),
            p(1.0, 0.0, 1.0),
            p(1.0, 1.0, 1.0),
            p(0.0, 1.0, 1.0),
        ],
        triangles: vec![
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
        ],
        face_of: vec![0; 12],
    };
    let (pb, ib) = mesh_blobs(&mesh);
    m.batch_walls("test_import", |db| {
        db.execute(
            "INSERT INTO mesh(level,category,name,positions,indices) VALUES (NULL,'x','c',?1,?2)",
            (pb, ib),
        )?;
        let id = db.last_insert_rowid();
        for (key, value) in [
            (SET[0], "Qto_X"),
            (SET[1], "6"),
            (SET[2], "1"),
            ("Pset.Code", "A7"),
        ] {
            db.execute(
                "INSERT INTO prop(kind,ref,key,value,unit) VALUES ('mesh',?1,?2,?3,'')",
                (id, key, value),
            )?;
        }
        Ok(id)
    })
    .unwrap()
}

fn keys(m: &Model, id: i64) -> Vec<String> {
    let mut k: Vec<String> = m
        .props("mesh", id)
        .unwrap()
        .into_iter()
        .map(|p| p.0)
        .filter(|k| k != ddc_model::MERGED_FROM)
        .collect();
    k.retain(|k| SET.contains(&k.as_str()) || k == "Pset.Code");
    k.sort();
    k
}

const FULL: [&str; 4] = [
    "IFC.QuantitySets",
    "Pset.Code",
    "Qto_X.NetArea",
    "Qto_X.NetVolume",
];

#[test]
fn a_move_and_a_turn_keep_the_quantities() {
    let mut m = Model::open(":memory:").unwrap();
    let a = cube(&mut m, 0.0);
    m.transform_meshes(&[a], &Affine::translate(v3(2.0, 1.0, 0.0)))
        .unwrap();
    m.transform_meshes(&[a], &Affine::rotate_z(v3(0.0, 0.0, 0.0), 0.7))
        .unwrap();
    assert_eq!(keys(&m, a), FULL);
}

#[test]
fn a_scale_drops_them_until_undone() {
    let mut m = Model::open(":memory:").unwrap();
    let a = cube(&mut m, 0.0);
    m.transform_meshes(&[a], &Affine::scale(v3(0.0, 0.0, 0.0), v3(2.0, 1.0, 1.0)))
        .unwrap();
    assert_eq!(keys(&m, a), ["Pset.Code"]);
    m.undo().unwrap();
    assert_eq!(keys(&m, a), FULL);
}

#[test]
fn neither_half_of_a_split_reports_the_whole() {
    let mut m = Model::open(":memory:").unwrap();
    let a = cube(&mut m, 0.0);
    let plane = Plane::new(v3(0.0, 0.0, 1.0), v3(0.0, 0.0, 0.5)).unwrap();
    let new = m.split_meshes(&[a], &plane).unwrap()[0];
    assert_eq!(keys(&m, a), ["Pset.Code"]);
    assert_eq!(keys(&m, new), ["Pset.Code"]);
    m.undo().unwrap();
    assert_eq!(keys(&m, a), FULL);
}

#[test]
fn a_merged_mesh_drops_them_until_undone() {
    let mut m = Model::open(":memory:").unwrap();
    let (a, b) = (cube(&mut m, 0.0), cube(&mut m, 3.0));
    m.merge_meshes(&[a, b]).unwrap();
    assert_eq!(keys(&m, a), ["Pset.Code"]);
    m.undo().unwrap();
    assert_eq!(keys(&m, a), FULL);
    assert_eq!(keys(&m, b), FULL);
}

#[test]
fn opening_an_old_project_takes_the_quantities_off_merged_meshes() {
    let dir = std::env::temp_dir().join(format!("ddc-mesh-qto-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("old.ddc");
    let path = path.to_str().unwrap();
    let id;
    {
        // as an earlier build left it: merged, the quantities of one part still stated
        let mut m = Model::open(path).unwrap();
        id = cube(&mut m, 0.0);
        m.sql()
            .execute(
                "INSERT INTO prop(kind,ref,key,value,unit) VALUES ('mesh',?1,?2,'1,2','')",
                (id, ddc_model::MERGED_FROM),
            )
            .unwrap();
        assert_eq!(keys(&m, id), FULL);
    }
    let m = Model::open(path).unwrap();
    assert_eq!(keys(&m, id), ["Pset.Code"]);
}
