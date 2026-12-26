// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::{ddcf, Built, Family, Lod};

pub(crate) const DOOR: &str = "ddcf 4
family Door
category door
host wall
extrude Leaf rect(0, 0, 900mm, 40mm) z(10mm, 2100mm)
joint Swing hinge moves(Leaf) at(0, 0, 0) dir(z) range(0deg, 90deg)
";

fn family(text: &str) -> Family {
    Family::parse(text).unwrap_or_else(|e| panic!("{e}"))
}

fn built(f: &Family, set: &str) -> Built {
    let iv = f.assignments(set).unwrap();
    let r = f.resolve(&[], &iv).unwrap();
    f.build_shown(&r, Lod::Fine).unwrap()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn joint_turns_the_leaf_and_keeps_its_volume() {
    let f = family(DOOR);
    let (shut, open) = (built(&f, ""), built(&f, "joint:Swing=90deg"));
    assert!(near(shut.bbox[1].x, 0.9) && near(shut.bbox[1].y, 0.04), "{:?}", shut.bbox);
    let [lo, hi] = open.bbox;
    assert!(near(lo.x, -0.04) && near(hi.x, 0.0) && near(lo.y, 0.0) && near(hi.y, 0.9), "{lo:?} {hi:?}");
    assert!(near(shut.volume, open.volume));
}

#[test]
fn joint_position_outside_its_limits_is_refused() {
    let f = family(DOOR);
    for bad in ["joint:Swing=91deg", "joint:Swing=-1deg"] {
        let iv = f.assignments(bad).unwrap();
        let e = f.resolve(&[], &iv).unwrap_err().to_string();
        assert!(e.contains("out of range"), "{e}");
    }
    assert!(f.assignments("joint:Lid=1deg").unwrap_err().contains("unknown joint Lid"));
}

#[test]
fn joint_values_follow_couplings_and_round_trip() {
    let f = family(
        "ddcf 4
family Gears
param Ratio number type 2
extrude A circle(0, 0, 50mm) z(0, 10mm)
extrude B circle(150mm, 0, 100mm) z(0, 10mm)
extrude C rect(0, 200mm, 100mm, 220mm) z(0, 10mm)
joint Drive hinge moves(A) at(0, 0, 0) dir(z) range(-360deg, 360deg)
joint Wheel hinge moves(B) at(150mm, 0, 0) dir(z) drive(-Drive / Ratio)
joint Rack slide moves(C) dir(x) drive(Drive / 360deg * 120mm)
",
    );
    let m = f.motion(&f.resolve(&[], &[]).unwrap()).unwrap();
    let v = m.values(&[("Drive".into(), std::f64::consts::PI)]);
    assert!(near(v[1], -std::f64::consts::FRAC_PI_2), "{v:?}");
    assert!(near(v[2], 0.06), "{v:?}");
    let iv = f.assignments("joint:Drive=180deg").unwrap();
    let text = f.assignments_text(&iv);
    assert_eq!(f.assignments(&text).unwrap(), iv, "{text}");
    let iv = f.assignments("joint:Wheel=10deg").unwrap();
    assert!(f.resolve(&[], &iv).unwrap_err().to_string().contains("follows another joint"));
}

#[test]
fn joint_slides_and_carries_the_joint_on_it() {
    let f = family(
        "ddcf 4
family Jib
extrude Carriage rect(0, 0, 100mm, 100mm) z(0, 100mm)
extrude Boom rect(100mm, 0, 1100mm, 100mm) z(0, 100mm)
joint Travel slide moves(Carriage) dir(0, 1, 0) range(0, 2m)
joint Turn hinge moves(Boom) at(100mm, 0, 0) dir(z) range(0deg, 90deg) on(Travel)
",
    );
    let b = built(&f, "joint:Travel=1m, joint:Turn=90deg");
    let [lo, hi] = b.bbox;
    assert!(near(lo.x, 0.0) && near(hi.x, 0.1) && near(lo.y, 1.0) && near(hi.y, 2.0), "{lo:?} {hi:?}");
}

#[test]
fn joint_of_a_nested_family_is_reached_by_its_path() {
    let f = family(
        "ddcf 4
family Cabinet
begin
family Drawer
extrude Box rect(0, 0, 400mm, 300mm) z(0, 100mm)
joint Pull slide moves(Box) dir(0, -1, 0) range(0, 250mm)
end
extrude Body rect(0, 0, 400mm, 300mm) z(200mm, 300mm)
nest Low Drawer at(1m, 0, 0)
",
    );
    let m = f.motion(&f.resolve(&[], &[]).unwrap()).unwrap();
    assert_eq!(m.joints.iter().map(|j| j.name.as_str()).collect::<Vec<_>>(), ["Low/Pull"]);
    let b = built(&f, "joint:Low/Pull=250mm");
    assert!(near(b.bbox[0].y, -0.25) && near(b.bbox[1].x, 1.4), "{:?}", b.bbox);
}

#[test]
fn joint_tells_the_door_operation_only_where_it_is_settled() {
    let op = |text: &str| {
        let f = family(text);
        f.door_operation(&f.resolve(&[], &[]).unwrap())
    };
    assert_eq!(op(DOOR), Some("SINGLE_SWING_LEFT"));
    // opening away from +y: left or right is not settled
    assert_eq!(op(&DOOR.replace("dir(z)", "dir(-z)").replace("range(0deg, 90deg)", "range(0deg, 90deg)")), None);
    let double = DOOR.to_string() + "extrude Second rect(1m, 0, 1900mm, 40mm) z(10mm, 2100mm)\njoint Other hinge moves(Second) at(1900mm, 0, 0) dir(z) drive(-Swing)\n";
    assert_eq!(op(&double), Some("DOUBLE_DOOR_SINGLE_SWING"));
    let sliding = DOOR.replace("hinge moves(Leaf) at(0, 0, 0) dir(z) range(0deg, 90deg)", "slide moves(Leaf) dir(-x) range(0, 850mm)");
    assert_eq!(op(&sliding), Some("SLIDING_TO_LEFT"));
}

#[test]
fn joint_needs_format_four_and_older_files_read_as_before() {
    let old = DOOR.replace("ddcf 4", "ddcf 2");
    let e = Family::parse(&old).unwrap_err().to_string();
    assert!(e.contains("ddcf 4"), "{e}");
    let newer = DOOR.replace("ddcf 4", "ddcf 5");
    let e = Family::parse(&newer).unwrap_err().to_string();
    assert!(e.contains("unsupported format '5'"), "{e}");
    assert!(ddcf::fmt(DOOR).unwrap().starts_with("ddcf 4\n"));
    let plain: String = DOOR.lines().filter(|l| !l.starts_with("joint")).map(|l| format!("{l}\n")).collect();
    assert!(ddcf::fmt(&plain).unwrap().starts_with("ddcf 2\n"));
}

#[test]
fn joint_mistakes_name_what_is_wrong() {
    for (from, to, said) in [
        ("moves(Leaf)", "moves(Lid)", "unknown body 'Lid'"),
        ("range(0deg, 90deg)", "", "needs range"),
        ("at(0, 0, 0)", "", "needs at"),
        ("dir(z)", "dir(z) on(Other)", "write joint Other before"),
        ("range(0deg, 90deg)", "drive(Nothing)", "no earlier joint or parameter"),
    ] {
        let e = Family::parse(&DOOR.replace(from, to)).unwrap_err().to_string();
        assert!(e.contains(said), "{to}: {e}");
    }
}

#[test]
fn joint_draws_the_swing_in_plan_only_without_a_drawn_symbol() {
    let reach = |b: &Built| b.plan.iter().flat_map(|l| [l.0, l.1]).map(|p| p.y).fold(0.0, f64::max);
    let own = built(&family(DOOR), "");
    assert!(reach(&own) > 0.88, "{}", reach(&own));
    let drawn = format!("{DOOR}symbol rect(0, 0, 900mm, 40mm) show(coarse, medium, fine, plan)\n");
    assert!(reach(&built(&family(&drawn), "")) < 0.05);
}

#[test]
fn joint_position_is_not_a_type_value_and_takes_a_unit() {
    let typed = format!("{DOOR}\ntype Open joint:Swing=30deg\n");
    assert!(Family::parse(&typed).unwrap_err().to_string().contains("type cannot set"));
    let f = Family::parse(DOOR).unwrap();
    let at = [("joint:Swing".to_string(), crate::component::Value::Text("30deg".into()))];
    let r = f.resolve(&[], &at).unwrap();
    assert!((r.num("joint:Swing").unwrap() - 30f64.to_radians()).abs() < 1e-9);
}
