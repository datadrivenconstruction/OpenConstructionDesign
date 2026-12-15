// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Temporary diagnostics of the MEP self-checks.

use ddc_gen::project::{build_project, parse_spec, SvcSys};
use serde_json::json;

fn dump(tag: &str, v: serde_json::Value) {
    std::env::set_var("DDC_DIAG", "1");
    let p = build_project(&parse_spec(&v).unwrap()).unwrap();
    eprintln!("==== {tag}");
    for m in &p.metrics {
        {
            eprintln!("  metric {} {}", m.0, m.1);
        }
    }
    for i in &p.services.issues {
        eprintln!("  issue {i}");
    }
    eprintln!("  plant {} nets {} ducts {}", p.hvac.plant.len(), p.hvac.nets.len(), p.hvac.ducts.len());
    for (k, st) in p.storeys.iter().enumerate() {
        for (i, r) in st.layout.rooms.iter().enumerate() {
            if r.polygon.len() != 4 {
                eprintln!("  st{k} room {i} {:?} '{}' poly {:?}", st.rooms[i].kind, r.name, r.polygon);
            }
        }
    }
    for (i, r) in p.storeys[0].layout.rooms.iter().enumerate().filter(|_| tag == "house2") {
        eprintln!("  st0 r{i} {:?} {:?} {:?}", p.storeys[0].rooms[i].kind, p.storeys[0].rooms[i].owner, r.polygon);
    }
    let san: Vec<_> = p.services.water.iter().filter(|r| r.sys == SvcSys::Sanitary).collect();
    let below = san.iter().filter(|r| r.points.iter().any(|q| q.2 < 0.0)).count();
    eprintln!("  sanitary runs {} below0 {} slab {:?}", san.len(), below, p.storeys[0].layout.slab);
}

#[test]
fn zz_diag_mep() {
    if false { dump("house2", json!({"typology": "house", "floors": 2, "services": true}));
    }
    dump("apt5", json!({"typology": "apartment_section", "floors": 5, "services": true}));
    let ward = |n: &str| json!({"kind": "ward", "area": 22, "count": 4, "name": n, "tags": ["clinical"]});
    if false { dump("hosp3.0", json!({"typology": "office", "floors": 4, "floor_height": 3.0, "services": true,
        "rules": {"mep.hvac.dedicated_oa": "operating_isolation"},
        "rooms": [ward("Ward"), {"kind": "technical", "area": 36, "name": "Theatre", "tags": ["operating"]},
                  {"kind": "ward", "area": 20, "name": "Isolation", "tags": ["isolation"]},
                  {"kind": "office", "area": 18, "count": 2}, {"kind": "wc", "area": 4, "count": 2}]}));
    }
    if false { dump("wing", json!({"typology": "hospital_wing", "floors": 4, "floor_height": 4.2, "services": true, "lift": true,
        "footprint": {"width": 80.0, "depth": 20.0}, "roof": {"kind": "flat"}, "basements": 0,
        "rules": {"core.lift_shaft_w": 2.6, "core.lift_shaft_d": 2.8}}));
    }
    panic!("diag");
}
