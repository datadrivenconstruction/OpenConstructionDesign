// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_geom::component::{name, Kind};
use serde_json::{json, Value as J};

use crate::family_compose::prepare;
use crate::{CompSpec, Lod, Model};

/// (width, height, body, connector, type) in one script each, right-to-left ones included.
const SCRIPTS: [[&str; 5]; 6] = [
    ["Breite der Tür", "Höhe", "Blatt 1", "Anschluß unten", "Größe 900"],
    ["Πλάτος πόρτας", "Ύψος", "Φύλλο 1", "Σύνδεση κάτω", "Μέγεθος 900"],
    ["عرض الباب", "الارتفاع", "لوح الباب", "وصلة سفلية", "مقاس 900"],
    ["רוחב הדלת", "גובה", "כנף הדלת", "חיבור תחתון", "מידה 900"],
    ["दरवाजे की चौड़ाई", "ऊँचाई", "पल्ला 1", "नीचे का जोड़", "आकार 900"],
    ["ドアの 幅", "高さ", "扉 板", "下 接続", "サイズ 900"],
];

fn define([w, h, b, c, t]: [&str; 5]) -> J {
    json!({
        "name": format!("{b} {t}"), "category": "generic", "unit": "mm",
        "params": [
            {"name": w, "type": "length", "default": 900},
            {"name": h, "type": "length", "default": 2000},
            {"name": "Half", "type": "length", "formula": format!("[{w}] / 2")}
        ],
        "forms": [{"name": b, "extrude": {"rect": [0, 0, w, 40]}, "z": [0, h], "visible": format!("[{w}] > 100mm"), "color": "#336699"}],
        "connectors": [{"name": c, "kind": "pipe", "side": "outlet", "at": ["Half", 20, 0], "dir": [0, 0, -1], "size": 20}],
        "types": [{"name": t, "values": {w: 800}}],
        "tests": [{w: 1200, h: 2200}]
    })
}

#[test]
fn a_program_defines_a_family_in_any_script() {
    for s in SCRIPTS {
        let p = prepare(&define(s));
        assert!(p.ok(), "{}: {}", s[0], p.problems_text());
        let mut m = Model::open(":memory:").unwrap();
        let (fid, _) = m.define_family_json(&p.def.to_string()).unwrap().unwrap_or_else(|e| panic!("{}: {e}", s[0]));
        let f = m.family(fid).unwrap();
        let shown: Vec<&str> = f.item_names().map(|n| f.label(n)).collect();
        assert_eq!(shown, [s[0], s[1], "Half", s[2], s[3]], "every item keeps the name it was given");
        let ty = &m.comp_types(fid).unwrap()[0];
        assert_eq!(ty.1, s[4]);
        let l = m.add_level("L", 0.0).unwrap();
        let id = m.add_component(&CompSpec::at(l, ty.0, 0.0, 0.0)).unwrap();
        let (_, r, b) = m.component_built(id, Lod::Medium).unwrap();
        assert!((r.num("Half").unwrap() - 0.4).abs() < 1e-9, "{}", s[0]);
        assert_eq!(b.parts[0].color, Some(0x33_66_99));
        // the stored text loads into another project unchanged
        let text = m.family_def(fid).unwrap();
        let mut n = Model::open(":memory:").unwrap();
        let other = n.load_family(&text).unwrap();
        assert_eq!(n.family_def(other).unwrap(), text);
        assert_eq!(n.family(other).unwrap(), f);
    }
}

#[test]
fn a_definition_of_identifiers_is_not_touched() {
    let d = json!({"name": "F", "params": [{"name": "Width", "type": "length", "default": "1m"}],
        "forms": [{"name": "B", "extrude": {"rect": [0, 0, "Width", "1m"]}, "z": [0, "1m"]}],
        "types": [{"name": "T", "values": {"Width": "2m"}}]});
    let mut o = d.as_object().unwrap().clone();
    assert!(crate::family_names::apply(&mut o).is_empty());
    assert_eq!(J::Object(o), d);
}

#[test]
fn conflicts_and_reserved_words_are_refused_at_their_place() {
    let two = json!({"name": "F", "params": [{"name": "Door width", "type": "length", "default": "1m"},
        {"name": "Door-width", "type": "length", "default": "1m"}]});
    let p = prepare(&two);
    let x = p.problems.iter().find(|x| x.path == "/params/1/name").expect("the second one is named");
    assert!(x.msg.contains("'Door-width'") && x.msg.contains("'Door width'"), "{}", x.msg);
    let word = json!({"name": "F", "params": [{"name": "not", "type": "length", "default": "1m"}]});
    let p = prepare(&word);
    assert!(p.problems.iter().any(|x| x.path == "/params/0/name" && x.msg.contains("word of the formulas")), "{}", p.problems_text());
}

#[test]
fn a_nested_family_takes_values_by_its_own_names() {
    let d = json!({
        "name": "Rahmen", "category": "generic", "unit": "mm",
        "params": [{"name": "Breite außen", "type": "length", "default": 1000}],
        "families": [{"name": "Glas", "category": "generic", "unit": "mm",
            "params": [{"name": "Breite innen", "type": "length", "default": 500}],
            "forms": [{"name": "Scheibe", "extrude": {"rect": [0, 0, "Breite innen", 10]}, "z": [0, 1000]}]}],
        "nests": [{"name": "Feld 1", "family": "Glas", "at": [0, 0, 0], "set": {"Breite innen": "[Breite außen] - 100mm"}}]
    });
    let p = prepare(&d);
    assert!(p.ok(), "{}", p.problems_text());
    let mut m = Model::open(":memory:").unwrap();
    let (fid, _) = m.define_family_json(&p.def.to_string()).unwrap().unwrap();
    let f = m.family(fid).unwrap();
    let b = f.build(&f.resolve(&[], &[]).unwrap(), Lod::Medium).unwrap();
    assert!((b.bbox[1].x - b.bbox[0].x - 0.9).abs() < 1e-9, "{:?}", b.bbox);
}

#[test]
fn a_parameter_is_added_renamed_and_set_by_its_shown_name() {
    let mut m = Model::open(":memory:").unwrap();
    let fid = m
        .load_family("family F\nparam W length type 1m\nextrude B rect(0, 0, W, 1m) z(0, 1m)\ntype A W=2m\n")
        .unwrap();
    m.family_set_param(fid, "عرض الباب", Kind::Length, false, "500mm").unwrap();
    m.family_set_label(fid, "W", "Largeur totale").unwrap();
    m.family_set_param(fid, "Moitié", Kind::Length, false, "= [Largeur totale] / 2 + [عرض الباب]").unwrap();
    let f = m.family(fid).unwrap();
    let ids: Vec<&str> = f.params.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(ids, ["W", &name::ident("عرض الباب").unwrap(), "Moitié"]);
    assert_eq!(f.label("W"), "Largeur totale");
    let ty = m.comp_types(fid).unwrap()[0].0;
    let r = f.resolve(&m.comp_type_values(ty).unwrap(), &[]).unwrap();
    assert!((r.num("Moitié").unwrap() - 1.5).abs() < 1e-9);
    // a value written under the shown name lands on the parameter
    let v = f.assignments("Largeur totale=3m").unwrap();
    assert_eq!(v[0].0, "W");
    let e = m.family_set_label(fid, "Moitié", "Largeur totale").unwrap_err().to_string();
    assert!(e.contains("already means W"), "{e}");
    m.undo().unwrap();
    assert!(m.family(fid).unwrap().param("Moitié").is_none(), "one step per edit");
}
