// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Alike bodies cut alike are cut once, and a change works out only what it touches.
use super::*;
use crate::{cancel, v2};

fn made<R>(f: impl FnOnce() -> R) -> (R, u64) {
    let from = booleans_made();
    let r = f();
    (r, booleans_made() - from)
}

fn shown(f: &Family, set: &[(String, Value)], lod: Lod) -> Built {
    f.build_shown(&f.resolve(set, &[]).unwrap(), lod).unwrap()
}

/// Volume of the shown mesh of a body.
fn part_volumes(b: &Built) -> Vec<f64> {
    let p = |i: u32| b.mesh.positions[i as usize];
    let mut v = vec![0.0; b.parts.len()];
    for (t, k) in b.mesh.triangles.iter().zip(&b.mesh.face_of) {
        v[*k as usize] += p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0;
    }
    v.into_iter().filter(|x| *x != 0.0).collect()
}

#[test]
fn an_array_of_alike_bored_bodies_costs_one_boolean_a_level() {
    let row = "family Row\nextrude P rect(0, 0, 83mm, 81mm) z(0, 11mm) array(40, 100mm, 0, 0)\nextrude H void circle(41mm, 40mm, 9.5mm) z(0, 11mm) array(40, 100mm, 0, 0)\n";
    let f = Family::parse(row).unwrap();
    let (b, n) = made(|| shown(&f, &[], Lod::Fine));
    // one on the coarse meshes for the volume, one for the picture
    assert!(n <= 2, "{n} booleans for 40 alike plates");
    let v = part_volumes(&b);
    assert_eq!(v.len(), 40);
    let (plate, hole) = (0.083 * 0.081 * 0.011, std::f64::consts::PI * 0.0095f64.powi(2) * 0.011);
    for x in &v {
        assert!((x - v[0]).abs() < 1e-12 && ((plate - x) / hole - 1.0).abs() < 0.02, "{x}");
    }
    let (again, n) = made(|| shown(&f, &[], Lod::Fine));
    assert_eq!(n, 0, "nothing changed, nothing is worked out");
    assert_eq!((again.mesh.positions, again.mesh.triangles, again.volume), (b.mesh.positions, b.mesh.triangles, b.volume));
}

#[test]
fn turned_and_mirrored_copies_share_the_work_and_stay_solid() {
    let text = "family Wheel\nextrude P rect(200mm, -21mm, 262mm, 22mm) z(0, 13mm) polar(12, 0, 0)\nextrude H void circle(230mm, 3mm, 7.5mm) z(0, 13mm) polar(12, 0, 0)\n";
    let f = Family::parse(text).unwrap();
    let (b, n) = made(|| shown(&f, &[], Lod::Fine));
    assert!(n <= 4, "{n} booleans for 12 turned copies");
    let v = part_volumes(&b);
    assert_eq!(v.len(), 12);
    assert!(v.iter().all(|x| *x > 0.0 && (x - v[0]).abs() < 1e-10), "{v:?}");
    // every copy keeps its hole where the void stood
    for k in 0..12 {
        let a = std::f64::consts::TAU * k as f64 / 12.0;
        let c = v2(0.23 * a.cos() - 0.003 * a.sin(), 0.23 * a.sin() + 0.003 * a.cos());
        let near = b.mesh.positions.iter().map(|p| (v2(p.x, p.y) - c).len()).fold(f64::MAX, f64::min);
        assert!((near - 0.0075).abs() < 1e-4, "copy {k}: {near}");
    }
}

#[test]
fn a_changed_body_is_the_only_one_worked_out_again() {
    let text = "family Bench\nparam A length type 31mm\nparam B length type 32mm\nextrude Pa rect(0, 0, A * 3, 97mm) z(0, 12mm)\nextrude Ha void circle(20mm, 20mm, 6.5mm) z(0, 12mm) cuts(Pa)\nextrude Pb rect(0, 200mm, B * 3, 297mm) z(0, 12mm)\nextrude Hb void circle(20mm, 220mm, 6.5mm) z(0, 12mm) cuts(Pb)\n";
    let f = Family::parse(text).unwrap();
    let set = |a: f64| vec![("A".to_string(), Value::Num(a)), ("B".to_string(), Value::Num(0.0327))];
    let (_, first) = made(|| shown(&f, &set(0.0311), Lod::Fine));
    assert_eq!(first, 4, "two bodies, for the volume and for the picture");
    let (b, n) = made(|| shown(&f, &set(0.0313), Lod::Fine));
    assert_eq!(n, 2, "only the body A changes");
    let fresh = part_volumes(&b);
    assert!((fresh[0] - fresh[1]).abs() > 1e-7);
}

#[test]
fn a_kept_result_still_stops_where_the_work_would() {
    let text = "family Stop\nextrude P rect(0, 0, 87mm, 85mm) z(0, 14mm)\nextrude H void circle(41mm, 40mm, 9.25mm) z(0, 14mm)\n";
    let f = Family::parse(text).unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    let whole = f.build_shown(&r, Lod::Fine).unwrap();
    let t = cancel::Token::new();
    t.cancel();
    let stopped = cancel::scope(&t, || f.build_shown(&r, Lod::Fine));
    assert!(t.heard(), "the stop is met with everything at hand");
    drop(stopped);
    let after = f.build_shown(&r, Lod::Fine).unwrap();
    assert_eq!(after.mesh.triangles.len(), whole.mesh.triangles.len(), "a stop leaves nothing half done behind");
}

#[test]
fn joined_parts_of_an_array_are_joined_once() {
    let text = "family Hooks\nextrude A rect(0, 0, 43mm, 12mm) z(0, 9mm) array(25, 100mm, 0, 0)\nextrude B rect(30mm, 0, 42.5mm, 57mm) z(1mm, 8mm) array(25, 100mm, 0, 0)\ngroup Hook parts(A, B) union\n";
    let f = Family::parse(text).unwrap();
    let (b, n) = made(|| shown(&f, &[], Lod::Fine));
    assert_eq!(n, 1, "25 hooks apart from one another are one hook 25 times");
    let one = 0.043 * 0.012 * 0.009 + 0.0125 * 0.057 * 0.007 - 0.0125 * 0.012 * 0.007;
    assert!((b.volume - 25.0 * one).abs() < 1e-10, "{} {}", b.volume, 25.0 * one);
    assert!((b.mesh.volume() - b.volume).abs() < 1e-10);
}

#[test]
fn different_cuts_worked_out_beside_each_other_are_each_taken_once() {
    let mut text = String::from("family Set\n");
    let radius = |i: usize| 0.0071 + 0.0004 * i as f64;
    for i in 0..10 {
        let x = 120 * i;
        text += &format!("extrude P{i} rect({x}mm, 0, {}mm, 91mm) z(0, 13mm)\nextrude H{i} void circle({}mm, 44mm, {}mm) z(0, 13mm)\n", x + 97, x + 47, radius(i) * 1e3);
    }
    let f = Family::parse(&text).unwrap();
    let (b, n) = made(|| shown(&f, &[], Lod::Fine));
    // each plate on the coarse meshes for the volume and on the fine ones for the picture
    assert!((10..=20).contains(&n), "{n}");
    for (i, v) in part_volumes(&b).iter().enumerate() {
        let (plate, hole) = (0.097 * 0.091 * 0.013, std::f64::consts::PI * radius(i).powi(2) * 0.013);
        assert!(((plate - v) / hole - 1.0).abs() < 0.02, "{i} {v}");
    }
    let (again, n) = made(|| shown(&f, &[], Lod::Fine));
    assert_eq!(n, 0);
    assert_eq!((again.mesh.positions, again.mesh.triangles, again.volume), (b.mesh.positions, b.mesh.triangles, b.volume));
}

#[test]
fn a_joined_group_and_a_void_of_the_same_shape_do_not_share_a_result() {
    let (plate, hole) = ("rect(0, 0, 87mm, 79mm) z(0, 17mm)", "rect(21mm, 23mm, 44mm, 51mm) z(0, 17mm)");
    let joined = format!("family G\nextrude P {plate}\nextrude H {hole}\ngroup Sheet parts(P, H) subtract\n");
    let cut = format!("family V\nextrude P {plate}\nextrude H void {hole}\n");
    let want = (0.087 * 0.079 - 0.023 * 0.028) * 0.017;
    for text in [&joined, &cut, &joined] {
        let v = shown(&Family::parse(text).unwrap(), &[], Lod::Fine).volume;
        assert!((v - want).abs() < 1e-9, "{v} {want}: {text}");
    }
}
