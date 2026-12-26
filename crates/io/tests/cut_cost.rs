// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Time of a save of one property over a source file with many joined cuts.

use std::io::Write;
use std::time::Instant;

use ddc_io::ifc::patch::{has_changes, patch_file};
use ddc_io::ifc::{export_ifc, import_ifc_file};
use ddc_model::{Form, LayerSpec, MassSpec, Model, WallSpec};

#[test]
fn cost_of_a_save_with_many_cuts() {
    for n in [250usize, 1000, 4000] {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let lay = |t: f64, name: &str| LayerSpec { material: name.into(), thickness: t };
        let wall_type = m.add_wall_type("W", &[lay(0.2, "concrete"), lay(0.1, "insulation")]).unwrap();
        for i in 0..n {
            let (x, y) = ((i % 50) as f64 * 6.0, (i / 50) as f64 * 4.0);
            let w = m.add_wall(&WallSpec { a: (x, y), b: (x + 5.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap();
            let form = Form::Cuboid { lo: (x + 1.0, y - 1.0, 1.0), hi: (x + 2.0, y + 1.0, 2.0) };
            let h = m.add_mass(&MassSpec { level, name: "Niche".into(), void: true, inplace: false, form }).unwrap();
            m.join_geometry(("mass", h), ("wall", w)).unwrap();
        }
        let d = std::env::temp_dir().join(format!("ddc-cut-cost-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (src, out) = (d.join("a.ifc"), d.join("b.ifc"));
        let t = Instant::now();
        std::fs::write(&src, export_ifc(&m).unwrap()).unwrap();
        let export = t.elapsed().as_millis();
        drop(m);
        let mut m = Model::open(":memory:").unwrap();
        import_ifc_file(&mut m, &src).unwrap();
        let key = m.sources().unwrap().remove(0).source;
        let joins: i64 = m.sql().query_row("SELECT count(*) FROM geom_join", [], |r| r.get(0)).unwrap();
        let t = Instant::now();
        let _ = has_changes(&m, &key, &src);
        let same = t.elapsed().as_millis();
        let w: i64 = m.sql().query_row("SELECT min(id) FROM wall", [], |r| r.get(0)).unwrap();
        m.set_prop("wall", w, "note", Some((rusqlite::types::Value::Text("x".into()), ""))).unwrap();
        let t = Instant::now();
        let changed = has_changes(&m, &key, &src).unwrap();
        let seen = t.elapsed().as_millis();
        let t = Instant::now();
        patch_file(&m, &key, &src, &out, None).unwrap();
        let save = t.elapsed().as_millis();
        let _ = writeln!(std::io::stderr(), "COST {n} walls, {joins} joins read | export {export} ms | look without a change {same} ms | with one {seen} ms ({changed}) | save of one property {save} ms");
        let _ = std::fs::remove_dir_all(&d);
    }
}
