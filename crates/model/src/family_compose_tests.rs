// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::Model;

fn desk() -> J {
    json!({"name": "Desk", "category": "furniture",
        "params": [
            {"name": "Width", "type": "length", "unit": "mm", "default": 1600, "min": 800, "max": 2400},
            {"name": "Depth", "type": "length", "unit": "mm", "default": 800},
            {"name": "Height", "type": "length", "unit": "mm", "default": 740},
            {"name": "Top", "type": "length", "unit": "mm", "default": 25}],
        "forms": [
            {"name": "Board", "extrude": {"rect": ["-Width / 2", "0mm", "Width / 2", "Depth"]}, "z": ["Height - Top", "Height"]},
            {"name": "Leg", "extrude": {"rect": ["-Width / 2", "0mm", "-Width / 2 + 60mm", "60mm"]}, "z": ["0mm", "Height - Top"],
             "pattern": "grid(2, 2, Width - 60mm, Depth - 60mm)"}],
        "types": [{"name": "1600x800", "values": {"Width": 1600, "Depth": 800}}],
        "tests": [{"Width": 900}]})
}

#[test]
fn a_valid_definition_passes_unchanged() {
    let p = prepare(&desk());
    assert!(p.ok(), "{}", p.problems_text());
    assert!(p.repairs.is_empty(), "{:?}", p.repairs);
    assert_eq!(p.def, desk());
}

#[test]
fn every_problem_comes_back_in_one_answer() {
    let mut d = desk();
    // three independent slips: an unknown name, a profile without area, a test out of range
    d["forms"][0]["z"][1] = json!("Hieght");
    d["forms"].as_array_mut().unwrap().push(json!({"name": "Flat", "extrude": {"rect": ["0mm", "0mm", "0mm", "Depth"]}, "z": ["0mm", "10mm"]}));
    d["tests"] = json!([{"Width": 5000}, {"Depth": 600}]);
    // the old check stops at the first
    let first = crate::family_def_from_json(&d.to_string()).and_then(|x| define::define(&x).map(|_| ()));
    assert!(first.is_err());
    let p = prepare(&d);
    let paths: Vec<&str> = p.problems.iter().map(|x| x.path.as_str()).collect();
    assert!(paths.contains(&"/forms/0"), "{}", p.problems_text());
    assert!(paths.contains(&"/forms/2"), "{}", p.problems_text());
    assert!(paths.contains(&"/tests/0"), "{}", p.problems_text());
    assert_eq!(p.problems.len(), 3, "{}", p.problems_text());
    let typo = p.problems.iter().find(|x| x.path == "/forms/0").unwrap();
    assert_eq!(typo.fix.as_deref(), Some("did you mean Height?"), "{typo}");
    let text = p.problems_text();
    assert!(text.starts_with("family refused: 3 problems"), "{text}");
}

#[test]
fn trivial_slips_are_repaired_and_reported() {
    let d = json!({"name": "Desk", "category": "furniture", "unit": "mm",
        "params": [
            {"name": "Width", "kind": "dimension", "default": "1.6 m", "min": "800mm", "max": "2400 mm", "unit": "millimeters"},
            {"name": "Depth", "type": "length", "default": "800mm"},
            {"name": "Height", "type": "length", "unit": "mm"},
            {"name": "Top", "type": "len", "unit": "mm", "value": 25, "instance": true},
            {"name": "Rails", "type": "boolean", "default": "yes"}],
        "forms": [
            {"name": "Board", "extrude": {"rect": ["-width / 2", 0, "Width / 2", "Depth"]}, "z": ["Height - Top", "Height"]},
            {"name": "Leg", "extrude": {"rect": ["-Width / 2", 0, "-Width / 2 + 60mm", 60]}, "z": [0, "Height - top"],
             "pattern": "grid(2, 2, Width - 60mm, Depth - 60mm)"}],
        "types": [{"name": "Std", "values": {"Width": "1.6m", "height": "740mm"}}]});
    let p = prepare(&d);
    assert!(p.ok(), "{}", p.problems_text());
    let w = &p.def["params"][0];
    assert_eq!((w["type"].as_str(), w["unit"].as_str(), w["default"].as_f64()), (Some("length"), Some("mm"), Some(1600.0)), "{w}");
    assert_eq!((w["min"].as_f64(), w["max"].as_f64()), (Some(800.0), Some(2400.0)));
    assert_eq!(p.def["params"][1]["unit"], "mm");
    assert_eq!(p.def["params"][2]["default"], 740, "a default from the first type");
    assert_eq!((p.def["params"][3]["type"].as_str(), p.def["params"][3]["scope"].as_str()), (Some("length"), Some("instance")));
    assert_eq!(p.def["params"][4]["default"], true);
    assert_eq!(p.def["forms"][0]["extrude"]["rect"][0], "-Width / 2");
    assert_eq!(p.def["forms"][1]["extrude"]["rect"][3], "60mm");
    assert_eq!(p.def["forms"][1]["z"], json!([0, "Height - Top"]));
    assert_eq!(p.def["types"][0]["values"], json!({"Width": 1600, "Height": 740}));
    let r = p.repairs.join("\n");
    for want in ["Width type dimension -> length", "bare numbers read as mm", "names: top -> Top, width -> Width", "value names: height -> Height", "defaults from the first type: Height"] {
        assert!(r.contains(want), "{want} not in\n{r}");
    }
    // the stored family is what the person sees: it loads as a draft
    let mut m = Model::open(":memory:").unwrap();
    assert!(m.define_family_json(&p.def.to_string()).unwrap().is_ok());
}

#[test]
fn a_size_table_becomes_the_types() {
    let mut d = desk();
    d.as_object_mut().unwrap().remove("types");
    d["sizes"] = json!({"params": ["Width", "depth"], "rows": {"1200x600": [1200, 600], "1600x800": ["1.6m", 800], "1800x900": [1800, "900mm"]}});
    let p = prepare(&d);
    assert!(p.ok(), "{}", p.problems_text());
    let t = p.def["types"].as_array().unwrap();
    assert_eq!(t.len(), 3);
    assert_eq!(t[1], json!({"name": "1600x800", "values": {"Width": 1600, "Depth": 800}}));
    assert!(p.def.get("sizes").is_none());
    // rows as lists with the name first, and a row of the wrong length
    d["sizes"] = json!({"params": ["Width"], "rows": [["A", 1000], ["B", 1200, 5]]});
    let p = prepare(&d);
    assert_eq!(p.problems.len(), 1, "{}", p.problems_text());
    assert_eq!(p.problems[0].path, "/sizes/rows/B");
    assert_eq!(p.def["types"].as_array().unwrap().len(), 1);
}

#[test]
fn problems_in_part_forms_point_at_the_part() {
    let d = json!({"name": "Plate", "unit": "mm",
        "params": [{"name": "W", "type": "length", "unit": "mm", "default": 100}],
        "parts": [{"use": "box", "name": "Body", "w": "W", "d": 100, "h": 20},
                  {"use": "box", "name": "Lid", "w": "W", "d": 100, "h": 20, "fillet": 80, "at": [0, 0, 20]}]});
    let p = prepare(&d);
    assert_eq!(p.problems.len(), 1, "{}", p.problems_text());
    assert_eq!(p.problems[0].path, "/parts/1");
    assert!(p.problems[0].msg.starts_with("part 1 (box): "), "{}", p.problems[0]);
}

#[test]
fn a_failing_test_is_named_and_the_rest_still_checked() {
    let mut d = desk();
    d["tests"] = json!([{"Width": 100}, {"Width": 1200}, {"Width": 9000}]);
    let p = prepare(&d);
    let paths: Vec<&str> = p.problems.iter().map(|x| x.path.as_str()).collect();
    assert_eq!(paths, ["/tests/0", "/tests/2"], "{}", p.problems_text());
    assert!(p.problems[0].msg.contains("Width"), "{}", p.problems[0]);
    assert_eq!(p.problems[0].fix.as_deref(), Some("keep the value within min..max, or widen the limit"));
}

#[test]
fn a_connector_pointing_into_its_body_is_turned_round() {
    let d = json!({"name": "Tank", "unit": "mm", "category": "equipment",
        "parts": [{"use": "box", "name": "Body", "w": 400, "d": 400, "h": 600}],
        "connectors": [{"name": "Drain", "kind": "pipe", "side": "outlet", "at": [0, 0, 0], "dir": [0, 0, 1], "size": 50}]});
    // the check as it was refuses the same family written out
    let mut raw = d.clone();
    raw["connectors"][0]["at"] = json!([0, 0, 0]);
    raw["connectors"][0]["size"] = json!("50mm");
    raw.as_object_mut().unwrap().remove("parts");
    raw["forms"] = json!([{"name": "Body", "extrude": {"rect": ["-200mm", "-200mm", "200mm", "200mm"]}, "z": [0, "600mm"]}]);
    let old = define::define(&crate::family_def_from_json(&raw.to_string()).unwrap()).unwrap_err();
    assert!(old.msg.contains("points into the body"), "{old}");
    let p = prepare(&d);
    assert!(p.ok(), "{}", p.problems_text());
    assert_eq!(p.def["connectors"][0]["dir"], json!([0, 0, -1]));
    assert!(p.repairs.iter().any(|x| x == "connector Drain turned to point out of the body"), "{:?}", p.repairs);
    let mut m = Model::open(":memory:").unwrap();
    assert!(m.define_family_json(&p.def.to_string()).unwrap().is_ok());
}

#[test]
fn a_connector_direction_turns_round() {
    let mut v = json!(["1", -1, "Rise", "0"]);
    flip(&mut v);
    assert_eq!(v, json!(["-1", 1, "-(Rise)", "0"]));
}

#[test]
fn quantities_read_with_their_units() {
    assert_eq!(qty("1600mm"), Some((1600.0, Some("mm"))));
    assert_eq!(qty(" 1.6 m "), Some((1.6, Some("m"))));
    assert_eq!(qty("90°"), Some((90.0, Some("deg"))));
    assert_eq!(qty("12"), Some((12.0, None)));
    assert_eq!(qty("Width / 2"), None);
    assert_eq!(qty("5 apples"), None);
    assert_eq!(convert(1.6, "m", "mm"), Some(1600.0));
    assert_eq!(convert(1.0, "m", "deg"), None);
}

#[test]
fn without_a_declared_unit_nothing_is_guessed_and_every_gap_is_named() {
    let mut d = desk();
    d["params"][1].as_object_mut().unwrap().remove("unit");
    d["forms"][0]["z"] = json!([700, "Height"]);
    d["forms"][1]["extrude"]["rect"][3] = json!("60");
    let p = prepare(&d);
    let got: Vec<(&str, &str)> = p.problems.iter().map(|x| (x.path.as_str(), x.code.as_str())).collect();
    assert_eq!(got, [("/params/1", "unit"), ("/forms/0/z/0", "unit"), ("/forms/1/extrude/rect/3", "unit")], "{}", p.problems_text());
    assert!(p.problems.iter().all(|x| x.fix.as_deref().is_some_and(|f| f.contains("\"unit\": \"mm\""))));
    // a formula carries its units in its terms
    let mut f = d.clone();
    f["params"][1] = json!({"name": "Depth", "type": "length", "formula": "Width / 2"});
    let p = prepare(&f);
    assert!(!p.problems.iter().any(|x| x.path == "/params/1"), "{}", p.problems_text());
    // declared once, the same definition passes
    d["unit"] = json!("mm");
    let p = prepare(&d);
    assert!(p.ok(), "{}", p.problems_text());
    assert_eq!(p.def["params"][1]["unit"], "mm");
    assert_eq!(p.def["forms"][0]["z"][0], "700mm");
}

#[test]
fn a_category_or_host_in_other_words_is_read() {
    let mut d = desk();
    d["category"] = json!("mechanical_equipment");
    d["host"] = json!("floor_standing");
    let p = prepare(&d);
    assert!(p.ok(), "{}", p.problems_text());
    assert_eq!((p.def["category"].as_str(), p.def["host"].as_str()), (Some("equipment"), Some("none")));
    d["category"] = json!("spaceship");
    let p = prepare(&d);
    assert_eq!(p.problems[0].path, "/category");
}

#[test]
fn every_coverage_object_passes_the_one_call_check() {
    let mut bad = vec![];
    for (key, text) in crate::family_coverage::SET {
        let p = prepare_text(text);
        let built = crate::family_def_from_json(&p.def.to_string()).and_then(|d| define::define(&d).map(|_| ()));
        if !p.ok() || built.is_err() {
            bad.push(format!("{key}: {} {built:?}", p.problems_text()));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn bare_numbers_in_lofts_symbols_and_curves_take_the_family_unit() {
    let d = json!({"name": "Basin", "category": "furniture", "unit": "mm",
        "params": [{"name": "W", "type": "length", "default": 600}],
        "forms": [
            {"name": "Bowl", "loft": [{"superellipse": [0, 0, "W / 2", 200, 2]}, {"superellipse": [0, 0, 300, 220, 4]}], "z": [0, 150], "shell": 12},
            {"name": "Pipe", "sweep": {"circle": [0, 0, 20]}, "path": [[0, 0, 0], [0, 0, 300], [200, 0, 300]], "bend": 60}],
        "symbols": [{"arc": [0, 0, 250, 0, 180]}, {"line": [-300, 0, 300, 0]}]});
    let p = prepare(&d);
    assert!(p.ok(), "{}", p.problems_text());
    let f = &p.def["forms"];
    assert_eq!(f[0]["loft"][0]["superellipse"][3], json!("200mm"));
    // the exponent of a superellipse is a plain number
    assert_eq!(f[0]["loft"][1]["superellipse"], json!([0, 0, "300mm", "220mm", 4]));
    assert_eq!((&f[0]["shell"], &f[1]["bend"]), (&json!("12mm"), &json!("60mm")));
    assert_eq!(p.def["symbols"][0]["arc"], json!([0, 0, "250mm", 0, "180deg"]));
    assert_eq!(p.def["symbols"][1]["line"], json!(["-300mm", 0, "300mm", 0]));
}

#[test]
fn a_broken_symbol_is_reported_with_the_other_problems() {
    let mut d = desk();
    d["symbols"] = json!([{"arc": ["0mm", "0mm", "Width"]}, {"line": ["0mm", "0mm", "Width", "Depth"]}]);
    d["forms"][0]["z"][1] = json!("Hieght");
    let p = prepare(&d);
    let paths: Vec<&str> = p.problems.iter().map(|x| x.path.as_str()).collect();
    assert!(paths.iter().any(|x| x.starts_with("/symbols/0")), "{}", p.problems_text());
    assert!(paths.contains(&"/forms/0"), "{}", p.problems_text());
    assert_eq!(p.problems.len(), 2, "{}", p.problems_text());
}

fn flange_bare() -> J {
    json!({"name": "Flange", "unit": "mm", "category": "pipe_fitting",
        "params": [
            {"name": "DN", "type": "length", "default": 50},
            {"name": "D", "type": "length"},
            {"name": "K", "type": "length"}],
        "forms": [{"name": "Disc", "extrude": {"ring": ["0", "0", "D / 2", "DN / 2"]}, "z": ["0mm", "20mm"]}],
        "lookup": [{"key": "dn", "params": ["d", "K"], "rows": {"50": [165, 125], "80": ["200mm", 160]}}],
        "types": [{"name": "DN80", "values": {"DN": 80}}]})
}

#[test]
fn a_lookup_passes_with_the_family_unit_and_letter_case_fixed() {
    let p = prepare(&flange_bare());
    assert!(p.ok(), "{}", p.problems_text());
    assert!(p.repairs.iter().any(|r| r.contains("dn -> DN")), "{:?}", p.repairs);
    assert_eq!(p.def["lookup"][0]["key"], "DN");
    let mut m = Model::open(":memory:").unwrap();
    assert!(m.define_family_json(&p.def.to_string()).unwrap().is_ok());
}

#[test]
fn lookup_problems_come_back_with_lookup_paths() {
    let mut d = flange_bare();
    d["lookup"][0]["params"] = json!(["D", "Kk"]);
    let p = prepare(&d);
    assert!(p.problems.iter().any(|x| x.path == "/lookup/0/params/1"), "{}", p.problems_text());
    let mut d = flange_bare();
    d["types"][0]["values"]["D"] = json!(300);
    let p = prepare(&d);
    assert!(p.problems.iter().any(|x| x.path == "/types/0/values/D"), "{}", p.problems_text());
}

#[test]
fn a_bare_number_added_to_a_length_is_a_length() {
    let p = prepare(&json!({
        "name": "Frame", "category": "generic", "unit": "mm",
        "params": [{"name": "W", "type": "length", "default": 900}, {"name": "N", "type": "integer", "default": 3}],
        "forms": [{"name": "Rail", "extrude": {"rect": ["-W/2+45", 0, "W/2-45", "(N - 1) * 20mm"]}, "z": [0, "60+W/10"]}]
    }));
    assert!(p.ok(), "{}", p.problems_text());
    assert_eq!(p.def["forms"][0]["extrude"]["rect"], json!(["-W/2+45mm", 0, "W/2-45mm", "(N - 1) * 20mm"]));
    assert_eq!(p.def["forms"][0]["z"], json!([0, "60mm+W/10"]));
    let d = crate::family_define::family_def_from_json(&p.def.to_string()).unwrap();
    let f = ddc_geom::component::Family::parse(&d.to_text().unwrap()).unwrap();
    assert!(f.build(&f.resolve(&[], &[]).unwrap(), ddc_geom::component::Lod::Medium).is_ok());
}

#[test]
fn a_material_or_a_connector_named_like_a_part_takes_a_name_of_its_own() {
    let p = prepare(&json!({
        "name": "Door", "category": "generic", "unit": "mm",
        "params": [{"name": "Frame", "type": "material", "default": "Oak"}],
        "forms": [{"name": "Frame", "extrude": {"rect": [0, 0, 100, 100]}, "z": [0, 10], "mat": "Frame"}],
        "connectors": [{"name": "Frame", "kind": "duct", "at": [50, 50, 10], "dir": [0, 0, 1], "size": 50}],
        "types": [{"name": "A", "values": {"Frame": "Pine"}}]
    }));
    assert!(p.ok(), "{}", p.problems_text());
    assert_eq!(p.def["params"][0]["name"], "FrameMaterial");
    assert_eq!(p.def["forms"][0]["mat"], "FrameMaterial");
    assert_eq!(p.def["types"][0]["values"]["FrameMaterial"], "Pine");
    assert_eq!(p.def["connectors"][0]["name"], "FramePort");
    assert!(p.repairs.iter().any(|r| r.contains("parameter Frame -> FrameMaterial")), "{:?}", p.repairs);
    // a count named like the part it repeats is renamed in its formulas too
    let p = prepare(&json!({
        "name": "Grid", "category": "generic", "unit": "mm",
        "params": [{"name": "Fins", "type": "int", "default": 5}, {"name": "Pitch", "type": "length", "formula": "100mm * Fins"}],
        "forms": [{"name": "Fins", "extrude": {"rect": [0, 0, 2, 50]}, "z": [0, 300], "pattern": "array(Fins, 20mm, 0, 0)"}],
        "sizes": {"params": ["Fins"], "rows": {"Few": [3], "Many": [9]}}
    }));
    assert!(p.ok(), "{}", p.problems_text());
    assert_eq!((p.def["params"][0]["name"].as_str(), p.def["forms"][0]["name"].as_str()), (Some("FinsCount"), Some("Fins")));
    assert_eq!(p.def["forms"][0]["pattern"], "array(FinsCount, 20mm, 0, 0)");
    assert!(p.def.to_string().contains("100mm * FinsCount"), "{}", p.def);
}

#[test]
fn the_type_of_the_size_asked_is_placed_first() {
    let p = prepare(&json!({
        "name": "Panel", "category": "generic", "unit": "mm",
        "params": [{"name": "Width", "type": "length", "default": 900}],
        "forms": [{"name": "Board", "extrude": {"rect": [0, 0, "Width", 40]}, "z": [0, 2000]}],
        "sizes": {"params": ["Width"], "rows": {"900 wide": [900], "1000 wide": [1000], "1200 wide": [1200]}}
    }));
    assert!(p.ok(), "{}", p.problems_text());
    let mut m = Model::open(":memory:").unwrap();
    let (id, _) = m.define_family_json(&p.def.to_string()).unwrap().unwrap();
    // types keep their order; placing without a type takes the one of the size asked
    assert_eq!(m.comp_types(id).unwrap()[0].1, "1000 wide");
    assert_eq!(m.asked_type(id).unwrap().map(|t| t.1).as_deref(), Some("900 wide"));
}

#[test]
fn a_bare_chamfer_takes_the_family_unit() {
    let d = json!({"name": "Block", "category": "generic", "unit": "mm",
        "forms": [{"name": "Block", "extrude": {"rect": [0, 0, 100, 100]}, "z": [0, 60], "chamfer": 5}]});
    let p = prepare(&d);
    assert!(p.ok(), "{}", p.problems_text());
    assert_eq!(p.def["forms"][0]["chamfer"], json!("5mm"));
}

#[test]
fn a_rounded_ring_becomes_a_rounded_disc_with_a_void_and_builds() {
    let d = json!({"name": "Flange", "category": "plumbing", "unit": "mm",
        "params": [{"name": "D", "type": "length", "default": 220}],
        "forms": [{"name": "Flange", "extrude": {"ring": [0, 0, "D/2", 57]}, "z": [0, 20], "round": [3], "material": "Steel", "dir": "x"},
                  {"name": "Bezel", "extrude": {"frame": [-100, -100, 100, 100, 20]}, "z": [0, 10], "chamfer": 2}]});
    let p = prepare(&d);
    assert!(p.ok(), "{}", p.problems_text());
    let f = &p.def["forms"];
    assert_eq!(f[0]["extrude"], json!({"circle": [0, 0, "D/2"]}));
    assert_eq!((&f[2]["name"], &f[2]["void"], &f[2]["cuts"], &f[2]["dir"]), (&json!("FlangeHole"), &json!(true), &json!(["Flange"]), &json!("x")));
    assert_eq!(f[2]["extrude"], json!({"circle": [0, 0, "57mm"]}));
    assert_eq!(f[3]["extrude"]["rect"][0], json!("(-100mm) + (20mm)"));
    assert!(p.repairs.iter().any(|r| r.contains("FlangeHole")), "{:?}", p.repairs);
    let mut m = crate::Model::open(":memory:").unwrap();
    m.define_family_json(&p.def.to_string()).unwrap().unwrap();
}

#[test]
fn a_round_or_chamfer_without_a_size_is_in_proportion_to_the_body() {
    let d = json!({"name": "Block", "category": "generic", "unit": "mm",
        "forms": [{"name": "Block", "extrude": {"rect": [0, 0, 100, 100]}, "z": [0, 60], "chamfer": true},
                  {"name": "Cap", "extrude": {"rect": [0, 0, 100, 100]}, "z": [60, 100], "round": true}]});
    let p = prepare(&d);
    assert!(p.ok(), "{}", p.problems_text());
    assert_eq!(p.def["forms"][0]["chamfer"], json!("((60mm) - (0)) / 20"));
    assert_eq!(p.def["forms"][1]["round"], json!(["((100mm) - (60mm)) / 20"]));
    let mut m = Model::open(":memory:").unwrap();
    m.define_family_json(&p.def.to_string()).unwrap().unwrap();
}

#[test]
fn curved_sweeps_take_units_and_build_from_json() {
    let d = json!({"name": "Kettle Parts", "category": "generic", "unit": "mm",
        "params": [{"name": "R", "type": "length", "default": 40}],
        "forms": [
            {"name": "Spring", "sweep": {"circle": [0, 0, 5]}, "coil": ["R", 20, 5]},
            {"name": "Handle", "sweep": {"circle": [0, 0, 8]}, "path": [[-92, 0, 40], [-140, 0, 100], [-92, 0, 165]], "curve": "spline"},
            {"name": "Arm", "sweep": [{"rect": [-15, -25, 15, 25]}, {"rect": [-10, -15, 10, 15]}],
             "path": [[0, 0, 0], [0, 0, 300], [200, 0, 500]], "bulge": [0, 0.41421356], "up": [0, 1, 0], "twist": 30},
            {"name": "Ring", "sweep": {"circle": [0, 0, 10]}, "path": [[0, 0, 0], [300, 0, 0], [300, 300, 0], [0, 300, 0]],
             "bend": 50, "closed": true}]});
    let p = prepare(&d);
    assert!(p.ok(), "{}", p.problems_text());
    let f = &p.def["forms"];
    // turns, bulges and the up direction are plain numbers; twist is an angle
    assert_eq!(f[0]["coil"], json!(["R", "20mm", 5]));
    assert_eq!((&f[2]["bulge"], &f[2]["up"], &f[2]["twist"]), (&json!([0, 0.41421356]), &json!([0, 1, 0]), &json!("30deg")));
    let built = crate::family_def_from_json(&p.def.to_string()).and_then(|d| define::define(&d).map(|_| ()));
    assert!(built.is_ok(), "{built:?}");
    // a sweep needs path points or a coil, and a curve it knows
    let mut bad = d.clone();
    bad["forms"][1]["curve"] = json!("zigzag");
    bad["forms"][0]["path"] = json!([[0, 0, 0], [1, 0, 0]]);
    let p = prepare(&bad);
    let built = crate::family_def_from_json(&p.def.to_string()).and_then(|d| define::define(&d).map(|_| ()));
    let e = format!("{built:?}");
    assert!(e.contains("forms/0/path") || e.contains("forms/1/curve"), "{e}");
}

#[test]
fn skins_take_units_and_build_from_json() {
    let d = json!({"name": "Skin Parts", "category": "generic", "unit": "mm",
        "params": [{"name": "R", "type": "length", "default": 120}],
        "forms": [
            {"name": "Basin", "loft": [{"rect": [-200, -200, 200, 200]}, {"circle": [0, 0, 220]}], "z": [0, 400], "smooth": 1},
            {"name": "Horn", "loft": [{"circle": [0, 0, "R"]}, {"circle": [0, 0, 40]}], "path": [[0, 0, 0], [300, 0, 300]], "follow": true},
            {"name": "Shade", "loft": [{"circle": [0, 0, 300]}, {"circle": [0, 0, 150]}], "z": [500, 800], "thick": 3, "side": "in", "cap": "first"},
            {"name": "Canopy", "revolve": {"poly": [[2000, 0], [2000, 3000]]}, "axis": [100, 0, 0, 0, 1, 0], "angle": 90, "thick": 80, "open": true}]});
    let p = prepare(&d);
    assert!(p.ok(), "{}", p.problems_text());
    let f = &p.def["forms"];
    assert_eq!((&f[2]["thick"], &f[3]["axis"]), (&json!("3mm"), &json!(["100mm", 0, 0, 0, 1, 0])));
    let def = crate::family_def_from_json(&p.def.to_string()).unwrap();
    let text = define::define(&def).unwrap_or_else(|e| panic!("{e:?}")).text;
    for k in ["smooth(1)", "300mm, 0, 300mm) follow", "thick(3mm) side(in) cap(first)", "axis(100mm, 0, 0, 0, 1, 0)", "thick(80mm) open"] {
        assert!(text.contains(k), "{k} in {text}");
    }
    // sheet words without a thickness, a guide with heights, and a side it does not know
    for (k, v, at) in [("side", json!("in"), 0), ("z", json!([0, 300]), 1), ("follow", json!(true), 0)] {
        let mut bad = d.clone();
        bad["forms"][at][k] = v;
        let p = prepare(&bad);
        let r = crate::family_def_from_json(&p.def.to_string()).and_then(|d| define::define(&d).map(|_| ()));
        assert!(format!("{r:?}").contains(&format!("forms/{at}")), "{k}: {r:?}");
    }
}

#[test]
fn points_repeated_in_place_are_removed_and_said() {
    let p = prepare(&json!({"name": "Slab", "category": "generic", "unit": "mm", "params": [],
        "forms": [{"name": "A", "extrude": {"poly": [[0, 0], [100, 0], [100, 0.0000001], [100, 50], [0, 50], [0, 0]]}, "z": [0, 10]}]}));
    assert!(p.repairs.iter().any(|r| r == "2 outline points repeated in place removed"), "{:?} {:?}", p.repairs, p.problems_text());
}

fn untouched(form: J) {
    let p = prepare(&json!({"name": "Sheet", "category": "generic", "unit": "mm", "params": [], "forms": [form]}));
    assert!(!p.repairs.iter().any(|r| r.contains("repeated in place")), "{:?}", p.repairs);
}

#[test]
fn an_open_run_keeps_its_closing_point() {
    untouched(json!({"name": "A", "revolve": {"poly": [[100, 0], [200, 0], [200, 100], [100, 0]]}, "open": true}));
}

#[test]
fn a_loft_section_keeps_a_point_repeated_to_match_the_other() {
    untouched(json!({"name": "A", "loft": [
        {"poly": [[0, 0], [100, 0], [100, 100], [0, 100]]}, {"poly": [[0, 0], [100, 0], [50, 80], [50, 80]]}], "z": [0, 200]}));
}
