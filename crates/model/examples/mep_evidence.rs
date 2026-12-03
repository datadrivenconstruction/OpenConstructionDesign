// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the repair of a drain held by two level drains changes. Prints the network before and after.
use ddc_geom::mep::{PipeMaterial, SystemKind};
use ddc_model::{Model, RunSpec};

fn show(m: &Model, s: i64, tag: &str) {
    let net = m.mep_network(Some(s)).unwrap();
    let c = m.mep_check(s).unwrap();
    println!("== {tag} parts={} nodes={} edges={:?} open={:?}", c.parts, net.nodes.len(), net.edges, net.open_ends);
    for f in &net.fittings {
        println!("  fitting {:?}", f);
    }
    for id in m.mep_runs(Some(s)).unwrap() {
        println!("  run {id} {:?}", m.mep_run(id).unwrap().points);
    }
    for (_, i) in c.issues.iter().enumerate() {
        println!("  issue {i:?}");
    }
    let all = m.mep_runs(Some(s)).unwrap();
    for (k, a) in all.iter().enumerate() {
        for b in &all[k + 1..] {
            let (p, q) = (m.mep_run(*a).unwrap().points, m.mep_run(*b).unwrap().points);
            for x in [p[0], p[p.len() - 1]] {
                for y in [q[0], q[q.len() - 1]] {
                    let d = ((x.0 - y.0).powi(2) + (x.1 - y.1).powi(2) + (x.2 - y.2).powi(2)).sqrt();
                    if d < 0.2 {
                        println!("  joint {a}-{b} gap {:.7} m", d);
                    }
                }
            }
        }
    }
}

fn main() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let s = m.add_mep_system("S", SystemKind::Sanitary).unwrap();
    let pipe = |p: Vec<(f64, f64, f64)>| RunSpec::pipe(s, l, PipeMaterial::Pvc, 50, p).unwrap();
    let r = m.add_mep_run(&pipe(vec![(0.0, 0.0, 1.0), (4.0, 0.0, 0.96)])).unwrap();
    let a = m.add_mep_run(&pipe(vec![(-3.0, 0.0, 1.1), (0.0, 0.0, 1.0)])).unwrap();
    let b = m.add_mep_run(&pipe(vec![(4.0, 0.0, 0.96), (7.0, 0.0, 0.86)])).unwrap();
    m.set_mep_country("us").unwrap();
    println!("repaired {r} joined above {a} joined below {b}");
    show(&m, s, "before");
    println!("repair {:?}", m.mep_repair_run(r).map_err(|e| e.to_string()));
    show(&m, s, "after");
}
