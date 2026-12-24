// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::component::{Family, Lod};

const DOOR: &str = "ddcf 4
family Door
category door
host wall
extrude Leaf rect(0, 0, 900mm, 40mm) z(10mm, 2100mm)
joint Swing hinge moves(Leaf) at(0, 0, 0) dir(z) range(0deg, 90deg)
";

fn door() -> (Motion, Vec<Tri>) {
    let f = Family::parse(DOOR).unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    let b = f.build_shown(&r, Lod::Fine).unwrap();
    let tris = b.mesh.triangles.iter().map(|t| t.map(|i| b.mesh.positions[i as usize])).collect();
    (f.motion(&r).unwrap(), tris)
}

/// A needle half a millimetre wide at `r` from the origin, `deg` from the x axis.
fn needle(r: f64, deg: f64) -> Tri {
    let (s, c) = deg.to_radians().sin_cos();
    let p = v3(r * c, r * s, 1.0);
    [p, p + v3(0.0005, 0.0, 0.0), p + v3(0.0, 0.0, 0.05)]
}

fn degrees(path: &Path, leaf: &[Moving], t: &Tri) -> Option<f64> {
    leaf.iter()
        .filter_map(|m| first_contact(path, m, Other::Still(t), 1.0))
        .map(|c| path.value(c.u).to_degrees())
        .min_by(f64::total_cmp)
}

fn path(motion: &Motion) -> Path<'_> {
    Path::new(motion, Rigid::ID, 0, motion.joints[0].max)
}

#[test]
fn a_needle_is_not_stepped_over() {
    let (motion, tris) = door();
    let leaf = shrunk(0, 0, &tris);
    // the leading face of the leaf stands SHRINK inside 40 mm
    let want = 64.0 - (0.037f64 / 0.85).asin().to_degrees();
    let got = degrees(&path(&motion), &leaf, &needle(0.85, 64.0)).expect("contact");
    assert!((got - want).abs() < 0.2, "{got} {want}");
    assert_eq!(degrees(&path(&motion), &leaf, &needle(0.95, 45.0)), None);
    assert_eq!(degrees(&path(&motion), &leaf, &needle(0.85, 120.0)), None);
}

#[test]
fn what_only_touches_in_the_drawn_position_is_not_a_meeting() {
    let (motion, tris) = door();
    let leaf = shrunk(0, 0, &tris);
    // the floor under the leaf, 10 mm below, and a jamb face against its hinge edge
    let floor = [v3(-1.0, -1.0, 0.0), v3(2.0, -1.0, 0.0), v3(0.0, 2.0, 0.0)];
    let jamb = [v3(0.0, 0.0, 0.0), v3(0.0, 0.0, 2.2), v3(0.0, -0.2, 0.0)];
    for t in [floor, jamb] {
        assert!(!leaf.iter().any(|m| meets_drawn(&path(&motion), m, &t)));
        assert_eq!(degrees(&path(&motion), &leaf, &t), None, "{t:?}");
    }
}

#[test]
fn two_leaves_meet_at_some_pair_of_positions() {
    let (motion, tris) = door();
    let leaf = shrunk(0, 0, &tris);
    let a = path(&motion);
    // the same door turned round, hinged 1.2 m away: each alone is clear of the other
    let facing = |x: f64| {
        let turned = Rigid::about(v3(x / 2.0, 0.6, 0.0), v3(0.0, 0.0, 1.0), std::f64::consts::PI);
        Path::new(&motion, turned, 0, motion.joints[0].max)
    };
    let meets = |b: &Path| leaf.iter().any(|m| leaf.iter().any(|o| first_contact(&a, m, Other::Moving(b, o), 1.0).is_some()));
    assert!(meets(&facing(0.9)));
    assert!(!meets(&facing(6.0)));
}

#[test]
fn swing_a_jumping_drive_is_not_checked_and_does_not_recurse() {
    let text = format!(
        "{DOOR}extrude Flap rect(0, 100mm, 400mm, 140mm) z(10mm, 2100mm)\n\
         joint Flap2 hinge moves(Flap) at(0, 100mm, 0) dir(z) drive(if(Swing > 45deg, 30deg, 0deg))\n"
    );
    let f = Family::parse(&text).unwrap();
    let motion = f.motion(&f.resolve(&[], &[]).unwrap()).unwrap();
    let p = path(&motion);
    assert!(!p.checkable());
    let m = Moving { joint: 1, body: 0, tri: needle(0.3, 10.0) };
    assert_eq!(first_contact(&p, &m, Other::Still(&needle(0.3, 20.0)), 1.0), None);
}

#[test]
fn swing_rates_follow_linear_drives() {
    let text = format!(
        "{DOOR}extrude Flap rect(0, 100mm, 400mm, 140mm) z(10mm, 2100mm)\n\
         joint Flap2 hinge moves(Flap) at(0, 100mm, 0) dir(z) drive(-Swing * 2)\n"
    );
    let f = Family::parse(&text).unwrap();
    let motion = f.motion(&f.resolve(&[], &[]).unwrap()).unwrap();
    let rates = motion.rates(0, 0.5);
    assert!((rates[0] - 0.5).abs() < 1e-12 && (rates[1] - 1.0).abs() < 1e-12, "{rates:?}");
}

#[test]
fn clear_width_is_the_widest_free_stretch() {
    let jamb = |x0: f64, x1: f64| [v3(x0, 0.0, 0.0), v3(x1, 0.0, 2.0), v3(x0, 0.1, 2.0)];
    let w = clear_width([jamb(0.0, 0.05), jamb(0.85, 0.9)].into_iter(), 0.0, 0.9, 0.2, 1.8);
    assert!((w - 0.8).abs() < 1e-9, "{w}");
}
