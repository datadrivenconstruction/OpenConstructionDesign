// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Temporary diagnostics; removed before landing.

use ddc_gen::project::{build_project, fire, parse_spec, GProject, RoomKind};
use ddc_gen::WallRole;
use serde_json::{json, Value as J};

fn b(v: J) -> Result<GProject, String> {
    let s = parse_spec(&v).map_err(|e| e.to_string())?;
    build_project(&s).map_err(|e| e.to_string())
}

#[test]
fn zz_basement() {
    let a = b(json!({"typology": "office", "floors": 2})).unwrap();
    let c = b(json!({"typology": "office", "floors": 2, "basements": 1})).unwrap();
    let mut out = vec![];
    for k in 0..2 {
        for (i, (x, y)) in a.storeys[k].layout.openings.iter().zip(&c.storeys[k].layout.openings).enumerate() {
            if x != y {
                out.push(format!("s{k} o{i}: {:?} || {:?}", x.ty, y.ty));
            }
        }
    }
    let marks = |p: &GProject| p.basements.iter().chain(&p.storeys).map(|s| s.layout.openings.iter().filter_map(|o| o.ty.as_ref().map(|t| format!("{}:{}", t.mark, t.catalogue))).collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>().join(",")).collect::<Vec<_>>();
    panic!("PROBE basement diffs {}: {}\nmarks plain {:?}\nmarks base {:?}", out.len(), out.iter().take(4).cloned().collect::<Vec<_>>().join("\n"), marks(&a), marks(&c));
}

#[test]
fn zz_fire_tower() {
    let v = json!({"typology": "office", "floors": 40, "footprint": {"polygon": [[0, 0], [45, 0], [45, 45], [0, 45]]}, "lifts": 8, "features": ["curtain wall", "sprinklers"]});
    let p = b(v).unwrap();
    let g = &p.storeys[0];
    let l = &g.layout;
    let mut out = vec![];
    for r in (0..g.rooms.len()).filter(|&r| g.rooms[r].kind == RoomKind::Stair) {
        let ext: Vec<usize> = (0..l.walls.len()).filter(|&w| l.walls[w].role == WallRole::Exterior && fire::on_outline(&l.rooms[r].polygon, l.walls[w].at(l.walls[w].length() / 2.0))).collect();
        let doors: Vec<String> = l.openings.iter().filter(|o| o.door && fire::centre(l, o).is_some_and(|c| fire::on_outline(&l.rooms[r].polygon, c))).map(|o| format!("w{}:{:?}:{:.2}", o.wall, l.walls[o.wall].role, o.width)).collect();
        out.push(format!("room {r} {:?} poly {:?} ext walls {:?} doors {:?}", g.rooms[r].number, l.rooms[r].polygon, ext, doors));
    }
    let kinds: Vec<String> = g.rooms.iter().enumerate().map(|(i, r)| format!("{i}:{:?}", r.kind)).collect();
    panic!("PROBE fire_tower slab {:?}\n{}\nrooms {}", l.slab, out.join("\n"), kinds.join(" "));
}

#[test]
fn zz_fire() {
    let p = b(json!({"typology": "office", "floors": 2, "sprinklers": true, "rules": {"fire.light.spacing": 2.5, "fire.light.head_area": 9}})).unwrap();
    let near = |q: &(f64, f64, f64)| (q.0 - 23.85).abs() < 1.5 && (q.1 - 6.9).abs() < 1.5;
    let runs: Vec<String> = p.fire.runs.iter().enumerate().filter(|(_, r)| r.run.points.iter().any(near)).map(|(i, r)| format!("{i} {:?} s{} {:?}", r.kind, r.run.storey, r.run.points)).collect();
    let heads: Vec<(f64, f64)> = p.storeys[0].layout.fixtures.iter().filter(|f| f.family.contains("Sprinkler") && (f.at.0 - 23.85).abs() < 3.0).map(|f| f.at).collect();
    let rooms: Vec<String> = p.storeys[0].rooms.iter().zip(&p.storeys[0].layout.rooms).map(|(r, g)| format!("{:?} {:?}", r.kind, g.polygon)).collect();
    panic!("PROBE fire issues {:?}\nruns\n{}\nheads {:?}\nrooms {}", p.fire.issues, runs.join("\n"), heads, rooms.join("\n"));
}

#[test]
fn zz_poly() {
    let base = |s: f64| json!({"typology": "office", "floors": 6, "footprint": {"shape": "circle", "width": 36}, "design": {"levels": [{"from": 5, "setback": s}]}});
    let mut out = vec![];
    for s in [1.0, 2.0, 2.4, 2.5, 2.6, 3.0] {
        match b(base(s)) {
            Ok(p) => {
                let st = &p.storeys[5];
                let rooms: Vec<String> = st.rooms.iter().zip(&st.layout.rooms).map(|(r, g)| format!("{:?}{}", r.kind, g.polygon.len())).collect();
                out.push(format!("setback {s}: ok, top {} rooms {}", st.rooms.len(), rooms.join(",")));
            }
            Err(e) => out.push(format!("setback {s}: {e}")),
        }
    }
    panic!("PROBE poly\n{}", out.join("\n"));
}

#[test]
fn zz_landscape() {
    let mut out = vec![];
    for t in [8, 0] {
        let p = b(json!({"typology": "office", "floors": 3, "design": {"trees": t, "paving": 3.0}})).unwrap();
        let mut fam: std::collections::BTreeMap<String, usize> = Default::default();
        for f in &p.storeys[0].layout.fixtures {
            *fam.entry(format!("{}/{}", f.family, if f.family == "Lawn" || f.family == "Paving Slab" { f.ty } else { "" })).or_default() += 1;
        }
        let lawn: Vec<(f64, f64)> = p.storeys[0].layout.fixtures.iter().filter(|f| f.family == "Lawn" && f.ty == "Lawn").map(|f| f.at).collect();
        out.push(format!("trees {t}: total {} slab {:?}\n{:?}\nlawn {:?}", p.storeys[0].layout.fixtures.len(), p.storeys[0].layout.slab, fam, lawn));
    }
    panic!("PROBE landscape\n{}", out.join("\n"));
}
