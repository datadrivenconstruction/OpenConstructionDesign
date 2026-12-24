// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `rule`, `hole`, `thread`, `pattern`.

use super::rules::{self, Broken};
use super::validate::{validate, Limits, Severity};
use super::{ddcf, Family, Lod};

const PLATE: &str = "family Plate
param Edge length type 10mm
param Bore length type 8mm
param PinD length type 7.6mm
param Th length type 10mm
extrude Plate rect(0mm, 0mm, 40mm, 20mm) z(0mm, Th)
extrude Pin circle(20mm, Edge, PinD / 2) z(-5mm, Th + 5mm)
hole H1 cuts(Plate) at(20mm, Edge, Th) dir(-z) d(Bore) through
rule wall Plate >= 1.2mm
rule gap Pin H1 >= 0.1mm <= 0.3mm
rule apart all
";

fn family(text: &str) -> Family {
    Family::parse(text).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

fn broken(text: &str, set: &str) -> Vec<Broken> {
    let f = family(text);
    let v = f.assignments(set).unwrap();
    rules::check(&f, &f.resolve(&v, &[]).unwrap())
}

#[test]
fn rules_that_hold_say_nothing() {
    assert_eq!(broken(PLATE, ""), vec![]);
}

#[test]
fn a_thin_wall_is_measured_and_names_what_to_change() {
    let b = broken(PLATE, "Edge=4.8mm");
    assert_eq!(b.len(), 1, "{b:?}");
    let m = b[0].message();
    assert!(m.starts_with("rule wall Plate >= 1.2mm: thinnest wall found 0.8"), "{m}");
    assert!(b[0].change.contains(&"Edge".to_string()) && b[0].change.contains(&"Bore".to_string()), "{m}");
}

#[test]
fn the_wall_agrees_with_the_bodies_of_known_thickness() {
    // a tube, and a plate with a bore at several distances from its side: thickness = edge - r
    for (ro, ri) in [(10.0, 8.5), (50.0, 49.0), (3.0, 1.0)] {
        let f = family(&format!("family T\nextrude A ring(0, 0, {ro}mm, {ri}mm) z(0, 100mm)\n"));
        let b = f.build(&f.resolve(&[], &[]).unwrap(), Lod::Fine).unwrap();
        let (d, _) = rules::wall_of(&b.mesh).unwrap();
        let want = (ro - ri) / 1000.0;
        assert!((d - want).abs() <= 0.0013 * want, "{d} vs {want}");
    }
    for edge in [4.3, 4.8, 5.1, 6.0, 9.0, 15.7] {
        let text = PLATE.replace("rule wall Plate >= 1.2mm", "rule wall Plate >= 30mm");
        let b = broken(&text, &format!("Edge={edge}mm, PinD=7.6mm"));
        let wall = b.iter().find(|b| b.text.starts_with("wall")).expect("a wall under 30 mm");
        let got: f64 = wall.measured.trim_start_matches("thinnest wall found ").trim_end_matches("mm").parse().unwrap();
        let want = (edge - 4.0_f64).min(20.0 - edge - 4.0).min(10.0);
        assert!((got - want).abs() < 0.01, "edge {edge}: {got} vs {want}");
    }
}

#[test]
fn a_tight_and_a_loose_fit_are_told() {
    let tight = broken(PLATE, "PinD=7.9mm");
    assert_eq!(tight.len(), 1, "{tight:?}");
    assert!(tight[0].measured.starts_with("gap 0.0"), "{}", tight[0].message());
    assert!(tight[0].change.contains(&"PinD".to_string()));
    let loose = broken(PLATE, "PinD=7mm");
    assert!(loose.len() == 1 && (loose[0].measured.starts_with("gap 0.4") || loose[0].measured.starts_with("gap 0.5")), "{loose:?}");
}

#[test]
fn overlapping_bodies_are_told_unless_said_to_lie_inside() {
    let two = "family T\nextrude A rect(0, 0, 10mm, 10mm) z(0, 10mm)\nextrude B rect(5mm, 0, 15mm, 10mm) z(0, 10mm)\nrule apart all\n";
    let b = broken(two, "");
    assert!(b.len() == 1 && b[0].place == "A and B" && b[0].measured.contains("500"), "{b:?}");
    let meant = two.replace("z(0, 10mm)\nrule", "z(0, 10mm) inside(A)\nrule");
    assert_eq!(broken(&meant, ""), vec![]);
}

#[test]
fn a_comparison_is_checked_over_the_limits_and_the_review_repairs_it() {
    let text = "family Shelf\nparam Width length type 800mm\nparam Board length type 20mm\nlimit Width 200mm 2000mm\n\
                extrude Top rect(0, 0, Width, 300mm) z(0, Board)\nrule Width - 2 * Board >= 300mm \"too narrow\"\n";
    assert_eq!(broken(text, ""), vec![]);
    let all = rules::check_all(&family(text));
    assert_eq!(all.len(), 1, "{all:?}");
    let m = all[0].message();
    assert!(m.contains("too narrow") && m.contains("at Width=") && m.contains("left side 160mm"), "{m}");
    let report = validate(text, &Limits::default());
    let f = report.find("rule_broken").expect("a finding");
    assert!(!report.ok && f.severity == Severity::Error && f.lines == vec![6], "{f:?}");
}

#[test]
fn a_hole_stays_a_hole() {
    let text = "family H\nparam PinD length type 6mm\nextrude Plate rect(0, 0, 100mm, 30mm) z(0, 10mm)\n\
                hole H1 cuts(Plate) at(20mm, 15mm, 10mm) dir(-z) d(PinD + 0.2mm) through csink(11mm, 90deg)\n\
                hole H2 cuts(Plate) at(80mm, 15mm, 10mm) dir(-z) depth(7mm)\n\
                thread H2 M8x1.25 length(5mm)\npattern Row of(H1) linear(3, 15mm, 0, 0)\n";
    let f = family(text);
    let r = f.resolve(&[], &[]).unwrap();
    let h = f.holes(&r).unwrap();
    assert_eq!(h.len(), 4, "{h:?}");
    assert!(h[..3].iter().all(|h| h.name == "H1" && (h.d - 0.0062).abs() < 1e-12 && h.depth.is_none() && h.dir == [0.0, 0.0, -1.0]));
    assert!((h[2].at[0] - 0.05).abs() < 1e-12 && h[0].countersink.is_some());
    let t = h[3].thread.expect("thread");
    assert!((h[3].d - 0.00675).abs() < 1e-12 && h[3].depth == Some(0.007) && t.pitch == 0.00125 && !t.real);
    let b = f.build(&r, Lod::Fine).unwrap();
    let gone = 0.1 * 0.03 * 0.01 - b.volume;
    // three countersunk through bores and one blind tap drill, facets and all
    assert!(gone > 1.1e-6 && gone < 1.4e-6, "{gone}");
    assert!(b.uncut.is_empty(), "{:?}", b.uncut);
}

#[test]
fn ridges_are_cut_only_when_asked() {
    let light = "family N\nextrude Nut ngon(0, 0, 13mm, 6) z(0, 6mm)\nhole H cuts(Nut) at(0, 0, 6mm) dir(-z) through\nthread H M8x1.25\n";
    let real = light.replace("M8x1.25", "M8x1.25 real");
    let tris = |t: &str| {
        let f = family(t);
        f.build_shown(&f.resolve(&[], &[]).unwrap(), Lod::Fine).unwrap().mesh.triangles.len()
    };
    assert!(tris(&real) > 3 * tris(light));
}

#[test]
fn the_canonical_text_keeps_rules_and_comments() {
    let messy = "family P\nrule   wall all >=   1mm   # thinnest\nhole H1 at(0, 0, 1cm) dir(-z) d(2mm) through\n\
                 extrude A rect(0,0,1cm,1cm) z(0,1cm)\n";
    let once = ddcf::fmt(messy).unwrap();
    assert!(once.contains("rule wall all >= 1mm # thinnest\n"), "{once}");
    assert!(once.find("extrude A").unwrap() < once.find("hole H1").unwrap(), "{once}");
    assert_eq!(ddcf::fmt(&once).unwrap(), once);
    assert_eq!(family(&once).rules, family(messy).rules);
}

#[test]
fn wrong_statements_are_refused_with_the_line() {
    let base = "family P\nextrude A rect(0,0,1cm,1cm) z(0,1cm)\n";
    for (line, say) in [
        ("rule wall B >= 1mm", "unknown body"),
        ("rule Nope >= 1mm", "unknown name"),
        ("thread B M8x1.25", "unknown hole or body"),
        ("thread A M8", "M8x1.25"),
        ("hole H at(0,0,0) dir(-z) d(2mm)", "through or depth"),
    ] {
        let e = Family::parse(&format!("{base}{line}\n")).unwrap_err().to_string();
        assert!(e.contains(say) && e.contains('3'), "{line}: {e}");
    }
}

#[test]
fn rules_of_the_request_are_checked_and_written() {
    let text = "family T\nparam W length type 100mm\nextrude A rect(0, 0, W, 10mm) z(0, 10mm) mat(\"Steel\")\nbegin\nfamily Foot\nextrude B rect(0, 0, 10mm, 10mm) z(0, 10mm) mat(\"Steel\")\nend\n";
    let spec = serde_json::json!({"rules": ["W >= 200mm", "rule wall A >= 1mm"]});
    let score = super::facts::expect::check(&family(text), &spec);
    assert_eq!(score.misses.len(), 1, "{:?}", score.misses);
    assert!(score.misses[0].contains("W >= 200mm"));
    let out = rules::with_rules(text, &["rule W >= 200mm".into(), "W >= 200mm".into(), "wall Z >= 1mm".into()]);
    assert_eq!(out.matches("rule ").count(), 1, "{out}");
    assert!(out.find("rule W").unwrap() < out.find("begin").unwrap());
}

#[test]
fn an_oversize_pin_interferes_though_no_surface_meets() {
    let b = broken(PLATE, "PinD=8.2mm");
    let gap = b.iter().find(|b| b.text.starts_with("gap")).expect("interference");
    assert!(gap.measured == "they overlap" && !gap.unmeasured, "{}", gap.message());
}

#[test]
fn a_slender_tube_keeps_its_side_facets() {
    for len in ["200mm", "12m"] {
        let b = broken(&format!("family T\nextrude A ring(0, 0, 10mm, 9mm) z(0, {len})\nrule wall A >= 1.2mm\n"), "");
        assert!(b.len() == 1 && !b[0].unmeasured, "{len}: {b:?}");
        let got: f64 = b[0].measured.trim_start_matches("thinnest wall found ").trim_end_matches("mm").parse().unwrap();
        assert!((got - 1.0).abs() < 0.02, "{len}: {got}");
    }
}

#[test]
fn copies_of_one_body_are_held_apart_too() {
    let row = "family T\nextrude A rect(0, 0, 10mm, 10mm) z(0, 10mm) array(3, 8mm, 0, 0)\nrule apart all\n";
    let b = broken(row, "");
    assert!(b.len() == 1 && b[0].place == "A copy 1 and copy 2" && b[0].measured.contains("200"), "{b:?}");
    assert_eq!(broken(&row.replace("8mm", "12mm"), ""), vec![]);
}

#[test]
fn a_countersink_or_counterbore_past_the_hole_is_refused() {
    for (top, say) in [("csink(20mm, 90deg)", "countersink"), ("cbore(12mm, 6mm)", "counterbore"), ("cbore(4mm, 1mm)", "wider")] {
        let f = family(&format!("family H\nextrude P rect(0, 0, 40mm, 40mm) z(0, 10mm)\nhole H1 at(20mm, 20mm, 10mm) dir(-z) d(6mm) depth(5mm) {top}\n"));
        let e = f.build(&f.resolve(&[], &[]).unwrap(), Lod::Fine).unwrap_err().to_string();
        assert!(e.contains(say), "{e}");
    }
}

/// Volume of a thread per length by hand, mm2: root flat at `core`, crest flat at `r`, straight flanks.
fn ridged_area(r: f64, core: f64, p: f64, flat: f64) -> f64 {
    let flank = (core * core + core * r + r * r) / 3.0;
    std::f64::consts::PI * (flat * core * core + flat * r * r + (p - 2.0 * flat) * flank) / p
}

fn volume_mm3(text: &str) -> f64 {
    let f = family(text);
    let b = f.build(&f.resolve(&[], &[]).unwrap(), Lod::Fine).unwrap();
    assert!(b.mesh.is_watertight(), "{text}");
    b.volume * 1e9
}

#[test]
fn a_rod_gets_a_real_outer_thread() {
    let bolt = "family B\nextrude Bolt circle(0, 0, 4mm) z(0, 30mm)\nthread Bolt M8x1.25 real\n";
    let area = ridged_area(4.0, 3.25, 1.25, 0.125);
    let v = volume_mm3(bolt);
    assert!((v - 30.0 * area).abs() < 0.01 * v, "{v} vs {}", 30.0 * area);
    let part = bolt.replace("real", "length(20mm) runout(0mm) real");
    let (v, want) = (volume_mm3(&part), 10.0 * std::f64::consts::PI * 16.0 + 20.0 * area);
    assert!((v - want).abs() < 0.01 * want, "{v} vs {want}");
    volume_mm3(&bolt.replace("real", "real left start length(10mm)"));
    let f = family(bolt);
    let r = f.resolve(&[], &[]).unwrap();
    let tris = |lod| f.build_shown(&r, lod).unwrap().mesh.triangles.len();
    assert!(tris(Lod::Fine) > 3 * tris(Lod::Coarse));
}

#[test]
fn a_pipe_end_keeps_its_bore() {
    let pipe = "family P\nextrude Pipe ring(0, 0, 10mm, 8mm) z(0, 40mm)\nthread Pipe M20x1.5 length(15mm) depth(0.9mm) runout(0mm) real\n";
    let want = std::f64::consts::PI * (100.0 * 25.0 - 64.0 * 40.0) + 15.0 * ridged_area(10.0, 9.1, 1.5, 0.15);
    let v = volume_mm3(pipe);
    assert!((v - want).abs() < 0.015 * want, "{v} vs {want}");
}

#[test]
fn ridges_on_a_box_are_refused() {
    let e = Family::parse("family B\nextrude A rect(0, 0, 8mm, 8mm) z(0, 30mm)\nthread A M8x1.25 real\n").unwrap_err().to_string();
    assert!(e.contains("round rod or pipe"), "{e}");
}

#[test]
fn past_the_time_limit_a_rule_is_not_checked_rather_than_kept() {
    let f = family(PLATE);
    let b = rules::check_within(&f, &f.resolve(&[], &[]).unwrap(), std::time::Duration::ZERO);
    assert!(b.len() == 3 && b.iter().all(|b| b.unmeasured && b.measured.contains("time limit")), "{b:?}");
}

#[test]
fn a_large_body_is_checked_or_says_it_was_not() {
    let text = "family G\nextrude Plate rect(0, 0, 600mm, 600mm) z(0, 10mm)\n\
                hole H cuts(Plate) at(15mm, 15mm, 10mm) dir(-z) d(8mm) through array(10, 60mm, 0, 0) array(10, 0, 60mm, 0)\n\
                rule wall Plate >= 1mm\n";
    let f = family(text);
    let r = f.resolve(&[], &[]).unwrap();
    let start = std::time::Instant::now();
    let b = f.build_shown(&r, Lod::Fine).unwrap();
    let built = start.elapsed();
    let found = rules::check(&f, &r);
    eprintln!("rules: {} triangles, build {:?}, build and check {:?}", b.mesh.triangles.len(), built, start.elapsed() - built);
    assert!(found.iter().all(|x| x.unmeasured), "{found:?}");
    assert!(start.elapsed() - built < rules::LIMIT * 3, "{:?}", start.elapsed());
}

#[test]
fn a_nested_family_keeps_its_rules_under_the_values_it_is_given() {
    let text = "family Frame
param Size length type 10mm
nest Peg Pin at(0, 0, 0) set(D = Size)
begin
family Pin
param D length type 10mm
extrude Body circle(0, 0, D / 2) z(0, 20mm)
rule D >= 8mm
end
";
    let f = family(text);
    let ok = rules::check(&f, &f.resolve(&[], &[]).unwrap());
    assert!(ok.is_empty(), "{ok:?}");
    let small = rules::check(&f, &f.resolve(&f.assignments("Size=4mm").unwrap(), &[]).unwrap());
    assert!(small.len() == 1 && small[0].message().contains("nest Peg") && small[0].change == ["Size"], "{small:?}");
}

#[test]
fn a_thread_that_is_not_the_radius_of_its_rod_is_refused() {
    let f = family("family B\nextrude Bolt circle(0, 0, 5mm) z(0, 30mm)\nthread Bolt M8x1.25 real\n");
    let e = f.build_shown(&f.resolve(&[], &[]).unwrap(), Lod::Fine).map(|_| ()).unwrap_err().to_string();
    assert!(e.contains("radius 4mm") && e.contains("has 5mm"), "{e}");
}
