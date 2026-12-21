// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A mass turns and mirrors as one more step of its form history.

use crate::qa_methods_tests::fx;
use crate::{Form, MassSpec, Model, Target};

fn add(m: &mut Model, level: i64) -> i64 {
    m.add_mass(&MassSpec {
        level,
        name: "M".into(),
        void: false,
        inplace: false,
        form: Form::Cuboid { lo: (0.0, 0.0, 0.0), hi: (4.0, 2.0, 3.0) },
    })
    .unwrap()
}

fn extent(m: &Model, id: i64) -> ((f64, f64), (f64, f64), f64) {
    let b = m.mass_body(id).unwrap();
    let (lo, hi) = b.bbox().unwrap();
    ((lo.x, hi.x), (lo.y, hi.y), b.volume())
}

#[test]
fn a_quarter_turn_swaps_the_sides_keeps_the_volume_and_undoes() {
    let mut f = fx();
    let id = add(&mut f.m, f.l1);
    let (_, _, v0) = extent(&f.m, id);
    f.m.rotate_elements(&[Target::Mass(id)], (0.0, 0.0), std::f64::consts::FRAC_PI_2, false).unwrap();
    let (x, y, v) = extent(&f.m, id);
    assert!((x.1 - x.0 - 2.0).abs() < 1e-9 && (y.1 - y.0 - 4.0).abs() < 1e-9, "{x:?} {y:?}");
    assert!((v - v0).abs() < 1e-9, "volume {v} vs {v0}");
    assert_eq!(f.m.mass(id).unwrap().form.op_kinds(), vec!["cuboid", "turn"], "stored and read back");
    f.m.undo().unwrap();
    assert!(matches!(f.m.mass(id).unwrap().form, Form::Cuboid { .. }));
}

#[test]
fn a_mirror_keeps_the_volume_positive() {
    let mut f = fx();
    let id = add(&mut f.m, f.l1);
    let (_, _, v0) = extent(&f.m, id);
    f.m.mirror_elements(&[Target::Mass(id)], (0.0, 0.0), (0.0, 1.0), false).unwrap();
    let (x, y, v) = extent(&f.m, id);
    assert!((x.0 + 4.0).abs() < 1e-9 && x.1.abs() < 1e-9, "{x:?}");
    assert!(y.0.abs() < 1e-9 && (y.1 - 2.0).abs() < 1e-9, "{y:?}");
    assert!((v - v0).abs() < 1e-9 && v > 0.0, "faces still look outward: {v}");
}

#[test]
fn a_copy_turns_and_the_original_stays() {
    let mut f = fx();
    let id = add(&mut f.m, f.l1);
    f.m.rotate_elements(&[Target::Mass(id)], (0.0, 0.0), std::f64::consts::FRAC_PI_2, true).unwrap();
    let n: i64 = f.m.sql().query_row("SELECT count(*) FROM mass", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 2);
    let (x, _, _) = extent(&f.m, id);
    assert!((x.1 - x.0 - 4.0).abs() < 1e-9, "the original did not turn");
}

#[test]
fn the_turn_step_survives_the_json_round_trip() {
    let form = Form::Turn {
        base: Box::new(Form::Cuboid { lo: (0.0, 0.0, 0.0), hi: (1.0, 1.0, 1.0) }),
        m: [0.0, -1.0, 1.0, 0.0],
        t: (2.0, 3.0),
    };
    let back = Form::from_json(&form.to_json()).unwrap();
    assert_eq!(back, form);
}
