// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;

fn of(src: &str) -> Facts {
    facts(&Family::parse(src).unwrap_or_else(|e| panic!("{e}")))
}

fn says(f: &Facts, what: &str) -> bool {
    f.check.iter().any(|c| c.contains(what))
}

#[test]
fn a_sound_table_has_its_sizes_and_nothing_to_check() {
    let f = of("family Table\ncategory furniture\nparam W length type 1.2m\nparam H length type 0.7m\n\
        type \"Small\" W=1m\ntype \"Large\" W=2m\n\
        extrude Top rect(0, 0, W, 0.6m) z(H, H + 30mm)\n\
        extrude Leg rect(0, 0, 50mm, 50mm) z(0, H) grid(2, 2, W - 50mm, 550mm)\n");
    assert_eq!(f.check, Vec::<String>::new());
    assert_eq!(f.types.len(), 2);
    let top = &f.types[1].parts[0];
    assert_eq!((top.name.as_str(), top.copies), ("Top", 1));
    assert!((top.bx[1][0] - 2.0).abs() < 1e-9 && (top.volume - 2.0 * 0.6 * 0.03).abs() < 1e-9, "{top:?}");
    assert_eq!(f.types[0].parts[1].copies, 4);
    assert!(f.side.contains("the floor is z = 0"), "{}", f.side);
}

#[test]
fn a_stop_keeps_what_was_measured_and_names_the_rest() {
    use crate::cancel::{checks, scope, trip_at, Token};
    let f = Family::parse(
        "family Sieve\nparam W length type 1m\nparam Idle length type 1m\ntype \"A\" W=1m\ntype \"B\" W=1.2m\ntype \"C\" W=1.4m\n\
        extrude Plate rect(0, 0, W, 0.5m) z(0, 5mm)\nextrude Holes void circle(50mm, 50mm, 10mm) z(0, 5mm) grid(10, 4, 90mm, 90mm)\n",
    )
    .unwrap();
    let n = checks();
    let all = scope(&Token::new(), || facts(&f));
    let total = checks() - n;
    assert!(all.skipped.is_empty() && all.types.len() == 3 && says(&all, "Idle"), "{all:?}");
    let mut seen = vec![];
    for k in 0..6 {
        trip_at(Some(checks() + 1 + total * k / 6));
        let some = scope(&Token::new(), || facts(&f));
        trip_at(None);
        assert!(!some.skipped.is_empty(), "stop {k} is told");
        assert_eq!(some.types, all.types[..some.types.len()], "stop {k}: a half cut body is not a measure");
        assert!(some.check.iter().all(|c| all.check.contains(c)), "stop {k}: {:?}", some.check);
        assert_eq!(some.types_more, 0);
        seen.push(some.types.len());
    }
    assert_eq!(seen[0], 0);
    assert!(seen.windows(2).all(|w| w[0] <= w[1]) && seen[5] > 0, "{seen:?}");
}

#[test]
fn a_body_behind_the_wall_or_over_the_ceiling_is_named_with_the_cause() {
    let basin = |y0: &str, y1: &str| of(&format!("family Basin\ncategory plumbing\nhost wall\nextrude B rect(0, {y0}, 0.5m, {y1}) z(0.8m, 0.9m)\n"));
    let bad = basin("-0.4m", "0");
    assert!(says(&bad, "behind the wall") && says(&bad, "y must be >= 0"), "{:?}", bad.check);
    assert_eq!(basin("0", "0.4m").check, Vec::<String>::new());
    assert!(says(&basin("0.1m", "0.4m"), "hangs 100 mm off the wall"));
    let lamp = |z0: &str, z1: &str| of(&format!("family Lamp\ncategory lighting\nhost ceiling\nextrude B circle(0, 0, 0.1m) z({z0}, {z1})\n"));
    assert!(says(&lamp("0", "0.2m"), "above the ceiling"));
    assert_eq!(lamp("-0.2m", "0").check, Vec::<String>::new());
    assert!(says(&of("family Stool\ncategory furniture\nextrude B circle(0, 0, 0.2m) z(0.4m, 0.5m)\n"), "400 mm above the floor"));
}

#[test]
fn a_window_drawn_from_its_sill_height_is_named() {
    let window = |a: &str, b: &str| of(&format!("family Win\ncategory window\nhost wall\nparam Width length type 1m\nparam Height length type 1m\n\
        param Sill length type 0.9m\nextrude Opening rect(-Width / 2, -0.3m, Width / 2, 0.3m) z({a}, {b}) void\n\
        extrude Frame rect(-Width / 2, -40mm, Width / 2, 40mm) z({a}, {b})\n"));
    assert!(says(&window("Sill", "Sill + Height"), "leave Sill out of every z"));
    assert_eq!(window("0", "Height").check, Vec::<String>::new(), "Sill is read by the opening, it is not idle");
}

#[test]
fn floating_hidden_and_buried_parts_are_found() {
    let f = of("family Box\ncategory equipment\nparam Lid bool type false\n\
        extrude Body rect(0, 0, 1m, 1m) z(0, 1m)\n\
        extrude Knob circle(0.5m, 0.5m, 20mm) z(1.05m, 1.1m) array(2, 0.2m, 0, 0)\n\
        extrude Core rect(0.4m, 0.4m, 0.6m, 0.6m) z(0.4m, 0.6m)\n\
        extrude Cover rect(0, 0, 1m, 1m) z(1m, 1.02m)\nvisible Cover Lid\n");
    assert!(says(&f, "part Knob (2 of 2 copies) floats") && says(&f, "the nearest part Body is 50 mm away"), "{:?}", f.check);
    assert!(says(&f, "part Core lies wholly inside Body"), "{:?}", f.check);
    assert!(says(&f, "hidden in every type: Cover"), "{:?}", f.check);
    // a round part that only comes near within its box still floats
    let g = of("family Disc\ncategory equipment\nextrude Ring ring(0, 0, 0.5m, 0.45m) z(0, 0.1m)\nextrude Pin circle(0.4m, 0, 10mm) z(0.02m, 0.08m)\n");
    assert!(says(&g, "part Pin floats"), "{:?}", g.check);
}

#[test]
fn idle_parameters_breaking_values_and_cuts_of_nothing_are_found() {
    let f = of("family Plate\ncategory equipment\nparam W length type 1m\nparam Gauge length type 5mm\nparam Label text type \"A\"\n\
        param Hole length type 0.48m\n\
        extrude Body rect(0, 0, W, 1m) z(0, 20mm)\nextrude Post rect(0, 0, 50mm, 50mm) z(0, 1m)\n\
        extrude Bore circle(0.5m, 0.5m, Hole) z(0, 20mm) void\n\
        extrude Miss rect(0.6m, 0.6m, 0.7m, 0.7m) z(0.5m, 0.6m) void\n");
    assert!(says(&f, "these parameters change nothing in any type: Gauge"), "{:?}", f.check);
    assert!(says(&f, "data only, nothing draws them: Label"), "{:?}", f.check);
    assert!(says(&f, "parameter Hole breaks the family near its value: 513.6 mm"), "{:?}", f.check);
    assert!(says(&f, "cut Miss takes nothing"), "{:?}", f.check);
    assert!(!says(&f, "cut Bore"), "{:?}", f.check);
}

#[test]
fn a_cut_meant_for_a_wall_hosted_product_is_named() {
    let f = of("family Cabinet\ncategory equipment\nhost wall\nextrude Body rect(0, 0, 1m, 0.3m) z(1m, 2m)\n\
        extrude Niche rect(0.2m, 0.1m, 0.8m, 0.3m) z(1.2m, 1.8m) void\n");
    assert!(says(&f, "cut Niche takes nothing from the product: in a family hosted by a wall"), "{:?}", f.check);
}

#[test]
fn a_cut_past_the_solids_says_by_which_axis() {
    let f = Family::parse("family P\nextrude B rect(0, 0, 1m, 1m) z(0, 0.1m)\nextrude V rect(0.2m, 0.2m, 0.4m, 0.4m) z(-5mm, 0.1m) void\n").unwrap();
    let e = f.build(&f.resolve(&[], &[]).unwrap(), Lod::Medium).unwrap_err().to_string();
    assert!(e.contains("along z it runs -5 to 100 mm, the solids 0 to 100 mm"), "{e}");
}

#[test]
fn a_part_that_floats_only_in_a_later_type_is_found_there() {
    let of = |far: &str, near: &str| of(&format!("family Post\ncategory equipment\nparam Gap length type 0mm\ntype \"A\" Gap={near}\ntype \"B\" Gap={far}\n\
        extrude Body rect(0, 0, 1m, 1m) z(0, 1m)\nextrude Knob circle(0.5m, 0.5m, 20mm) z(1m + Gap, 1.05m + Gap)\n"));
    let f = of("80mm", "0mm");
    let hits: Vec<&String> = f.check.iter().filter(|c| c.contains("floats")).collect();
    assert!(hits.len() == 1 && hits[0].starts_with("type B: part Knob floats"), "{:?}", f.check);
    // in both types: told once
    let f = of("80mm", "60mm");
    let hits: Vec<&String> = f.check.iter().filter(|c| c.contains("floats")).collect();
    assert!(hits.len() == 1 && hits[0].starts_with("in every state checked: part Knob floats"), "{:?}", f.check);
    assert!(f.skipped.is_empty(), "{:?}", f.skipped);
}

#[test]
fn each_switch_and_each_nested_part_is_tried() {
    let f = of("family Post\ncategory equipment\nparam HasLamp bool instance false\nparam Cap bool type true\nparam Kind familytype type \"Knob:Near\"\n\
        extrude Body rect(0, 0, 1m, 1m) z(0, 1m)\n\
        extrude Lamp circle(0.2m, 0.2m, 20mm) z(1.2m, 1.3m)\nvisible Lamp HasLamp\n\
        extrude Lid rect(0.7m, 0.7m, 0.9m, 0.9m) z(1m, 1.02m)\nvisible Lid Cap\n\
        nest K of(Kind) at(0.5m, 0.5m, 1m)\n\
        begin\nfamily Knob\nparam Lift length type 0mm\nextrude Ball circle(0, 0, 20mm) z(Lift, Lift + 50mm)\n\
        type \"Near\" Lift=0mm\ntype \"Far\" Lift=90mm\nend\n");
    let hits: Vec<&String> = f.check.iter().filter(|c| c.contains("floats")).collect();
    assert_eq!(hits.len(), 2, "{:?}", f.check);
    assert!(says(&f, "with HasLamp on: part Lamp floats"), "{:?}", f.check);
    assert!(says(&f, "with Kind = Knob:Far: part K/Ball floats"), "{:?}", f.check);
    // a state that does not build at all
    let f = of("family Post\ncategory equipment\nparam Thin bool type false\nextrude Body rect(0, 0, if(Thin, 0m, 1m), 1m) z(0, 1m)\n");
    assert!(says(&f, "with Thin on: the family breaks: "), "{:?}", f.check);
    assert_eq!(f.check.iter().filter(|c| c.contains("Thin")).count(), 1, "{:?}", f.check);
}

#[test]
fn ranges_that_hold_alone_are_tried_together() {
    let f = of("family R\ncategory equipment\nparam A length type 50mm\nparam B length type 50mm\nlimit A 10mm 120mm\nlimit B 20mm 100mm\n\
        extrude P ring(0, 0, 200mm - A, B) z(0, 10mm)\n");
    assert!(says(&f, "with every limited parameter at its greatest value (A 120 mm, B 100 mm) the family breaks: "), "{:?}", f.check);
    assert!(says(&f, "give an inner r above 0 and below 0.08"), "{:?}", f.check);
    assert!(!says(&f, "at its least value"), "{:?}", f.check);
}

#[test]
fn a_crossing_outline_names_the_point_and_a_generic_door_is_told() {
    let f = of("family Door\nparam W length type 1m\nextrude A poly(0, 0, 100mm, 50mm, 100mm, 0, 0, 50mm) z(0, W)\n");
    assert!(says(&f, "profile crosses itself near (0.05, 0.025) m"), "{:?}", f.check);
    assert!(says(&f, "the name says door but the category is generic"), "{:?}", f.check);
}

#[test]
fn a_range_that_breaks_names_the_value() {
    let of = |max: &str| of(&format!("family Post\ncategory equipment\nparam W length type 1m\nlimit W 500mm {max}\n\
        extrude Body rect(0, 0, 1.5m - W, 1m) z(0, 1m)\n"));
    let f = of("1500mm");
    assert!(says(&f, "parameter W breaks inside its range 500 mm to 1500 mm: at 1500 mm: "), "{:?}", f.check);
    assert!(says(&f, "500 mm to 1437.5 mm builds"), "{:?}", f.check);
    assert_eq!(of("1400mm").check, Vec::<String>::new());
}

#[test]
fn a_family_of_many_states_stays_in_time_and_names_the_unchecked() {
    let mut t = String::from("family Wall\ncategory equipment\nextrude Plate rect(0, 0, 3m, 3m) z(0, 20mm)\n");
    for k in 0..60 {
        t += &format!("param S{k} bool type false\nextrude B{k} rect({k} * 40mm, 0, {k} * 40mm + 20mm, 20mm) z(20mm, 60mm) grid(1, 5, 0, 0.5m)\nvisible B{k} S{k}\n");
    }
    let start = web_time::Instant::now();
    let f = of(&t);
    // the time the assistant gives the measuring
    assert!(start.elapsed().as_secs() < 8, "{:?}", start.elapsed());
    let left = f.skipped.join("; ");
    assert!(left.contains("with S31 on") && left.contains(" more") && !left.contains("with S30 on"), "{left}");
}
