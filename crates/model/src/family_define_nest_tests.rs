// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use ddc_geom::component::Lod;
use serde_json::json;

use crate::family_compose::prepare;

/// A table whose four legs are a nested family with two types, chosen by a familytype parameter.
const TABLE: &str = r#"{"name": "NestTable", "category": "furniture",
  "params": [
    {"name": "Width", "type": "length", "unit": "mm", "default": 1200},
    {"name": "Depth", "type": "length", "unit": "mm", "default": 700},
    {"name": "Height", "type": "length", "unit": "mm", "default": 740},
    {"name": "LegKind", "type": "familytype", "default": "Leg:Round"}],
  "forms": [{"name": "Board", "extrude": {"rect": ["0mm", "0mm", "Width", "Depth"]}, "z": ["Height - 30mm", "Height"]}],
  "families": [{"name": "Leg", "category": "furniture",
    "params": [{"name": "H", "type": "length", "unit": "mm", "default": 500},
               {"name": "S", "type": "length", "unit": "mm", "default": 50}],
    "forms": [{"name": "Post", "extrude": {"rect": ["0mm", "0mm", "S", "S"]}, "z": ["0mm", "H"]}],
    "types": [{"name": "Round", "values": {"S": 40}}, {"name": "Square", "values": {"S": 60}}]}],
  "nests": [
    {"name": "LegA", "of": "LegKind", "at": ["0mm", "0mm", "0mm"], "set": {"H": "Height - 30mm"}},
    {"name": "LegB", "of": "LegKind", "at": ["Width - 60mm", "0mm", "0mm"], "set": {"H": "Height - 30mm"}},
    {"name": "LegC", "of": "LegKind", "at": ["0mm", "Depth - 60mm", "0mm"], "rot": "0deg", "set": {"H": "Height - 30mm"}},
    {"name": "LegD", "family": "Leg", "type": "Round", "at": ["Width - 60mm", "Depth - 60mm", "0mm"], "set": {"H": "Height - 30mm"}}],
  "types": [{"name": "RoundLegs", "values": {"LegKind": "Leg:Round"}},
            {"name": "SquareLegs", "values": {"LegKind": "Leg:Square"}}]}"#;

#[test]
fn json_nested_family_is_placed_and_swapped_by_its_type_parameter() {
    let d = family_def_from_json(TABLE).unwrap();
    let text = d.to_text().unwrap();
    for want in [
        "param LegKind familytype type \"Leg:Round\"",
        "nest LegA of(LegKind) at(0mm, 0mm, 0mm) set(H = Height - 30mm)",
        "nest LegC of(LegKind) at(0mm, Depth - 60mm, 0mm) rot(0deg) set(H = Height - 30mm)",
        "nest LegD Leg type(\"Round\") at(Width - 60mm, Depth - 60mm, 0mm) set(H = Height - 30mm)",
        "begin\nfamily Leg\n",
        "type \"Square\" S=60mm\nend\n",
    ] {
        assert!(text.contains(want), "{want}\n{text}");
    }
    // only the parent is a draft
    assert_eq!(text.matches("status draft").count(), 1, "{text}");
    let mut m = Model::open(":memory:").unwrap();
    let (id, _) = m.define_family_json(TABLE).unwrap().unwrap();
    let f = Family::parse(&m.family_def(id).unwrap()).unwrap();
    assert_eq!(f.ext.children.len(), 1);
    let build = |ty: &str| {
        let t = f.family_type(ty).unwrap();
        f.build(&f.resolve(&t.values, &[]).unwrap(), Lod::Medium).unwrap()
    };
    let (round, square) = (build("RoundLegs"), build("SquareLegs"));
    assert_eq!(round.parts.iter().filter(|p| p.name.ends_with("/Post")).count(), 4);
    let board = 1.2 * 0.7 * 0.03;
    // LegD is fixed to Round; the other three follow LegKind
    assert!((round.volume - board - 4.0 * 0.04 * 0.04 * 0.71).abs() < 1e-9, "{}", round.volume);
    let want = board + 3.0 * 0.06 * 0.06 * 0.71 + 0.04 * 0.04 * 0.71;
    assert!((square.volume - want).abs() < 1e-9, "{}", square.volume);
}

#[test]
fn json_nested_refusals_point_inside_the_nested_family() {
    let bad = TABLE.replace(r#""z": ["0mm", "H"]"#, r#""z": ["0mm", "Hx"]"#);
    let mut m = Model::open(":memory:").unwrap();
    let r = m.define_family_json(&bad).unwrap().unwrap_err();
    assert_eq!(r.path, "/families/0/forms/0", "{r}");
    let bad = TABLE.replace(r#"{"name": "S", "type": "length","#, r#"{"name": "S","#);
    assert_eq!(family_def_from_json(&bad).unwrap_err().path, "/families/0/params/1/type");
    let bad = TABLE.replace(r#""at": ["0mm", "0mm", "0mm"]"#, r#""at": ["0mm", "0mm"]"#);
    assert_eq!(family_def_from_json(&bad).unwrap_err().path, "/nests/0/at");
    let bad = TABLE.replace(r#""of": "LegKind", "at": ["0mm", "0mm", "0mm"]"#, r#""of": "LegKind", "type": "Round", "at": ["0mm", "0mm", "0mm"]"#);
    assert_eq!(family_def_from_json(&bad).unwrap_err().path, "/nests/0/type");
    let bad = TABLE.replace(r#""family": "Leg", "type": "Round""#, r#""family": "Leg", "type": "Hex""#);
    let r = m.define_family_json(&bad).unwrap().unwrap_err();
    assert_eq!(r.path, "/nests/3", "{r}");
    assert!(m.families().unwrap().is_empty());
}

#[test]
fn compose_gives_a_nested_family_the_parent_unit() {
    let src = json!({"name": "MmTable", "unit": "mm", "category": "furniture",
        "params": [{"name": "Width", "type": "length", "default": 1200},
                   {"name": "Depth", "type": "length", "default": 700},
                   {"name": "LegKind", "type": "familytype", "default": "Leg:Round"}],
        "forms": [{"name": "Board", "extrude": {"rect": [0, 0, "Width", "Depth"]}, "z": [710, 740]}],
        "families": [{"name": "Leg",
            "params": [{"name": "H", "type": "length", "default": 500},
                       {"name": "S", "type": "length", "default": 50}],
            "forms": [{"name": "Post", "extrude": {"rect": [0, 0, "S", "S"]}, "z": [0, "H"]}],
            "types": [{"name": "Round", "values": {"S": 40}}, {"name": "Square", "values": {"S": 60}}]}],
        "nests": [{"name": "LegA", "family": "Leg", "type": "Round", "at": [0, 0, 0], "set": {"H": 710}},
                  {"name": "LegB", "of": "legkind", "at": [1200, 700, 0], "rot": 180, "set": {"H": 710}}]});
    let p = prepare(&src);
    assert!(p.ok(), "{}", p.problems_text());
    assert_eq!(p.def["families"][0]["params"][0]["unit"], json!("mm"));
    assert_eq!(p.def["families"][0]["forms"][0]["extrude"]["rect"][2], json!("S"));
    assert_eq!(p.def["nests"][1]["at"], json!(["1200mm", "700mm", 0]));
    assert_eq!(p.def["nests"][1]["rot"], json!("180deg"));
    assert_eq!(p.def["nests"][0]["set"]["H"], json!("710mm"));
    assert_eq!(p.def["nests"][1]["of"], json!("LegKind"), "letter case is fixed in nests");
    let mut m = Model::open(":memory:").unwrap();
    let (id, _) = m.define_family_json(&p.def.to_string()).unwrap().unwrap();
    let f = Family::parse(&m.family_def(id).unwrap()).unwrap();
    let b = f.build(&f.resolve(&[], &[]).unwrap(), Lod::Medium).unwrap();
    let want = 1.2 * 0.7 * 0.03 + 2.0 * 0.04 * 0.04 * 0.71;
    assert!((b.volume - want).abs() < 1e-9, "{}", b.volume);
    // a problem inside the nested family is reported at its path
    let mut bad = src.clone();
    bad["families"][0]["forms"][0]["z"][1] = json!("Hx");
    let p = prepare(&bad);
    assert!(p.problems.iter().any(|x| x.path == "/families/0/forms/0"), "{}", p.problems_text());
}

#[test]
fn bare_numbers_of_a_turn_take_their_units() {
    let p = prepare(&json!({
        "name": "Flap", "category": "generic", "unit": "mm",
        "forms": [{"name": "Lid", "extrude": {"rect": [0, 0, 400, 300]}, "z": [100, 110], "turn": [35, 20, 100, "x"]}]
    }));
    assert!(p.ok(), "{}", p.problems_text());
    assert_eq!(p.def["forms"][0]["turn"], json!(["35deg", "20mm", "100mm", "x"]));
}
