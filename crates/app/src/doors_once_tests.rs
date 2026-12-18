// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A door or window is two rows of the model, the opening and the component in it, and one
//! element in every list, total and file.

use crate::editor::Editor;
use crate::mesh_io::{mesh_set, write, Fmt};
use crate::schedule::{build_in, cats, Cat};
use ddc_io::meshx::{MeshSet, Units};
use ddc_model::{CompSpec, LayerSpec, Lod, OpeningSpec, Swing, WallSpec};
use std::collections::BTreeMap;

/// A wall with two doors and three windows of families, a table beside it.
fn room() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let (level, m) = (ed.level, &mut ed.model);
    let wall_type = m.add_wall_type("W200", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let (a, b) = ((0.0, 0.0), (12.0, 0.0));
    let wall = WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let w = m.add_wall(&wall).unwrap();
    for (k, kind) in ["door", "window", "door", "window", "window"].into_iter().enumerate() {
        let (sill, height) = if kind == "door" { (0.0, 2.1) } else { (0.9, 1.4) };
        let o = OpeningSpec { along: 0.5 + 2.2 * k as f64, width: 1.0, sill, height, kind: kind.into() };
        m.add_opening_typed(w, &o, Swing::default(), None).unwrap();
    }
    let f = m.load_library_family("Table").unwrap();
    let t = m.comp_types(f).unwrap()[0].0;
    m.add_component(&CompSpec::at(level, t, 3.0, 3.0)).unwrap();
    ed.reload().unwrap();
    ed
}

#[test]
fn the_schedules_list_a_door_once() {
    let ed = room();
    for (cat, n) in [(Cat::Doors, 2), (Cat::Windows, 3), (Cat::Components, 1)] {
        assert_eq!(build_in(&ed, cat, false).rows.len(), n, "{cat:?}");
        assert_eq!(cats::count(&ed, cat), n, "{cat:?}");
    }
}

#[test]
fn the_statistics_count_a_door_once() {
    let ed = room();
    let level = &ed.model.level_totals().unwrap()[0].categories;
    for (key, n) in [("door", 2), ("window", 3), ("component", 1)] {
        assert_eq!(level.iter().find(|c| c.key == key).map(|c| c.count), Some(n), "{key}");
    }
    let all = ddc_model::category_counts(&ed.model);
    assert_eq!(all.iter().find(|c| c.0 == "component").map(|c| c.1), Some(1), "{all:?}");
}

#[test]
fn the_import_summary_counts_a_door_once() {
    let s = crate::open::summary::from_model(&room().model, "a.ifc");
    let n: BTreeMap<_, _> = s.native.into_iter().collect();
    assert_eq!((n.get("opening"), n.get("comp"), n.get("wall")), (Some(&5), Some(&1), Some(&1)), "{n:?}");
}

/// Parts of a file by their category.
fn parts(set: &MeshSet) -> BTreeMap<String, usize> {
    let mut by = BTreeMap::new();
    for p in &set.parts {
        *by.entry(p.category.clone()).or_default() += 1;
    }
    by
}

#[test]
fn gltf_holds_a_door_once_with_the_body_of_its_component() {
    let mut ed = room();
    let g = crate::gltf_export::build(&mut ed, "t").unwrap().gltf;
    let mut nodes: BTreeMap<(String, i64), usize> = BTreeMap::new();
    for n in &g.nodes {
        let d = &n.extras["ddc"];
        if let (Some(t), Some(id)) = (d["table"].as_str(), d["id"].as_i64()) {
            *nodes.entry((t.to_string(), id)).or_default() += 1;
        }
    }
    let of = |t: &str| nodes.keys().filter(|k| k.0 == t).count();
    assert_eq!((of("opening"), of("comp"), of("wall")), (5, 1, 1), "{nodes:?}");
    let (set, _) = mesh_set(&mut ed, "t", None).unwrap();
    let by = parts(&set);
    assert_eq!((by.get("door"), by.get("window")), (Some(&2), Some(&3)), "{by:?}");
    // the triangles of the component and nothing beside them
    for p in &set.parts {
        let Some(id) = p.key.strip_prefix("opening:") else { continue };
        let comp = ed.model.opening_component(id.parse().unwrap()).unwrap().unwrap();
        let body = ed.model.component_built(comp, Lod::Medium).unwrap().2.mesh;
        assert_eq!(p.triangles.len(), body.triangles.len(), "{}", p.key);
    }
}

/// Seven bodies reach every mesh format: the wall, two doors, three windows and the table.
fn written(fmt: Fmt) -> (usize, usize, Vec<u8>) {
    let mut ed = room();
    let path = std::env::temp_dir().join(format!("ddc_once_{}.{}", std::process::id(), fmt.ext()));
    let r = write(&mut ed, "t", &path, fmt, Units::Metre, None).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("mtl"));
    (r.parts, r.triangles, bytes)
}

/// Triangles of the seven bodies, counted from the model and not from the export.
fn expected_triangles() -> usize {
    let mut ed = room();
    let comps = ed.model.component_records(None).unwrap();
    let own: usize =
        comps.iter().map(|c| ed.model.component_built(c.id, Lod::Medium).unwrap().2.mesh.triangles.len()).sum();
    let (set, _) = mesh_set(&mut ed, "t", None).unwrap();
    own + set.parts.iter().filter(|p| p.key.starts_with("wall:")).map(|p| p.triangles.len()).sum::<usize>()
}

#[test]
fn obj_holds_a_door_once() {
    let (parts, _, bytes) = written(Fmt::Obj);
    let faces = String::from_utf8(bytes).unwrap().lines().filter(|l| l.starts_with("f ")).count();
    assert_eq!((parts, faces), (7, expected_triangles()));
}

#[test]
fn stl_holds_a_door_once() {
    let (parts, _, bytes) = written(Fmt::Stl);
    let n = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
    assert_eq!((parts, n), (7, expected_triangles()));
}

#[test]
fn step_holds_a_door_once() {
    assert_eq!(written(Fmt::Step).0, 7);
}

#[test]
fn threemf_holds_a_door_once() {
    assert_eq!(written(Fmt::ThreeMf).0, 7);
}
