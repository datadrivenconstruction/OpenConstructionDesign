// SPDX-License-Identifier: AGPL-3.0-only
// scratch probe, not committed
use ddc_gen::project::{build_project, parse_spec, void_check};
use serde_json::json;

fn hospital(extra: serde_json::Value) -> serde_json::Value {
    let ward = |n: &str| json!({"kind": "ward", "area": 22, "count": 4, "name": n, "tags": ["clinical"]});
    json!({"typology": "office", "floors": 10, "services": true, "sprinklers": true, "rules": extra,
        "rooms": [ward("Ward"), {"kind": "technical", "area": 36, "name": "Theatre", "tags": ["operating"]},
                  {"kind": "ward", "area": 20, "name": "Isolation", "tags": ["isolation"]},
                  {"kind": "office", "area": 18, "count": 2}, {"kind": "wc", "area": 4, "count": 2}]})
}

fn show(name: &str, v: serde_json::Value) {
    let p = build_project(&parse_spec(&v).unwrap()).unwrap();
    eprintln!("== {name}: ducts {} fire {} water {} elec {}", p.hvac.ducts.len(), p.fire.runs.len(), p.services.water.len(), p.services.elec.len());
    for i in p.services.issues.iter().take(8) {
        eprintln!("  issue {i}");
    }
    for c in void_check(&p) {
        eprintln!("  {c}");
    }
}

#[test]
fn zprobe_clash() {
    let which = std::env::var("ZP").unwrap_or_default();
    if which.contains('o') {
        show("office", json!({"typology": "office", "floors": 8, "services": true, "sprinklers": true}));
    }
    if which.contains('h') {
        show("hospital", hospital(json!({})));
    }
    if which.contains('O') {
        show("office layers", json!({"typology": "office", "floors": 8, "services": true, "sprinklers": true, "rules": {"mep.layers": true}}));
    }
    if which.contains('H') {
        show("hospital layers", hospital(json!({"mep.layers": true})));
    }
}

#[test]
fn zprobe_tower() {
    let t = std::fs::read_to_string("data/bench/form_round_tower.json").unwrap();
    let v: serde_json::Value = serde_json::from_str(&t).unwrap();
    let p = build_project(&parse_spec(&v["spec"]).unwrap()).unwrap();
    eprintln!("roof slope {} vault {} ring {} pts", p.roof.slope, p.roof.vault.is_some(), p.roof.ring.len());
    for r in &p.extra_roofs {
        eprintln!("extra slope {} eave {:?} edges {} ring {:?}", r.slope, r.eave, r.edges.len(), r.ring);
    }
    for h in &p.fire.head_issues {
        eprintln!("head issue {h}");
    }
    eprintln!("metrics {:?}", p.metrics.iter().filter(|m| m.0.contains("roof") || m.0.contains("programme")).collect::<Vec<_>>());
}
