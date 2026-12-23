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

const TWO_PINS: &str = "begin
family Plate
ref Under z = 0mm
ref Over z = 10mm
ref Cross x = 70mm
extrude Body rect(0, 0, 100mm, 60mm) z(0, 10mm)
extrude Left circle(20mm, 30mm, 5mm) z(0, 10mm) void
extrude Right circle(70mm, 30mm, 5mm) z(0, 10mm) void
end
begin
family Pin
ref Mid x = 0mm
ref Foot z = 0mm
extrude Shank circle(0, 0, 4mm) z(0, 40mm)
end
";

fn report(lines: &str) -> (Family, super::mate::MateReport) {
    let f = Family::parse(&format!("family Jig\n{lines}{TWO_PINS}")).unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    let report = f.ext.mate_report(&f, &r).unwrap();
    (f, report)
}

#[test]
fn a_face_that_clocks_a_part_on_its_axis_repeats_nothing() {
    let (_, m) = report(
        "nest Base Plate at(0, 0, 0)\nnest Stud Pin at(1m, 1m, 0)\n\
         mate axis Base.Right Stud.Shank\nmate flush Base.Cross Stud.Mid\n",
    );
    assert!(m.redundant.is_empty(), "{:?}", m.redundant);
}

#[test]
fn two_axes_hold_the_turn_of_a_part() {
    for start in ["0deg", "35deg"] {
        let (f, m) = report(&format!(
            "nest Base Plate at(0, 0, 0)\nnest Lid Plate at(1m, 0, 0) rot({start})\n\
             mate axis Base.Left Lid.Left\nmate axis Base.Right Lid.Right\nmate flush Base.Over Lid.Under\n"
        ));
        assert!(m.free.is_empty() && m.redundant.is_empty(), "{start}: {:?} {:?}", m.free, m.redundant);
        let r = f.resolve(&[], &[]).unwrap();
        let lid = f.ext.nest_places(&r).unwrap().remove(1);
        assert!(close(lid.at, [0.0, 0.0, 0.01]) && lid.rot.abs() < 1e-9, "{start}: {:?} {}", lid.at, lid.rot);
    }
}

/// Every order of the lines, by the next permutation of their indices.
fn orders(n: usize) -> Vec<Vec<usize>> {
    if n == 0 {
        return vec![vec![]];
    }
    orders(n - 1)
        .into_iter()
        .flat_map(|p| (0..n).map(move |at| {
            let mut q = p.clone();
            q.insert(at, n - 1);
            q
        }))
        .collect()
}

/// A lid on two pins that stand in the base: the pins decide its turn.
#[test]
fn dowel_pins_place_a_lid_the_same_in_any_order_of_the_mates() {
    let parts = "nest Base Plate at(0, 0, 0)\nnest One Pin at(1m, 0, 0)\nnest Two Pin at(2m, 0, 0)\nnest Lid Plate at(3m, 0, 0) rot(35deg)\n";
    let mates = [
        "mate axis Base.Left One.Shank",
        "mate axis Base.Right Two.Shank",
        "mate axis Lid.Left One.Shank",
        "mate axis Lid.Right Two.Shank",
        "mate flush Base.Over Lid.Under",
        "mate flush Base.Under One.Foot",
        "mate flush Base.Under Two.Foot",
    ];
    let mut first: Option<super::mate::MateReport> = None;
    for order in orders(mates.len()).into_iter().step_by(311) {
        let lines: String = order.iter().map(|&k| format!("{}\n", mates[k])).collect();
        let (_, m) = report(&format!("{parts}{lines}"));
        for (name, at, rot) in [("Lid", [0.0, 0.0, 0.01], 0.0), ("One", [0.02, 0.03, 0.0], 0.0), ("Two", [0.07, 0.03, 0.0], 0.0)] {
            let got = m.places[name];
            assert!(close(got.0, at), "{order:?} {name}: {:?}", got.0);
            assert!(name != "Lid" || (got.1 - rot).abs() < 1e-9, "{order:?}: {}", got.1);
        }
        // the pins are round: they alone can still turn, and no mate repeats another
        let spinning: Vec<&str> = m.free.iter().map(|f| f.0.as_str()).collect();
        assert_eq!(spinning, ["One", "Two"], "{order:?}");
        assert!(m.redundant.is_empty(), "{order:?}: {:?}", m.redundant);
        let same = first.get_or_insert_with(|| m.clone());
        assert_eq!((&same.free, &same.redundant), (&m.free, &m.redundant), "{order:?}");
    }
}

/// Crossed pins turn the lid half round: (70, 30) turned by 180 degrees and moved by (90, 60)
/// is (20, 30), and (20, 30) so is (70, 30).
#[test]
fn crossed_axes_turn_a_part_half_round() {
    let (_, m) = report(
        "nest Base Plate at(0, 0, 0)\nnest Lid Plate at(1m, 0, 0)\n\
         mate axis Base.Left Lid.Right\nmate axis Base.Right Lid.Left\nmate flush Base.Over Lid.Under\n",
    );
    let (at, rot) = m.places["Lid"];
    assert!(close(at, [0.09, 0.06, 0.01]) && (rot.cos() + 1.0).abs() < 1e-9, "{at:?} {rot}");
    assert!(m.free.is_empty() && m.redundant.is_empty(), "{:?} {:?}", m.free, m.redundant);
}

#[test]
fn a_repeated_or_conflicting_mate_has_the_same_words_in_any_order() {
    let parts = "nest Base Plate at(0, 0, 0)\nnest Stud Pin at(1m, 1m, 0)\n";
    for (extra, fails) in [("mate distance 10mm Base.Under Stud.Foot", false), ("mate distance 40mm Base.Under Stud.Foot", true)] {
        let mates = ["mate axis Base.Right Stud.Shank", "mate flush Base.Over Stud.Foot", extra];
        let said: std::collections::BTreeSet<String> = orders(mates.len())
            .iter()
            .map(|o| {
                let lines: String = o.iter().map(|&k| format!("{}\n", mates[k])).collect();
                let f = Family::parse(&format!("family Jig\n{parts}{lines}{TWO_PINS}")).unwrap();
                match f.resolve(&[], &[]).and_then(|r| f.ext.mate_report(&f, &r)) {
                    Ok(m) => format!("{:?}", m.redundant),
                    Err(e) => e.to_string(),
                }
            })
            .collect();
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(said.iter().next().unwrap().contains("conflict"), fails, "{said:?}");
    }
}

#[test]
fn a_frame_takes_the_datums_its_kind_allows() {
    let parts = "nest Base Plate at(0, 0, 0)\n";
    let ok = "datum A Base.Under\ngtol Base.Over parallelism 0.05mm datum A\ngtol Base.Over flatness 0.02mm\n";
    let f = family(&format!("{parts}{ok}")).unwrap();
    assert_eq!(f.ext.marks.frames[0].datums, ["A"]);
    assert!((f.ext.marks.frames[1].value - 2e-5).abs() < 1e-12);
    for (line, says) in [
        ("gtol Base.Over flatness 0.05mm datum A", "takes no datum"),
        ("gtol Base.Over parallelism 0.05mm", "needs a datum"),
        ("gtol Base.Over parallelism 0.05mm datum B", "no datum B"),
        ("gtol Base.Over waviness 0.05mm", "a frame is one of"),
        ("gtol Gone.Over flatness 0.05mm", "no part named Gone"),
        ("gtol Base.Over flatness 0mm", "wider than zero"),
    ] {
        let e = family(&format!("{parts}datum A Base.Under\n{line}\n")).unwrap_err();
        assert!(e.contains(says), "{line}: {e}");
    }
}
