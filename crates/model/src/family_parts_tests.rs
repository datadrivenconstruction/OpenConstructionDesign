// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::family_compose::prepare;
use ddc_geom::component::{define, Built, Family, Lod};
use serde_json::json;

/// Arguments that make each part of the library on its own.
fn sample(part: &str) -> J {
    match part {
        "pipe_stub" => json!({"od": 100, "length": 300, "bore": 80, "connect": "End"}),
        "flange" => json!({"od": 200, "t": 20, "bore": 90, "pcd": 160, "bolts": 6}),
        "bolt_circle" => json!({"d": 16, "length": 60, "pcd": 160, "n": 6, "head": 24}),
        "handle" => json!({"span": 128, "standoff": 35, "d": 12}),
        "hinge" => json!({"length": 80, "leaf": 30, "t": 2}),
        "legs" => json!({"span_x": 1000, "span_y": 500, "height": 700, "size": 50}),
        "drawer" => json!({"width": 500, "depth": 450, "height": 150}),
        "profile" => json!({"section": "I", "h": 300, "b": 150, "tw": 7, "tf": 11, "length": 1000}),
        "box" => json!({"w": 400, "d": 300, "h": 200, "fillet": 20}),
        "rib" => json!({"a": 100, "b": 150, "t": 10}),
        "frame" => json!({"w": 800, "h": 2000, "m": 60}),
        "hole" => json!({"d": 20, "depth": 50}),
        other => panic!("no sample for part {other}"),
    }
}

fn entry(part: &str, name: &str, axis: &str, at: [f64; 3]) -> J {
    let mut e = sample(part);
    e["use"] = json!(part);
    e["name"] = json!(name);
    e["axis"] = json!(axis);
    e["at"] = json!(at);
    e
}

fn built(def: &J) -> (Family, Built) {
    let p = prepare(def);
    assert!(p.ok(), "{}\n{}", p.problems_text(), p.def);
    let d = crate::family_def_from_json(&p.def.to_string()).unwrap();
    let f = define::define(&d).unwrap_or_else(|r| panic!("{r}\n{}", p.def)).family;
    let b = f.build(&f.resolve(&[], &[]).unwrap(), Lod::Medium).unwrap();
    (f, b)
}

fn fam(parts: J) -> J {
    json!({"name": "PartCheck", "unit": "mm", "category": "generic", "parts": parts})
}

#[test]
fn every_part_builds_on_every_axis() {
    let mut failed = vec![];
    for p in PARTS {
        let axes: &[&str] = if p.name == "legs" { &["z"] } else { &["z", "x", "-y"] };
        for axis in axes {
            let mut parts = vec![entry(p.name, "P", axis, [100.0, 200.0, 300.0])];
            if p.name == "hole" {
                // a hole needs a solid to cut
                parts.insert(0, json!({"use": "box", "name": "Body", "w": 200, "d": 200, "h": 200, "axis": axis, "at": [100, 200, 300]}));
            }
            let pr = prepare(&fam(json!(parts)));
            let r = if pr.ok() {
                crate::family_def_from_json(&pr.def.to_string())
                    .map_err(|e| e.to_string())
                    .and_then(|d| define::define(&d).map(|_| ()).map_err(|e| e.to_string()))
            } else {
                Err(pr.problems_text())
            };
            if let Err(e) = r {
                failed.push(format!("{} on {axis}: {e}", p.name));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn a_stub_runs_from_at_along_its_axis_and_ends_in_its_connector() {
    for (axis, lo, hi, dir) in [("x", 0.0, 0.3, "1"), ("-x", -0.3, 0.0, "-1")] {
        let def = fam(json!([{"use": "pipe_stub", "name": "Run", "axis": axis, "od": 100, "length": 300, "connect": "Port"}]));
        let (_, b) = built(&def);
        assert!((b.bbox[0].x - lo).abs() < 1e-6 && (b.bbox[1].x - hi).abs() < 1e-6, "{axis}: {:?}", b.bbox);
        assert!((b.bbox[1].y - 0.05).abs() < 1e-3 && (b.bbox[1].z - 0.05).abs() < 1e-3, "{axis}: {:?}", b.bbox);
        let p = prepare(&def);
        let c = &p.def["connectors"][0];
        assert_eq!(c["name"], "Port");
        assert_eq!(c["dir"], json!([dir, "0", "0"]), "{c}");
        let end = if axis == "x" { "300mm" } else { "-300mm" };
        assert_eq!(c["at"][0], end, "{c}");
    }
}

#[test]
fn stub_connectors_sit_on_the_family_and_point_out() {
    let def = json!({"name": "Spool", "unit": "mm", "category": "pipe_fitting",
        "params": [{"name": "L", "type": "length", "default": 600}],
        "parts": [{"use": "pipe_stub", "name": "RunA", "at": ["L / 2", 0, 0], "axis": "-x", "od": 60, "length": "L / 2", "connect": "In", "side": "inlet"},
                  {"use": "pipe_stub", "name": "RunB", "at": ["L / 2", 0, 0], "axis": "x", "od": 60, "length": "L / 2", "connect": "Out", "side": "outlet"},
                  {"use": "flange", "name": "FlA", "axis": "x", "od": 150, "t": 16, "pcd": 110, "bolts": 4}]});
    let (f, _) = built(&def);
    let ports = f.ports(&f.resolve(&[], &[]).unwrap()).unwrap();
    let ends: Vec<(String, f64, f64)> = ports.iter().map(|p| (p.name.clone(), p.at.x, p.dir.x)).collect();
    assert_eq!(ends.len(), 2, "{ends:?}");
    assert!(ends.iter().any(|e| e.0 == "In" && e.1.abs() < 1e-9 && e.2 < 0.0), "{ends:?}");
    assert!(ends.iter().any(|e| e.0 == "Out" && (e.1 - 0.6).abs() < 1e-9 && e.2 > 0.0), "{ends:?}");
}

#[test]
fn flange_holes_are_one_polar_form_upright_and_one_form_each_lying() {
    let up = prepare(&fam(json!([entry("flange", "F", "z", [0.0, 0.0, 0.0])])));
    let holes: Vec<&J> = up.def["forms"].as_array().unwrap().iter().filter(|f| f["name"].as_str().unwrap().starts_with("FHole")).collect();
    assert_eq!(holes.len(), 1);
    assert_eq!(holes[0]["pattern"], "polar(6, 0, 0)");
    assert_eq!(holes[0]["void"], true);
    let side = prepare(&fam(json!([entry("flange", "F", "x", [0.0, 0.0, 0.0])])));
    let n = side.def["forms"].as_array().unwrap().iter().filter(|f| f["name"].as_str().unwrap().starts_with("FHole")).count();
    assert_eq!(n, 6);
    // holes cut the disc: less volume than the disc with its bore alone
    let (_, with) = built(&fam(json!([entry("flange", "F", "x", [0.0, 0.0, 0.0])])));
    let plain = fam(json!([{"use": "flange", "name": "F", "axis": "x", "od": 200, "t": 20, "bore": 90}]));
    let (_, without) = built(&plain);
    assert!(with.volume < without.volume - 1e-6, "{} vs {}", with.volume, without.volume);
    // a count from a parameter works upright only
    let mut e = entry("flange", "F", "x", [0.0, 0.0, 0.0]);
    e["bolts"] = json!("N");
    let p = prepare(&fam(json!([e])));
    assert!(p.problems.iter().any(|x| x.path == "/parts/0" && x.msg.contains("whole number")), "{}", p.problems_text());
}

#[test]
fn a_filleted_box_keeps_its_outer_size_and_rounds_its_corners() {
    let (_, round) = built(&fam(json!([entry("box", "B", "z", [0.0, 0.0, 0.0])])));
    assert!((round.bbox[1].x - 0.2).abs() < 1e-6 && (round.bbox[1].y - 0.15).abs() < 1e-6, "{:?}", round.bbox);
    let (_, sharp) = built(&fam(json!([{"use": "box", "name": "B", "w": 400, "d": 300, "h": 200}])));
    assert!(round.volume < sharp.volume, "{} vs {}", round.volume, sharp.volume);
    let (_, cham) = built(&fam(json!([{"use": "box", "name": "B", "w": 400, "d": 300, "h": 200, "chamfer": 20}])));
    assert!(cham.volume < sharp.volume && cham.volume < round.volume, "{} {} {}", cham.volume, round.volume, sharp.volume);
}

#[test]
fn legs_stand_at_the_four_corners() {
    let (_, b) = built(&fam(json!([entry("legs", "Leg", "z", [0.0, 0.0, 0.0])])));
    assert_eq!(b.parts.iter().filter(|p| p.name == "Leg").count(), 4, "{} parts", b.parts.len());
    assert!((b.bbox[0].x + 0.525).abs() < 1e-6 && (b.bbox[1].x - 0.525).abs() < 1e-6, "{:?}", b.bbox);
    assert!((b.bbox[1].z - 0.7).abs() < 1e-6);
}

#[test]
fn parts_take_family_parameters_and_formulas() {
    let def = json!({"name": "Shelf", "unit": "mm",
        "params": [{"name": "W", "type": "length", "unit": "mm", "default": 900},
                   {"name": "T", "type": "length", "unit": "mm", "default": 18}],
        "parts": [{"use": "box", "name": "Board", "w": "W", "d": 300, "h": "T"},
                  {"use": "handle", "name": "Pull", "span": "W / 4", "standoff": "T * 2", "at": [0, -150, "T"], "axis": "-y"}],
        "types": [{"name": "Wide", "values": {"W": 1200}}]});
    let (_, b) = built(&def);
    assert!((b.bbox[1].x - 0.45).abs() < 1e-6, "the default W sizes the board: {:?}", b.bbox);
}

#[test]
fn part_mistakes_name_the_argument_and_the_signature() {
    let p = prepare(&fam(json!([
        {"use": "flang", "name": "A"},
        {"use": "flange", "name": "B", "t": 20},
        {"use": "flange", "name": "C", "od": 200, "t": 20, "colour": "red"},
        {"use": "legs", "name": "D", "axis": "x", "span_x": 1, "span_y": 1, "height": 1, "size": 1},
        {"use": "box", "name": "1E", "w": 1, "d": 1, "h": 1}
    ])));
    let paths: Vec<&str> = p.problems.iter().map(|x| x.path.as_str()).collect();
    for want in ["/parts/0/use", "/parts/1/od", "/parts/2/colour", "/parts/3", "/parts/4/name"] {
        assert!(paths.contains(&want), "{want} missing: {}", p.problems_text());
    }
    let od = p.problems.iter().find(|x| x.path == "/parts/1/od").unwrap();
    assert!(od.fix.as_deref().is_some_and(|f| f.starts_with("flange(od, t,")), "{od}");
    assert!(p.problems[0].msg.contains("pipe_stub"), "unknown part lists the library: {}", p.problems[0]);
}

#[test]
fn near_argument_names_are_read_and_reported() {
    let p = prepare(&fam(json!([{"use": "pipe_stub", "name": "S", "diameter": 60, "len": 200}])));
    assert!(p.ok(), "{}", p.problems_text());
    assert!(p.repairs.iter().any(|r| r.contains("diameter read as od")), "{:?}", p.repairs);
    assert!(p.repairs.iter().any(|r| r.contains("len read as length")), "{:?}", p.repairs);
}

#[test]
fn the_index_lists_every_part_with_its_arguments() {
    let ix = index();
    assert_eq!(ix.len(), PARTS.len());
    assert!(ix.iter().any(|l| l.starts_with("flange(od, t, bore?, pcd?, bolts=4, hole?)")), "{ix:#?}");
    // help text stays small: the whole list within 2000 characters
    assert!(ix.iter().map(|l| l.len() + 1).sum::<usize>() < 2000);
}
