// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::repair::{left_out, repair, sound, Action, Repaired};
use super::{Built, Family, Lod};

const BOX: &str = "family A\nextrude Body rect(0, 0, 1m, 1m) z(0, 1m)\n";

fn strict(text: &str) -> Result<Built, String> {
    let f = Family::parse(text).map_err(|e| e.to_string())?;
    let v = f.types.first().map(|t| t.values.clone()).unwrap_or_default();
    let r = f.resolve(&v, &[]).map_err(|e| e.to_string())?;
    f.build(&r, Lod::Medium).map_err(|e| e.to_string())
}

fn volume(text: &str) -> f64 {
    strict(text).unwrap_or_else(|e| panic!("{e}\n{text}")).volume
}

/// Repairs `BOX` plus `line`; the note must be about line 3.
fn one(line: &str) -> Repaired {
    let t = format!("{BOX}{line}\n");
    assert!(strict(&t).is_err(), "the line is bad to begin with: {line}");
    let r = repair(&t);
    assert!(r.ok, "{r:?}");
    assert_eq!(r.notes.len(), 1, "{r:?}");
    assert_eq!(r.notes[0].line, 3, "{r:?}");
    assert!(!r.notes[0].reason.is_empty() && !r.notes[0].fix.is_empty());
    volume(&r.text);
    r
}

fn fixed(line: &str) -> f64 {
    let r = one(line);
    assert_eq!(r.notes[0].action, Action::Fixed, "{r:?}");
    volume(&r.text)
}

fn off(line: &str) {
    let r = one(line);
    assert_eq!(r.notes[0].action, Action::Disabled, "{r:?}");
    assert!(r.text.contains(&format!("# off: {line}")), "{}", r.text);
    near(volume(&r.text), 1.0);
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6, "{a} vs {b}");
}

#[test]
fn sound_text_is_untouched() {
    let r = repair(BOX);
    assert!(r.ok && r.notes.is_empty());
    assert_eq!(r.text, BOX);
}

#[test]
fn zero_height_gets_a_thickness() {
    near(fixed("extrude B rect(0, 0, 1m, 1m) z(2m, 2m)"), 1.01);
    near(fixed("blend B rect(0, 0, 1m, 1m) rect(0, 0, 1m, 1m) z(2m, 2m)"), 1.01);
    off("extrude B rect(0, 0, 1m, 1m) z(500mm, 500mm) void");
}

#[test]
fn blend_from_the_top_down_is_turned_over() {
    let r = one("blend B rect(0, 0, 1m, 1m) rect(0, 0, 2m, 2m) z(2m, 1m)");
    let up = volume(&format!("{BOX}blend B rect(0, 0, 2m, 2m) rect(0, 0, 1m, 1m) z(1m, 2m)\n"));
    near(volume(&r.text), up);
}

#[test]
fn void_outside_is_trimmed_or_left_out() {
    near(fixed("extrude V rect(-1m, 0, 500mm, 1m) z(-100mm, 2m) void"), 0.5);
    near(fixed("extrude V poly(0, 0, 1500mm, 0, 0, 1500mm) z(0, 1m) void"), 1.0 - 0.875);
    off("extrude V rect(2m, 0, 3m, 1m) z(0, 1m) void");
    off("extrude V circle(1m, 1m, 200mm) z(0, 1m) void");
}

#[test]
fn void_trim_keeps_formulas() {
    let t = "family A\nparam H length type 1m\nextrude Body rect(0, 0, 1m, 1m) z(0, H)\n\
             extrude V rect(0, 0, 500mm, 1m) z(-1mm, H + 1mm) void\n";
    let r = repair(t);
    assert!(r.ok, "{r:?}");
    assert!(r.text.contains("min(H + 1mm"), "{}", r.text);
    near(volume(&r.text), 0.5);
}

#[test]
fn revolve_axis_and_angle() {
    let disc = std::f64::consts::PI * 0.01 * 0.1;
    near(fixed("revolve R poly(0, 0, -100mm, 0, -100mm, 100mm, 0, 100mm)"), 1.0 + disc);
    near(fixed("revolve R rect(-100mm, 0, 100mm, 100mm)"), 1.0 + disc);
    near(fixed("revolve R rect(0, 0, 100mm, 100mm) angle(400deg)"), 1.0 + disc);
}

/// A disc whose axis was given as (x, z) lands in the room; it goes back onto the face.
#[test]
fn stray_disc_returns_to_the_body() {
    let t = format!("{BOX}revolve R rect(0, 0, 40mm, 4mm) axis(500mm, 3m)\n");
    assert!(repair(&t).notes.is_empty(), "(500, 3000) read as (x, z) touches nothing either");
    let tall = "family A\nextrude Body rect(0, 0, 1m, 100mm) z(0, 4m)\nrevolve R rect(0, 0, 40mm, 4mm) axis(500mm, 3m)\n";
    let r = repair(tall);
    assert!(r.ok && r.notes.len() == 1, "{r:?}");
    assert!(r.notes[0].line == 3 && r.text.contains("dir(y)"), "{r:?}");
    let b = strict(&r.text).unwrap();
    near(b.bbox[1].y, 0.1);
}

#[test]
fn repeated_path_point_is_dropped() {
    near(fixed("sweep S rect(-50mm, -50mm, 50mm, 50mm) path(0, 0, 2m, 0, 0, 2m, 1m, 0, 2m)"), 1.01);
    off("sweep S rect(-50mm, -50mm, 50mm, 50mm) path(0, 0, 2m, 0, 0, 2m)");
}

#[test]
fn crossing_outline_is_put_in_order() {
    near(fixed("extrude B poly(0, 0, 1m, 1m, 1m, 0, 0, 1m) z(2m, 3m)"), 2.0);
}

#[test]
fn blend_counts_are_evened() {
    let v = fixed("blend B poly(0,0, 1m,0, 1m,1m, 0,1m) poly(0,0, 1m,0, 1m,500mm, 1m,1m, 0,1m) z(2m, 3m)");
    assert!(v > 1.5 && v < 2.5, "{v}");
}

#[test]
fn open_bracket_is_closed() {
    let t = "family A\nextrude Top rect(0, 0, 1m, 1m) z(0, 1m\nextrude Body rect(0, 0, 1m, 1m) z(1m, 2m)\n";
    let r = repair(t);
    assert!(r.ok && r.notes[0].line == 2, "{r:?}");
    near(volume(&r.text), 2.0);
}

#[test]
fn unreadable_lines_are_left_out() {
    off("```");
    off("extrude B rect(0, 0, Wide, 1m) z(0, 1m)");
    off("extrude B rect(0, 0, 1m) z(0, 1m)");
    off("symbol circle(0, 0, Ghost)");
}

#[test]
fn bad_line_of_a_nested_family_is_named() {
    let t = "family A\nbegin\nfamily Leg\nextrude Good rect(0, 0, 1m, 1m) z(0, 1m)\n\
             extrude Bad rect(0, 0, 0, 1m) z(0, 1m)\nend\nnest L Leg at(0, 0, 0)\n";
    let f = Family::parse(t).unwrap();
    let (b, faults) = f.build_lenient(&f.resolve(&[], &[]).unwrap(), Lod::Medium).unwrap();
    near(b.volume, 1.0);
    assert_eq!((faults.len(), faults[0].name.as_str()), (1, "Bad"));
    let l = left_out(t, "", "");
    assert!(l.len() == 1 && l[0].starts_with("line 5, Bad: rectangle has no area"), "{l:?}");
    let r = repair(&t.replace("0, 0, 0, 1m", "0, 0, Nope, 1m"));
    assert!(r.ok && r.notes[0].line == 5, "{r:?}");
}

#[test]
fn lenient_build_reports_and_keeps_the_rest() {
    let t = format!("{BOX}extrude V rect(2m, 0, 3m, 1m) z(0, 1m) void\n");
    let f = Family::parse(&t).unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    assert!(f.build(&r, Lod::Medium).is_err(), "the strict build still refuses");
    let (b, faults) = f.build_lenient(&r, Lod::Medium).unwrap();
    near(b.volume, 1.0);
    assert!(faults[0].miss);
    let l = left_out(&t, "", "");
    assert!(l[0].contains("line 3, V: void misses every solid"), "{l:?}");
    assert!(sound("not a family").is_none());
    // nothing sound to show stays an error
    let f = Family::parse("family A\nextrude B rect(0, 0, 0, 1m) z(0, 1m)\n").unwrap();
    assert!(f.build_lenient(&f.resolve(&[], &[]).unwrap(), Lod::Medium).is_err());
}

#[test]
fn sizes_without_a_unit_are_millimetres_when_too_big_for_metres() {
    near(fixed("extrude B rect(0, 0, 1000, 1000) z(2000, 3000)"), 2.0);
    off("extrude B rect(0, 0, 1, 1) z(2, 3)");
}

/// Real answers of models, as they came: shown by the strict build, with no model call.
/// Answer 5 was sound; each of the others showed nothing.
#[test]
fn model_answers_become_visible() {
    let all = [
        include_str!("repair_data/answer_1.ddcf"),
        include_str!("repair_data/answer_2.ddcf"),
        include_str!("repair_data/answer_3.ddcf"),
        include_str!("repair_data/answer_4.ddcf"),
        include_str!("repair_data/answer_5.ddcf"),
        include_str!("repair_data/answer_6.ddcf"),
        include_str!("repair_data/answer_7.ddcf"),
        include_str!("repair_data/answer_8.ddcf"),
        include_str!("repair_data/answer_9.ddcf"),
    ];
    let mut table = vec![];
    for (k, t) in all.iter().enumerate() {
        let r = repair(t);
        let now = r.ok && strict(&r.text).is_ok_and(|b| !b.mesh.triangles.is_empty());
        let notes: Vec<String> = r.notes.iter().map(|n| n.to_string()).collect();
        let dropped = r.notes.iter().filter(|n| n.action == Action::Disabled).count();
        table.push((k + 1, strict(t).err(), now, notes, dropped));
    }
    let shown = table.iter().filter(|r| r.2).count();
    let was = table.iter().filter(|r| r.1.is_none()).count();
    assert_eq!((was, shown), (1, 9), "{table:#?}");
    let dropped: Vec<usize> = table.iter().map(|r| r.4).collect();
    assert_eq!(dropped, [0, 1, 2, 1, 0, 0, 3, 3, 2], "{table:#?}");
}
