// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Why the fall of each drain of a model is not repaired. Edits the given file.
use ddc_model::{with_run_slope, MepIssue, Model, RunSpec, DRAIN_SLOPE};

fn texts(m: &Model) -> Vec<String> {
    m.mep_check_all().unwrap().iter().flat_map(|c| c.issues.iter().map(|i| format!("{i:?}"))).collect()
}
fn hits(m: &Model) -> Vec<String> {
    match m.mep_clashes(None, 1e-6) {
        Ok(c) => c.iter().map(|c| format!("run {} in {} {} v={:.6}", c.run, c.other, c.other_id, c.volume)).collect(),
        Err(e) => vec![format!("error {e}")],
    }
}
fn falls(s: &RunSpec, pct: f64) -> Vec<(&'static str, RunSpec)> {
    let down = s.points[0].2 >= s.points[s.points.len() - 1].2;
    let mut src = s.clone();
    if !down {
        src.points.reverse();
    }
    let mut high = with_run_slope(&src, pct).unwrap();
    let dz = src.points.last().unwrap().2 - high.points.last().unwrap().2;
    let mut low = high.clone();
    for p in &mut low.points {
        p.2 += dz;
    }
    if !down {
        high.points.reverse();
        low.points.reverse();
    }
    vec![("low end kept", low), ("high end kept", high)]
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut m = Model::open(&a[1]).unwrap();
    m.set_mep_country("de").unwrap();
    for h in hits(&m) {
        println!("CLASH {h}");
    }
    for t in texts(&m) {
        println!("ISSUE {t}");
    }
    let ports = m.component_ports(None).unwrap();
    for p in &ports {
        println!("PORT {} {} {:?} {:?} at {:?} dir {:?} size {}", p.comp, p.name, p.domain, p.system, p.at, p.dir, p.size);
    }
    for l in m.mep_port_links(None).unwrap() {
        println!("LINK {l:?}");
    }
    for c in m.mep_check_all().unwrap() {
        if format!("{:?}", c.kind) != "Sanitary" {
            continue;
        }
        println!("SYSTEM {} {}", c.system, c.name);
        for d in &c.devices {
            println!("DEVICE {d:?}");
        }
        for r in &c.runs {
            println!("FLOW {r:?}");
        }
        let n = m.mep_network(Some(c.system)).unwrap();
        for (k, x) in n.nodes.iter().enumerate() {
            println!("NODE {k} {:?} arms {:?} port {:?} fitting {:?}", x.at, x.arms, x.port, x.fitting);
        }
        println!("EDGES {:?}", n.edges);
        println!("OPEN {:?}", n.open_ends);
        let bad: Vec<i64> = c
            .issues
            .iter()
            .filter_map(|i| match i {
                MepIssue::RuleFail { run, rule: "mep.issue.rule_slope", .. } => Some(*run),
                _ => None,
            })
            .collect();
        for run in bad {
            let s = m.mep_run(run).unwrap();
            let min = m.mep_profile().unwrap().claim(DRAIN_SLOPE).and_then(|r| r.of_run(&s)).unwrap();
            let (b, h) = (texts(&m), hits(&m));
            for (name, t) in falls(&s, min + 0.02) {
                println!("TRY run {run} {name}: {:?}", t.points);
                if let Err(e) = m.update_mep_run(run, &t) {
                    println!("  refused by the edit itself: {e}");
                    continue;
                }
                let mut b2 = b.clone();
                for x in texts(&m) {
                    match b2.iter().position(|y| *y == x) {
                        Some(k) => drop(b2.remove(k)),
                        None => println!("  NEW {x}"),
                    }
                }
                for x in b2 {
                    println!("  GONE {x}");
                }
                for x in hits(&m) {
                    if !h.contains(&x) {
                        println!("  HIT {x}");
                    }
                }
                m.update_mep_run(run, &s).unwrap();
            }
        }
    }
}
