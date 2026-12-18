// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::Model;
use ddc_geom::component::{Built, Family, Lod, Resolved, Value};
use std::f64::consts::PI;

fn family(json: &str) -> Result<Family, String> {
    let mut m = Model::open(":memory:").unwrap();
    let (id, _) = m.define_family_json(json).map_err(|e| e.to_string())?.map_err(|r| r.to_string())?;
    Family::parse(&m.family_def(id).unwrap()).map_err(|e| e.to_string())
}

fn json(key: &str) -> &'static str {
    SET.iter().find(|s| s.0 == key).unwrap_or_else(|| panic!("no {key}")).1
}

/// The family of `key`, resolved for type `ty` with `vals` on top, and built at `lod`.
fn built(key: &str, ty: &str, vals: &[(&str, f64)], lod: Lod) -> (Family, Resolved, Built) {
    let f = family(json(key)).unwrap_or_else(|e| panic!("{key}: {e}"));
    let mut v = f.type_values(ty).unwrap_or_else(|| panic!("{key}: no type {ty}")).to_vec();
    let mut iv = vec![];
    for (k, x) in vals {
        v.retain(|p| p.0 != *k);
        let inst = f.param(k).unwrap_or_else(|| panic!("{key}: no {k}")).instance;
        (if inst { &mut iv } else { &mut v }).push((k.to_string(), Value::Num(*x)));
    }
    let r = f.resolve(&v, &iv).unwrap();
    let b = f.build(&r, lod).unwrap();
    (f, r, b)
}

/// Box of each copy of part `name`, in part order.
fn boxes(b: &Built, name: &str) -> Vec<[[f64; 3]; 2]> {
    let mut out: Vec<(usize, [[f64; 3]; 2])> = vec![];
    for (t, k) in b.mesh.triangles.iter().zip(&b.mesh.face_of) {
        let k = *k as usize;
        if b.parts[k].name != name {
            continue;
        }
        let i = match out.iter().position(|e| e.0 == k) {
            Some(i) => i,
            None => {
                let v = b.mesh.positions[t[0] as usize];
                out.push((k, [[v.x, v.y, v.z]; 2]));
                out.len() - 1
            }
        };
        for v in t.iter().map(|i| b.mesh.positions[*i as usize]) {
            for (a, x) in [v.x, v.y, v.z].into_iter().enumerate() {
                out[i].1[0][a] = out[i].1[0][a].min(x);
                out[i].1[1][a] = out[i].1[1][a].max(x);
            }
        }
    }
    out.into_iter().map(|e| e.1).collect()
}

fn centre(bx: &[[f64; 3]; 2]) -> [f64; 3] {
    [0, 1, 2].map(|a| (bx[0][a] + bx[1][a]) / 2.0)
}

fn volume(b: &Built, name: &str) -> f64 {
    b.parts.iter().filter(|p| p.name == name).map(|p| p.volume).sum()
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

/// Every object defines through the JSON path, and every type builds at every level of detail
/// with a body, a plan and all its connectors; all failures are listed at once.
#[test]
fn every_object_of_the_set_defines_and_builds_every_type() {
    let mut bad: Vec<String> = vec![];
    let mut failed: Vec<&str> = vec![];
    for (key, src) in SET {
        let before = bad.len();
        let f = match family(src) {
            Ok(f) => f,
            Err(e) => {
                bad.push(format!("{key}: {e}"));
                failed.push(key);
                continue;
            }
        };
        if f.types.len() < 2 {
            bad.push(format!("{key}: only {} types", f.types.len()));
        }
        for t in &f.types {
            let r = match f.resolve(&t.values, &[]) {
                Ok(r) => r,
                Err(e) => {
                    bad.push(format!("{key} {}: {e}", t.name));
                    continue;
                }
            };
            for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] {
                match f.build(&r, lod) {
                    Ok(b) if b.volume > 0.0 && !b.mesh.triangles.is_empty() && !b.plan.is_empty() => {}
                    Ok(_) => bad.push(format!("{key} {} {lod:?}: no body or no plan", t.name)),
                    Err(e) => bad.push(format!("{key} {} {lod:?}: {e}", t.name)),
                }
            }
            match f.ports(&r) {
                Ok(p) if p.len() == f.connectors.len() => {}
                Ok(p) => bad.push(format!("{key} {}: {} of {} connectors", t.name, p.len(), f.connectors.len())),
                Err(e) => bad.push(format!("{key} {}: {e}", t.name)),
            }
        }
        if bad.len() > before {
            failed.push(key);
        }
    }
    assert!(bad.is_empty(), "{} of {} objects fail: {failed:?}\n{}", failed.len(), SET.len(), bad.join("\n"));
}

/// A flange's bolt circle turns about the pipe axis (x): the studs stand on the pitch circle
/// in the (y, z) plane, one per hole, each through the flange.
#[test]
fn flange_bolt_circle_turns_about_the_pipe_axis() {
    let (_, _, b) = built("weld_neck_flange", "DN100 PN16", &[], Lod::Fine);
    let studs = boxes(&b, "Studs");
    assert_eq!(studs.len(), 8);
    let mut angles = vec![];
    for s in &studs {
        let c = centre(s);
        assert!(near(c[1].hypot(c[2]), 0.09, 1e-3), "{s:?}");
        assert!(s[0][0] < -0.002 && s[1][0] > 0.02, "a stud runs along the pipe axis: {s:?}");
        angles.push(c[2].atan2(c[1]).to_degrees().round() as i64);
    }
    angles.sort();
    angles.dedup();
    assert_eq!(angles.len(), 8, "{angles:?}");
    assert_eq!(boxes(&b, "Nuts").len(), 8);
    // a stud count from the type table
    let (_, _, b) = built("weld_neck_flange", "DN200 PN16", &[], Lod::Fine);
    assert_eq!(boxes(&b, "Studs").len(), 12);
}

/// Motor fins repeat about the shaft (y) through the shaft height.
#[test]
fn pump_fins_turn_about_the_shaft() {
    let (_, _, b) = built("centrifugal_pump", "65-50-160 7.5kW", &[], Lod::Fine);
    let fins = boxes(&b, "Fins");
    assert_eq!(fins.len(), 24);
    for f in &fins {
        let c = centre(f);
        assert!(near(c[0].hypot(c[2] - 0.28), 0.124, 2e-3), "{f:?}");
    }
    let (_, _, b) = built("centrifugal_pump", "65-50-160 7.5kW", &[], Lod::Medium);
    assert!(boxes(&b, "Fins").is_empty(), "fins are fine detail");
}

/// Each damper blade turns about its own axis (x): open, the blades lie flat; closed, they
/// stand across the airway.
#[test]
fn damper_blades_turn_each_about_its_own_axis() {
    let (_, _, b) = built("fire_damper", "400x300", &[], Lod::Medium);
    let open = boxes(&b, "Blades");
    assert_eq!(open.len(), 2);
    for (k, bl) in open.iter().enumerate() {
        assert!(near(bl[1][1] - bl[0][1], 0.142, 1e-6) && near(bl[1][2] - bl[0][2], 0.003, 1e-6), "{bl:?}");
        assert!(near(centre(bl)[2], -0.075 + 0.15 * k as f64, 1e-6), "{bl:?}");
    }
    let (_, _, b) = built("fire_damper", "400x300", &[("Open", 0.0)], Lod::Medium);
    for bl in boxes(&b, "Blades") {
        assert!(near(bl[1][1] - bl[0][1], 0.003, 1e-6) && near(bl[1][2] - bl[0][2], 0.142, 1e-6), "{bl:?}");
    }
    // the casing is a hollow frame: its volume is the wall only
    let wall = (0.4 * 0.3 - 0.396 * 0.296) * 0.3;
    assert!(near(volume(&b, "Casing"), wall, 1e-9), "{}", volume(&b, "Casing"));
}

/// A ring revolved part way is a hollow bend; the far connector follows the bend angle.
#[test]
fn elbow_is_a_hollow_bend_with_its_connector_on_the_angle() {
    let (f, r, b) = built("pipe_elbow", "DN100", &[], Lod::Medium);
    let (ro, ri, rad) = (0.1143 / 2.0, 0.1143 / 2.0 - 0.00602, 0.1524);
    let want = PI / 2.0 * PI * (ro * ro - ri * ri) * rad;
    assert!(near(volume(&b, "Body"), want, want * 1e-9), "{} {want}", volume(&b, "Body"));
    let ports = f.ports(&r).unwrap();
    assert!(near(ports[1].at.x, 0.0, 1e-9) && near(ports[1].at.y, rad, 1e-9) && near(ports[1].dir.x, -1.0, 1e-9));
    let (f, r, _) = built("pipe_elbow", "DN100", &[("Angle", 45f64.to_radians())], Lod::Medium);
    let p = &f.ports(&r).unwrap()[1];
    let s = 0.5f64.sqrt();
    assert!(near(p.at.x, rad * s, 1e-9) && near(p.at.y, rad * s, 1e-9) && near(p.dir.x, -s, 1e-9) && near(p.dir.y, s, 1e-9), "{p:?}");
}

/// A bent sweep rounds every corner of its path: the bar is shorter than the mitred one and
/// keeps the outline of the stirrup.
#[test]
fn stirrup_corners_are_bent_on_the_mandrel() {
    let (_, _, b) = built("rebar_stirrup", "10 300x500", &[("Count", 1.0)], Lod::Medium);
    let (bent, sharp) = (volume(&b, "Bar"), volume(&b, "Sharp"));
    assert!(bent < sharp && bent > sharp * 0.9, "{bent} {sharp}");
    let bar = boxes(&b, "Bar");
    assert_eq!(bar.len(), 1);
    assert!(near(bar[0][0][0], -0.005, 1e-4) && near(bar[0][1][0], 0.305, 1e-4), "{bar:?}");
    assert!(near(bar[0][0][2], -0.005, 1e-4) && near(bar[0][1][2], 0.505, 1e-4), "{bar:?}");
    let (_, _, b) = built("rebar_stirrup", "10 300x500", &[], Lod::Medium);
    assert_eq!(boxes(&b, "Bar").len(), 10);
}

/// The second leaf's swing and leaf line are named plan symbols hidden for a single door.
#[test]
fn door_swing_symbols_follow_the_leaf_count() {
    let (_, r, single) = built("door", "Single 900x2100", &[], Lod::Medium);
    assert!(r.hidden.iter().any(|h| h == "SwingB") && r.hidden.iter().any(|h| h == "LeafLineB"), "{:?}", r.hidden);
    let (_, r, double) = built("door", "Double 1600x2100", &[], Lod::Medium);
    assert!(!r.hidden.iter().any(|h| h == "SwingB"), "{:?}", r.hidden);
    // the second swing starts open at (Xb, LeafW)
    let far = double.plan.iter().any(|(a, b)| [a, b].iter().any(|p| near(p.x, 0.75, 0.01) && near(p.y, 0.75, 0.01)));
    assert!(far && double.plan.len() > single.plan.len(), "{} {}", double.plan.len(), single.plan.len());
    // the leaf swings with its hinge on the frame
    let (_, _, open) = built("door", "Single 900x2100", &[("OpenAngle", PI / 2.0)], Lod::Medium);
    let leaf = boxes(&open, "LeafA")[0];
    assert!(near(leaf[0][0], -0.42, 1e-6) && near(leaf[1][1], 0.8, 1e-6), "{leaf:?}");
}

/// A shelled loft is an open bowl; a hollow ring outline makes the drain body.
#[test]
fn shelled_and_hollow_parts_hold_only_their_walls() {
    let (_, _, b) = built("wc", "Standard 650", &[], Lod::Medium);
    // the solid loft holds at least its bottom ellipse times its height
    let solid = PI * (0.36 * 0.42) * (0.65 * 0.36) * 0.04;
    assert!(volume(&b, "Bowl") > 0.0 && volume(&b, "Bowl") < solid * 0.8, "{} {solid}", volume(&b, "Bowl"));
    let (_, _, b) = built("floor_drain", "150 vertical DN50", &[], Lod::Medium);
    let wall = PI * (0.055f64.powi(2) - 0.051f64.powi(2)) * 0.13;
    assert!(near(volume(&b, "Body"), wall, 1e-9), "{} {wall}", volume(&b, "Body"));
}
