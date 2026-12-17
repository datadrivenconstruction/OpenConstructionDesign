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

#[test]
fn diag_services_house() {
    let p = build_project(&parse_spec(&json!({"typology": "house", "floors": 2, "services": true})).unwrap()).unwrap();
    let mut o = String::new();
    o += &format!("ISSUES {:#?}\n", p.services.issues);
    for (k, st) in p.storeys.iter().enumerate() {
        for (i, f) in st.layout.fixtures.iter().enumerate() {
            if f.family == "Washing Machine" {
                let links: Vec<_> = p.services.links.iter().filter(|x| x.storey == k && x.fixture == i).map(|x| (x.connector.clone(), format!("{:?}", x.sys))).collect();
                o += &format!("WM st{k} #{i} {} at {:?} rot {:.3} links {links:?}\n", f.ty, f.at, f.rotation);
                for (r, g) in st.layout.rooms.iter().enumerate() {
                    let xs: Vec<f64> = g.polygon.iter().map(|q| q.0).collect();
                    let ys: Vec<f64> = g.polygon.iter().map(|q| q.1).collect();
                    if f.at.0 > xs.iter().cloned().fold(f64::MAX, f64::min) - 0.5 && f.at.0 < xs.iter().cloned().fold(f64::MIN, f64::max) + 0.5 && f.at.1 > ys.iter().cloned().fold(f64::MAX, f64::min) - 0.5 && f.at.1 < ys.iter().cloned().fold(f64::MIN, f64::max) + 0.5 {
                        o += &format!("  room {r} {:?} poly {:?}\n", st.rooms[r].kind, g.polygon);
                    }
                }
            }
        }
    }
    panic!("DIAGH {o}");
}

#[test]
fn diag_water_apartment() {
    let p = build_project(&parse_spec(&json!({"typology": "apartment_section", "floors": 5, "services": true})).unwrap()).unwrap();
    let iss: Vec<_> = p.services.issues.iter().filter(|i| !i.contains("lamp") && !i.contains("light")).collect();
    let m: Vec<_> = p.metrics.iter().filter(|m| m.0.contains("water") || m.0.contains("drain") || m.0.contains("sanitary")).collect();
    let san = p.services.water.iter().filter(|r| r.sys == ddc_gen::project::SvcSys::Sanitary).count();
    panic!("DIAGW sanitary runs {san}\nissues {iss:#?}\nmetrics {m:?}");
}

#[test]
fn diag_hvac4() {
    use ddc_gen::project::SvcSys;
    let v = json!({"typology": "hospital_wing", "floors": 4, "floor_height": 4.2, "services": true, "lift": true,
        "footprint": {"width": 80.0, "depth": 20.0}, "roof": {"kind": "flat"}, "basements": 0,
        "rules": {"core.lift_shaft_w": 2.6, "core.lift_shaft_d": 2.8}});
    let p = build_project(&parse_spec(&v).unwrap()).unwrap();
    let slab = &p.storeys[0].layout.slab;
    let below: Vec<_> = p.services.water.iter().filter(|r| r.sys == SvcSys::Sanitary && r.points.iter().any(|q| q.2 < 0.0)).map(|r| (r.points.len(), r.points[0], *r.points.last().unwrap())).collect();
    let m: Vec<_> = p.metrics.iter().filter(|m| m.0.contains("water") || m.0.contains("drain") || m.0.contains("sanitary")).collect();
    let iss: Vec<_> = p.services.issues.iter().filter(|i| i.contains("drain") || i.contains("sanit") || i.contains("water")).collect();
    panic!("DIAG4 slab {slab:?}\nbelow-zero runs {} first {:?}\nmetrics {m:?}\nissues {iss:#?}", below.len(), below.iter().take(6).collect::<Vec<_>>());
}

#[test]
fn diag_fire45() {
    let v = json!({"typology": "office", "floors": 40, "footprint": {"polygon": [[0, 0], [45, 0], [45, 45], [0, 45]]}, "lifts": 8, "features": ["curtain wall", "sprinklers"]});
    let p = build_project(&parse_spec(&v).unwrap()).unwrap();
    let g = &p.storeys[0];
    let mut o = String::new();
    for (r, pr) in g.rooms.iter().enumerate() {
        if pr.kind == ddc_gen::project::RoomKind::Stair {
            o += &format!("stair room {r} poly {:?}\n", g.layout.rooms[r].polygon);
        }
    }
    for (i, w) in g.layout.walls.iter().enumerate() {
        if w.role == ddc_gen::WallRole::Exterior {
            let n = g.layout.openings.iter().filter(|o| o.wall == i && o.door).count();
            if n > 0 { o += &format!("ext wall {i} {:?}->{:?} doors {n}\n", w.a, w.b); }
        }
    }
    panic!("DIAGF {o}");
}
