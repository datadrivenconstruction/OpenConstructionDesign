// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::{CompSpec, Model};
use ddc_geom::component::{Built, Family, Lod, Value};

fn defined(json: &str) -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let (id, _) = m.define_family_json(json).unwrap().unwrap_or_else(|r| panic!("{r}"));
    (m, id, level)
}

fn ctype(m: &Model, family: i64, name: &str) -> i64 {
    m.comp_type_id(family, name).unwrap().unwrap()
}

/// Box of the triangles of every copy of part `name`; None when the part is not shown.
fn part_box(b: &Built, name: &str) -> Option<[[f64; 3]; 2]> {
    let mut out: Option<[[f64; 3]; 2]> = None;
    for (t, k) in b.mesh.triangles.iter().zip(&b.mesh.face_of) {
        if b.parts[*k as usize].name != name {
            continue;
        }
        for i in t {
            let v = b.mesh.positions[*i as usize];
            let p = [v.x, v.y, v.z];
            let e = out.get_or_insert([p, p]);
            for (a, x) in p.iter().enumerate() {
                e[0][a] = e[0][a].min(*x);
                e[1][a] = e[1][a].max(*x);
            }
        }
    }
    out
}

fn copies(b: &Built, name: &str) -> usize {
    b.parts.iter().filter(|p| p.name == name && p.visible).count()
}

fn set_values(m: &mut Model, id: i64, vals: &[(&str, f64)]) {
    let mut s = m.component(id).unwrap();
    s.values = vals.iter().map(|(k, v)| (k.to_string(), Value::Num(*v))).collect();
    m.update_component(id, &s).unwrap();
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn every_example_defines_with_its_type_table() {
    for (json, types) in ALL.iter().zip([6, 5, 3]) {
        let (m, id, _) = defined(json);
        assert_eq!(m.comp_types(id).unwrap().len(), types, "{json:.40}");
        let f = Family::parse(&m.family_def(id).unwrap()).unwrap();
        assert!(f.has_levels(), "coarse, medium and fine differ");
    }
}

#[test]
fn ball_valve_follows_type_handle_open_state_and_zone() {
    let (mut m, fam, level) = defined(BALL_VALVE);
    let dn32 = ctype(&m, fam, "DN32");
    let id = m.add_component(&CompSpec::at(level, dn32, 0.0, 0.0)).unwrap();
    // connectors: on the end faces, outward, sized by DN
    let ports = m.component_ports(Some(id)).unwrap();
    assert_eq!(ports.len(), 2);
    assert!(near(ports[0].at.0, -0.051, 1e-9) && near(ports[0].dir.0, -1.0, 1e-9), "{:?}", ports[0]);
    assert!(near(ports[1].at.0, 0.051, 1e-9) && near(ports[0].size, 0.032, 1e-9));
    // the body turns about the pipe axis (x), not about the vertical
    let (_, r, b) = m.component_built(id, Lod::Medium).unwrap();
    let body = part_box(&b, "Body").unwrap();
    let le = 0.17 * 0.102;
    assert!(near(body[0][0], -0.051 + le, 1e-6), "{body:?}");
    assert!(near(body[1][2], 0.68 * 0.0424, 0.68 * 0.0424 * 0.02), "{body:?}");
    assert!(near(body[0][2], -body[1][2], 1e-6), "{body:?}");
    // defaults: lever along the pipe, open; butterfly and sweep zone hidden
    assert!(r.hidden.contains(&"Butterfly".to_string()) && r.hidden.contains(&"Zone".to_string()));
    let lever = part_box(&b, "Lever").unwrap();
    assert!(near(lever[1][0], 0.12, 1e-6) && near(lever[1][1], 0.007, 1e-6), "{lever:?}");
    // closed: the handle swings a quarter turn, across the pipe
    set_values(&mut m, id, &[("Open", 0.0)]);
    let (_, _, b) = m.component_built(id, Lod::Medium).unwrap();
    let lever = part_box(&b, "Lever").unwrap();
    assert!(near(lever[1][1], 0.12, 1e-6) && near(lever[0][0], -0.007, 1e-6), "{lever:?}");
    // butterfly handle and the handle's sweep zone
    set_values(&mut m, id, &[("Handle", 2.0), ("ShowZone", 1.0)]);
    let (_, r, b) = m.component_built(id, Lod::Medium).unwrap();
    assert!(r.hidden.contains(&"Lever".to_string()) && r.hidden.contains(&"Grip".to_string()));
    assert!(part_box(&b, "Butterfly").is_some());
    let zone = part_box(&b, "Zone").unwrap();
    assert!(near(zone[1][0], 0.4 * 0.12, 1e-6) && near(zone[1][1], 0.4 * 0.12, 1e-6) && near(zone[0][0], 0.0, 1e-9), "{zone:?}");
    // another type: the geometry and the connectors follow
    let dn15 = ctype(&m, fam, "DN15");
    m.set_components_type(&[id], dn15).unwrap();
    let ports = m.component_ports(Some(id)).unwrap();
    assert!(near(ports[0].at.0, -0.0375, 1e-9) && near(ports[0].size, 0.015, 1e-9), "{:?}", ports[0]);
    // levels of detail: one cylinder when coarse, thread rings only when fine
    let (_, _, coarse) = m.component_built(id, Lod::Coarse).unwrap();
    assert!(part_box(&coarse, "Coarse").is_some() && part_box(&coarse, "Body").is_none());
    let (_, _, fine) = m.component_built(id, Lod::Fine).unwrap();
    assert_eq!(copies(&fine, "Thread"), 4);
    assert!(part_box(&fine, "Coarse").is_none());
}

#[test]
fn connector_off_the_body_or_pointing_in_is_refused_with_its_path() {
    let mut m = Model::open(":memory:").unwrap();
    let off = BALL_VALVE.replace(r#""at": ["-L / 2", "0", "0"]"#, r#""at": ["-L / 2 - 20mm", "0", "0"]"#);
    let r = m.define_family_json(&off).unwrap().unwrap_err();
    assert_eq!((r.code, r.path.as_str()), ("connector", "/connectors/0"), "{r}");
    assert!(r.msg.contains("type DN15") && r.msg.contains("off every body"), "{r}");
    let inward = BALL_VALVE.replace(r#""dir": [-1, 0, 0]"#, r#""dir": [1, 0, 0]"#);
    let r = m.define_family_json(&inward).unwrap().unwrap_err();
    assert_eq!((r.code, r.path.as_str()), ("connector", "/connectors/0"), "{r}");
    assert!(r.msg.contains("points into"), "{r}");
    let view = BALL_VALVE.replace(r#""views": ["plan", "3d"]"#, r#""views": ["plan", "side"]"#);
    let r = m.define_family_json(&view).unwrap().unwrap_err();
    assert_eq!(r.path, "/forms/13/views", "{r}");
    assert!(m.families().unwrap().is_empty());
}

#[test]
fn gate_valve_stem_rises_when_open() {
    let (mut m, fam, level) = defined(GATE_VALVE);
    let id = m.add_component(&CompSpec::at(level, ctype(&m, fam, "DN80"), 0.0, 0.0)).unwrap();
    let (_, _, b) = m.component_built(id, Lod::Medium).unwrap();
    assert!(near(part_box(&b, "Stem").unwrap()[1][2], 0.36 + 0.9 * 0.08, 1e-6));
    assert_eq!(copies(&b, "Spokes"), 3);
    assert_eq!(copies(&b, "BonnetBolts"), 0);
    let flange = part_box(&b, "FlangeIn").unwrap();
    assert!(near(flange[1][2], 0.1, 1e-3) && near(flange[0][0], -0.09, 1e-9), "{flange:?}");
    set_values(&mut m, id, &[("Open", 0.0)]);
    let (_, _, b) = m.component_built(id, Lod::Fine).unwrap();
    assert!(near(part_box(&b, "Stem").unwrap()[1][2], 0.36, 1e-6));
    assert_eq!(copies(&b, "BonnetBolts"), 4);
    let ports = m.component_ports(Some(id)).unwrap();
    assert!(ports.iter().all(|p| near(p.size, 0.08, 1e-9) && near(p.at.0.abs(), 0.09, 1e-9)), "{ports:?}");
}

#[test]
fn base_plate_anchor_grid_stiffeners_and_grout_follow_parameters() {
    let (mut m, fam, level) = defined(BASE_PLATE);
    let small = ctype(&m, fam, "HEA200 360x360x25");
    let id = m.add_component(&CompSpec::at(level, small, 0.0, 0.0)).unwrap();
    let (f, _, b) = m.component_built(id, Lod::Medium).unwrap();
    assert_eq!(copies(&b, "Anchors"), 4);
    assert!(part_box(&b, "StiffN").is_some() && part_box(&b, "Grout").is_some());
    assert!(near(part_box(&b, "Column").unwrap()[1][2], 0.625, 1e-9));
    set_values(&mut m, id, &[("Hs", 2.5), ("ShowGrout", 0.0)]);
    let (_, r, b) = m.component_built(id, Lod::Medium).unwrap();
    assert!(near(part_box(&b, "Column").unwrap()[1][2], 2.525, 1e-9));
    assert!(r.hidden.contains(&"Grout".to_string()));
    // three anchors a row: the middle one would hit the stiffener, so the stiffeners go
    let mut tv = f.type_values("HEA200 360x360x25").unwrap().to_vec();
    tv.retain(|v| v.0 != "Nx");
    tv.push(("Nx".into(), Value::Num(3.0)));
    let r = f.resolve(&tv, &[]).unwrap();
    assert!(r.hidden.contains(&"StiffN".to_string()) && r.hidden.contains(&"StiffS".to_string()));
    assert_eq!(copies(&f.build(&r, Lod::Medium).unwrap(), "Anchors"), 6);
    let big = ctype(&m, fam, "HEB400 560x600x40");
    m.set_components_type(&[id], big).unwrap();
    let (_, _, b) = m.component_built(id, Lod::Medium).unwrap();
    assert_eq!(copies(&b, "Anchors"), 6);
}
