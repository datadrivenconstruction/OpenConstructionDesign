// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Every element kind the 3D view draws must be in OBJ, glTF, IFC and the picture of a project,
//! or be named by the export as left out.

use crate::editor::Editor;
use crate::elem::{Cap, FAMILIES};
use ddc_io::meshx::MeshSet;
use std::path::{Path, PathBuf};

/// Kinds with a body in 3D that no format takes for an element: spaces and datums.
const NO_ELEMENT: [&str; 6] = ["room", "zone", "shaft", "grid", "ref_plane", "room_sep"];

/// Shown in 3D only when the view switches it on: named, not drawn.
const SWITCHED_ON: [&str; 2] = ["rebar_set", "analytical_adj"];

/// (table, prefix of the body's key in a mesh file, word that names it when it is left out).
const BESIDE: [(&str, &str, &str); 5] = [
    ("freeform", "freeform:", "freeform"),
    ("panel_system", "panel_system:", "panel system"),
    ("shell_elem", "shell_elem:", "shell"),
    ("soffit", "soffit:", "roof edge"),
    ("gridshell", "gridshell:", "gridshell"),
];

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ddc_coverage_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// What each output holds of a project: triangles of glTF and of the picture, bodies of IFC.
fn sizes(file: &Path) -> [usize; 3] {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.open_project(file).unwrap();
    let glb = MeshSet::from_gltf(&crate::gltf_export::build(&mut ed, "t").unwrap().gltf).triangle_count();
    let (ifc, _) = ddc_io::ifc::export_ifc_with(&ed.model, &Default::default()).unwrap();
    let bodies = ifc.lines().filter(|l| l.contains("IFCSHAPEREPRESENTATION(") && l.contains("'Body'")).count();
    let s = crate::ai_photo::scene_of(file).unwrap();
    let drawn = s.meshes.iter().map(|m| m.triangles.len()).sum::<usize>()
        + s.instanced.iter().map(|g| g.proto.triangles.len() * g.inst.len()).sum::<usize>();
    [glb, bodies, drawn]
}

/// Outputs that lose the element `table:id` of `ed` without a word. An output holds the element
/// when it gets smaller without it.
fn silent(ed: &mut Editor, table: &str, id: i64, key: &str, word: &str, remove: impl FnOnce(&mut Editor)) -> Vec<&'static str> {
    let mut out = vec![];
    let (set, warns) = MeshSet::from_model(&ed.model).unwrap();
    if !set.parts.iter().any(|p| p.key.starts_with(key)) && !warns.iter().any(|w| w.contains(word)) {
        out.push("OBJ");
    }
    let d = dir(table);
    let (with, without) = (d.join("with.ddc"), d.join("without.ddc"));
    ed.model.snapshot_to(&with).unwrap();
    remove(ed);
    ed.model.snapshot_to(&without).unwrap();
    let (a, b) = (sizes(&with), sizes(&without));
    for (k, name) in ["glTF", "IFC", "picture"].into_iter().enumerate() {
        if a[k] <= b[k] {
            out.push(name);
        }
    }
    let _ = std::fs::remove_dir_all(&d);
    eprintln!("coverage {table} {id}: with {a:?}, without {b:?}, silent {out:?}");
    out
}

#[test]
fn every_kind_of_the_3d_view_is_exported_or_named() {
    let mut gaps = vec![];
    for f in FAMILIES {
        let drawn = matches!(f.body3d, Cap::Yes(())) && !NO_ELEMENT.contains(&f.table) && !SWITCHED_ON.contains(&f.table);
        // a void or a door leaf changes its wall too: the opening has its own test
        if !drawn || f.table == "opening" {
            continue;
        }
        let mut c = crate::elem::matrix::ctx(f.table);
        let (t, id) = (f.table, c.id);
        let lost = silent(&mut c.ed, t, id, &format!("{t}:{id}"), t, |ed| ed.model.delete_items("elem_delete", &[(t, id)]).unwrap());
        gaps.extend(lost.into_iter().map(|o| format!("{t}: {o}")));
    }
    for (t, key, word) in BESIDE {
        let mut ed = crate::links_ui::tests_fed::beside_the_families();
        let lost = silent(&mut ed, t, 0, key, word, |ed| {
            ed.model.sql().execute_batch(&format!("PRAGMA foreign_keys=OFF; DELETE FROM {t};")).unwrap();
        });
        gaps.extend(lost.into_iter().map(|o| format!("{t}: {o}")));
    }
    assert!(gaps.is_empty(), "left out without a word:\n{}", gaps.join("\n"));
}

/// The leaf of a door and the pane of a window: in the file, or named.
#[test]
fn door_leaves_and_panes_are_exported_or_named() {
    let mut c = crate::elem::matrix::ctx("opening");
    let (_, warns) = MeshSet::from_model(&c.ed.model).unwrap();
    assert!(warns.iter().any(|w| w.contains("door") && w.contains("window")), "{warns:?}");
    let g = crate::gltf_export::build(&mut c.ed, "t").unwrap().gltf;
    assert!(g.nodes.iter().any(|n| n.extras["ddc"]["table"] == "opening" && n.extras["ddc"]["id"] == c.id));
    let (ifc, _) = ddc_io::ifc::export_ifc_with(&c.ed.model, &Default::default()).unwrap();
    assert!(ifc.contains("IFCWINDOW("));
}

/// The picture of a project names its slabs and stairs among the colours, on every level.
#[test]
fn a_picture_shows_slabs_and_stairs() {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let wall_type = ed.current_type().unwrap().id;
    let m = &mut ed.model;
    let top = m.add_level("Upper", 3.0).unwrap();
    let slab_type = m
        .add_slab_type("S", &[ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.2 }])
        .unwrap();
    m.add_wall(&ddc_model::WallSpec {
        a: (0.0, 6.0),
        b: (6.0, 6.0),
        level,
        base_offset: 0.0,
        height: 2.5,
        wall_type,
        offset0: None,
    })
    .unwrap();
    for (level, w) in [(level, 6.0), (top, 2.0)] {
        m.add_slab(&ddc_model::SlabSpec {
            level,
            slab_type,
            offset: 0.0,
            outer: vec![(0.0, 0.0), (w, 0.0), (w, 6.0), (0.0, 6.0)],
            holes: vec![],
        })
        .unwrap();
    }
    m.add_stair(&ddc_model::StairSpec::straight(level, top, (2.2, 1.0), 0.0)).unwrap();
    let d = dir("picture");
    let file = d.join("p.ddc");
    ed.model.snapshot_to(&file).unwrap();
    let p = crate::ai_photo::picture(&file, 35.0, 30.0, 640).unwrap();
    if let Ok(out) = std::env::var("DDC_PICTURE_OUT") {
        std::fs::write(out, &p.png).unwrap();
    }
    let names: Vec<&str> = p.legend.iter().map(|l| l.0).collect();
    for want in ["wall", "floor", "stair"] {
        assert!(names.contains(&want), "no {want} in the picture: {names:?}");
    }
    let s = crate::ai_photo::scene_of(&file).unwrap();
    let hi = s.bounds.unwrap().max.z;
    assert!((hi - 3.0).abs() < 0.01, "the upper slab is not drawn: top at {hi}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn cost_of_a_picture_of_a_tower() {
    use crate::elem::big_model::{count, storey, types};
    let hwm = || {
        std::fs::read_to_string("/proc/self/status").unwrap_or_default().lines().find(|l| l.starts_with("VmHWM")).unwrap_or("").to_string()
    };
    let d = dir("cost");
    let mut out = vec![];
    for n in [1usize, 20, 60] {
        let mut m = ddc_model::Model::open(":memory:").unwrap();
        let ty = types(&mut m);
        for k in 0..n {
            let lv = m.add_level(&format!("L{k}"), k as f64 * 3.5).unwrap();
            storey(&mut m, lv, ty, 6, 4);
        }
        let file = d.join(format!("t{n}.ddc"));
        m.save_project_to(&file, &mut |_, _| Ok(())).unwrap();
        let elements = count(&m);
        drop(m);
        let base = hwm();
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let s = crate::ai_photo::scene_of(&file).unwrap();
            let build = t.elapsed().as_millis();
            let tris: usize = s.meshes.iter().map(|m| m.triangles.len()).sum();
            drop(s);
            let t = std::time::Instant::now();
            let _ = crate::ai_photo::picture(&file, 35.0, 25.0, 1024).unwrap();
            out.push(format!("COST storeys {n} elements {elements} triangles {tris} scene {build} ms, whole picture {} ms, before {base}, after {}", t.elapsed().as_millis(), hwm()));
        }
    }
    panic!("{}", out.join("\n"));
}
