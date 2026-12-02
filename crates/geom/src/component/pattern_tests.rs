// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::validate::{validate, Limits};
use super::*;
use std::f64::consts::PI;

fn built(text: &str) -> Result<Built, FamilyError> {
    let f = Family::parse(text)?;
    let r = f.resolve(&[], &[])?;
    f.build(&r, Lod::Fine)
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-6, "{a} vs {b}");
}

const PLATE: &str = "family Base
category generic
param Steel material type \"Steel\"
param Rows number type 4
param Pitch length type 90mm
extrude Plate rect(-100mm, -200mm, 100mm, 200mm) z(0, 20mm) mat(Steel)
extrude Bolt circle(-60mm, -135mm, 10mm) z(20mm, 80mm) mat(Steel) grid(2, Rows, 120mm, Pitch)
";

#[test]
fn bolt_group_grid_2x4() {
    let b = built(PLATE).unwrap();
    let bolts: Vec<&Part> = b.parts.iter().filter(|p| p.name == "Bolt").collect();
    assert_eq!(bolts.len(), 8);
    assert!(bolts.iter().all(|p| p.material == "Steel" && p.visible));
    let one = bolts[0].volume;
    assert!((one / (PI * 0.0001 * 0.06) - 1.0).abs() < 0.02, "{one}");
    near(b.volume, 0.2 * 0.4 * 0.02 + 8.0 * one);
    // the 3D mesh carries one body per copy (what IFC export and picking read)
    let mut faces: Vec<u32> = b.mesh.face_of.clone();
    faces.dedup();
    assert_eq!(faces.len(), 9);
    // copies span 120 mm in x and 3 × 90 mm in y
    let (lo, hi) = b.bbox_of_parts_named("Bolt");
    near(hi.x - lo.x, 0.14);
    near(hi.y - lo.y, 0.29);
}

#[test]
fn rivet_rows_by_array_with_formula_spacing() {
    let t = "family Angle
param L length type 1m
param N number type 9
extrude Leg rect(0, 0, L, 8mm) z(0, 80mm)
extrude Rivet circle(50mm, -5mm, 8mm) z(20mm, 30mm) array(N, (L - 100mm) / (N - 1), 0, 0) array(2, 0, 0, 30mm)
";
    let f = Family::parse(t).unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    let b = f.build(&r, Lod::Medium).unwrap();
    assert_eq!(b.parts.iter().filter(|p| p.name == "Rivet").count(), 18);
    let (lo, hi) = b.bbox_of_parts_named("Rivet");
    near(lo.x, 0.042);
    near(hi.x, 0.958);
    near(hi.z - lo.z, 0.04);
    // the count follows the parameter
    let r = f.resolve(&[("N".into(), Value::Num(3.0))], &[]).unwrap();
    assert_eq!(f.build(&r, Lod::Medium).unwrap().parts.iter().filter(|p| p.name == "Rivet").count(), 6);
}

impl Built {
    fn bbox_of_parts_named(&self, n: &str) -> (crate::math::V3, crate::math::V3) {
        let mut lo = crate::math::v3(f64::MAX, f64::MAX, f64::MAX);
        let mut hi = crate::math::v3(f64::MIN, f64::MIN, f64::MIN);
        for (t, f) in self.mesh.triangles.iter().zip(&self.mesh.face_of) {
            if self.parts[*f as usize].name == n {
                for &i in t {
                    let p = self.mesh.positions[i as usize];
                    lo = crate::math::v3(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
                    hi = crate::math::v3(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
                }
            }
        }
        (lo, hi)
    }
}

#[test]
fn polar_bolt_circle() {
    let t = "family Flange
param R length type 100mm
revolve Disc poly(0,0, 150mm,0, 150mm,20mm, 0,20mm) axis(0, 0)
extrude Bolt circle(R, 0, 8mm) z(20mm, 50mm) polar(6, 0, 0)
";
    let b = built(t).unwrap();
    assert_eq!(b.parts.iter().filter(|p| p.name == "Bolt").count(), 6);
    let (lo, hi) = b.bbox_of_parts_named("Bolt");
    near(hi.x, 0.108);
    near(lo.x, -0.108);
    near(hi.y, -lo.y);
    // a part sweep puts the last copy at its end: 3 copies over 90 degrees
    let t = t.replace("polar(6, 0, 0)", "polar(3, 0, 0, 90deg)");
    let (lo, hi) = built(&t).unwrap().bbox_of_parts_named("Bolt");
    near(hi.y, 0.108);
    near(lo.x, -0.008);
}

#[test]
fn pattern_text_round_trips() {
    let canon = ddcf::fmt(PLATE).unwrap();
    assert!(canon.contains("grid(2, Rows, 120mm, Pitch)"), "{canon}");
    assert_eq!(Family::parse(&canon).unwrap().solids, Family::parse(PLATE).unwrap().solids);
    let f = Family::parse(PLATE).unwrap();
    assert!(matches!(f.solids[1].pattern[0], Pattern::Grid(_)));
    // a text without patterns parses as before
    assert!(f.solids[0].pattern.is_empty());
}

#[test]
fn refusals_list_the_allowed_words() {
    let e = |line: &str| Family::parse(&format!("{PLATE}{line}\n")).unwrap_err().to_string();
    let c = e("connector Inlet pipe water at(0, 0, 0) dir(0, 0, 1) size(15mm)");
    assert!(c.contains("cold_water") && c.contains("cable_tray"), "{c}");
    assert!(Family::parse(&format!("{PLATE}connector Inlet pipe cold_water at(0, 0, 0) dir(0, 0, 1) size(15mm)\n")).is_ok());
    assert!(e("param Q lenght type 1mm").contains("length, angle"));
    assert!(e("extrude Z rect(0, 0, Pich, 1mm) z(0, 1mm)").contains("Pitch"));
    assert!(e("extrude Z rect(0, 0, 1mm, 1mm) z(0, 1mm) color(1)").contains("mat"));
}

#[test]
fn guide_examples_parse() {
    for line in [
        "param Lid bool type true",
        "blend Hole rect(-9mm, -9mm, 9mm, 9mm) rect(-5mm, -5mm, 5mm, 5mm) z(0, 20mm) void",
        "type \"Default\"",
    ] {
        let t = format!("{PLATE}{line}\n");
        assert!(built(&t).is_ok(), "{line}: {:?}", built(&t).err());
    }
}

#[test]
fn bad_counts_are_refused() {
    for bad in ["grid(0, 4, 1mm, 1mm)", "grid(2.5, 4, 1mm, 1mm)", "grid(-2, 4, 1mm, 1mm)", "array(5000, 1mm, 0, 0)", "grid(Pitch, 4, 1mm, 1mm)"] {
        let t = PLATE.replace("grid(2, Rows, 120mm, Pitch)", bad);
        assert!(built(&t).is_err(), "{bad} builds");
        assert!(!validate(&t, &Limits::default()).ok, "{bad} validates");
    }
    assert!(Family::parse(&PLATE.replace("grid(2, Rows, 120mm, Pitch)", "grid(2, 4)")).is_err());
    assert!(Family::parse(&PLATE.replace("grid(2, Rows, 120mm, Pitch)", "grid(2, Nope, 1mm, 1mm)")).is_err());
    let many: String = (0..3).map(|k| format!("extrude X{k} circle(0, 0, 1mm) z(0, 9mm) array(2000, 1mm, 0, 0)
")).collect();
    assert!(built(&format!("{PLATE}{many}")).is_err(), "family total is bounded");
    assert!(validate(PLATE, &Limits::default()).ok);
}

/// The steel end-plate joint written part by part and with patterns builds the same body.
#[test]
fn end_plate_joint_with_patterns_matches_the_enumerated_one() {
    let (old, new) = (include_str!("endplate_old.ddcf"), include_str!("endplate_new.ddcf"));
    assert!(new.len() * 2 < old.len(), "{} vs {}", new.len(), old.len());
    let (a, b) = (built(old).unwrap(), built(new).unwrap());
    assert_eq!(a.parts.len(), b.parts.len());
    assert_eq!(b.parts.iter().filter(|p| p.name == "Nut").count(), 8);
    assert!((a.volume - b.volume).abs() < 1e-9, "{} vs {}", a.volume, b.volume);
    for t in [old, new] {
        let rep = validate(t, &Limits::default());
        assert!(rep.ok, "{:?}", rep.findings);
    }
}
