// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Ten family requests across disciplines, answered the way a model writes them: once in the old
//! style (every solid written out, every type spelled out) and once with library parts and a size
//! table, each with the slips models make. A scripted model fixes exactly what a refusal names;
//! the bench counts calls per family, first-call success and characters sent both ways, for the
//! old check (first problem only) and for `prepare` (repairs, then every problem at once).

use super::*;
use web_time::Instant;

struct Req {
    id: &'static str,
    old: J,
    old_slips: Vec<(&'static str, J)>,
    new: J,
    new_slips: Vec<(&'static str, J)>,
}

/// The unit rule of the chat tool before `prepare` (`app/src/ai/geo_tools.rs::check_family`):
/// the first parameter without a unit or bare number in a plane, form or constraint.
fn old_units(def: &J) -> Option<String> {
    fn bare(v: &J, path: &str) -> Option<String> {
        match v {
            J::Number(n) if n.as_f64().is_some_and(|x| x != 0.0) => Some(path.to_string()),
            J::String(s) if crate::parse_invariant(s).is_some_and(|x| x != 0.0) => Some(path.to_string()),
            J::Array(a) => a.iter().enumerate().find_map(|(i, x)| bare(x, &format!("{path}/{i}"))),
            J::Object(o) => o.iter().find_map(|(k, x)| bare(x, &format!("{path}/{k}"))),
            _ => None,
        }
    }
    let list = |k: &str| def[k].as_array().cloned().unwrap_or_default();
    if def["name"].as_str().map_or(true, |n| n.trim().is_empty()) {
        return Some("/name".into());
    }
    for (i, p) in list("params").iter().enumerate() {
        let k = p["type"].as_str().unwrap_or_default();
        if ["length", "area", "volume", "angle"].contains(&k) && p["unit"].as_str().map_or(true, str::is_empty) {
            return Some(format!("/params/{i}"));
        }
    }
    for (i, r) in list("refs").iter().enumerate() {
        for k in ["at", "free"] {
            if let Some(x) = bare(&r[k], &format!("/refs/{i}/{k}")) {
                return Some(x);
            }
        }
    }
    for (i, f) in list("forms").iter().enumerate() {
        for (k, v) in f.as_object().into_iter().flatten() {
            if !matches!(k.as_str(), "name" | "mat" | "void") {
                if let Some(x) = bare(v, &format!("/forms/{i}/{k}")) {
                    return Some(x);
                }
            }
        }
    }
    None
}

type Verdict = Option<(Vec<String>, String)>;

/// The check as it was: units, then the JSON, then the family; the first problem only.
fn old_check(def: &J) -> Verdict {
    if let Some(p) = old_units(def) {
        return Some((vec![p.clone()], format!("{p}: a bare number has no unit, or a dimensioned parameter has none")));
    }
    let r = match crate::family_def_from_json(&def.to_string()) {
        Err(r) => r,
        Ok(d) => define::define(&d).err()?,
    };
    let mut paths = vec![r.path.clone()];
    if let Some(t) = r.test {
        paths.push(format!("/tests/{t}"));
    }
    Some((paths, format!("family {}: {} ({})", r.path, r.msg, r.code)))
}

/// The check now: `prepare`, then the same unit rule on what it made.
fn new_check(def: &J) -> Verdict {
    let p = prepare(def);
    if !p.ok() {
        return Some((p.problems.iter().map(|x| x.path.clone()).collect(), p.problems_text()));
    }
    old_units(&p.def).map(|x| (vec![x.clone()], format!("{x}: no unit")))
}

fn set(v: &mut J, ptr: &str, val: &J) {
    let keys: Vec<&str> = ptr.trim_start_matches('/').split('/').collect();
    let (last, head) = keys.split_last().unwrap();
    let mut cur = v;
    for k in head {
        cur = match cur {
            J::Array(a) => &mut a[k.parse::<usize>().unwrap()],
            J::Object(o) => o.get_mut(*k).unwrap_or_else(|| panic!("no {k} in {ptr}")),
            _ => panic!("{ptr}"),
        };
    }
    match (cur, val) {
        (J::Object(o), J::Null) => {
            o.remove(*last);
        }
        (J::Object(o), v) => {
            o.insert(last.to_string(), v.clone());
        }
        (J::Array(a), v) => a[last.parse::<usize>().unwrap()] = v.clone(),
        _ => panic!("{ptr}"),
    }
}

/// Item a path belongs to: `/forms/3/z/0` -> `/forms/3`.
fn head(p: &str) -> String {
    p.split('/').take(3).collect::<Vec<_>>().join("/")
}

#[derive(Default, Debug, Clone, Copy)]
struct Run {
    calls: usize,
    ok: bool,
    first: bool,
    out: usize,
    back: usize,
    micros: u128,
}

/// A scripted model: sends the definition with its slips, and after each refusal fixes every slip
/// in an item the refusal names (one of them if it names none of its slips).
fn run(correct: &J, slips: &[(&'static str, J)], check: fn(&J) -> Verdict) -> Run {
    let mut pending = slips.to_vec();
    let mut r = Run::default();
    while r.calls < 8 {
        r.calls += 1;
        let mut attempt = correct.clone();
        for (p, v) in &pending {
            set(&mut attempt, p, v);
        }
        r.out += attempt.to_string().len();
        let t = Instant::now();
        let v = check(&attempt);
        r.micros += t.elapsed().as_micros();
        let Some((paths, text)) = v else {
            r.ok = true;
            r.first = r.calls == 1;
            return r;
        };
        r.back += text.len();
        let before = pending.len();
        pending.retain(|(m, _)| !paths.iter().any(|p| head(p) == head(m)));
        if pending.len() == before {
            if pending.is_empty() {
                return r;
            }
            pending.remove(0);
        }
    }
    r
}

fn reqs() -> Vec<Req> {
    vec![
        Req {
            id: "desk",
            old: json!({"name": "BenchDesk", "category": "furniture",
                "params": [
                    {"name": "Width", "type": "length", "unit": "mm", "default": 1600, "min": 800, "max": 2400},
                    {"name": "Depth", "type": "length", "unit": "mm", "default": 800},
                    {"name": "Height", "type": "length", "unit": "mm", "default": 740},
                    {"name": "Top", "type": "length", "unit": "mm", "default": 25},
                    {"name": "Leg", "type": "length", "unit": "mm", "default": 60}],
                "forms": [
                    {"name": "Board", "extrude": {"rect": ["-Width / 2", "0mm", "Width / 2", "Depth"]}, "z": ["Height - Top", "Height"]},
                    {"name": "Legs", "extrude": {"rect": ["-Width / 2 + 40mm", "40mm", "-Width / 2 + 40mm + Leg", "40mm + Leg"]},
                     "z": ["0mm", "Height - Top"], "pattern": "grid(2, 2, Width - 80mm - Leg, Depth - 80mm - Leg)"}],
                "types": [{"name": "1200x600", "values": {"Width": 1200, "Depth": 600}},
                          {"name": "1600x800", "values": {"Width": 1600, "Depth": 800}},
                          {"name": "1800x900", "values": {"Width": 1800, "Depth": 900}}],
                "tests": [{"Width": 900}]}),
            old_slips: vec![
                ("/params/0/default", json!("1600mm")),
                ("/params/0/unit", J::Null),
                ("/types/0/values/Width", json!("1200mm")),
                ("/tests/0/Width", json!(500)),
            ],
            new: json!({"name": "BenchDesk", "category": "furniture", "unit": "mm",
                "params": [{"name": "Width", "type": "length", "min": 800, "max": 2400}, {"name": "Depth", "type": "length"},
                           {"name": "Height", "type": "length", "default": 740}, {"name": "Top", "type": "length", "default": 25},
                           {"name": "Leg", "type": "length", "default": 60}],
                "parts": [
                    {"use": "box", "name": "Board", "w": "Width", "d": "Depth", "h": "Top", "at": [0, "Depth / 2", "Height - Top"]},
                    {"use": "legs", "name": "Legs", "span_x": "Width - 80mm - Leg", "span_y": "Depth - 80mm - Leg",
                     "height": "Height - Top", "size": "Leg", "at": [0, "Depth / 2", 0]}],
                "sizes": {"params": ["Width", "Depth"], "rows": {"1200x600": [1200, 600], "1600x800": [1600, 800], "1800x900": [1800, 900]}},
                "tests": [{"Width": 900}]}),
            new_slips: vec![
                ("/params/2/default", json!("740mm")),
                ("/sizes/rows/1200x600/0", json!("1200mm")),
                ("/tests/0/Width", json!(500)),
            ],
        },
        Req {
            id: "spool",
            old: json!({"name": "FlangedSpool", "category": "pipe_fitting",
                "params": [{"name": "OD", "type": "length", "unit": "mm", "default": 88.9},
                           {"name": "L", "type": "length", "unit": "mm", "default": 400},
                           {"name": "FlOD", "type": "length", "unit": "mm", "default": 200},
                           {"name": "FlT", "type": "length", "unit": "mm", "default": 20}],
                "forms": [
                    {"name": "Run", "extrude": {"circle": ["0mm", "0mm", "OD / 2"]}, "z": ["0mm", "L"], "dir": "x"},
                    {"name": "FlangeA", "extrude": {"circle": ["0mm", "0mm", "FlOD / 2"]}, "z": ["0mm", "FlT"], "dir": "x"},
                    {"name": "FlangeB", "extrude": {"circle": ["0mm", "0mm", "FlOD / 2"]}, "z": ["L - FlT", "L"], "dir": "x"}],
                "types": [{"name": "DN50", "values": {"OD": 60.3, "L": 300, "FlOD": 165, "FlT": 18}},
                          {"name": "DN80", "values": {"OD": 88.9, "L": 400, "FlOD": 200, "FlT": 20}},
                          {"name": "DN100", "values": {"OD": 114.3, "L": 500, "FlOD": 220, "FlT": 22}}]}),
            old_slips: vec![
                ("/params/0/unit", J::Null),
                ("/forms/0/extrude/circle/2", json!("od / 2")),
                ("/types/1/values/FlOD", json!("200mm")),
            ],
            new: json!({"name": "FlangedSpool", "category": "pipe_fitting", "unit": "mm",
                "params": [{"name": "OD", "type": "length"}, {"name": "L", "type": "length"}, {"name": "FlOD", "type": "length"},
                           {"name": "FlT", "type": "length"}, {"name": "PCD", "type": "length"}],
                "parts": [
                    {"use": "pipe_stub", "name": "RunIn", "at": ["L / 2", 0, 0], "axis": "-x", "od": "OD", "length": "L / 2", "connect": "In", "side": "inlet"},
                    {"use": "pipe_stub", "name": "RunOut", "at": ["L / 2", 0, 0], "axis": "x", "od": "OD", "length": "L / 2", "connect": "Out", "side": "outlet"},
                    {"use": "flange", "name": "FlA", "axis": "x", "od": "FlOD", "t": "FlT", "pcd": "PCD", "bolts": 4},
                    {"use": "flange", "name": "FlB", "at": ["L - FlT", 0, 0], "axis": "x", "od": "FlOD", "t": "FlT", "pcd": "PCD", "bolts": 4}],
                "sizes": {"params": ["OD", "L", "FlOD", "FlT", "PCD"],
                          "rows": {"DN50": [60.3, 300, 165, 18, 125], "DN80": [88.9, 400, 200, 20, 160], "DN100": [114.3, 500, 220, 22, 180]}}}),
            new_slips: vec![("/parts/0/od", json!("od")), ("/sizes/rows/DN80/2", json!("200mm"))],
        },
        Req {
            id: "drawer_cabinet",
            old: json!({"name": "DrawerCabinet", "category": "casework",
                "params": [{"name": "Width", "type": "length", "unit": "mm", "default": 600},
                           {"name": "Height", "type": "length", "unit": "mm", "default": 720},
                           {"name": "Depth", "type": "length", "unit": "mm", "default": 560},
                           {"name": "T", "type": "length", "unit": "mm", "default": 18},
                           {"name": "DrH", "type": "length", "unit": "mm", "default": 330}],
                "forms": [
                    {"name": "SideL", "extrude": {"rect": ["-Width / 2", "0mm", "-Width / 2 + T", "Depth"]}, "z": ["0mm", "Height"]},
                    {"name": "SideR", "extrude": {"rect": ["Width / 2 - T", "0mm", "Width / 2", "Depth"]}, "z": ["0mm", "Height"]},
                    {"name": "Bottom", "extrude": {"rect": ["-Width / 2 + T", "0mm", "Width / 2 - T", "Depth"]}, "z": ["0mm", "T"]},
                    {"name": "TopBoard", "extrude": {"rect": ["-Width / 2 + T", "0mm", "Width / 2 - T", "Depth"]}, "z": ["Height - T", "Height"]},
                    {"name": "Back", "extrude": {"rect": ["-Width / 2 + T", "Depth - T", "Width / 2 - T", "Depth"]}, "z": ["T", "Height - T"]},
                    {"name": "Front1", "extrude": {"rect": ["-Width / 2 + T", "-T", "Width / 2 - T", "0mm"]}, "z": ["T + 10mm", "T + DrH"]},
                    {"name": "Box1", "extrude": {"rect": ["-Width / 2 + 2 * T", "0mm", "Width / 2 - 2 * T", "Depth - 2 * T"]}, "z": ["T + 10mm", "T + DrH - 20mm"]},
                    {"name": "Front2", "extrude": {"rect": ["-Width / 2 + T", "-T", "Width / 2 - T", "0mm"]}, "z": ["T + DrH + 10mm", "T + 2 * DrH"]},
                    {"name": "Box2", "extrude": {"rect": ["-Width / 2 + 2 * T", "0mm", "Width / 2 - 2 * T", "Depth - 2 * T"]}, "z": ["T + DrH + 10mm", "T + 2 * DrH - 20mm"]}]}),
            old_slips: vec![
                ("/params/2/default", json!("0.56 m")),
                ("/forms/4/z/1", json!(702)),
                ("/forms/0/z/1", json!("Hieght")),
            ],
            new: json!({"name": "DrawerCabinet", "category": "casework", "unit": "mm",
                "params": [{"name": "Width", "type": "length", "default": 600}, {"name": "Height", "type": "length", "default": 720},
                           {"name": "Depth", "type": "length", "default": 560}, {"name": "T", "type": "length", "default": 18},
                           {"name": "DrH", "type": "length", "default": 330}],
                "parts": [
                    {"use": "frame", "name": "Carcass", "w": "Width", "h": "Height", "m": "T", "depth": "Depth", "at": [0, "Depth / 2", 0]},
                    {"use": "box", "name": "Back", "w": "Width - 2 * T", "d": "T", "h": "Height - 2 * T", "at": [0, "Depth - T / 2", "T"]},
                    {"use": "drawer", "name": "Dr1", "width": "Width - 2 * T", "depth": "Depth - 2 * T", "height": "DrH - 20mm", "t": 12, "front": "T", "at": [0, 0, "T + 10mm"]},
                    {"use": "drawer", "name": "Dr2", "width": "Width - 2 * T", "depth": "Depth - 2 * T", "height": "DrH - 20mm", "t": 12, "front": "T", "at": [0, 0, "T + DrH + 10mm"]}]}),
            new_slips: vec![("/params/2/default", json!("0.56 m")), ("/parts/0/h", json!("Hieght"))],
        },
        Req {
            id: "beam_ribs",
            old: json!({"name": "RibbedBeam", "category": "structural",
                "params": [{"name": "H", "type": "length", "unit": "mm", "default": 300}, {"name": "B", "type": "length", "unit": "mm", "default": 150},
                           {"name": "Tw", "type": "length", "unit": "mm", "default": 7.1}, {"name": "Tf", "type": "length", "unit": "mm", "default": 10.7},
                           {"name": "Len", "type": "length", "unit": "mm", "default": 1000}, {"name": "RibT", "type": "length", "unit": "mm", "default": 10}],
                "forms": [
                    {"name": "Beam", "dir": "x", "z": ["0mm", "Len"], "extrude": {"poly": [
                        ["-B / 2", "-H / 2"], ["B / 2", "-H / 2"], ["B / 2", "-H / 2 + Tf"], ["Tw / 2", "-H / 2 + Tf"], ["Tw / 2", "H / 2 - Tf"],
                        ["B / 2", "H / 2 - Tf"], ["B / 2", "H / 2"], ["-B / 2", "H / 2"], ["-B / 2", "H / 2 - Tf"], ["-Tw / 2", "H / 2 - Tf"],
                        ["-Tw / 2", "-H / 2 + Tf"], ["-B / 2", "-H / 2 + Tf"]]}},
                    {"name": "Rib1", "dir": "x", "extrude": {"rect": ["-B / 2", "-H / 2 + Tf", "B / 2", "H / 2 - Tf"]}, "z": ["Len / 3", "Len / 3 + RibT"]},
                    {"name": "Rib2", "dir": "x", "extrude": {"rect": ["-B / 2", "-H / 2 + Tf", "B / 2", "H / 2 - Tf"]}, "z": ["2 * Len / 3", "2 * Len / 3 + RibT"]}],
                "types": [{"name": "I300", "values": {"H": 300, "B": 150, "Tw": 7.1, "Tf": 10.7}},
                          {"name": "I200", "values": {"H": 200, "B": 100, "Tw": 5.6, "Tf": 8.5}}],
                "tests": [{"Len": 2000}]}),
            old_slips: vec![("/params/0/type", json!("len")), ("/params/4/unit", J::Null), ("/tests/0/Len", json!("2m"))],
            new: json!({"name": "RibbedBeam", "category": "structural", "unit": "mm",
                "params": [{"name": "H", "type": "length"}, {"name": "B", "type": "length"}, {"name": "Tw", "type": "length"},
                           {"name": "Tf", "type": "length"}, {"name": "Len", "type": "length", "default": 1000}, {"name": "RibT", "type": "length", "default": 10}],
                "parts": [
                    {"use": "profile", "name": "Beam", "section": "I", "axis": "x", "h": "H", "b": "B", "tw": "Tw", "tf": "Tf", "length": "Len"},
                    {"use": "box", "name": "Rib1", "axis": "x", "at": ["Len / 3", 0, 0], "w": "B", "d": "H - 2 * Tf", "h": "RibT"},
                    {"use": "box", "name": "Rib2", "axis": "x", "at": ["2 * Len / 3", 0, 0], "w": "B", "d": "H - 2 * Tf", "h": "RibT"}],
                "sizes": {"params": ["H", "B", "Tw", "Tf"], "rows": {"I300": [300, 150, 7.1, 10.7], "I200": [200, 100, 5.6, 8.5]}},
                "tests": [{"Len": 2000}]}),
            new_slips: vec![("/params/0/type", json!("len")), ("/tests/0/Len", json!("2m"))],
        },
        Req {
            id: "pull",
            old: json!({"name": "PullGrip", "category": "generic",
                "params": [{"name": "Span", "type": "length", "unit": "mm", "default": 128},
                           {"name": "Standoff", "type": "length", "unit": "mm", "default": 35},
                           {"name": "D", "type": "length", "unit": "mm", "default": 12}],
                "forms": [
                    {"name": "PostA", "extrude": {"circle": ["-Span / 2", "0mm", "D / 2"]}, "z": ["0mm", "Standoff - D / 2"]},
                    {"name": "PostB", "extrude": {"circle": ["Span / 2", "0mm", "D / 2"]}, "z": ["0mm", "Standoff - D / 2"]},
                    {"name": "Grip", "dir": "x", "extrude": {"circle": ["0mm", "Standoff - D / 2", "D / 2"]}, "z": ["-Span / 2 - D / 2", "Span / 2 + D / 2"]}],
                "types": [{"name": "96", "values": {"Span": 96}}, {"name": "128", "values": {"Span": 128}}, {"name": "160", "values": {"Span": 160}}]}),
            old_slips: vec![
                ("/params/1/default", json!("35 mm")),
                ("/types/0/values/Span", json!("96mm")),
                ("/forms/0/extrude/circle/2", json!(6)),
            ],
            new: json!({"name": "PullGrip", "category": "generic", "unit": "mm",
                "params": [{"name": "Span", "type": "length"}, {"name": "Standoff", "type": "length", "default": 35}, {"name": "D", "type": "length", "default": 12}],
                "parts": [{"use": "handle", "name": "Grip", "span": "Span", "standoff": "Standoff", "d": "D"}],
                "sizes": {"params": ["Span"], "rows": {"96": [96], "128": [128], "160": [160]}}}),
            new_slips: vec![("/params/1/default", json!("35 mm")), ("/sizes/rows/96/0", json!("96mm"))],
        },
        Req {
            id: "pump_skid",
            old: json!({"name": "PumpSkid", "category": "equipment",
                "params": [{"name": "BodyD", "type": "length", "unit": "mm", "default": 300}, {"name": "BodyL", "type": "length", "unit": "mm", "default": 500},
                           {"name": "OD", "type": "length", "unit": "mm", "default": 88.9}, {"name": "StubL", "type": "length", "unit": "mm", "default": 150},
                           {"name": "FlOD", "type": "length", "unit": "mm", "default": 200}, {"name": "FlT", "type": "length", "unit": "mm", "default": 20},
                           {"name": "RailH", "type": "length", "unit": "mm", "default": 100}, {"name": "RailW", "type": "length", "unit": "mm", "default": 80}],
                "forms": [
                    {"name": "Body", "dir": "x", "extrude": {"circle": ["0mm", "RailH + BodyD / 2", "BodyD / 2"]}, "z": ["-BodyL / 2", "BodyL / 2"]},
                    {"name": "StubIn", "dir": "y", "extrude": {"circle": ["0mm", "RailH + BodyD / 2", "OD / 2"]}, "z": ["-BodyD / 2 - StubL", "0mm"]},
                    {"name": "StubOut", "dir": "y", "extrude": {"circle": ["0mm", "RailH + BodyD / 2", "OD / 2"]}, "z": ["0mm", "BodyD / 2 + StubL"]},
                    {"name": "FlIn", "dir": "y", "extrude": {"circle": ["0mm", "RailH + BodyD / 2", "FlOD / 2"]}, "z": ["-BodyD / 2 - StubL - FlT", "-BodyD / 2 - StubL"]},
                    {"name": "FlOut", "dir": "y", "extrude": {"circle": ["0mm", "RailH + BodyD / 2", "FlOD / 2"]}, "z": ["BodyD / 2 + StubL", "BodyD / 2 + StubL + FlT"]},
                    {"name": "RailA", "extrude": {"rect": ["-BodyL / 2", "-BodyD / 2", "BodyL / 2", "-BodyD / 2 + RailW"]}, "z": ["0mm", "RailH"]},
                    {"name": "RailB", "extrude": {"rect": ["-BodyL / 2", "BodyD / 2 - RailW", "BodyL / 2", "BodyD / 2"]}, "z": ["0mm", "RailH"]}]}),
            old_slips: vec![
                ("/category", json!("mechanical_equipment")),
                ("/params/3/default", json!("150mm")),
                ("/forms/1/z/0", json!("-bodyD / 2 - StubL")),
            ],
            new: json!({"name": "PumpSkid", "category": "equipment", "unit": "mm",
                "params": [{"name": "BodyD", "type": "length", "default": 300}, {"name": "BodyL", "type": "length", "default": 500},
                           {"name": "OD", "type": "length", "default": 88.9}, {"name": "StubL", "type": "length", "default": 150},
                           {"name": "FlOD", "type": "length", "default": 200}, {"name": "FlT", "type": "length", "default": 20},
                           {"name": "RailH", "type": "length", "default": 100}, {"name": "RailW", "type": "length", "default": 80}],
                "parts": [
                    {"use": "pipe_stub", "name": "Body", "axis": "x", "at": ["-BodyL / 2", 0, "RailH + BodyD / 2"], "od": "BodyD", "length": "BodyL"},
                    {"use": "pipe_stub", "name": "StubIn", "axis": "-y", "at": [0, 0, "RailH + BodyD / 2"], "od": "OD", "length": "BodyD / 2 + StubL", "connect": "In", "side": "inlet"},
                    {"use": "pipe_stub", "name": "StubOut", "axis": "y", "at": [0, 0, "RailH + BodyD / 2"], "od": "OD", "length": "BodyD / 2 + StubL", "connect": "Out", "side": "outlet"},
                    {"use": "flange", "name": "FlIn", "axis": "-y", "at": [0, "-BodyD / 2 - StubL", "RailH + BodyD / 2"], "od": "FlOD", "t": "FlT"},
                    {"use": "flange", "name": "FlOut", "axis": "y", "at": [0, "BodyD / 2 + StubL", "RailH + BodyD / 2"], "od": "FlOD", "t": "FlT"},
                    {"use": "box", "name": "RailA", "w": "BodyL", "d": "RailW", "h": "RailH", "at": [0, "-BodyD / 2 + RailW / 2", 0]},
                    {"use": "box", "name": "RailB", "w": "BodyL", "d": "RailW", "h": "RailH", "at": [0, "BodyD / 2 - RailW / 2", 0]}]}),
            new_slips: vec![
                ("/category", json!("mechanical_equipment")),
                ("/params/3/default", json!("150mm")),
                ("/parts/1/length", json!("bodyD / 2 + StubL")),
            ],
        },
        Req {
            id: "silencer",
            old: json!({"name": "DuctSilencer", "category": "duct_fitting",
                "params": [{"name": "W", "type": "length", "unit": "mm", "default": 600, "min": 300, "max": 2000},
                           {"name": "H", "type": "length", "unit": "mm", "default": 400}, {"name": "L", "type": "length", "unit": "mm", "default": 1200},
                           {"name": "Neck", "type": "length", "unit": "mm", "default": 100}],
                "forms": [
                    {"name": "Casing", "extrude": {"rect": ["-L / 2", "-W / 2", "L / 2", "W / 2"]}, "z": ["0mm", "H"]},
                    {"name": "NeckA", "extrude": {"rect": ["-L / 2 - Neck", "-W / 2 + 50mm", "-L / 2", "W / 2 - 50mm"]}, "z": ["50mm", "H - 50mm"]},
                    {"name": "NeckB", "extrude": {"rect": ["L / 2", "-W / 2 + 50mm", "L / 2 + Neck", "W / 2 - 50mm"]}, "z": ["50mm", "H - 50mm"]}],
                "tests": [{"W": 800}]}),
            old_slips: vec![("/params/0/unit", json!("millimeters")), ("/tests/0/W", json!(5000))],
            new: json!({"name": "DuctSilencer", "category": "duct_fitting", "unit": "mm",
                "params": [{"name": "W", "type": "length", "default": 600, "min": 300, "max": 2000}, {"name": "H", "type": "length", "default": 400},
                           {"name": "L", "type": "length", "default": 1200}, {"name": "Neck", "type": "length", "default": 100}],
                "parts": [
                    {"use": "box", "name": "Casing", "w": "L", "d": "W", "h": "H"},
                    {"use": "box", "name": "NeckA", "axis": "-x", "at": ["-L / 2", 0, "H / 2"], "w": "W - 100mm", "d": "H - 100mm", "h": "Neck"},
                    {"use": "box", "name": "NeckB", "axis": "x", "at": ["L / 2", 0, "H / 2"], "w": "W - 100mm", "d": "H - 100mm", "h": "Neck"}],
                "tests": [{"W": 800}]}),
            new_slips: vec![("/params/0/unit", json!("millimeters")), ("/tests/0/W", json!(5000))],
        },
        Req {
            id: "luminaire",
            old: json!({"name": "LinearLuminaire", "category": "lighting", "host": "ceiling",
                "params": [{"name": "W", "type": "length", "unit": "mm", "default": 1200}, {"name": "D", "type": "length", "unit": "mm", "default": 300},
                           {"name": "H", "type": "length", "unit": "mm", "default": 80}, {"name": "C", "type": "length", "unit": "mm", "default": 20},
                           {"name": "Drop", "type": "length", "unit": "mm", "default": 500}, {"name": "Rod", "type": "length", "unit": "mm", "default": 6}],
                "forms": [
                    {"name": "Body", "extrude": {"poly": [["-W / 2 + C", "-D / 2"], ["W / 2 - C", "-D / 2"], ["W / 2", "-D / 2 + C"], ["W / 2", "D / 2 - C"],
                        ["W / 2 - C", "D / 2"], ["-W / 2 + C", "D / 2"], ["-W / 2", "D / 2 - C"], ["-W / 2", "-D / 2 + C"]]}, "z": ["0mm", "H"]},
                    {"name": "Rods", "extrude": {"circle": ["-W / 2 + 100mm", "0mm", "Rod / 2"]}, "z": ["H", "H + Drop"], "pattern": "array(2, W - 200mm, 0mm, 0mm)"}]}),
            old_slips: vec![("/params/0/default", json!("1.2 m")), ("/forms/0/extrude/poly/0/0", json!("-w / 2 + C"))],
            new: json!({"name": "LinearLuminaire", "category": "lighting", "host": "ceiling", "unit": "mm",
                "params": [{"name": "W", "type": "length", "default": 1200}, {"name": "D", "type": "length", "default": 300},
                           {"name": "H", "type": "length", "default": 80}, {"name": "C", "type": "length", "default": 20},
                           {"name": "Drop", "type": "length", "default": 500}, {"name": "Rod", "type": "length", "default": 6}],
                "parts": [
                    {"use": "box", "name": "Body", "w": "W", "d": "D", "h": "H", "chamfer": "C"},
                    {"use": "pipe_stub", "name": "Rods", "od": "Rod", "length": "Drop", "at": ["-W / 2 + 100mm", 0, "H"], "pattern": "array(2, W - 200mm, 0mm, 0mm)"}]}),
            new_slips: vec![("/params/0/default", json!("1.2 m")), ("/parts/0/w", json!("w"))],
        },
        Req {
            id: "enclosure",
            old: json!({"name": "WallEnclosure", "category": "electrical", "host": "none",
                "params": [{"name": "W", "type": "length", "unit": "mm", "default": 600}, {"name": "H", "type": "length", "unit": "mm", "default": 800},
                           {"name": "D", "type": "length", "unit": "mm", "default": 250}, {"name": "Door", "type": "length", "unit": "mm", "default": 20}],
                "forms": [
                    {"name": "Body", "extrude": {"rect": ["-W / 2", "0mm", "W / 2", "D"]}, "z": ["0mm", "H"]},
                    {"name": "DoorLeaf", "extrude": {"rect": ["-W / 2", "-Door", "W / 2", "0mm"]}, "z": ["0mm", "H"]},
                    {"name": "Knuckle", "extrude": {"circle": ["-W / 2", "-Door / 2", "8mm"]}, "z": ["100mm", "H - 100mm"]},
                    {"name": "PostA", "dir": "y", "extrude": {"circle": ["W / 2 - 50mm", "H / 2 - 64mm", "6mm"]}, "z": ["-Door - 35mm", "-Door"]},
                    {"name": "PostB", "dir": "y", "extrude": {"circle": ["W / 2 - 50mm", "H / 2 + 64mm", "6mm"]}, "z": ["-Door - 35mm", "-Door"]},
                    {"name": "Grip", "extrude": {"circle": ["W / 2 - 50mm", "-Door - 29mm", "6mm"]}, "z": ["H / 2 - 70mm", "H / 2 + 70mm"]}],
                "types": [{"name": "600x800", "values": {"W": 600, "H": 800, "D": 250}}, {"name": "800x1000", "values": {"W": 800, "H": 1000, "D": 300}}]}),
            old_slips: vec![("/params/0/type", json!("dimension")), ("/host", json!("floor_standing"))],
            new: json!({"name": "WallEnclosure", "category": "electrical", "unit": "mm",
                "params": [{"name": "W", "type": "length"}, {"name": "H", "type": "length"}, {"name": "D", "type": "length"},
                           {"name": "Door", "type": "length", "default": 20}],
                "parts": [
                    {"use": "box", "name": "Body", "w": "W", "d": "D", "h": "H", "fillet": 15, "at": [0, "D / 2", 0]},
                    {"use": "box", "name": "DoorLeaf", "w": "W", "d": "Door", "h": "H", "at": [0, "-Door / 2", 0]},
                    {"use": "hinge", "name": "Hinge", "length": "H - 200mm", "leaf": 30, "at": ["-W / 2", "-Door / 2", 100]},
                    {"use": "handle", "name": "Pull", "span": 128, "standoff": 35, "axis": "-y", "at": ["W / 2 - 50mm", "-Door", "H / 2"]}],
                "sizes": {"params": ["W", "H", "D"], "rows": {"600x800": [600, 800, 250], "800x1000": [800, 1000, 300]}}}),
            new_slips: vec![("/params/0/type", json!("dimension")), ("/host", json!("floor_standing"))],
        },
        Req {
            id: "slat_bench",
            old: json!({"name": "SlatBench", "category": "furniture",
                "params": [{"name": "L", "type": "length", "unit": "mm", "default": 1800}, {"name": "W", "type": "length", "unit": "mm", "default": 400},
                           {"name": "H", "type": "length", "unit": "mm", "default": 450}, {"name": "N", "type": "int", "default": 6, "min": 3, "max": 12},
                           {"name": "SlatW", "type": "length", "unit": "mm", "default": 50}, {"name": "SlatT", "type": "length", "unit": "mm", "default": 25},
                           {"name": "Leg", "type": "length", "unit": "mm", "default": 50}],
                "forms": [
                    {"name": "Slats", "extrude": {"rect": ["-L / 2", "-W / 2", "L / 2", "-W / 2 + SlatW"]}, "z": ["H - SlatT", "H"],
                     "pattern": "array(N, 0mm, (W - SlatW) / (N - 1), 0mm)"},
                    {"name": "Legs", "extrude": {"rect": ["-L / 2 + 50mm", "-W / 2 + 20mm", "-L / 2 + 50mm + Leg", "-W / 2 + 20mm + Leg"]},
                     "z": ["0mm", "H - SlatT"], "pattern": "grid(2, 2, L - 100mm - Leg, W - 40mm - Leg)"}],
                "tests": [{"N": 4}]}),
            old_slips: vec![("/params/3/type", json!("count")), ("/forms/0/pattern", json!("array(n, 0mm, (W - SlatW) / (n - 1), 0mm)"))],
            new: json!({"name": "SlatBench", "category": "furniture", "unit": "mm",
                "params": [{"name": "L", "type": "length", "default": 1800}, {"name": "W", "type": "length", "default": 400},
                           {"name": "H", "type": "length", "default": 450}, {"name": "N", "type": "int", "default": 6, "min": 3, "max": 12},
                           {"name": "SlatW", "type": "length", "default": 50}, {"name": "SlatT", "type": "length", "default": 25},
                           {"name": "Leg", "type": "length", "default": 50}],
                "parts": [
                    {"use": "box", "name": "Slats", "w": "L", "d": "SlatW", "h": "SlatT", "at": [0, "-W / 2 + SlatW / 2", "H - SlatT"],
                     "pattern": "array(N, 0mm, (W - SlatW) / (N - 1), 0mm)"},
                    {"use": "legs", "name": "Legs", "span_x": "L - 100mm - Leg", "span_y": "W - 40mm - Leg", "height": "H - SlatT", "size": "Leg"}],
                "tests": [{"N": 4}]}),
            new_slips: vec![("/params/3/type", json!("count")), ("/parts/0/pattern", json!("array(n, 0mm, (W - SlatW) / (n - 1), 0mm)"))],
        },
    ]
}

/// Calls, first-call successes and characters of the ten requests, old against new; the line the
/// bench pins (time is measured, printed, not pinned).
#[test]
fn ten_requests_need_fewer_calls_and_succeed_first_more_often() {
    let mut bad = vec![];
    for q in reqs() {
        for (side, def, check) in [("old", &q.old, old_check as fn(&J) -> Verdict), ("new", &q.new, new_check)] {
            if let Some((p, t)) = check(def) {
                bad.push(format!("{} {side} without slips: {p:?} {t}", q.id));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
    let (mut o, mut n) = (vec![], vec![]);
    let mut table = String::from("request calls old->new, first-call ok, chars sent old->new, chars back, check us per call\n");
    for q in reqs() {
        let a = run(&q.old, &q.old_slips, old_check);
        let b = run(&q.new, &q.new_slips, new_check);
        table.push_str(&format!(
            "{:<15} {}->{}  {}->{}  {}->{}  {}->{}  {}->{}\n",
            q.id,
            a.calls,
            b.calls,
            a.first,
            b.first,
            a.out,
            b.out,
            a.back,
            b.back,
            a.micros / a.calls as u128,
            b.micros / b.calls as u128
        ));
        assert!(a.ok && b.ok, "{} did not finish: {a:?} {b:?}\n{table}", q.id);
        o.push(a);
        n.push(b);
    }
    let sum = |v: &[Run], f: fn(&Run) -> usize| v.iter().map(f).sum::<usize>();
    let line = format!(
        "calls {}->{}, first-call ok {}->{} of 10, chars sent {}->{}",
        sum(&o, |r| r.calls),
        sum(&n, |r| r.calls),
        sum(&o, |r| usize::from(r.first)),
        sum(&n, |r| usize::from(r.first)),
        sum(&o, |r| r.out),
        sum(&n, |r| r.out),
    );
    table.push_str(&format!("{line}, chars back {}->{}", sum(&o, |r| r.back), sum(&n, |r| r.back)));
    assert!(sum(&n, |r| r.back) < sum(&o, |r| r.back), "{table}");
    assert!(sum(&n, |r| r.calls) < sum(&o, |r| r.calls), "{table}");
    assert!(sum(&n, |r| usize::from(r.first)) > sum(&o, |r| usize::from(r.first)), "{table}");
    assert!(sum(&n, |r| r.out) < sum(&o, |r| r.out), "{table}");
    assert_eq!(line, PINNED, "{table}");
}

const PINNED: &str = "calls 36->13, first-call ok 0->7 of 10, chars sent 35048->9328";
