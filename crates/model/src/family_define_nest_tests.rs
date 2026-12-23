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
fn groups_and_copy_numbers_come_through_the_definition() {
    let p = prepare(&json!({
        "name": "Swing", "category": "generic", "unit": "mm",
        "params": [{"name": "Open", "type": "angle", "unit": "deg", "default": 30}, {"name": "N", "type": "number", "default": 3}],
        "parts": [{"use": "box", "name": "Post", "at": [0, 0, 0], "w": 50, "d": 50, "h": 900}],
        "forms": [{"name": "Panel", "extrude": {"rect": [0, 0, 800, 40]}, "z": [0, 2000]},
                  {"name": "Bar", "extrude": {"rect": [0, -20, 800, 0]}, "z": [0, 20], "pattern": "each(n, N) move(0, 0, 100mm + n * 300mm)"}],
        "symbols": [{"name": "Sweep", "arc": [0, 0, 800, 0, 90]}],
        "groups": [{"name": "Leaf", "parts": ["Panel", "Bar", "Sweep", "Post"], "pattern": ["turn(open, 0, 0)", "mirror(x, -900)"]}]
    }));
    assert!(p.ok(), "{}", p.problems_text());
    assert_eq!(p.def["groups"][0]["pattern"], json!(["turn(Open, 0, 0)", "mirror(x, -900mm)"]), "{:?}", p.repairs);
    let d = crate::family_define::family_def_from_json(&p.def.to_string()).unwrap();
    let f = ddc_geom::component::Family::parse(&d.to_text().unwrap()).unwrap();
    let b = f.build(&f.resolve(&[], &[]).unwrap(), ddc_geom::component::Lod::Medium).unwrap();
    assert_eq!(b.parts.iter().filter(|p| p.name == "Bar").count(), 6);
    // the bar corner (800, -20) turned by 30deg, its image across x = -900
    let corner = 0.8 * 30f64.to_radians().cos() + 0.02 * 30f64.to_radians().sin();
    assert!((b.bbox[0].x + 1.8 + corner).abs() < 1e-6, "{:?}", b.bbox);
}

#[test]
fn a_part_set_aside_does_not_blame_its_group() {
    let p = prepare(&json!({
        "name": "Bad", "category": "generic", "unit": "mm",
        "forms": [{"name": "A", "extrude": {"rect": [0, 0, 800, 40]}, "z": [0, 0]},
                  {"name": "B", "extrude": {"rect": [0, 0, 800, 40]}, "z": [0, 10]}],
        "groups": [{"name": "G", "parts": ["A", "B"], "pattern": "move(0, 0, 10)"}, {"name": "H", "parts": ["Gone"], "pattern": "move(0, 0, 10)"}]
    }));
    let paths: Vec<&str> = p.problems.iter().map(|x| x.path.as_str()).collect();
    assert_eq!(paths.len(), 2, "{}", p.problems_text());
    assert!(paths[0].starts_with("/forms/0") || paths[1].starts_with("/forms/0"), "{paths:?}");
    assert!(p.problems_text().contains("no body, nested part, connector, symbol or group Gone"), "{}", p.problems_text());
}

#[test]
fn arcs_and_repeated_points_come_through_the_definition() {
    let p = prepare(&json!({
        "name": "Lines", "category": "generic", "unit": "mm",
        "params": [{"name": "N", "type": "number", "default": 4}],
        "forms": [{"name": "Arch", "extrude": {"poly": [[500, 0], {"arc": [180, 0, 0]}]}, "dir": "y", "z": [0, 100]},
                  {"name": "Steps", "extrude": {"poly": [[0, 0], {"each": ["n", "n_total", ["n * 300mm", "(n + 1) * 180mm"], ["(n + 1) * 300mm", "(n + 1) * 180mm"]]}, [1200, 0]]},
                   "dir": "y", "z": [200, 1200]},
                  {"name": "Nut", "extrude": {"ngon": [0, 2000, 24, 6]}, "z": [0, 10]},
                  {"name": "Coil", "sweep": {"circle": [0, 0, 5]}, "path": [[100, 0, 0], {"arc": [720, 0, 0, 200]}, {"corner": [100, 300, 200, 50]}, [300, 300, 200]]}],
        "symbols": [{"name": "Rim", "loop": [{"smooth": [[0, 0], [100, 0], [100, 100]]}]}]
    }).to_string().replace("n_total", "N").parse::<serde_json::Value>().unwrap());
    assert!(p.ok(), "{}", p.problems_text());
    assert_eq!(p.def["forms"][0]["extrude"]["poly"][1]["arc"][0], json!("180deg"), "{:?}", p.repairs);
    assert_eq!(p.def["forms"][2]["extrude"]["ngon"][3], json!(6));
    let d = crate::family_define::family_def_from_json(&p.def.to_string()).unwrap();
    let f = ddc_geom::component::Family::parse(&d.to_text().unwrap()).unwrap();
    let b = f.build(&f.resolve(&[], &[]).unwrap(), Lod::Medium).unwrap();
    let vol = |n: &str| b.parts.iter().find(|p| p.name == n).unwrap().volume;
    assert!((vol("Arch") - std::f64::consts::PI * 0.125 * 0.1).abs() < 1e-9);
    assert!((vol("Steps") - 0.3 * 0.18 * 10.0).abs() < 1e-9);
    let bad = p.def.to_string().replace("\"corner\"", "\"round\"");
    let r = crate::family_define::family_def_from_json(&bad).unwrap_err();
    assert!(r.path == "/forms/3/path/2" && r.msg.contains("between points stand"), "{r:?}");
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

#[test]
fn a_cut_names_parts_forms_and_groups() {
    let def = |cuts: serde_json::Value| {
        json!({
            "name": "Crate", "category": "generic", "unit": "mm",
            "forms": [
                {"name": "Base", "extrude": {"rect": [0, 0, 400, 300]}, "z": [0, 20]},
                {"name": "Lid", "extrude": {"rect": [0, 0, 400, 300]}, "z": [200, 220]},
                {"name": "Hole", "extrude": {"circle": [200, 150, 40]}, "z": [-10, 230], "void": true, "cuts": cuts}
            ]
        })
    };
    let volume = |cuts: serde_json::Value| {
        let p = prepare(&def(cuts));
        assert!(p.ok(), "{}", p.problems_text());
        let d = crate::family_define::family_def_from_json(&p.def.to_string()).unwrap();
        let f = ddc_geom::component::Family::parse(&d.to_text().unwrap()).unwrap();
        f.build(&f.resolve(&[], &[]).unwrap(), ddc_geom::component::Lod::Fine).unwrap().volume
    };
    let (plate, hole) = (0.4 * 0.3 * 0.02, std::f64::consts::PI * 0.04 * 0.04 * 0.02);
    assert!((volume(json!(["Lid"])) / (2.0 * plate - hole) - 1.0).abs() < 2e-3);
    assert!((volume(json!("all")) / (2.0 * plate - 2.0 * hole) - 1.0).abs() < 2e-3);
}

#[test]
fn bare_numbers_along_a_path_take_their_units() {
    let p = prepare(&json!({
        "name": "Rail", "category": "generic", "unit": "mm",
        "forms": [{"name": "Post", "extrude": {"circle": [0, 0, 10]}, "z": [0, 900], "pattern": "along(5, 1000, 0, 0, arc(90, 0, 0, z, 500), 0, 3000, 500)"}]
    }));
    assert!(p.ok(), "{}", p.problems_text());
    let text = p.def["forms"][0]["pattern"].as_str().unwrap().replace(' ', "");
    assert_eq!(text, "along(5,1000mm,0,0,arc(90deg,0,0,z,500mm),0,3000mm,500mm)");
}

#[test]
fn a_thread_reads_the_same_from_json_and_from_text() {
    let built = |text: &str| {
        let f = ddc_geom::component::Family::parse(text).unwrap_or_else(|e| panic!("{e}\n{text}"));
        f.build(&f.resolve(&[], &[]).unwrap(), Lod::Fine).unwrap_or_else(|e| panic!("{e}\n{text}"))
    };
    let of = |form: serde_json::Value| {
        prepare(&json!({
            "name": "Turned", "category": "generic", "unit": "mm",
            "params": [{"name": "D", "type": "length", "default": 10}, {"name": "Root", "type": "length", "formula": "D / 2 - 1mm"},
                       {"name": "P", "type": "length", "default": 2}, {"name": "L", "type": "length", "default": 24}],
            "forms": [form]
        }))
    };
    let outline = json!({"poly": [["Root", 0], ["D / 2", "0.44 * P"], ["D / 2", "0.56 * P"], ["Root", "P"]]});
    let head = "family Turned\nparam D length type 10mm\nparam Root length type = D / 2 - 1mm\nparam P length type 2mm\nparam L length type 24mm\n";
    let line = "sweep Shank poly(Root, 0, D / 2, 0.44 * P, D / 2, 0.56 * P, Root, P)";
    for (more, clauses) in [
        (json!({"helix": "P", "z": [0, "L"], "core": "Root"}), "helix(P) z(0, L) core(Root)"),
        (
            json!({"helix": 2, "z": [0, 24], "core": 4, "starts": 2, "left": true, "taper": "1/16", "runout": [2, 3], "clear": 0.05, "dir": "x", "axis": [5, 6]}),
            "helix(P) z(0, L) core(Root) starts(2) left taper(1/16) runout(2mm, 3mm) clear(0.05mm) dir(x) axis(5mm, 6mm)",
        ),
    ] {
        let mut form = json!({"name": "Shank", "sweep": outline.clone()});
        form.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let p = of(form);
        assert!(p.ok(), "{}", p.problems_text());
        let d = crate::family_define::family_def_from_json(&p.def.to_string()).unwrap();
        let (a, b) = (built(&d.to_text().unwrap()), built(&format!("{head}{line} {clauses}\n")));
        assert_eq!(a.mesh.triangles, b.mesh.triangles, "{clauses}");
        assert!(a.mesh.positions.iter().zip(&b.mesh.positions).all(|(p, q)| (*p - *q).len() < 1e-12), "{clauses}");
        assert!((a.volume / b.volume - 1.0).abs() < 1e-12 && a.volume > 1e-6, "{clauses}: {}", a.volume);
    }
    // what does not go together is refused at its key
    let refused = |form: serde_json::Value| {
        let e = crate::family_define::family_def_from_json(&json!({"name": "T", "category": "generic", "forms": [form]}).to_string()).unwrap_err();
        (e.path, e.msg)
    };
    let (path, msg) = refused(json!({"name": "A", "sweep": outline.clone(), "path": [["0", "0", "0"], ["0", "0", "1m"]], "core": "4mm"}));
    assert!(path == "/forms/0/core" && msg.contains("add \"helix\""), "{path} {msg}");
    let (path, msg) = refused(json!({"name": "A", "sweep": outline.clone(), "helix": "2mm"}));
    assert!(path == "/forms/0/z" && msg.contains("[from, to]"), "{path} {msg}");
    let (path, msg) = refused(json!({"name": "A", "sweep": outline, "pitch": "2mm", "z": ["0", "1m"]}));
    assert!(path == "/forms/0/pitch" && msg.contains("\"helix\": pitch"), "{path} {msg}");
}
