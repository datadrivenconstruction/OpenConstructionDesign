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

fn refused(text: &str) -> String {
    match built(text) {
        Ok(b) => panic!("built, volume {}", b.volume),
        Err(e) => e.to_string(),
    }
}

#[test]
fn a_union_group_counts_the_overlap_once() {
    // 2 m3 and 4 m3 sharing 1 m3
    let b = built("family U
extrude A rect(0, 0, 2m, 1m) z(0, 1m) mat(\"Steel\")
extrude B rect(1m, 0, 3m, 1m) z(0, 2m)
group Block parts(A, B) union
")
    .unwrap();
    near(b.volume, 5.0);
    let block: Vec<&Part> = b.parts.iter().filter(|p| !p.void).collect();
    assert_eq!(block.len(), 1, "one body of the group's name");
    assert_eq!((block[0].name.as_str(), block[0].material.as_str()), ("Block", "Steel"));
    near(block[0].volume, 5.0);
    assert!(b.mesh.face_of.iter().all(|&f| f == 0));
    near(b.bbox[1].x, 3.0);
    near(b.bbox[1].z, 2.0);
}

#[test]
fn a_perforated_panel_is_a_plate_less_an_array_of_holes() {
    // 15 square holes 20 x 20 mm through a 400 x 200 x 10 mm plate; the hole tool runs past both faces
    let b = built("family Panel
param Nx number type 5
param Gap length type 60mm
extrude Plate rect(-200mm, -100mm, 200mm, 100mm) z(0, 10mm) mat(\"Steel\")
extrude Hole rect(-130mm, -60mm, -110mm, -40mm) z(-1mm, 11mm) grid(Nx, 3, Gap, 50mm)
group Sheet parts(Plate, Hole) subtract
")
    .unwrap();
    near(b.volume, 0.4 * 0.2 * 0.01 - 15.0 * 0.02 * 0.02 * 0.01);
    assert_eq!(b.parts.len(), 1);
    // the count is a parameter
    let f = Family::parse("family Panel
param Nx number type 5
extrude Plate rect(-200mm, -100mm, 200mm, 100mm) z(0, 10mm)
extrude Hole rect(-130mm, -60mm, -110mm, -40mm) z(-1mm, 11mm) grid(Nx, 3, 60mm, 50mm)
group Sheet parts(Plate, Hole) subtract
")
    .unwrap();
    let r = f.resolve(&[("Nx".into(), Value::Num(2.0))], &[]).unwrap();
    near(f.build(&r, Lod::Fine).unwrap().volume, 0.4 * 0.2 * 0.01 - 6.0 * 0.02 * 0.02 * 0.01);
}

#[test]
fn an_intersect_group_keeps_what_the_parts_share() {
    let b = built("family I
extrude A rect(0, 0, 2m, 2m) z(0, 2m)
extrude B rect(1m, 1m, 3m, 3m) z(-1m, 1m)
group Core parts(A, B) intersect
")
    .unwrap();
    near(b.volume, 1.0);
    // a 1 m square and itself turned 45 degrees share a regular octagon of 2 (sqrt 2 - 1) m2
    let o = built("family O
extrude A rect(-0.5m, -0.5m, 0.5m, 0.5m) z(0, 1m)
extrude B rect(-0.5m, -0.5m, 0.5m, 0.5m) z(-0.1m, 1.1m) turn(45deg)
group Oct parts(A, B) intersect
")
    .unwrap();
    near(o.volume, 2.0 * (2f64.sqrt() - 1.0));
}

#[test]
fn a_mirrored_bracket_joins_its_image() {
    // an arm and its mirror image overlap 100 mm at the middle, a web stands across both
    let b = built("family Bracket
param T length type 10mm
extrude Arm rect(-50mm, 0, 300mm, 80mm) z(0, T) mirror(x, 0)
extrude Web rect(-100mm, 0, 100mm, T) z(0, 120mm)
group Body parts(Arm, Web) union
")
    .unwrap();
    let arms = 0.6 * 0.08 * 0.01;
    let web = 0.2 * 0.01 * 0.12;
    let shared = 0.2 * 0.01 * 0.01;
    near(b.volume, arms + web - shared);
    near(b.bbox[0].x, -0.3);
    near(b.bbox[1].x, 0.3);
}

#[test]
fn a_thread_is_a_helix_swept_round_a_core() {
    // a 60 degree profile on a helix of 2 mm pitch, joined to its core: more than the core, less
    // than core and thread counted apart
    let t = "family Bolt
param P length type 2mm
param Turns number type 6
extrude Core circle(0, 0, 4.4mm) z(0, 16mm) mat(\"Steel\")
sweep Thread poly(0.2mm, -0.9mm, 0.2mm, 0.9mm, -0.9mm, 0) path(4.3mm, 0, 2mm, arc(Turns * 360deg, 0, 0, Turns * P))
group Shank parts(Core, Thread) union
";
    let b = built(t).unwrap();
    let core = PI * 0.0044f64.powi(2) * 0.016;
    let apart = built(&t.replace("group Shank parts(Core, Thread) union\n", "")).unwrap().volume;
    assert!(b.volume > core * 1.01 && b.volume < apart - 1e-9, "{} {core} {apart}", b.volume);
    assert_eq!(b.parts.len(), 1);
    // a cosmetic thread is a stand-in: drawn, never counted
    let c = built(&t.replace("group Shank parts(Core, Thread) union\n", "").replace(") path(4.3mm", ") alt path(4.3mm")).unwrap();
    assert!((c.volume / core - 1.0).abs() < 0.01, "{} {core}", c.volume);
}

#[test]
fn a_boolean_group_says_what_is_wrong() {
    let m = refused("family E
extrude A rect(0, 0, 1m, 1m) z(0, 1m)
extrude B rect(2m, 0, 3m, 1m) z(0, 1m)
group G parts(A, B) intersect
");
    assert!(m.contains("intersect leaves nothing: the parts do not overlap"), "{m}");
    let m = refused("family E
extrude A rect(0, 0, 1m, 1m) z(0, 1m)
extrude B rect(-1m, -1m, 2m, 2m) z(-1m, 2m)
group G parts(A, B) subtract
");
    assert!(m.contains("subtract leaves nothing"), "{m}");
    let m = refused("family E
extrude A rect(0, 0, 1m, 1m) z(0, 1m)
extrude B rect(0, 0, 1m, 1m) z(0, 1m) void
group G parts(A, B) union
");
    assert!(m.contains("B is a void or a stand-in"), "{m}");
    let m = refused("family E
extrude A rect(0, 0, 1m, 1m) z(0, 1m)
group G parts(A) union
");
    assert!(m.contains("two or more bodies"), "{m}");
    let m = refused("family E
extrude A rect(0, 0, 1m, 1m) z(0, 1m)
extrude B rect(0, 0, 1m, 1m) z(1m, 2m)
extrude H circle(0.5m, 0.5m, 0.1m) z(0, 2m) void cuts(A)
group G parts(A, B) union
");
    assert!(m.contains("A is joined into G; name that group"), "{m}");
    let m = refused("family E
extrude A rect(0, 0, 1m, 1m) z(0, 1m)
extrude B rect(0, 0, 1m, 1m) z(1m, 2m)
group G parts(A, B) union intersect
");
    assert!(m.contains("one of union, subtract or intersect"), "{m}");
}

#[test]
fn a_void_cuts_the_joined_body() {
    let b = built("family V
extrude A rect(0, 0, 1m, 1m) z(0, 1m)
extrude B rect(0.5m, 0, 1.5m, 1m) z(0, 1m)
extrude H rect(0.2m, 0.2m, 0.4m, 0.4m) z(0, 1m) void cuts(G)
group G parts(A, B) union
")
    .unwrap();
    near(b.volume, 1.5 - 0.04);
}

#[test]
fn the_operation_pictures_build() {
    let fam = |t: &str| built(t).unwrap_or_else(|e| panic!("{e}\n{t}"));
    let panel = fam(include_str!("../../../../tests/shots/ops2/fam/panel.ddcf"));
    // 14 x 9 round holes of 12 mm through a 600 x 400 x 3 mm sheet
    let exact = 0.6 * 0.4 * 0.003 - 126.0 * PI * 0.012f64.powi(2) * 0.003;
    assert!((panel.volume / exact - 1.0).abs() < 2e-3, "{} vs {exact}", panel.volume);
    assert_eq!(panel.parts.len(), 1);
    let bracket = fam(include_str!("../../../../tests/shots/ops2/fam/bracket.ddcf"));
    near(bracket.bbox[0].x, -0.15);
    near(bracket.bbox[1].x, 0.15);
    let bolt = fam(include_str!("../../../../tests/shots/ops2/fam/bolt.ddcf"));
    near(bolt.bbox[1].z, 0.05 + 0.6 * 0.016);
    assert_eq!(bolt.parts.len(), 1);
    let plate = fam(include_str!("../../../../tests/shots/ops2/fam/plate.ddcf"));
    assert!(plate.volume < 0.4 * 0.12 * 0.012, "the title is engraved: {}", plate.volume);
    let fan = fam(include_str!("../../../../tests/shots/ops2/fam/fan.ddcf"));
    assert_eq!(fan.parts.iter().filter(|p| p.name == "Rotor").count(), 1);
}

fn shut(b: &Built) -> bool {
    meshbody::MeshBody::new(b.mesh.positions.clone(), b.mesh.triangles.clone()).map(|m| m.welded().closed()).unwrap_or(false)
}

#[test]
fn lettering_is_engraved_and_raised_by_boolean_groups() {
    let base = 0.4 * 0.12 * 0.012;
    // the letters alone, 3 mm and 2 mm deep: outline area times depth (letters of one contour
    // each; where a font's contours overlap, the boolean takes their true union)
    let deep = built("family L\nextrude T letters(\"HILT 1\", 0, 0, 50mm, 360mm) z(9mm, 12mm)").unwrap().volume;
    let high = built("family L\nextrude T letters(\"HILT 1\", 0, 0, 50mm, 360mm) z(12mm, 14mm)").unwrap().volume;
    let plate = "family P
extrude Base rect(-200mm, -60mm, 200mm, 60mm) z(0, 12mm)
extrude T letters(\"HILT 1\", 0, 0, 50mm, 360mm) z(9mm, 13mm)
group Plate parts(Base, T) subtract
";
    let e = built(plate).unwrap();
    assert!((e.volume - (base - deep)).abs() < 1e-12, "{} vs {}", e.volume, base - deep);
    assert!(shut(&e));
    let r = built(&plate.replace("z(9mm, 13mm)", "z(11mm, 14mm)").replace("subtract", "union")).unwrap();
    assert!((r.volume - (base + high)).abs() < 1e-12, "{} vs {}", r.volume, base + high);
    assert!(shut(&r));
}

#[test]
fn a_joined_thread_is_closed_and_counts_its_overlap_once() {
    let t = "family Bolt
param P length type 2mm
extrude Core circle(0, 0, 4.4mm) z(0, 16mm)
sweep Thread poly(0.2mm, -0.9mm, 0.2mm, 0.9mm, -0.9mm, 0) path(4.3mm, 0, 2mm, arc(6 * 360deg, 0, 0, 6 * P))
group Shank parts(Core, Thread) union
";
    let u = built(t).unwrap();
    assert!(shut(&u));
    // inclusion and exclusion on the same meshes: core + thread - (core and thread)
    let mesh_of = |w: &str| built(&t.replace("group Shank parts(Core, Thread) union", w)).unwrap().volume;
    let core = mesh_of("group S parts(Core, Thread) subtract") + mesh_of("group S parts(Core, Thread) intersect");
    let thread = mesh_of("group S parts(Thread, Core) subtract") + mesh_of("group S parts(Thread, Core) intersect");
    let both = mesh_of("group S parts(Core, Thread) intersect");
    assert!((u.volume - (core + thread - both)).abs() < 1e-12, "{} vs {}", u.volume, core + thread - both);
    assert!(both > 0.0 && u.volume > core);
}
