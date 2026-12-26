// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Throwaway measurement: 1,000 roofs out to IFC and back.

use super::*;
use ddc_model::{LayerSpec, RoofKind, RoofSpec};

#[test]
fn timing_of_a_thousand_roofs() {
    for n in [1000] {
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
    for run in 0..1 {
        let t = std::time::Instant::now();
        let text = crate::ifc::export_ifc_with(&m, &Default::default()).unwrap().0;
        let out = t.elapsed().as_millis();
        let mut back = Model::open(":memory:").unwrap();
        let t = std::time::Instant::now();
        import_ifc(&mut back, text.as_bytes()).unwrap();
        let first = t.elapsed().as_millis();
        back.count_sql().unwrap();
        ddc_model::sql_count::take();
        ddc_model::sql_count::top(0);
        let t = std::time::Instant::now();
        import_ifc(&mut back, text.as_bytes()).unwrap();
        let again = t.elapsed().as_millis();
        println!("WORK {:?}", ddc_model::sql_count::take());
        for (us, runs, sql) in ddc_model::sql_count::top(25) {
            println!("SQL ms={} runs={runs} :: {}", us / 1000, sql.split_whitespace().collect::<Vec<_>>().join(" "));
        }
        let roofs: i64 = back.sql().query_row("SELECT count(*) FROM roof", [], |r| r.get(0)).unwrap();
        line += &format!(" | run {run}: export_ms={out} import_ms={first} reimport_ms={again} bytes={} roofs={roofs}", text.len());
    }
    println!("TIMING n={n}{line}");
}
