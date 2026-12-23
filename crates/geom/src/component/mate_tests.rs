// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::tol::{self, Link};
use super::Family;

const PARTS: &str = "begin
family Plate
param T length type 10mm
ref Under z = 0mm
ref Over z = T
ref West x = 0mm
ref East x = 100mm
extrude Body rect(0, 0, 100mm, 60mm) z(0, T)
extrude Bore circle(70mm, 30mm, 5mm) z(0, T) void
end
begin
family Pin
ref Foot z = 0mm
ref Side x = -4mm
extrude Shank circle(0, 0, 4mm) z(0, 40mm)
end
";

fn family(lines: &str) -> Result<Family, String> {
    let f = Family::parse(&format!("family Jig\n{lines}{PARTS}")).map_err(|e| e.to_string())?;
    f.resolve(&[], &[]).map_err(|e| e.to_string())?;
    Ok(f)
}

fn at(f: &Family, name: &str) -> [f64; 3] {
    let r = f.resolve(&[], &[]).unwrap();
    f.ext.nest_places(&r).unwrap().into_iter().find(|p| p.name == name).unwrap().at
}

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9)
}

const PINNED: &str = "nest Base Plate at(0, 0, 0)
nest Stud Pin at(1m, 1m, 1m)
mate axis Base.Bore Stud.Shank
mate flush Base.Over Stud.Foot
";

#[test]
fn an_axis_and_two_faces_put_a_pin_into_its_bore() {
    let f = family(PINNED).unwrap();
    assert!(close(at(&f, "Base"), [0.0, 0.0, 0.0]), "{:?}", at(&f, "Base"));
    assert!(close(at(&f, "Stud"), [0.07, 0.03, 0.01]), "{:?}", at(&f, "Stud"));
}

#[test]
fn a_changed_part_keeps_its_mates() {
    let thick = PINNED.replace("at(0, 0, 0)", "at(0, 0, 0) set(T = 25mm)");
    let f = family(&thick).unwrap();
    assert!(close(at(&f, "Stud"), [0.07, 0.03, 0.025]), "{:?}", at(&f, "Stud"));
}

#[test]
fn a_distance_and_a_turn() {
    let f = family(
        "nest Base Plate at(0, 0, 0)\nnest Lid Plate at(0, 0, 0) rot(80deg)\n\
         mate angle 90deg Base.West Lid.West\nmate distance 7mm Base.Over Lid.Under\n",
    )
    .unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    let lid = f.ext.nest_places(&r).unwrap().remove(1);
    assert!((lid.rot - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "{}", lid.rot);
    assert!((lid.at[2] - 0.017).abs() < 1e-9, "{:?}", lid.at);
}

#[test]
fn an_open_direction_is_named() {
    let f = family("nest Base Plate at(0, 0, 0)\nnest Stud Pin at(1m, 2m, 3m)\nmate flush Base.Over Stud.Foot\n").unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    let rep = f.ext.mate_report(&f, &r).unwrap();
    assert_eq!(rep.free, vec![("Stud".to_string(), [true, true, false], true)]);
    assert!(close(at(&f, "Stud"), [1.0, 2.0, 0.01]));
}

#[test]
fn a_repeated_statement_is_named_and_a_conflict_refused() {
    let twice = format!("{PINNED}mate distance 40mm Base.Under Stud.Foot\n");
    let e = family(&twice).unwrap_err();
    assert!(e.contains("mates conflict: mate flush Base.Over Stud.Foot; mate distance 0.04m Base.Under Stud.Foot"), "{e}");
    let same = format!("{PINNED}mate distance 10mm Base.Under Stud.Foot\n");
    let f = family(&same).unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    let rep = f.ext.mate_report(&f, &r).unwrap();
    assert_eq!(rep.redundant.len(), 1, "{rep:?}");
    assert_eq!(rep.redundant[0].1, vec!["mate flush Base.Over Stud.Foot".to_string()]);
}

#[test]
fn wrong_names_and_tilts_are_refused() {
    for (line, says) in [
        ("mate flush Base.Nope Stud.Foot", "no reference plane"),
        ("mate flush Gone.Over Stud.Foot", "no part named Gone"),
        ("mate flush Base.West Stud.Foot", "parts only turn in plan"),
        ("mate axis Base.Body Stud.Shank", "not round"),
    ] {
        let e = family(&format!("nest Base Plate at(0, 0, 0)\nnest Stud Pin at(0, 0, 0)\n{line}\n")).unwrap_err();
        assert!(e.contains(says), "{line}: {e}");
    }
}

#[test]
fn parts_and_holes_of_a_family() {
    let f = family(PINNED).unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    let parts = f.placed_parts(&r).unwrap();
    assert_eq!(parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Base", "Stud"]);
    let h = &parts[0].holes[0];
    assert!((h.diameter - 0.01).abs() < 1e-9 && (h.depth - 0.01).abs() < 1e-9 && h.through, "{h:?}");
    assert!((h.at.x - 0.07).abs() < 1e-9 && (h.at.z - 0.01).abs() < 1e-9, "{h:?}");
    assert!((parts[0].size[0] - 0.1).abs() < 1e-9 && parts[0].volume < 0.1 * 0.06 * 0.01);
}

#[test]
fn a_chain_adds_worst_case_and_statistically() {
    let link = |sign: f64, nominal: f64, upper: f64, lower: f64| Link { name: String::new(), sign, nominal, upper, lower };
    let s = tol::stack(vec![link(1.0, 50.0, 0.1, -0.1), link(-1.0, 30.0, 0.3, 0.0), link(-1.0, 19.0, 0.0, -0.2)]);
    assert!((s.nominal - 1.0).abs() < 1e-12);
    assert!((s.worst.0 - 0.3).abs() < 1e-12 && (s.worst.1 + 0.4).abs() < 1e-12, "{:?}", s.worst);
    assert!((s.middle + 0.05).abs() < 1e-12, "{}", s.middle);
    assert!((s.rss - (0.01_f64 + 0.0225 + 0.01).sqrt()).abs() < 1e-12, "{}", s.rss);
}

#[test]
fn tolerances_are_entered_by_the_person() {
    let f = Family::parse(
        "family S\nparam W length type 50mm\nparam B length type 20mm\ntolerance general 0.2mm\n\
         tolerance B +0.021mm 0mm H7\nstack Gap W -B\nsurface Top \"Ra 3.2\"\nref Top z = W\n",
    )
    .unwrap();
    let m = &f.ext.marks;
    assert_eq!(m.of("W").map(|t| (t.upper, t.lower)), Some((0.0002, -0.0002)));
    let b = m.of("B").unwrap();
    assert!((b.upper - 0.000021).abs() < 1e-15 && b.lower == 0.0 && b.fit.as_deref() == Some("H7"));
    for bad in ["tolerance Nope 1mm", "tolerance W -1mm 1mm", "tolerance W 3", "stack G W -W2"] {
        assert!(Family::parse(&format!("family S\nparam W length type 50mm\n{bad}\n")).is_err(), "{bad}");
    }
}
