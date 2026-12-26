// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Throwaway measurement: 1,000 roofs out to IFC and back.

use super::*;
use ddc_model::{LayerSpec, RoofKind, RoofSpec};

#[test]
fn timing_of_a_thousand_roofs() {
    for n in [250, 500, 1000] {
        measure(n);
    }
}

fn measure(n: i32) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let layer = LayerSpec { material: "Timber".into(), thickness: 0.2 };
    let slab_type = m.add_slab_type("Roof", &[layer]).unwrap();
    for i in 0..n {
        let (x, y) = (f64::from(i % 40) * 15.0, f64::from(i / 40) * 15.0);
        let ring = vec![(x, y), (x + 10.0, y), (x + 10.0, y + 8.0), (x, y + 8.0)];
        let kind = RoofKind::Footprint { ring, slopes: vec![Some(35.0), None, Some(35.0), None], mansard: None };
        m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
    }
    let mut line = String::new();
    for run in 0..2 {
        let t = std::time::Instant::now();
        let text = crate::ifc::export_ifc_with(&m, &Default::default()).unwrap().0;
        let out = t.elapsed().as_millis();
        let mut back = Model::open(":memory:").unwrap();
        let t = std::time::Instant::now();
        import_ifc(&mut back, text.as_bytes()).unwrap();
        let first = t.elapsed().as_millis();
        let t = std::time::Instant::now();
        import_ifc(&mut back, text.as_bytes()).unwrap();
        let again = t.elapsed().as_millis();
        let roofs: i64 = back.sql().query_row("SELECT count(*) FROM roof", [], |r| r.get(0)).unwrap();
        line += &format!(" | run {run}: export_ms={out} import_ms={first} reimport_ms={again} bytes={} roofs={roofs}", text.len());
    }
    println!("TIMING n={n}{line}");
}

/// A one-roof file imported again into a project that holds a million properties.
#[test]
fn timing_of_a_thousand_roofs_small_file_into_a_big_project() {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let layer = LayerSpec { material: "Timber".into(), thickness: 0.2 };
    let slab_type = m.add_slab_type("Roof", &[layer]).unwrap();
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![Some(35.0), None, Some(35.0), None], mansard: None };
    m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
    let text = crate::ifc::export_ifc_with(&m, &Default::default()).unwrap().0;
    let path = std::env::temp_dir().join(format!("ddc-timing-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut back = Model::open(path.to_str().unwrap()).unwrap();
    import_ifc(&mut back, text.as_bytes()).unwrap();
    back.sql()
        .execute_batch(
            "WITH RECURSIVE c(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM c WHERE i<999999) \
             INSERT INTO prop(kind,ref,key,value,unit) \
             SELECT 'wall', 1000000+i/8, 'Pset_Common.Name'||(i%8), 'some value text', '' FROM c",
        )
        .unwrap();
    let mut line = String::new();
    for run in 0..5 {
        let t = std::time::Instant::now();
        import_ifc(&mut back, text.as_bytes()).unwrap();
        line += &format!(" | run {run}: reimport_ms={}", t.elapsed().as_millis());
    }
    println!("TIMING small-into-1M{line}");
    drop(back);
    let _ = std::fs::remove_file(&path);
}
