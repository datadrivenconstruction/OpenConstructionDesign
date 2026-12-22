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

#[test]
fn a_part_said_to_lie_inside_another_is_no_overlap_and_still_counts() {
    let post = |inside: &str| {
        Family::parse(&format!(
            "family Post\nparam Concrete material type \"Concrete\"\nparam Steel material type \"Steel\"\n\
             extrude Column rect(0, 0, 300mm, 300mm) z(0, 3m) mat(Concrete)\n\
             extrude Bars circle(50mm, 50mm, 8mm) z(50mm, 2.95m) grid(2, 2, 200mm, 200mm) mat(Steel){inside}\n"
        ))
        .unwrap()
    };
    let spec = json!({"parts": {"bar": {"count": 4}}});
    let hidden = check(&post(""), &spec);
    assert!(hidden.misses.iter().any(|m| m.contains("lies wholly inside Column") && m.contains("inside: Column")), "{:?}", hidden.misses);
    let meant = check(&post(" inside(Column)"), &spec);
    assert!(meant.misses.is_empty(), "{:?}", meant.misses);
    // the bars are drawn and counted
    let f = post(" inside(Column)");
    let b = f.build(&f.resolve(&[], &[]).unwrap(), Lod::Medium).unwrap();
    assert_eq!(b.parts.iter().filter(|p| p.name == "Bars").count(), 4);
    let bars = 4.0 * std::f64::consts::PI * 0.008 * 0.008 * 2.9;
    assert!((b.volume - (0.09 * 3.0 + bars)).abs() < 1e-4, "{}", b.volume);
    // a name that is no body is refused with the bodies there are
    let e = Family::parse("family P\nextrude A rect(0, 0, 1m, 1m) z(0, 1m)\nextrude B rect(0, 0, 1m, 1m) z(0, 1m) inside(C)\n")
        .map_err(|e| e.to_string())
        .and_then(|f| f.build(&f.resolve(&[], &[]).map_err(|e| e.to_string())?, Lod::Medium).map(|_| ()).map_err(|e| e.to_string()));
    assert!(e.as_ref().is_err_and(|m| m.contains("inside: no body C to lie in; the bodies are A")), "{e:?}");
}

const CABINET: &str = "family Cabinet\nparam Open angle type 0deg\nparam HasShelf bool type true\nparam Boards int type 2\n\
    param Finish text type \"plain\"\nparam Wood material type \"Oak\"\nparam Kind familytype type \"Knob:Small\"\n\
    extrude Case rect(0, 0, 1m, 0.4m) z(0, 0.5m) mat(Wood)\n\
    extrude Flap rect(0, -20mm, 1m, 0) z(0, 100mm + 1m * sin(Open)) mat(Wood)\n\
    extrude Shelf rect(0, 0.4m, 1m, 0.6m) z(0.1m, 0.12m) array(Boards, 0, 0, 0.2m) mat(Wood)\nvisible Shelf HasShelf\n\
    nest K of(Kind) at(0.5m, 0.2m, 0.5m)\n\
    begin\nfamily Knob\nparam S length type 20mm\nextrude Ball rect(0, 0, S, S) z(0, S) mat(\"Steel\")\n\
    type \"Small\" S=20mm\ntype \"Large\" S=60mm\nend\n";

fn cabinet(spec: J) -> Score {
    check(&Family::parse(CABINET).unwrap_or_else(|e| panic!("{e}")), &spec)
}

#[test]
fn a_set_value_is_read_by_the_kind_of_its_parameter() {
    let open = |v: J| cabinet(json!({"drives": [{"set": {"Open": v}, "size": [null, null, 1100]}]}));
    for v in [json!(90), json!("90deg")] {
        let s = open(v);
        assert_eq!((s.misses.clone(), s.total), (vec![], 4), "{s:?}");
    }
    assert!(open(json!(30)).misses[0].contains("along z is 600 mm"));
    assert!(open(json!(true)).misses[0].contains("set Open: a number in degrees"));
    let s = cabinet(json!({"drives": [
        {"set": {"Boards": 1}, "parts": {"shelf": {"count": 1, "each": [20, 200, 1000]}}},
        {"set": {"Wood": "Walnut"}, "parts": {"shelf": {"material": "walnut"}, "case": {"material": "walnut"}}},
        {"set": {"Kind": "Knob:Large"}, "parts": {"ball": {"each": [60, 60, 60], "material": "steel"}}},
        {"set": {"Finish": "matt"}, "size": [1000, null, null]}
    ]}));
    assert!(s.misses.is_empty(), "{:?}", s.misses);
    assert!(cabinet(json!({"drives": [{"set": {"Boards": 1.5}, "size": [1000, null, null]}]})).misses[0].contains("a whole number"));
    assert!(cabinet(json!({"drives": [{"set": {"Kind": "Knob:Huge"}, "size": [1000, null, null]}]})).misses[0].contains("Huge"));
}

#[test]
fn a_switch_is_measured_by_the_parts_it_takes_away() {
    let shelf = |on: bool, p: J| cabinet(json!({"drives": [{"set": {"HasShelf": on}, "parts": {"shelf": p}}]}));
    for p in [json!({"count": 0}), json!({"absent": true})] {
        let s = shelf(false, p.clone());
        assert!(s.misses.is_empty() && s.total == 4, "{s:?}");
        let s = shelf(true, p);
        assert_eq!(s.misses, ["with HasShelf = true: 2 shelf copies, the request says none"]);
    }
    assert!(shelf(false, json!({"count": 2})).misses[0].starts_with("with HasShelf = false: no part is a shelf"));
}

#[test]
fn what_is_not_read_is_a_miss_with_its_path() {
    let s = cabinet(json!({"sizes": [1, 2, 3], "size": [1000, 2], "touch": [["case"]],
        "parts": {"case": {"colour": "red", "count": "one", "side": "top"}},
        "drives": [{"set": {"Boards": 1}, "weight": 5}, {"parts": {}}]}));
    let says = |t: &str| s.misses.iter().any(|m| m.starts_with(t));
    for t in ["sizes: unknown", "size: 3 numbers", "touch[0]: two words", "parts.case.colour: unknown", "parts.case.count: a whole number",
        "parts.case.side: +x", "drives[0].weight: unknown", "drives[0].size or parts: ", "drives[1].set: "] {
        assert!(says(t), "{t}: {:?}", s.misses);
    }
    assert_eq!((s.met, s.misses.len()), (3, 9), "{:?}", s.misses);
}
