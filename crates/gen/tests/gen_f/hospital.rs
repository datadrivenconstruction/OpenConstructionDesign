// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The hospital wing as briefs ask for it: a long wing of seven storeys, U and courtyard forms,
//! the brief's own ground floor rooms and a concrete frame.

use ddc_gen::project::brief::check;
use ddc_gen::project::{build_project, check_project, merge_patch, parse_spec, GProject, ProjectSpec};
use serde_json::{json, Value as J};

fn hospital(extra: J) -> J {
    let mut v = json!({"typology": "hospital_wing"});
    merge_patch(&mut v, &extra);
    v
}

fn build(v: &J) -> (ProjectSpec, GProject, Vec<String>) {
    let s = parse_spec(v).unwrap_or_else(|e| panic!("{v}: {e}"));
    let p = build_project(&s).unwrap_or_else(|e| panic!("{v}: {e}"));
    let g = check_project(&s, &p);
    assert!(g.passed(), "{v}: {:?}", g.failures);
    (s, p, g.warnings)
}

fn names(p: &GProject) -> Vec<String> {
    p.storeys.iter().flat_map(|s| s.layout.rooms.iter().map(|r| r.name.clone())).collect()
}

#[test]
fn a_seven_storey_wing_is_reported_as_the_hospital_it_is() {
    let (s, p, _) = build(&hospital(json!({"floors": 7, "footprint": {"width": 96, "depth": 22}})));
    assert_eq!(p.storeys.len(), 7);
    let all = names(&p);
    for n in ["Operating theatre", "Patient room", "Intensive care room"] {
        assert!(all.iter().any(|x| x == n), "{n} in {all:?}");
    }
    let r = check(&s, &p).report;
    assert_eq!(r["typology"]["asked"], "hospital_wing", "{}", r["typology"]);
    assert_eq!(r["typology"]["built_as"], "hospital_wing", "{}", r["typology"]);
    assert_eq!(r["typology"]["base"], "office", "{}", r["typology"]);
    assert!(!s.notes.iter().any(|n| n.starts_with("approximated")), "{:?}", s.notes);
    // a template without a model of its own stays an approximation of its base
    let c = parse_spec(&json!({"typology": "clinic", "floors": 3})).unwrap();
    assert!(c.notes[0].starts_with("approximated"), "{:?}", c.notes);
}

#[test]
fn a_concrete_hospital_wing_stands_on_a_column_frame() {
    for structure in [json!("concrete"), J::Null] {
        let v = hospital(json!({"floors": 7, "footprint": {"width": 96, "depth": 22}, "design": {"structure": structure}}));
        let (_, p, _) = build(&v);
        for (k, st) in p.storeys.iter().enumerate() {
            // a 96 m wing on its grid: well over two rows of columns along its length
            assert!(st.layout.columns.len() >= 30, "{v}: storey {k} has {} columns", st.layout.columns.len());
        }
    }
    // bearing masonry walls carry a wing of the usual depth without columns
    let s = parse_spec(&hospital(json!({"design": {"structure": "masonry"}}))).unwrap();
    let p = build_project(&s).unwrap();
    assert!(p.storeys.iter().all(|st| st.layout.columns.is_empty()));
}

#[test]
fn the_briefs_own_ground_rooms_stand_for_the_typologys() {
    let v = hospital(json!({"floors": 4, "ground_rooms": [
        {"name": "Entrance lobby", "kind": "lobby", "area": 80, "count": 1},
        {"name": "Outpatient consulting room", "kind": "office", "area": 16, "count": 6},
        {"name": "Emergency bay", "kind": "ward", "area": 20, "count": 4},
        {"name": "X-ray room", "kind": "lab", "area": 36, "count": 1},
        {"name": "Operating room", "kind": "technical", "area": 48, "count": 1},
        {"name": "Staff room", "kind": "staff", "area": 20, "count": 1},
        {"name": "Toilet", "kind": "wc", "area": 5, "count": 2}]}));
    let (s, p, warnings) = build(&v);
    let ground: Vec<String> = p.storeys[0].layout.rooms.iter().map(|r| r.name.clone()).collect();
    for n in ["Entrance lobby", "Outpatient consulting room", "Emergency bay"] {
        assert!(ground.iter().any(|x| x == n), "{n} in {ground:?}");
    }
    assert!(!ground.iter().any(|x| x == "Reception hall"), "{ground:?}");
    // the one ground space no room of the brief stands for is named, not failed
    assert!(warnings.iter().any(|w| w.contains("'Pharmacy store'")), "{warnings:?}");
    assert!(!warnings.iter().any(|w| w.contains("'Reception hall'") || w.contains("'Consulting room'")), "{warnings:?}");
    assert_eq!(check(&s, &p).report["typology"]["built_as"], "hospital_wing");
    // a typology room the brief names and does not get is still a failure
    let s = parse_spec(&hospital(json!({}))).unwrap();
    let mut p = build_project(&s).unwrap();
    for st in &mut p.storeys {
        for r in &mut st.layout.rooms {
            if r.name == "Operating theatre" {
                r.name = "Store".into();
            }
        }
    }
    let g = check_project(&s, &p);
    assert!(g.failures.iter().any(|f| f.contains("no 'Operating theatre' built")), "{:?}", g.failures);
}

#[test]
fn u_and_courtyard_hospitals_share_the_programme_between_their_wings() {
    let briefs = [
        ("u", 3, json!({})),
        ("u", 3, json!({"floors": 7})),
        ("courtyard", 4, json!({})),
        ("courtyard", 4, json!({"floors": 5, "footprint": {"width": 60, "depth": 22}})),
    ];
    for (massing, wings, extra) in briefs {
        let mut v = hospital(json!({"design": {"massing": massing}}));
        merge_patch(&mut v, &extra);
        let (s, p, _) = build(&v);
        assert_eq!(p.copies, wings, "{v}");
        let shared = p.metrics.iter().find(|m| m.0 == "program_shared").map(|m| m.1);
        assert_eq!(shared, Some(f64::from(wings)), "{v}");
        // the wings together hold at least the rooms the typology asks of one storey
        let count = |k: usize, n: &str| p.storeys[k].layout.rooms.iter().filter(|r| r.name == n).count();
        assert!(count(0, "Operating theatre") >= 2, "{v}");
        assert!(count(0, "Consulting room") >= 8, "{v}");
        assert!(count(1, "Patient room") >= 14, "{v}");
        assert_eq!(check(&s, &p).report["typology"]["built_as"], "hospital_wing", "{v}");
    }
}
