// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The parts of a linked boolean are in no exchange file: the result stands for them.

use ddc_geom::csg::BoolOp;
use ddc_io::elements_parquet::{collect, GeoMap};
use ddc_io::ifc::patch::{base_rebase, has_changes, patch_file};
use ddc_io::ifc::{export_ifc_with_warnings, import_ifc_file};
use ddc_io::meshx::MeshSet;
use ddc_model::{BoolRequest, Form, MassSpec, Model};
use std::path::Path;

fn form(m: &mut Model, name: &str, lo: (f64, f64, f64), hi: (f64, f64, f64)) -> i64 {
    let level = m.sql().query_row("SELECT id FROM level", [], |r| r.get(0)).unwrap();
    m.add_mass(&MassSpec { level, name: name.into(), void: false, inplace: false, form: Form::Cuboid { lo, hi } }).unwrap()
}

fn block(m: &mut Model) -> i64 {
    m.add_level("L0", 0.0).unwrap();
    form(m, "Block", (0., 0., 0.), (4., 4., 3.))
}

fn drill(m: &mut Model, a: i64) -> i64 {
    let b = form(m, "Post", (1., 1., -1.), (2., 2., 4.));
    m.apply_boolean(&BoolRequest { op: BoolOp::Subtract, a, b, name: Some("Drilled".into()) }).unwrap()
}

/// Volume and box of every form that counts.
fn forms(m: &Model) -> Vec<(f64, [f64; 6])> {
    let near = |v: f64| (v * 1e4).round() / 1e4;
    let one = |x: ddc_model::MassMeasure| {
        let (lo, hi) = m.mass(x.mass).unwrap().form.eval().unwrap().bbox().unwrap();
        (near(x.volume), [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z].map(near))
    };
    m.mass_measures().unwrap().into_iter().map(one).collect()
}

const DRILLED: (f64, [f64; 6]) = (45.0, [0.0, 0.0, 0.0, 4.0, 4.0, 3.0]);

fn read(path: &Path) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    import_ifc_file(&mut m, path).unwrap();
    m
}

#[test]
fn every_export_carries_the_result_alone() {
    let mut m = Model::open(":memory:").unwrap();
    let a = block(&mut m);
    let r = drill(&mut m, a);
    let (text, said) = export_ifc_with_warnings(&m).unwrap();
    assert_eq!(text.matches("'DDC_MassForm'").count(), 1);
    assert!(said.iter().all(|w| !w.contains("mass")), "a part is no element left out: {said:?}");
    let keys: Vec<String> = MeshSet::from_model(&m).unwrap().0.parts.into_iter().map(|p| p.key).collect();
    assert_eq!(keys, [format!("mass:{r}")]);
    let rows = collect(&mut m, &GeoMap::new()).unwrap().rows;
    let names: Vec<&str> = rows.iter().filter(|x| x.element_type == "Mass").map(|x| x.name.as_str()).collect();
    assert_eq!(names, ["Drilled"]);

    let dir = std::env::temp_dir().join(format!("ddc-bool-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.ifc");
    std::fs::write(&file, text).unwrap();
    assert_eq!(forms(&read(&file)), [DRILLED]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A form read from a file and then drilled here: the file gets the drilled body in its place,
/// once, and both bodies again when the link is released.
#[test]
fn a_write_into_the_source_replaces_the_parts() {
    let dir = std::env::temp_dir().join(format!("ddc-bool-write-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (src, out) = (dir.join("a.ifc"), dir.join("out.ifc"));
    let mut m = Model::open(":memory:").unwrap();
    block(&mut m);
    std::fs::write(&src, export_ifc_with_warnings(&m).unwrap().0).unwrap();

    let mut m = read(&src);
    let key = m.sources().unwrap().remove(0).source;
    assert_eq!(has_changes(&m, &key, &src), Ok(false), "as read");
    let a = m.sql().query_row("SELECT id FROM mass", [], |r| r.get(0)).unwrap();
    let r = drill(&mut m, a);
    let save = |m: &Model| {
        let p = patch_file(m, &key, &src, &out, None).unwrap();
        let rebase = base_rebase(m, &key, &p).unwrap();
        std::fs::copy(&out, &src).unwrap();
        let hash = ddc_model::source::file::hash_file(&src, &|| false).unwrap();
        assert!(m.note_source_written(&key, &hash).unwrap());
        m.apply_source_rebase(&key, &rebase).unwrap();
        assert_eq!(has_changes(m, &key, &src), Ok(false), "a second save has nothing to write");
    };
    save(&m);
    assert_eq!(forms(&read(&src)), [DRILLED]);

    m.release_boolean(r).unwrap();
    assert_eq!(has_changes(&m, &key, &src), Ok(true), "the parts are elements again");
    save(&m);
    let mut back = forms(&read(&src));
    back.sort_by(|x, y| x.0.total_cmp(&y.0));
    assert_eq!(back.iter().map(|x| x.0).collect::<Vec<_>>(), [5.0, 45.0, 48.0]);
    let _ = std::fs::remove_dir_all(&dir);
}
