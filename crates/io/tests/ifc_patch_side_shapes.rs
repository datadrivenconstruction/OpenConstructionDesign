// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A shape an element has beside its own row (points of a slab, bottom and niches of a wall, arcs of
//! a roof) is written when the project is saved over the IFC it came from.

use std::fs;
use std::path::PathBuf;

use ddc_geom::shape_edit::SlabShape;
use ddc_geom::sketch::ElevationProfile;
use ddc_geom::v2;
use ddc_io::ifc::patch::{base_rebase, has_changes, patch_file, PatchOutput};
use ddc_io::ifc::{export_ifc, import_ifc_file};
use ddc_model::{LayerSpec, Model, RoofKind, RoofSpec, SlabSpec, WallSide, WallSpec};

struct Fx {
    dir: PathBuf,
    m: Model,
    key: String,
    src: PathBuf,
    out: PathBuf,
}

/// An IFC with a slab, a wall on it and an extruded roof, imported into a new project.
fn setup(tag: &str) -> Fx {
    let dir = std::env::temp_dir().join(format!("ddc-side-shape-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let layer = |material: &str| LayerSpec { material: material.into(), thickness: 0.2 };
    let slab_type = m.add_slab_type("Floor", &[layer("concrete")]).unwrap();
    let outer = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
    m.add_slab(&SlabSpec { level, slab_type, offset: 0.3, outer, holes: vec![] }).unwrap();
    let wall_type = m.add_wall_type("W", &[layer("brick")]).unwrap();
    m.add_wall(&WallSpec { a: (2.0, 3.0), b: (8.0, 3.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap();
    let kind = RoofKind::Extrusion { a: (20.0, 0.0), b: (20.0, 8.0), profile: vec![(0.0, 0.0), (8.0, 0.0)], depth: 10.0 };
    m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
    let (src, out) = (dir.join("a.ifc"), dir.join("out.ifc"));
    fs::write(&src, export_ifc(&m).unwrap()).unwrap();
    let mut m = Model::open(dir.join("w.ddc").to_str().unwrap()).unwrap();
    import_ifc_file(&mut m, &src).unwrap();
    let key = m.sources().unwrap().remove(0).source;
    assert_eq!(has_changes(&m, &key, &src), Ok(false), "nothing edited yet");
    Fx { dir, m, key, src, out }
}

fn id(m: &Model, table: &str) -> i64 {
    m.sql().query_row(&format!("SELECT id FROM {table}"), [], |r| r.get(0)).unwrap()
}

/// What a save over the source does; the next save has nothing to do.
fn save(f: &Fx) -> PatchOutput {
    assert_eq!(has_changes(&f.m, &f.key, &f.src), Ok(true));
    let p = patch_file(&f.m, &f.key, &f.src, &f.out, None).unwrap();
    assert!(p.will_not.is_empty() && p.unwritten.is_empty(), "{:?}", p.will_not);
    let r = base_rebase(&f.m, &f.key, &p).unwrap();
    fs::copy(&f.out, &f.src).unwrap();
    let hash = ddc_model::source::file::hash_file(&f.src, &|| false).unwrap();
    assert!(f.m.note_source_written(&f.key, &hash).unwrap());
    f.m.apply_source_rebase(&f.key, &r).unwrap();
    assert_eq!(has_changes(&f.m, &f.key, &f.src), Ok(false), "saved");
    p
}

#[test]
fn points_of_an_imported_slab_are_written() {
    let mut f = setup("slab");
    let slab = id(&f.m, "slab");
    let outer = [v2(0.0, 0.0), v2(10.0, 0.0), v2(10.0, 6.0), v2(0.0, 6.0)];
    f.m.set_slab_shape(slab, Some(&SlabShape::drain(&outer, v2(5.0, 3.0), 0.06))).unwrap();
    let meshes = |f: &Fx| fs::read_to_string(&f.src).unwrap().matches("'Tessellation'").count();
    let before = meshes(&f);
    assert_eq!(save(&f).edited, 1);
    assert!(meshes(&f) > before, "the slab is still a flat extrusion");
    f.m.set_slab_shape(slab, None).unwrap();
    assert_eq!(save(&f).edited, 1, "flat again");
    let _ = fs::remove_dir_all(&f.dir);
}

#[test]
fn the_bottom_of_an_imported_wall_set_on_a_slab_is_written() {
    let mut f = setup("base");
    let (wall, slab) = (id(&f.m, "wall"), id(&f.m, "slab"));
    f.m.attach_wall_to_slab(wall, WallSide::Base, slab).unwrap();
    assert!(f.m.local_changes(&f.key, false).unwrap().is_empty(), "no column of the wall tells it");
    assert_eq!(save(&f).edited, 1);
    f.m.undo().unwrap();
    assert_eq!(has_changes(&f.m, &f.key, &f.src), Ok(true), "the file holds the raised bottom");
    let _ = fs::remove_dir_all(&f.dir);
}

#[test]
fn a_second_niche_in_an_imported_wall_is_written() {
    let mut f = setup("niche");
    let wall = id(&f.m, "wall");
    let niche = |z: f64| ElevationProfile {
        outer: vec![(0.0, 0.0), (6.0, 0.0), (6.0, z), (5.0, z), (5.0, z + 1.0), (6.0, z + 1.0), (6.0, 3.0), (0.0, 3.0)],
        holes: vec![],
    };
    f.m.set_wall_profile(wall, Some(&niche(0.5))).unwrap();
    save(&f);
    // the same outline from above and below, so the row of the wall stays as it is
    f.m.set_wall_profile(wall, Some(&niche(1.5))).unwrap();
    assert_eq!(save(&f).edited, 1);
    let _ = fs::remove_dir_all(&f.dir);
}

#[test]
fn arcs_of_an_imported_roof_count_as_a_change() {
    let mut f = setup("roof");
    let roof = id(&f.m, "roof");
    f.m.set_roof_arcs(roof, &[-0.5], 0.0).unwrap();
    assert_eq!(has_changes(&f.m, &f.key, &f.src), Ok(true));
    let of: Vec<(String, i64)> = f.m.shapes_behind(&f.key).unwrap().into_iter().map(|s| (s.kind, s.id)).collect();
    assert_eq!(of, [("roof".to_string(), roof)]);
    f.m.undo().unwrap();
    assert_eq!(has_changes(&f.m, &f.key, &f.src), Ok(false));
    let _ = fs::remove_dir_all(&f.dir);
}
