// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_geom::pm::Pm;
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
    let b = f.build_shown(&r, lod).unwrap();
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
        assert!(near(c[1].hypot_p(c[2]), 0.09, 1e-3), "{s:?}");
        assert!(s[0][0] < -0.002 && s[1][0] > 0.02, "a stud runs along the pipe axis: {s:?}");
        angles.push(c[2].atan2_p(c[1]).to_degrees().round() as i64);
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
        assert!(near(c[0].hypot_p(c[2] - 0.28), 0.124, 2e-3), "{f:?}");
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

/// Ray parity of `p` against the display triangles of part `name`.
fn inside_shown(b: &Built, name: &str, p: [f64; 3]) -> bool {
    let sub = |a: [f64; 3], c: [f64; 3]| [a[0] - c[0], a[1] - c[1], a[2] - c[2]];
    let dot = |a: [f64; 3], c: [f64; 3]| a[0] * c[0] + a[1] * c[1] + a[2] * c[2];
    let cross = |a: [f64; 3], c: [f64; 3]| [a[1] * c[2] - a[2] * c[1], a[2] * c[0] - a[0] * c[2], a[0] * c[1] - a[1] * c[0]];
    let d = [0.4123, 0.5871, 0.6962];
    let mut n = 0;
    for (t, k) in b.mesh.triangles.iter().zip(&b.mesh.face_of) {
        if b.parts[*k as usize].name != name {
            continue;
        }
        let v = t.map(|i| {
            let q = b.mesh.positions[i as usize];
            [q.x, q.y, q.z]
        });
        let (e1, e2) = (sub(v[1], v[0]), sub(v[2], v[0]));
        let h = cross(d, e2);
        let det = dot(e1, h);
        if det.abs() < 1e-18 {
            continue;
        }
        let s = sub(p, v[0]);
        let u = dot(s, h) / det;
        let q = cross(s, e1);
        let w = dot(d, q) / det;
        if (0.0..=1.0).contains(&u) && w >= 0.0 && u + w <= 1.0 && dot(e2, q) / det > 0.0 {
            n += 1;
        }
    }
    n % 2 == 1
}

/// Voids show in the display mesh at medium and fine: the bolt holes of a flange, the cores of
/// a hollow-core slab and the branch opening in the run wall of a tee.
#[test]
fn voids_show_in_the_display_mesh() {
    let a = PI / 8.0;
    for lod in [Lod::Medium, Lod::Fine] {
        let (_, _, b) = built("weld_neck_flange", "DN100 PN16", &[], lod);
        assert!(!inside_shown(&b, "Body", [0.01, 0.09, 0.0]), "{lod:?}: a bolt hole is open");
        assert!(inside_shown(&b, "Body", [0.01, 0.09 * a.cos_p(), 0.09 * a.sin_p()]), "{lod:?}: flange between holes");
        let (_, _, b) = built("hollow_core_slab", "HC200", &[], lod);
        assert!(!inside_shown(&b, "Slab", [3.0, 0.1, 0.1]), "{lod:?}: a core is hollow");
        assert!(inside_shown(&b, "Slab", [3.0, 0.2, 0.1]), "{lod:?}: the web between two cores");
        let (_, _, b) = built("pipe_tee", "DN100", &[], lod);
        assert!(!inside_shown(&b, "Run", [0.0, 0.054, 0.0]), "{lod:?}: the run wall is open under the branch");
        assert!(inside_shown(&b, "Run", [0.08, 0.054, 0.0]), "{lod:?}: the run wall beside the branch");
        assert!(!inside_shown(&b, "BranchPipe", [0.054, 0.02, 0.0]), "{lod:?}: no branch wall inside the run bore");
        assert!(inside_shown(&b, "BranchPipe", [0.054, 0.08, 0.0]), "{lod:?}: the branch wall above the run");
    }
}

/// A void through a hollow body takes only what the walls hold: the tee's bores (mostly empty
/// space) remove the saddle of the run wall and the branch wall inside the run, at every level
/// of detail; counted whole they would exceed the solids.
#[test]
fn bores_take_only_what_the_walls_hold() {
    let (ro, ri) = (0.05715, 0.05113);
    let run = PI * (ro * ro - ri * ri) * 0.21;
    let branch = PI * (ro * ro - ri * ri) * 0.105;
    let mut seen = vec![];
    for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] {
        let (_, _, b) = built("pipe_tee", "DN100", &[], lod);
        assert!(b.volume > run * 0.85 + branch * 0.3 && b.volume < run + branch * 0.7, "{lod:?}: {} ({run} + {branch})", b.volume);
        seen.push(b.volume);
    }
    assert!(seen.iter().all(|v| near(*v, seen[2], seen[2] * 0.03)), "{seen:?}");
}

/// A rectangular duct connector holds its width and height, a pipe connector only its
/// diameter; a height on a pipe is refused with the path.
#[test]
fn rectangular_connectors_hold_width_and_height() {
    let f = family(json("fire_damper")).unwrap();
    let ports = f.ports(&f.resolve(&[], &[]).unwrap()).unwrap();
    let a = ports.iter().find(|p| p.name == "A").unwrap();
    assert!(near(a.size, 0.4, 1e-12) && a.height.is_some_and(|h| near(h, 0.3, 1e-12)), "{a:?}");
    let f = family(json("weld_neck_flange")).unwrap();
    let ports = f.ports(&f.resolve(&[], &[]).unwrap()).unwrap();
    assert!(ports.iter().all(|p| p.height.is_none()), "{ports:?}");
    // the other spelling: a height of its own
    let mut d: serde_json::Value = serde_json::from_str(json("fire_damper")).unwrap();
    for c in d["connectors"].as_array_mut().unwrap() {
        c["size"] = serde_json::json!("W");
        c["height"] = serde_json::json!("H - 10mm");
    }
    let f = family(&d.to_string()).unwrap();
    let ports = f.ports(&f.resolve(&[], &[]).unwrap()).unwrap();
    assert!(ports.iter().all(|p| p.height.is_some_and(|h| near(h, 0.29, 1e-12))), "{ports:?}");
    let mut d: serde_json::Value = serde_json::from_str(json("weld_neck_flange")).unwrap();
    d["connectors"][0]["size"] = serde_json::json!(["DN", "DN"]);
    let e = family(&d.to_string()).unwrap_err();
    assert!(e.contains("/connectors/0") && e.contains("round"), "{e}");
}

/// A wall-hosted family reads its host wall's thickness: `HostThickness` follows the wall each
/// instance sits in, and the sleeve it drives is as long as the wall is thick.
#[test]
fn a_wall_hosted_family_reads_the_host_thickness() {
    use crate::components::{CompHost, CompSpec};
    use crate::walls::{LayerSpec, WallSpec};
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let mut walls = vec![];
    for (k, (n, t)) in [("W200", 0.2), ("W365", 0.365)].into_iter().enumerate() {
        let wt = m.add_wall_type(n, &[LayerSpec { material: "Brick".into(), thickness: t }]).unwrap();
        let y = k as f64 * 4.0;
        let w = WallSpec { a: (0.0, y), b: (8.0, y), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        walls.push(m.add_wall(&w).unwrap());
    }
    let def = serde_json::json!({"name": "Wall sleeve", "category": "generic", "host": "wall",
        "params": [{"name": "HostThickness", "type": "length", "scope": "instance", "unit": "mm", "default": 100}],
        "forms": [{"name": "Tube", "extrude": {"ring": ["0", "1200mm", "60mm", "50mm"]}, "dir": "y", "z": ["0", "HostThickness"]}],
        "types": [{"name": "D120", "values": {}}]});
    let (fid, _) = m.define_family_json(&def.to_string()).unwrap().unwrap();
    let t = m.comp_type_id(fid, "D120").unwrap().unwrap();
    for (w, want) in walls.into_iter().zip([0.2, 0.365]) {
        let mut s = CompSpec::at(lv, t, 2.0, 0.0);
        s.host = CompHost::Wall(w);
        let c = m.add_component(&s).unwrap();
        let (_, r, b) = m.component_built(c, Lod::Medium).unwrap();
        assert!(near(r.nums["HostThickness"].v, want, 1e-9), "{:?}", r.nums.get("HostThickness"));
        let span = b.bbox[1].y - b.bbox[0].y;
        assert!(near(span, want, 1e-9), "sleeve {span} in a {want} wall");
        let rec = m.component_records(None).unwrap().into_iter().find(|r| r.id == c).unwrap();
        assert_eq!(rec.param("HostThickness").unwrap().value, ddc_geom::component::Value::Num(want), "export record");
    }
}

fn flange(extra: &str, types: &str) -> String {
    format!(
        r#"{{"name": "Flange", "category": "pipe_fitting",
        "params": [
            {{"name": "DN", "type": "length", "unit": "mm", "default": 50}},
            {{"name": "D", "type": "length", "unit": "mm"}},
            {{"name": "K", "type": "length", "unit": "mm"}},
            {{"name": "N", "type": "int"}}],
        "forms": [
            {{"name": "Disc", "extrude": {{"ring": ["0", "0", "D / 2", "DN / 2"]}}, "z": ["0mm", "20mm"]}},
            {{"name": "Mark", "extrude": {{"ring": ["0", "0", "K / 2 + 5mm", "K / 2"]}}, "z": ["20mm", "25mm"]}}],
        "lookup": [{{"key": "DN", "params": ["D", "K", "N"],
            "rows": {{"100": [220, 180, 8], "50": [165, 125, 4], "80": [200, 160, 8]{extra}}}}}],
        "types": [{types}]}}"#
    )
}

fn lookup_row(json: &str, ty: &str) -> [f64; 3] {
    let f = family(json).unwrap();
    let v = f.type_values(ty).unwrap().to_vec();
    let r = f.resolve(&v, &[]).unwrap();
    ["D", "K", "N"].map(|k| r.nums[k].v)
}

const FLANGE_TYPES: &str = r#"{"name": "DN80", "values": {"DN": 80}}, {"name": "DN100", "values": {"DN": 100}},
    {"name": "DN90", "values": {"DN": 90}}, {"name": "DN150", "values": {"DN": 150}}, {"name": "DN10", "values": {"DN": 10}}"#;

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-9)
}

#[test]
fn a_size_lookup_gives_each_type_its_row() {
    let j = flange("", FLANGE_TYPES);
    assert!(close(lookup_row(&j, "DN80"), [0.2, 0.16, 8.0]), "{:?}", lookup_row(&j, "DN80"));
    assert!(close(lookup_row(&j, "DN100"), [0.22, 0.18, 8.0]));
    // between rows: the next larger row; below the table: the first; above: the last
    assert!(close(lookup_row(&j, "DN90"), [0.22, 0.18, 8.0]));
    assert!(close(lookup_row(&j, "DN10"), [0.165, 0.125, 4.0]));
    assert!(close(lookup_row(&j, "DN150"), [0.22, 0.18, 8.0]));
}

#[test]
fn a_type_may_not_set_a_looked_up_parameter() {
    let j = flange("", r#"{"name": "A", "values": {"DN": 80}}, {"name": "B", "values": {"DN": 80, "D": 300}}"#);
    let mut m = Model::open(":memory:").unwrap();
    let r = match m.define_family_json(&j).unwrap() {
        Err(r) => r,
        Ok(_) => panic!("accepted"),
    };
    assert_eq!(r.path, "/types/1/values/D");
    assert!(r.msg.contains("lookup 0") && r.msg.contains("set DN"), "{}", r.msg);
}

#[test]
fn a_lookup_naming_an_unknown_parameter_is_refused_with_its_path() {
    let j = flange("", FLANGE_TYPES).replace(r#""params": ["D", "K", "N"]"#, r#""params": ["D", "Kx", "N"]"#);
    let mut m = Model::open(":memory:").unwrap();
    let r = match m.define_family_json(&j).unwrap() {
        Err(r) => r,
        Ok(_) => panic!("accepted"),
    };
    assert_eq!(r.path, "/lookup/0/params/1");
    let j = flange(r#", "120": [1, 2]"#, FLANGE_TYPES);
    let r = match m.define_family_json(&j).unwrap() {
        Err(r) => r,
        Ok(_) => panic!("accepted"),
    };
    assert_eq!(r.path, "/lookup/0/rows/120");
}

/// A table that does not fit is refused at its rows with the limits named; the stated count fits.
#[test]
fn a_lookup_with_too_many_rows_names_the_limit() {
    let def = |n: usize, v: &str| {
        let rows: Vec<String> = (1..=n).map(|k| format!(r#""{k}": [{v}]"#)).collect();
        format!(
            r#"{{"name": "Table", "category": "generic",
            "params": [{{"name": "S", "type": "int", "default": 1}}, {{"name": "N", "type": "int"}},
                       {{"name": "W", "type": "length", "unit": "mm", "default": 100}}],
            "forms": [{{"name": "Box", "extrude": {{"rect": ["0", "0", "W", "W"]}}, "z": ["0", "W + N * 0mm"]}}],
            "lookup": [{{"key": "S", "params": ["N"], "rows": {{{}}}}}],
            "types": [{{"name": "A", "values": {{"S": 2}}}}]}}"#,
            rows.join(", ")
        )
    };
    let refusal = |n: usize, v: &str| match Model::open(":memory:").unwrap().define_family_json(&def(n, v)).unwrap() {
        Err(r) => (r.path, r.msg),
        Ok(_) => panic!("{n} rows accepted"),
    };
    for (n, v) in [(90, "3"), (58, "123456789")] {
        let (path, msg) = refusal(n, v);
        assert_eq!(path, "/lookup/0/rows", "{msg}");
        assert!(msg.contains("limit 1000 characters"), "{msg}");
        let fit: usize = msg.split("about ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
        assert!(fit > 40 && fit < n, "{msg}");
        family(&def(fit, v)).unwrap();
    }
}

/// Plan-only symbols and elevation-only parts come from the JSON: a symbol draws in plan and
/// never in 3D, a form with views ["elev"] is neither in the 3D mesh nor in the plan.
#[test]
fn plan_symbols_and_elevation_only_parts() {
    let def = serde_json::json!({"name": "Marked box", "category": "generic",
        "params": [{"name": "W", "type": "length", "unit": "mm", "default": 600}],
        "forms": [
            {"name": "Box", "extrude": {"rect": ["0", "0", "W", "W"]}, "z": ["0", "W"]},
            {"name": "Tag", "extrude": {"rect": ["0", "0", "W", "10mm"]}, "z": ["W", "W + 10mm"], "views": ["elev"]}],
        "symbols": [{"rect": ["-50mm", "-50mm", "W + 50mm", "W + 50mm"]}, {"circle": ["W / 2", "W / 2", "W / 4"]}],
        "types": [{"name": "600", "values": {}}]});
    let f = family(&def.to_string()).unwrap();
    let b = f.build_shown(&f.resolve(&[], &[]).unwrap(), Lod::Medium).unwrap();
    let tag = b.parts.iter().position(|p| p.name == "Tag").unwrap() as u32;
    assert!(!b.mesh.face_of.contains(&tag), "elevation-only part in 3D");
    // the symbol rect reaches 50 mm beyond the box: only plan lines can be there
    let out = b.plan.iter().any(|(a, e)| a.x < -0.04 || e.x < -0.04);
    assert!(out, "plan symbol missing: {:?}", b.plan.len());
    assert!(b.mesh.positions.iter().all(|p| p.x > -0.001), "a symbol reached the 3D mesh");
}
