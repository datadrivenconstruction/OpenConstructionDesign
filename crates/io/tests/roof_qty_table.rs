// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe, not for merge: fails on purpose and prints the material quantities of the samples.

use ddc_io::sheets::dset_samples::{sample_into, Sample};
use ddc_model::Model;

#[test]
fn print_the_quantities_of_every_sample() {
    let mut out = String::new();
    for s in Sample::ALL {
        let mut m = Model::open(":memory:").unwrap();
        sample_into(&mut m, s).unwrap();
        for (table, id) in [("wall_qty", "wall"), ("roof_qty", "roof"), ("slab_qty", "slab")] {
            let q = format!("SELECT material, COUNT(DISTINCT {id}), SUM(volume) FROM {table} GROUP BY material ORDER BY material");
            let mut st = m.sql().prepare(&q).unwrap();
            let rows = st
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, f64>(2)?)))
                .unwrap();
            for r in rows {
                let (material, n, volume) = r.unwrap();
                out += &format!("QTY {} {table} {material} elements={n} m3={volume:.4}\n", s.key());
            }
        }
        let mut st = m.sql().prepare("SELECT wall, SUM(volume) FROM wall_qty GROUP BY wall ORDER BY wall").unwrap();
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?))).unwrap();
        for r in rows {
            let (wall, volume) = r.unwrap();
            out += &format!("WALL {} {wall} m3={volume:.4}\n", s.key());
        }
    }
    panic!("\n{out}");
}
