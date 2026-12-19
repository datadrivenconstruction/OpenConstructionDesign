// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use serde_json::json;

use super::*;

fn table(leg_top: &str, legs: &str) -> Family {
    Family::parse(&format!(
        "family Table\nparam W length type 1.2m\nparam Wood material type \"Oak\"\ntype \"Wide\" W=1800mm\n\
         extrude Top rect(0, 0, W, 0.8m) z(0.72m, 0.75m) mat(Wood)\n\
         extrude Legs rect(0, 0, 50mm, 50mm) z(0, {leg_top}) {legs} mat(Wood)\n"
    ))
    .unwrap()
}

fn spec() -> J {
    json!({
        "size": [1200, 800, 750],
        "parts": {"leg": {"count": 4, "each": [50, 50, 720], "material": "oak"}, "top": {"each": [30, 800, 1200]}},
        "touch": [["leg", "top"]],
        "drives": [{"set": {"W": 1500}, "size": [1500, 800, 750]}]
    })
}

#[test]
fn a_family_as_asked_meets_every_item() {
    let s = check(&table("0.72m", "grid(2, 2, W - 50mm, 750mm)"), &spec());
    assert!(s.misses.is_empty(), "{:?}", s.misses);
    // size 3, floats, crossing, materials, leg 3, top 1, touch 1, drive 3
    assert_eq!((s.met, s.total), (14, 14));
}

#[test]
fn counts_sizes_contact_and_parameters_are_measured() {
    // three legs that stop short of the top and do not follow W
    let s = check(&table("0.7m", "array(3, 575mm, 0, 0)"), &spec());
    let says = |t: &str| s.misses.iter().any(|m| m.contains(t));
    assert!(says("3 leg copies, the request says 4"), "{:?}", s.misses);
    assert!(says("a leg measures 50 x 50 x 700 mm, the request says 50 x 50 x 720 mm"), "{:?}", s.misses);
    assert!(says("the leg does not meet the top"), "{:?}", s.misses);
    assert!(s.share() < 0.8);
    // a word the family has no part for is named with the parts it has
    let s = check(&table("0.72m", ""), &json!({"parts": {"drawer": {"count": 1}}}));
    assert!(s.misses[0].contains("no part is a drawer") && s.misses[0].contains("Legs"), "{:?}", s.misses);
}

#[test]
fn a_word_means_its_parts_whatever_they_are_called() {
    assert!(means("Legs", "leg") && means("FrontLeg", "legs") && means("GlassPanes", "glass"));
    assert!(means("Benches", "bench") && !means("Top", "leg"));
    assert!(means("Shelves", "shelf") && means("Knives", "knife"));
}
