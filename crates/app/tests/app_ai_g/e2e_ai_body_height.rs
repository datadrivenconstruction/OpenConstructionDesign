// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The height of a mass, solid or imported mesh and the thickness of a terrain, set by
//! update_elements on one twin and by the Properties panel row on the other: the same model.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_app::editor::Editor;
use ddc_app::geom_props;
use ddc_geom::mesh::Mesh;
use ddc_geom::{v2, v3};
use ddc_model::{Form, MassSpec, SolidForm, SolidFrame, SolidSection, SolidSpec, TopoSpec};
use serde_json::json;

fn add_mass(ed: &mut Editor) -> i64 {
    let form = Form::Cuboid { lo: (0.0, 0.0, 0.0), hi: (6.0, 4.0, 3.0) };
    let spec = MassSpec { level: ed.level, name: "Box".into(), void: false, inplace: false, form };
    ed.model.add_mass(&spec).unwrap()
}

fn add_solid(ed: &mut Editor) -> i64 {
    let pts = vec![v2(0.0, 0.0), v2(4.0, 0.0), v2(4.0, 4.0), v2(0.0, 4.0)];
    let spec = SolidSpec {
        level: ed.level,
        name: "Block".into(),
        void: false,
        material: "Concrete".into(),
        ifc: None,
        frame: SolidFrame::default(),
        form: SolidForm::Extrusion { profile: SolidSection::polygon(pts), start: 0.0, end: 3.0 },
    };
    ed.model.add_solid(&spec).unwrap()
}

fn add_terrain(ed: &mut Editor) -> i64 {
    let spec = TopoSpec {
        name: "Ground".into(),
        thickness: 2.0,
        material: "earth".into(),
        points: vec![(0.0, 0.0, 0.0), (6.0, 0.0, 0.0), (6.0, 6.0, 0.0), (0.0, 6.0, 0.0)],
        ..Default::default()
    };
    ed.model.add_toposolid(&spec).unwrap()
}

/// A closed box on two z planes: the only mesh shape whose height the panel edits.
fn add_mesh(ed: &mut Editor) -> i64 {
    let mut positions = vec![];
    for z in [0.0, 2.0] {
        for (x, y) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            positions.push(v3(x, y, z));
        }
    }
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
    let mesh = Mesh { face_of: vec![0; triangles.len()], positions, triangles };
    let (pb, ib) = ddc_model::mesh_blobs(&mesh);
    let level = ed.level;
    ed.model
        .batch_walls("e2e_body_height_mesh", |db| {
            db.execute(
                "INSERT INTO mesh(level,category,name,positions,indices) VALUES (?1,'generic','m',?2,?3)",
                (level, pb, ib),
            )?;
            Ok(db.last_insert_rowid())
        })
        .unwrap()
}

fn fixture(build: fn(&mut Editor) -> i64) -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let id = build(&mut ed);
    (ed, id)
}

/// update_elements is a draft, its Apply one undo step, and the model ends where the panel row
/// of `kind` (`key`) leaves a twin.
fn same_as_panel(build: fn(&mut Editor) -> i64, cat: &str, kind: &str, key: &str, field: &str, v: f64) {
    let (mut ed, id) = fixture(build);
    let before = live_hash(&ed.model);
    let args = json!({"title": "Size", "target": {"refs": [format!("{cat}:{id}")]}, "set": {field: v}});
    let (mut s, provider) = run(&mut ed, vec![tool("update_elements", args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{kind}: {results:?}");
    assert!(!results[0].1, "{kind}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{kind}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);

    let (mut twin, tid) = fixture(build);
    assert_eq!(id, tid);
    let row = geom_props::rows().into_iter().find(|r| r.kind == kind && r.key == key).expect("panel row");
    let untouched = live_hash(&twin.model);
    geom_props::commit(&mut twin, &row, tid, v);
    assert_ne!(live_hash(&twin.model), untouched, "{kind}: the panel changed nothing: {:?}", twin.status);
    assert!(((row.get)(&twin.model, tid).unwrap() - v).abs() < 1e-9, "{kind}: the panel holds another value");
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), kind);
}

#[test]
fn a_mass_height_set_by_the_ai_matches_the_panel_row() {
    same_as_panel(add_mass, "mass", "mass", "geom.height", "height", 5.0);
}

#[test]
fn a_solid_height_set_by_the_ai_matches_the_panel_row() {
    same_as_panel(add_solid, "solid", "solid", "geom.height", "height", 5.0);
}

#[test]
fn a_terrain_thickness_set_by_the_ai_matches_the_panel_row() {
    same_as_panel(add_terrain, "toposolid", "toposolid", "geom.thickness", "thickness", 3.0);
}

#[test]
fn a_mesh_height_set_by_the_ai_matches_the_panel_row() {
    same_as_panel(add_mesh, "imported", "mesh", "geom.height", "height", 3.0);
}
