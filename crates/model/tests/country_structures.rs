// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The structural country files: every value names its source, and the program really loads them.

use ddc_model::country_profile::{field, shipped, Val};
use serde_json::Value as J;

const IDS: [&str; 15] =
    ["ar", "at", "au", "ca", "es", "fi", "id", "it", "jp", "nl", "no", "tw", "uk", "us", "vn"];

fn files() -> Vec<(String, J)> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/data/country/structure");
    let mut out: Vec<(String, J)> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| {
            let id = p.file_stem().unwrap().to_string_lossy().into_owned();
            (id, serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap())
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn text<'a>(v: &'a J, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("").trim()
}

#[test]
fn every_structural_value_has_a_source_that_may_ship() {
    let files = files();
    assert_eq!(files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), IDS);
    for (id, f) in &files {
        assert_eq!(text(f, "id"), id);
        for e in f["values"].as_array().unwrap() {
            let at = format!("{id} {} {} {}", e["key"], e["applies"], e["zone"]);
            assert!(!text(e, "clause").is_empty(), "{at}: no clause");
            let s = &f["sources"][text(e, "source")];
            assert_eq!(text(s, "may_ship"), "yes", "{at}");
            for part in ["title", "edition", "url", "licence", "attribution", "read_on"] {
                assert!(!text(s, part).is_empty(), "{at}: source without {part}");
            }
            assert!(text(s, "url").starts_with("https://"), "{at}");
            let known = field(text(e, "key")).unwrap_or_else(|| panic!("{at}: unknown key"));
            assert_eq!(text(e, "unit"), known.unit, "{at}");
        }
        for a in f["ask"].as_array().unwrap() {
            assert!(field(text(a, "key")).is_some(), "{id}: unknown key {}", a["key"]);
            assert!(f["sources"][text(a, "source")].is_object(), "{id}: {}", a["key"]);
        }
    }
}

#[test]
fn every_structural_value_is_in_the_program() {
    for (id, f) in files() {
        for e in f["values"].as_array().unwrap() {
            let key = text(e, "key");
            let got = shipped(&id, field(key).unwrap());
            let same = got.values.iter().any(|v| {
                v.applies == text(e, "applies") && v.zone == text(e, "zone") && v.clause == text(e, "clause")
            });
            assert!(same, "{id} {key} {}", e["applies"]);
        }
    }
}

#[test]
fn known_values_are_found_and_blocked_ones_stay_empty() {
    let one = |id: &str, key: &str, applies: &str, zone: &str| {
        let f = shipped(id, field(key).unwrap());
        f.values.iter().find(|v| v.applies == applies && v.zone == zone).map(|v| v.value.clone())
    };
    assert_eq!(one("es", "load.snow_ground", "", "Madrid"), Some(Val::Num(0.6)));
    assert_eq!(one("jp", "load.live", "dwelling", ""), Some(Val::Num(1.8)));
    assert_eq!(one("tw", "load.live", "dwelling", ""), Some(Val::Num(1.961)));
    for id in ["au", "it", "uk"] {
        let f = shipped(id, field("standard.family").unwrap());
        assert!(f.values.is_empty() && f.rule_not_shipped, "{id}");
    }
}

#[test]
fn units_are_converted_from_the_printed_number() {
    let factor = |unit: &str| match unit {
        "psf" => 0.047_880_258_98,
        "mph" => 0.447_04,
        "in" => 0.025_4,
        "kgf/m2" | "kgf/m" => 0.009_806_65,
        "N/m2" => 0.001,
        "N/m2 per cm" => 0.1,
        _ => 0.0,
    };
    for (id, f) in files() {
        for e in f["values"].as_array().unwrap().iter().filter(|e| e["orig"].is_object()) {
            let (v, o, u) = (e["value"].as_f64().unwrap(), e["orig"]["value"].as_f64().unwrap(), text(&e["orig"], "unit"));
            let want = if u == "1/x" { 1.0 / o } else { o * factor(u) };
            assert!((v - want).abs() <= want * 0.003, "{id} {}: {v} is not {o} {u}", e["key"]);
        }
    }
}
