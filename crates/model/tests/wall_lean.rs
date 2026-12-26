// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Leaning and tapered walls in the model: quantities against the analytic solids, a door cut
//! normal to the surface, file round trip, undo, refusal where the lean cannot hold.

use ddc_geom::wall_lean::cut_area;
use ddc_model::{Lean, LayerSpec, Model, OpeningSpec, WallSpec};

fn one_wall(m: &mut Model, t: f64, len: f64, h: f64) -> i64 {
    let lv = m.add_level("L1", 0.0).unwrap();
    let ty = m
        .add_wall_type(
            "w",
            &[LayerSpec {
                material: "brick".into(),
                thickness: t,
            }],
        )
        .unwrap();
    m.add_wall(&WallSpec {
        a: (0.0, 0.0),
        b: (len, 0.0),
        level: lv,
        base_offset: 0.0,
        height: h,
        wall_type: ty,
        offset0: None,
    })
    .unwrap()
}

fn volume(m: &Model) -> f64 {
    m.material_volumes().unwrap().iter().map(|v| v.1).sum()
}

#[test]
fn leaning_and_tapered_volumes_are_analytic() {
    let mut m = Model::open(":memory:").unwrap();
    let w = one_wall(&mut m, 0.3, 6.0, 3.0);
    let plain = volume(&m);
    assert!((plain - 6.0 * 0.3 * 3.0).abs() < 1e-9);
    // lean only: a shear, the volume stays plan area times height
    m.set_wall_lean(w, Lean::new(10f64.to_radians(), 1.0)).unwrap();
    assert!((volume(&m) - plain).abs() < 1e-9, "{}", volume(&m));
    // taper to 40 %: trapezoid section (0.3 + 0.12) / 2 * 3 times the length
    m.set_wall_lean(w, Lean::new(10f64.to_radians(), 0.4)).unwrap();
    let want = 6.0 * (0.3 + 0.12) / 2.0 * 3.0;
    assert!((volume(&m) - want).abs() < 1e-9, "{} vs {want}", volume(&m));
    // undo steps back to the lean only, then to the vertical wall
    m.undo().unwrap();
    assert!((m.wall_lean(w).unwrap().top_scale - 1.0).abs() < 1e-12);
    m.undo().unwrap();
    assert!(m.wall_lean(w).unwrap().is_plain());
    assert!((volume(&m) - plain).abs() < 1e-9);
}

#[test]
fn door_in_leaning_wall_removes_its_normal_section() {
    let mut m = Model::open(":memory:").unwrap();
    let w = one_wall(&mut m, 0.3, 5.0, 3.0);
    let l = Lean::new(12f64.to_radians(), 1.0);
    m.set_wall_lean(w, l).unwrap();
    m.add_opening(
        w,
        &OpeningSpec {
            along: 1.5,
            width: 0.9,
            sill: 0.0,
            height: 2.1,
            kind: "door".into(),
        },
    )
    .unwrap();
    // cut normal to the surface: width x height along the surface x thickness normal to it
    let cut = 0.9 * cut_area(&l, 3.0, -0.15, 0.15, 0.0, 2.1);
    assert!((cut - 0.9 * 2.1 * 0.3 * l.angle.cos()).abs() < 1e-9);
    let want = 5.0 * 0.3 * 3.0 - cut;
    assert!((volume(&m) - want).abs() < 1e-9, "{} vs {want}", volume(&m));
}

#[test]
fn lean_survives_save_and_reopen() {
    let dir = std::env::temp_dir().join(format!("ddc_lean_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("lean.ddc");
    let p = path.to_string_lossy().to_string();
    let _ = std::fs::rename(&path, dir.join("old.ddc"));
    let (w, vol) = {
        let mut m = Model::open(&p).unwrap();
        let w = one_wall(&mut m, 0.25, 4.0, 3.5);
        m.set_wall_lean(w, Lean::new(-15f64.to_radians(), 0.7)).unwrap();
        (w, volume(&m))
    };
    let m = Model::open(&p).unwrap();
    let l = m.wall_lean(w).unwrap();
    assert!((l.angle + 15f64.to_radians()).abs() < 1e-12 && (l.top_scale - 0.7).abs() < 1e-12);
    assert!((volume(&m) - vol).abs() < 1e-12);
}

#[test]
fn lean_is_refused_out_of_range() {
    let mut m = Model::open(":memory:").unwrap();
    let w = one_wall(&mut m, 0.3, 6.0, 3.0);
    assert!(m.set_wall_lean(w, Lean::new(70f64.to_radians(), 1.0)).is_err());
    assert!(m.set_wall_lean(w, Lean::new(0.0, 0.0)).is_err());
    assert!(m.wall_lean(w).unwrap().is_plain());
}

/// An arc wall leans by the radial map: every face a cone about the arc's centre. The layer
/// section at z is the annular sector of sweep th between radii r - (+-t/2 k + shift), area
/// th t k (r - shift), quadratic in z; a door removes the box it stands in.
#[test]
fn arc_wall_leans_and_tapers_with_analytic_volume() {
    let mut m = Model::open(":memory:").unwrap();
    let (t, h, b) = (0.3, 3.0, 0.3);
    let w = one_wall(&mut m, t, 6.0, h);
    m.set_wall_bulge(w, b).unwrap();
    let plain = volume(&m);
    let l = Lean::new(7f64.to_radians(), 0.7);
    m.set_wall_lean(w, l).unwrap();
    assert_eq!(m.wall_lean(w).unwrap(), l);
    let th = 4.0 * f64::atan(b);
    let r = 6.0 * (1.0 + b * b) / (4.0 * b);
    let f = |z: f64| th * t * l.k(z, h) * (r - l.shift(z));
    let want = h / 6.0 * (f(0.0) + 4.0 * f(h / 2.0) + f(h));
    assert!((volume(&m) - want).abs() < 1e-9, "{} vs {want}", volume(&m));
    assert!((plain - th * t * r * h).abs() < 1e-9);
    // a door: the volume its box takes out of the body, checked against the solid in ddc-geom
    let door = OpeningSpec {
        along: 2.0,
        width: 0.9,
        sill: 0.0,
        height: 2.1,
        kind: "door".into(),
    };
    m.add_opening(w, &door).unwrap();
    let ops = [ddc_geom::layered::Opening {
        along: 2.0,
        width: 0.9,
        sill: 0.0,
        height: 2.1,
    }];
    let cut = ddc_geom::wall_lean::openings_volume(&l, h, -t / 2.0, t / 2.0, &ops, Some((r, 1.0)));
    assert!(cut > 0.0);
    assert!((volume(&m) - (want - cut)).abs() < 1e-9);
    // the lean holds: no warning that the geometry ignores it
    assert!(m.wall_warnings().unwrap().iter().all(|x| !x.message.contains("ignored")));
}

/// A room bounded by a wall that leans into it: its area is taken at the 1.2 m cut height,
/// where the wall face has moved in by 1.2 tan(lean); undo restores the plan area.
#[test]
fn room_sees_leaning_wall_at_the_cut_height() {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 2.0).unwrap();
    let ty = m.add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.3 }]).unwrap();
    let p = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
    let walls: Vec<i64> = (0..4)
        .map(|i| {
            m.add_wall(&WallSpec {
                a: p[i],
                b: p[(i + 1) % 4],
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: ty,
                offset0: None,
            })
            .unwrap()
        })
        .collect();
    let room = m
        .add_room(&ddc_model::RoomSpec {
            level: lv,
            name: "Hall".into(),
            number: "1".into(),
            point: (5.0, 5.0),
            height: 3.0,
        })
        .unwrap();
    let area = |m: &Model| m.room_quantities(room).unwrap().expect("room closes").area;
    assert!((area(&m) - 9.7 * 9.7).abs() < 1e-6, "{}", area(&m));
    // the first wall runs along x with its left normal into the room
    let th = 8f64.to_radians();
    m.set_wall_lean(walls[0], Lean::new(th, 1.0)).unwrap();
    let want = 9.7 * (9.7 - 1.2 * th.tan());
    assert!((area(&m) - want).abs() < 1e-6, "{} vs {want}", area(&m));
    // leaning away from the room widens it the same way
    m.set_wall_lean(walls[0], Lean::new(-th, 1.0)).unwrap();
    let want = 9.7 * (9.7 + 1.2 * th.tan());
    assert!((area(&m) - want).abs() < 1e-6, "{} vs {want}", area(&m));
    m.undo().unwrap();
    m.undo().unwrap();
    assert!((area(&m) - 9.7 * 9.7).abs() < 1e-6);
}

/// Middle of the wall across its axis (y) at height `z`, over the points `ps`.
fn middle_at(ps: &[(f64, f64)], z: f64) -> f64 {
    let (lo, hi) = ps
        .iter()
        .filter(|p| (p.1 - z).abs() < 1e-6)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| (l.min(p.0), h.max(p.0)));
    assert!(lo.is_finite(), "nothing at height {z}: {ps:?}");
    (lo + hi) / 2.0
}

/// A 6 m wall leaning by 10 degrees and its shift at the top.
fn leaning() -> (Model, i64, f64) {
    let mut m = Model::open(":memory:").unwrap();
    let w = one_wall(&mut m, 0.3, 6.0, 3.0);
    m.set_wall_lean(w, Lean::new(10f64.to_radians(), 1.0)).unwrap();
    (m, w, 3.0 * 10f64.to_radians().tan())
}

#[test]
fn the_body_of_a_leaning_wall_leans() {
    let (mut m, w, shift) = leaning();
    let at = |m: &Model| -> Vec<(f64, f64)> {
        let ps = m.joined_parts("wall", w).unwrap();
        ps.iter().flat_map(|(_, b)| b.to_mesh().positions).map(|p| (p.y, p.z)).collect()
    };
    let ps = at(&m);
    let moved = middle_at(&ps, 3.0) - middle_at(&ps, 0.0);
    assert!((moved.abs() - shift).abs() < 1e-6, "the top stands {moved} m off the foot, not {shift}");
    // a taper narrows the top, a hole goes through the leaning body
    m.set_wall_lean(w, Lean::new(10f64.to_radians(), 0.5)).unwrap();
    let door = OpeningSpec { along: 2.0, width: 1.0, sill: 0.0, height: 2.0, kind: "door".into() };
    m.add_opening(w, &door).unwrap();
    let body: f64 = m.joined_parts("wall", w).unwrap().iter().map(|(_, b)| b.volume()).sum();
    assert!((body - volume(&m)).abs() < 1e-6, "body {body}, quantity {}", volume(&m));
}

#[test]
fn a_section_shows_the_lean_of_a_wall() {
    use ddc_model::{SectionSpec, ViewKind, ViewPrim};
    let (mut m, w, shift) = leaning();
    let win = OpeningSpec { along: 4.0, width: 1.2, sill: 0.9, height: 1.5, kind: "window".into() };
    let o = m.add_opening(w, &win).unwrap();
    let spec = |kind, x: f64| SectionSpec {
        kind,
        name: "S".into(),
        a: (x, 5.0),
        b: (x, -5.0),
        depth: 20.0,
        far_clip: false,
        steps: vec![],
    };
    let v = m.section_view(&spec(ViewKind::Section, 1.0), &[]).unwrap();
    let cut = |v: &ddc_model::PlanView, table: &str, id: i64| -> Vec<(f64, f64)> {
        let of = |p: &ViewPrim| match p {
            ViewPrim::SectionCut { table: t, element, rings, .. } if *t == table && *element == id => rings.clone(),
            _ => vec![],
        };
        v.prims.iter().flat_map(of).collect()
    };
    let ps = cut(&v, "wall", w);
    let moved = middle_at(&ps, 3.0) - middle_at(&ps, 0.0);
    assert!((moved.abs() - shift).abs() < 1e-6, "the cut top stands {moved} m off the foot, not {shift}");
    // the cut wall hides the window behind it, frame and reveal
    let behind = |p: &&ViewPrim| match p {
        ViewPrim::Edge { table, a, b, .. } => *table == "opening" || (a.1.min(b.1) > 0.1 && a.1.max(b.1) < 2.9),
        _ => false,
    };
    assert!(!v.prims.iter().any(|p| behind(&p)), "{:?}", v.prims.iter().filter(behind).collect::<Vec<_>>());
    // the window turns with its wall
    let v = m.section_view(&spec(ViewKind::Section, 4.6), &[]).unwrap();
    let ps = cut(&v, "opening", o);
    let far = |hi: bool| {
        let z = ps.iter().map(|p| p.1).fold(if hi { f64::MIN } else { f64::MAX }, if hi { f64::max } else { f64::min });
        let near: Vec<f64> = ps.iter().filter(|p| (p.1 - z).abs() < 0.03).map(|p| p.0).collect();
        near.iter().sum::<f64>() / near.len().max(1) as f64
    };
    assert!((far(true) - far(false)).abs() > 0.2, "the window stands upright: {ps:?}");
    // seen from its end the wall is a slanted outline
    let v = m.section_view(&spec(ViewKind::Elevation, -1.0), &[]).unwrap();
    let slanted = v.prims.iter().any(|p| {
        matches!(p, ViewPrim::Edge { table: "wall", element, a, b, .. }
            if *element == w && ((a.0 - b.0).abs() - shift).abs() < 1e-6 && ((a.1 - b.1).abs() - 3.0).abs() < 1e-6)
    });
    assert!(slanted, "no slanted edge in the elevation");
}
