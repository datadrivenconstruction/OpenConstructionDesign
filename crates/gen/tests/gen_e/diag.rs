// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Throwaway diagnostics.
use ddc_gen::project::{build_project, parse_spec, project_keys};
use serde_json::json;

#[test]
fn diag_keys_school() {
    let get = |f: u32| {
        let s = parse_spec(&json!({"typology": "school", "floors": f})).unwrap();
        let p = build_project(&s).unwrap();
        let k = project_keys(&p, 1);
        let mut out: Vec<String> = k.all().into_iter().map(String::from).filter(|x| x.contains("staff")).collect();
        out.sort();
        (out, p.storeys.len())
    };
    let (a, na) = get(3);
    let (b, nb) = get(4);
    let only_a: Vec<_> = a.iter().filter(|x| !b.contains(x)).collect();
    let only_b: Vec<_> = b.iter().filter(|x| !a.contains(x)).collect();
    panic!("DIAG storeys {na}/{nb}\nA-only {only_a:#?}\nB-only {only_b:#?}\nA-staff {a:#?}");
}

#[test]
fn diag_hvac3_low() {
    let ward = |n: &str| json!({"kind": "ward", "area": 22, "count": 4, "name": n, "tags": ["clinical"]});
    for (h, rules) in [(3.0, json!({"mep.hvac.dedicated_oa": "operating_isolation"})), (3.0, json!({})), (4.2, json!({}))] {
        let v = json!({"typology": "office", "floors": 4, "floor_height": h, "services": true, "rules": rules,
            "rooms": [ward("Ward"), {"kind": "technical", "area": 36, "name": "Theatre", "tags": ["operating"]},
                      {"kind": "ward", "area": 20, "name": "Isolation", "tags": ["isolation"]},
                      {"kind": "office", "area": 18, "count": 2}, {"kind": "wc", "area": 4, "count": 2}]});
        let s = parse_spec(&v).unwrap();
        let p = build_project(&s).unwrap();
        let m: Vec<_> = p.metrics.iter().filter(|m| m.0.contains("hvac")).collect();
        eprintln!("DIAG h={h} rules={v:?} plant={} nets={} metrics={m:?}", p.hvac.plant.len(), p.hvac.nets.len());
        eprintln!("DIAG issues {:?}", p.services.issues.iter().filter(|i| i.to_lowercase().contains("air") || i.contains("hvac") || i.contains("vent")).collect::<Vec<_>>());
    }
    panic!("DIAG done");
}
