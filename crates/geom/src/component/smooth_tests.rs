// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::validate::{validate, Limits};
use super::*;
use std::f64::consts::PI;

fn built(body: &str, lod: Lod) -> Built {
    let f = Family::parse(&format!("family X\n{body}\n")).unwrap();
    f.build(&f.resolve(&[], &[]).unwrap(), lod).unwrap()
}

fn refused(body: &str) -> String {
    match Family::parse(&format!("family X\n{body}\n")) {
        Err(e) => e.to_string(),
        Ok(f) => f.build(&f.resolve(&[], &[]).unwrap(), Lod::Fine).unwrap_err().to_string(),
    }
}

fn close(a: f64, b: f64, tol: f64) {
    assert!((a / b - 1.0).abs() < tol, "{a} vs {b}");
}

/// Watertight at every level, outward facing, one volume for all levels.
fn volume(body: &str) -> f64 {
    let vols: Vec<f64> = [Lod::Coarse, Lod::Medium, Lod::Fine]
        .into_iter()
        .map(|lod| {
            let b = built(body, lod);
            assert!(b.mesh.is_watertight(), "{body} at {lod:?}");
            let signed: f64 = b
                .mesh
                .triangles
                .iter()
                .map(|t| {
                    let [a, c, d] = t.map(|i| b.mesh.positions[i as usize]);
                    a.dot(c.cross(d)) / 6.0
                })
                .sum();
            assert!(signed > 0.0, "{body} at {lod:?} faces inwards");
            b.volume
        })
        .collect();
    assert!(vols.iter().all(|v| (v - vols[0]).abs() < 1e-12), "{vols:?}");
    vols[0]
}

#[test]
fn outline_areas_match_the_formulas() {
    close(volume("extrude A ellipse(0, 0, 200mm, 100mm) z(0, 1m)"), PI * 0.02, 1e-3);
    close(volume("extrude A superellipse(0, 0, 200mm, 100mm, 2) z(0, 1m)"), PI * 0.02, 1e-3);
    // area 4 rx ry G(1 + 1/n)^2 / G(1 + 2/n), G the gamma function
    close(volume("extrude A superellipse(0, 0, 200mm, 100mm, 4) z(0, 1m)"), 3.70815 * 0.02, 2e-3);
    volume("extrude A superellipse(0, 0, 200mm, 100mm, 1.2) z(0, 1m)");
    assert!(refused("extrude A superellipse(0, 0, 200mm, 100mm, 1) z(0, 1m)").contains("from 1.2"));
    close(volume("extrude A rrect(0, 0, 400mm, 200mm, 50mm) z(0, 1m)"), 0.08 - (4.0 - PI) * 0.0025, 1e-3);
    close(volume("extrude A egg(0, 0, 300mm, 400mm, 0) z(0, 1m)"), PI * 0.03, 1e-3);
    let b = built("extrude A egg(0, 0, 300mm, 400mm, 0.2) z(0, 1m)", Lod::Fine);
    close(b.bbox[1].x - b.bbox[0].x, 0.3, 0.005);
    close(b.bbox[1].y - b.bbox[0].y, 0.4, 0.005);
}

#[test]
fn loft_of_two_sections_is_a_cone_frustum() {
    let v = volume("loft A ellipse(0, 0, 100mm, 100mm) ellipse(0, 0, 200mm, 200mm) z(0, 300mm)");
    close(v, PI * 0.3 / 3.0 * (0.01 + 0.02 + 0.04), 2e-3);
}

#[test]
fn loft_is_smooth_without_overshoot() {
    let t = "loft A circle(0, 0, 100mm) circle(0, 0, 200mm) circle(0, 0, 200mm) z(0, 200mm, 400mm)";
    volume(t);
    let b = built(t, Lod::Fine);
    assert!(b.bbox[1].x <= 0.2 + 1e-9 && b.bbox[0].x >= -0.2 - 1e-9, "{:?}", b.bbox);
}

#[test]
fn rounded_edges_take_the_fillet_volume_away() {
    // solid of revolution: radius R, both caps rounded by r (Pappus)
    let (big, r, h) = (0.1, 0.02, 0.2);
    let corner = (1.0 - PI / 4.0) * r * r;
    // centroid of the removed corner, measured from the fillet centre: r (1/2 - 1/3) / (1 - PI/4)
    let arm = r * (1.0 / 6.0) / (1.0 - PI / 4.0);
    let cut = corner * 2.0 * PI * (big - r + arm);
    let v = volume("extrude A circle(0, 0, 100mm) z(0, 200mm) round(20mm)");
    let full = PI * big * big * h;
    assert!(v < full);
    close(full - v, 2.0 * cut, 0.2);
    let one = volume("extrude A circle(0, 0, 100mm) z(0, 200mm) round(20mm, 0)");
    assert!(one > v && one < full);
}

#[test]
fn shell_keeps_the_wall_and_the_floor() {
    let v = volume("extrude A rect(0, 0, 400mm, 300mm) z(0, 200mm) shell(10mm)");
    close(v, 0.4 * 0.3 * 0.2 - 0.38 * 0.28 * 0.19, 1e-9);
    volume("loft A egg(0, 0, 240mm, 360mm, 0.2) egg(0, 0, 360mm, 480mm, 0.2) z(0, 300mm) round(15mm) shell(12mm)");
}

#[test]
fn a_shell_has_its_own_floor_or_none() {
    let tub = volume("extrude A rect(0, 0, 400mm, 300mm) z(0, 200mm) shell(10mm, 40mm)");
    close(tub, 0.4 * 0.3 * 0.2 - 0.38 * 0.28 * 0.16, 1e-9);
    let tube = volume("extrude A rrect(0, 0, 400mm, 300mm, 50mm) z(0, 2m) dir(x) shell(10mm, 0)");
    let area = |w: f64, h: f64, r: f64| w * h - (4.0 - PI) * r * r;
    close(tube, 2.0 * (area(0.4, 0.3, 0.05) - area(0.38, 0.28, 0.04)), 1e-3);
    // a sleeve of changing section, open at both ends: nothing on its axis
    let b = built("loft A circle(0, 0, 100mm) circle(0, 0, 60mm) z(0, 300mm) shell(5mm, 0)", Lod::Fine);
    assert!(b.mesh.positions.iter().all(|p| p.x.hypot(p.y) > 0.054));
    assert!(refused("extrude A rect(0, 0, 1m, 1m) z(0, 1m) shell(10mm, 1m)").contains("below the height"));
    assert!(refused("extrude A rect(0, 0, 1m, 1m) z(0, 1m) shell(10mm, 1mm, 1mm)").contains("floor 0 opens both ends"));
}

#[test]
fn sideways_shapes_face_outwards() {
    for d in ["x", "y", "z"] {
        let v = volume(&format!("extrude A rrect(0, 0, 200mm, 100mm, 20mm) dir({d}) z(0, 50mm) round(5mm)"));
        assert!(v > 0.0);
    }
}

#[test]
fn wrong_calls_say_the_right_form() {
    assert!(refused("extrude A egg(0, 0, 1m) z(0, 1m)").contains("egg(cx, cy, width, length, k)"));
    assert!(refused("extrude A rrect(0, 0, 100mm, 100mm, 80mm) z(0, 1m)").contains("wrong size"));
    assert!(refused("extrude A rect(0, 0, 20mm, 20mm) z(0, 1m) round(15mm)").contains("make it smaller"));
    assert!(refused("extrude A rect(0, 0, 1m, 1m) z(0, 1m) shell(10mm) round(0, 10mm)").contains("open at the top"));
    assert!(refused("loft A circle(0, 0, 1m) z(0)").contains("at least 2"));
    assert!(refused("loft A circle(0, 0, 1m) circle(0, 0, 1m) z(0)").contains("one height per outline"));
    assert!(refused("loft A circle(0, 0, 1m) ring(0, 0, 1m, 0.5m) z(0, 1m)").contains("ring and frame outlines"));
    assert!(refused("loft A circle(0, 0, 1m) circle(0, 0, 2m) z(1m, 0)").contains("must grow"));
    assert!(refused("revolve A circle(1m, 0, 10mm) round(1mm)").contains("extrude, loft"));
}

#[test]
fn shapes_flex_over_the_range() {
    let f = Family::parse(
        "family X\nparam W length type 360mm\nparam H length type 400mm\nloft A egg(0, 0, W * 0.6, W, 0.2) egg(0, 0, W, W * 1.4, 0.2) z(0, H) round(W * 0.03) shell(W * 0.03)\n",
    )
    .unwrap();
    let mut last = 0.0;
    for w in [0.18, 0.36, 0.54, 0.72] {
        let r = f.resolve(&[("W".into(), Value::Num(w))], &[]).unwrap();
        let b = f.build(&r, Lod::Fine).unwrap();
        assert!(b.mesh.is_watertight() && b.volume > last, "{w}");
        last = b.volume;
    }
}

#[test]
fn every_part_is_a_valid_family_in_every_type() {
    let names: Vec<&str> = parts::sources().iter().map(|p| p.0).collect();
    assert_eq!(
        names,
        ["BoltSet", "ThreadedRod", "PipeElbow", "PipeTee", "FlushPlate", "AngleValve", "Hinge", "FloorFoot", "WeldFillet"]
    );
    for (name, text) in parts::sources() {
        let r = validate(text, &Limits::default());
        assert!(r.ok, "{name}: {:?}", r.findings);
        assert!(!r.has("flex_fails"), "{name}: {:?}", r.findings);
        assert!(text.contains("ISO ") || text.contains("ASME ") || text.contains("preset"), "{name} cites no source");
    }
}

#[test]
fn elbow_and_weld_volumes() {
    let vol = |n: &str, ty: Option<&str>| {
        let f = Family::parse(parts::source(n).unwrap()).unwrap();
        let v = ty.map(|t| f.type_values(t).unwrap().to_vec()).unwrap_or_default();
        f.build(&f.resolve(&v, &[]).unwrap(), Lod::Fine).unwrap().volume
    };
    let (ro, ri) = (0.1143 / 2.0, 0.1143 / 2.0 - 0.00602);
    close(vol("PipeElbow", Some("DN100")), PI / 2.0 * 0.152 * PI * (ro * ro - ri * ri), 1e-3);
    close(vol("WeldFillet", None), 0.006 * 0.006 / 2.0 * 0.1, 1e-6);
}

#[test]
fn a_part_is_nested_by_name_and_stays_editable() {
    let t = "family Plate\nextrude P rect(0, 0, 100mm, 100mm) z(0, 20mm)\nnest B1 BoltSet type(\"M20\") at(50mm, 50mm, 0) set(Grip = 20mm)\nnest B2 BoltSet type(\"M8\") at(20mm, 20mm, 0)\n";
    assert!(Family::parse(t).is_err());
    let full = parts::embed(t);
    assert_eq!(full.matches("family BoltSet").count(), 1);
    assert_eq!(parts::embed(&full), full);
    let edited = full.replace("param Tail length type 5mm", "param Tail length type 50mm");
    let low = |t: &str| {
        let f = Family::parse(t).unwrap();
        f.build(&f.resolve(&[], &[]).unwrap(), Lod::Medium).unwrap().bbox[0].z
    };
    assert!((low(&full) - low(&edited) - 0.045).abs() < 1e-9);
    let unknown = "family Plate\nnest B Nothing at(0, 0, 0)\n";
    assert_eq!(parts::embed(unknown), unknown);
}

#[test]
fn the_toilet_text_is_several_times_shorter() {
    let (old, new) = (include_str!("toilet_old.ddcf"), include_str!("toilet_new.ddcf"));
    let vol = |t: &str| {
        let f = Family::parse(t).unwrap();
        f.build(&f.resolve(&[], &[]).unwrap(), Lod::Fine).unwrap().volume
    };
    close(vol(new), vol(old), 0.05);
    assert!(new.len() * 4 < old.len(), "{} vs {}", new.len(), old.len());
}

#[test]
fn an_edge_may_be_rounded_as_much_as_the_corner_and_more() {
    let build = |t: &str, lod| {
        let f = Family::parse(&format!("family B\nextrude P {t}\n")).unwrap();
        f.build(&f.resolve(&[], &[]).unwrap(), lod)
    };
    for lod in [Lod::Coarse, Lod::Medium, Lod::Fine] {
        // corner and edges of one radius: a box grown by a ball
        let b = build("rrect(0, 0, 100mm, 60mm, 6mm) z(0, 40mm) round(6mm)", lod).unwrap();
        let (a, w, h, r) = (0.088, 0.048, 0.028, 0.006f64);
        let pi = std::f64::consts::PI;
        let want = a * w * h + 2.0 * r * (a * w + w * h + h * a) + pi * r * r * (a + w + h) + 4.0 / 3.0 * pi * r.powi(3);
        close(b.volume, want, 1e-3);
        // an edge larger than the corner closes it to a point
        let c = build("rrect(0, 0, 100mm, 60mm, 3mm) z(0, 40mm) round(12mm)", lod).unwrap();
        assert!(c.volume < 0.1 * 0.06 * 0.04 && c.volume > 0.076 * 0.036 * 0.04, "{}", c.volume);
        let p = |i: u32| c.mesh.positions[i as usize];
        let v: f64 = c.mesh.triangles.iter().map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0).sum();
        close(v, c.volume, 0.02);
        // more than half the width leaves nothing
        let m = build("rrect(0, 0, 100mm, 20mm, 3mm) z(0, 40mm) round(12mm)", lod).map(|b| b.volume).unwrap_err().to_string();
        assert!(m.contains("larger than the outline allows"), "{m}");
    }
}

#[test]
fn letters_are_an_outline() {
    let size = |b: &Built| [b.bbox[1].x - b.bbox[0].x, b.bbox[1].y - b.bbox[0].y, b.bbox[1].z - b.bbox[0].z];
    // closed at every level with one volume; a capital is as high as it says, in the middle
    volume("extrude A letters(\"EXIT 8\", 0, 0, 100mm) z(0, 5mm)");
    let b = built("extrude A letters(\"H\", 1m, 2m, 100mm) z(0, 5mm)", Lod::Fine);
    assert!((size(&b)[1] - 0.1).abs() < 1e-6 && (b.bbox[0].x + b.bbox[1].x - 2.0).abs() < 1e-6 && (b.bbox[0].y - 1.95).abs() < 1e-6);
    // no wider than it may be
    let long = built("extrude A letters(\"A long line of text\", 0, 0, 100mm, 400mm) z(0, 5mm)", Lod::Fine);
    assert!((size(&long)[0] - 0.4).abs() < 1e-6);
    // L has its foot on the right of the one who reads: from +y that is -x, from -y it is +x
    let foot = |t: &str| {
        let b = built(t, Lod::Fine);
        let low = b.mesh.positions.iter().filter(|p| p.z < b.bbox[0].z + 0.001).map(|p| p.x).collect::<Vec<_>>();
        let high = b.mesh.positions.iter().filter(|p| p.z > b.bbox[1].z - 0.001).map(|p| p.x).collect::<Vec<_>>();
        let mid = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        mid(&low) - mid(&high)
    };
    assert!(foot("extrude A letters(\"L\", 0, 0, 100mm) z(0, 5mm) dir(y)") < 0.0);
    assert!(foot("extrude A letters(\"L\", 0, 0, 100mm) z(5mm, 0) dir(y)") > 0.0);
    // engraved
    let cut = volume("extrude A rect(-100mm, -100mm, 100mm, 100mm) z(0, 10mm)\nextrude B void letters(\"8\", 0, 0, 100mm) z(5mm, 10mm)");
    assert!(cut < 0.0004 && cut > 0.00035, "{cut}");
    assert!(refused("extrude A letters(\"\u{4e00}\", 0, 0, 100mm) z(0, 5mm)").contains("Latin, Greek and Cyrillic"));
    assert!(refused("extrude A letters(\"A\", 0, 0) z(0, 5mm)").contains("letters("));
    assert!(refused("extrude A letters(\"A\", 0, 0, 10mm) z(0, 5mm) round(1mm)").contains("extrude alone"));
}

#[test]
fn letters_read_parameters_and_the_copy_number() {
    let f = Family::parse("family X\nparam Label text type \"EXIT\"\nparam W length type 900mm\nextrude A letters(\"{Label} {W} {i + 1}\", 0, 0, 10mm) z(0, 1mm) each(i, 3) move(0, 0, i * 10mm)\n").unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    let Shape::Extrude { profile: Profile::Letters(t), .. } = &f.solids[0].shape else { panic!() };
    let mut one = r.clone();
    one.nums.insert("i".into(), super::expr::q(2.0, super::expr::NUMBER));
    assert_eq!(t.text(&one).unwrap(), "EXIT 900 3");
    let b = f.build(&r, Lod::Fine).unwrap();
    let v: Vec<f64> = b.parts.iter().map(|p| p.volume).collect();
    assert!(v.len() == 3 && v[0] != v[1] && v[1] != v[2], "{v:?}");
}

#[test]
fn a_shell_that_crosses_itself_in_a_neck_is_drawn_and_says_so() {
    let neck = "poly(0,0, 10mm,0, 10mm,4mm, 20mm,4mm, 20mm,0, 30mm,0, 30mm,10mm, 20mm,10mm, 20mm,6mm, 10mm,6mm, 10mm,10mm, 0,10mm)";
    let b = built(&format!("extrude P {neck} z(0, 10mm) shell(1.5mm, 2mm)"), Lod::Fine);
    assert!(b.notes.iter().any(|(s, m)| s == "P" && m.contains("crosses itself")), "{:?}", b.notes);
}
