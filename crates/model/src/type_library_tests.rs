// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use serde_json::json;

use crate::checks::norm_pack::PackSet;
use crate::checks::norm_types::{type_problems, CONFIDENCE, KINDS, PIPE_SYSTEMS};
use crate::type_library::country_library;
use crate::Model;

/// Countries with a shipped library, by region: Africa, Americas, Asia, Europe, Oceania.
const WITH_LIBRARY: [&str; 8] = ["za", "br", "us", "in", "jp", "de", "uk", "au"];

fn bad(extra: serde_json::Value) -> Vec<String> {
    let mut t = json!({"id":"x.door.a","kind":"door","name":"Door","source":"typical-practice","basis":"b",
        "verified":false,"confidence":"low","note":"unchecked","values":{"width":0.9,"height":2.0}});
    for (k, v) in extra.as_object().unwrap() {
        t[k] = v.clone();
    }
    type_problems("x", &[t])
}

#[test]
fn the_good_entry_of_the_tests_is_clean() {
    assert!(bad(json!({})).is_empty());
}

#[test]
fn every_shipped_library_validates_and_covers_every_kind() {
    let set = PackSet::embedded();
    assert!(set.problems.is_empty(), "{:?}", set.problems);
    for c in WITH_LIBRARY {
        let p = set.resolve(c).unwrap_or_else(|e| panic!("{c}: {e}"));
        for k in KINDS {
            assert!(p.types.iter().any(|t| t.kind == k), "{c} has no {k} type");
        }
        for t in &p.types {
            assert!(CONFIDENCE.contains(&t.confidence.as_str()), "{}", t.id);
            assert!(t.id.starts_with(&format!("{c}.")), "{} sits in the pack of {c}", t.id);
            assert!(p.sources.iter().any(|s| s.id == t.source), "{}: source {}", t.id, t.source);
            assert!(!t.verified || !t.clause.is_empty(), "{}: verified without a clause", t.id);
            assert!(t.verified || t.confidence != "high", "{}: unverified but high", t.id);
            assert!(!t.layers.is_empty() || !t.values.is_empty(), "{} has no numbers", t.id);
            if t.kind == "pipe" {
                assert!(PIPE_SYSTEMS.contains(&t.system.as_str()) && !t.designation.is_empty(), "{}", t.id);
            }
        }
    }
}

#[test]
fn pipes_use_the_naming_of_their_country() {
    let sys = |c: &str| -> Vec<String> {
        let mut v: Vec<String> =
            country_library(c).into_iter().filter(|t| t.kind == "pipe").map(|t| t.system).collect();
        v.sort();
        v.dedup();
        v
    };
    assert!(sys("us").contains(&"nps".to_string()));
    assert!(sys("de").contains(&"dn".to_string()));
    assert!(sys("jp").contains(&"jis_a".to_string()));
    assert!(sys("in").contains(&"dn_inch".to_string()));
    let us = country_library("us");
    let two = us.iter().find(|t| t.designation == "NPS 2").unwrap();
    assert!((two.values["od"] - 0.0603).abs() < 1e-6, "NPS 2 is 60.3 mm outside");
    let de = country_library("de");
    let d100 = de.iter().find(|t| t.designation == "DN 100" && t.id.contains("steel")).unwrap();
    assert!((d100.values["od"] - 0.1143).abs() < 1e-6);
}

#[test]
fn bad_entries_are_refused() {
    let has = |v: Vec<String>, w: &str| assert!(v.iter().any(|p| p.contains(w)), "{w} in {v:?}");
    has(bad(json!({"kind":"sofa"})), "kind");
    has(bad(json!({"values":{"width":900.0,"height":2.0}})), "width");
    has(bad(json!({"values":{"width":0.9}})), "`height` is required");
    has(bad(json!({"values":{"width":0.9,"height":2.0,"depth":1.0}})), "not a door size");
    has(bad(json!({"confidence":"high"})), "never high confidence");
    has(bad(json!({"confidence":"certain"})), "confidence");
    has(bad(json!({"verified":true,"confidence":"high"})), "names its clause");
    has(bad(json!({"verified":null})), "`verified`");
    has(bad(json!({"note":""})), "unchecked");
    has(bad(json!({"source":""})), "`source` is required");
    has(bad(json!({"orig":{"width":{"value":36.0,"unit":"in"}}})), "orig");
    has(bad(json!({"verbatim":"text of the clause"})), "never the text");
    has(
        bad(json!({"kind":"wall","values":null,"layers":[{"material":"Brick","thickness":150.0}]})),
        "mm typed as m",
    );
    has(bad(json!({"kind":"wall","values":null,"layers":[]})), "1 to 12 layers");
    has(bad(json!({"kind":"duct","values":{"width":0.3,"height":0.2,"diameter":0.2}})), "round");
    has(bad(json!({"kind":"pipe","values":{"od":0.06}})), "designation");
    let twice = type_problems("x", &[json!({"id":"a","disabled":true}), json!({"id":"a","disabled":true})]);
    assert!(twice.iter().any(|p| p.contains("twice")));
}

#[test]
fn an_unknown_source_refuses_the_pack() {
    let mut files: Vec<(String, String)> = crate::checks::norm_pack::EMBEDDED
        .iter()
        .filter(|(p, _)| p.starts_with("generic/") || p.starts_with("uk/"))
        .map(|(p, t)| (p.to_string(), t.to_string()))
        .collect();
    for f in files.iter_mut().filter(|f| f.0 == "uk/types.json") {
        f.1 = f.1.replacen("\"typical-practice\"", "\"made-up\"", 1);
    }
    let set = PackSet::from_files(&files);
    let e = set.resolve("uk").unwrap_err().to_string();
    assert!(e.contains("made-up"), "{e}");
}

#[test]
fn a_project_in_a_country_offers_that_countrys_types() {
    for c in WITH_LIBRARY {
        let mut m = Model::open(":memory:").unwrap();
        assert!(m.country_types("").unwrap().is_empty(), "no country, no offer");
        m.set_project_country(c).unwrap();
        let all = m.country_types("").unwrap();
        assert!(!all.is_empty(), "{c} offers its types");
        assert!(all.iter().all(|t| t.id.starts_with(&format!("{c}."))), "only {c}");
        let walls = m.country_types("wall").unwrap();
        assert!(!walls.is_empty() && walls.iter().all(|t| t.kind == "wall"));
        for other in WITH_LIBRARY.iter().filter(|o| **o != c) {
            assert!(all.iter().all(|t| !t.id.starts_with(&format!("{other}."))));
        }
    }
}

#[test]
fn a_country_without_a_library_offers_nothing_and_changing_country_changes_the_offer() {
    let mut m = Model::open(":memory:").unwrap();
    m.set_project_country("us").unwrap();
    assert!(m.country_types("pipe").unwrap().iter().any(|t| t.system == "nps"));
    m.set_project_country("de").unwrap();
    assert!(m.country_types("pipe").unwrap().iter().all(|t| t.system != "nps"));
    m.set_project_country("kr").unwrap();
    assert!(m.country_types("").unwrap().is_empty(), "kr has norms but no library yet");
}

#[test]
fn adopting_a_library_type_makes_a_project_type_once() {
    let mut m = Model::open(":memory:").unwrap();
    m.set_project_country("de").unwrap();
    let t = m.country_types("wall").unwrap().remove(0);
    let id = m.adopt_country_type(&t.id).unwrap();
    let layers = m.wall_type_layers_full(id).unwrap();
    assert_eq!(layers.len(), t.layers.len());
    assert!((layers.iter().map(|l| l.thickness).sum::<f64>() - t.total_thickness()).abs() < 1e-9);
    assert_eq!(m.adopt_country_type(&t.id).unwrap(), id, "the same type is reused");
    let slab = m.country_types("slab").unwrap().remove(0);
    m.adopt_country_type(&slab.id).unwrap();
    let roof = m.country_types("roof").unwrap().remove(0);
    m.adopt_country_type(&roof.id).unwrap();
    let door = m.country_types("door").unwrap().remove(0);
    assert!(m.adopt_country_type(&door.id).is_err(), "sizes are read, not adopted");
    assert!(m.adopt_country_type("us.wall.wood-2x6-ext").is_err(), "another country's type");
}

mod pick {
    use crate::type_pick::{pick_type, Pick};

    fn items(n: usize) -> Vec<Pick> {
        (0..n)
            .map(|i| Pick { id: i as i64 + 1, name: format!("T{i:05}"), label: format!("F: T{i:05}") })
            .collect()
    }

    #[test]
    fn exact_in_any_case_then_unique_prefix_then_a_refusal_with_candidates() {
        let v = vec![
            Pick { id: 1, name: "Oak".into(), label: "A: Oak".into() },
            Pick { id: 2, name: "Oakwood".into(), label: "A: Oakwood".into() },
            Pick { id: 3, name: "Pine".into(), label: "A: Pine".into() },
        ];
        assert_eq!(pick_type(&v, " oak ", "x").unwrap(), 1, "the whole name wins over a longer one");
        assert_eq!(pick_type(&v, "OAKW", "x").unwrap(), 2);
        assert_eq!(pick_type(&v, "3", "x").unwrap(), 3);
        let e = pick_type(&v, "o", "x").unwrap_err().to_string();
        assert!(e.contains("ambiguous") && e.contains("A: Oak") && e.contains("A: Oakwood"), "{e}");
        let e = pick_type(&v, "zz", "x").unwrap_err().to_string();
        assert!(e.contains("no type") && e.contains("A: Pine"), "{e}");
        assert!(pick_type(&v, "  ", "x").is_err());
    }

    #[test]
    fn ten_thousand_types_resolve_with_one_pass_and_a_short_message() {
        let v = items(10_000);
        assert_eq!(pick_type(&v, "t09999", "x").unwrap(), 10_000);
        let e = pick_type(&v, "t0", "x").unwrap_err().to_string();
        assert!(e.contains("+9992 more") && e.len() < 400, "{e}");
    }
}
