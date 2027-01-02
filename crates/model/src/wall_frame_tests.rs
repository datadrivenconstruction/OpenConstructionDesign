// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A split, flipped, mirrored or stretched wall keeps what stands on it where it was.

use crate::*;
use ddc_geom::sketch::ElevationProfile;
use ddc_geom::v2;
use ddc_geom::wall_edit::{EndPrefs, Sweep};

/// A 6 x 3 wall from the origin along x with a door at 1.0..1.9.
fn one() -> (Model, i64, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let lv = m.add_level("L1", 0.0).unwrap();
    let t = m
        .add_wall_type(
            "t",
            &[LayerSpec {
                material: "brick".into(),
                thickness: 0.2,
            }],
        )
        .unwrap();
    let w = m
        .add_wall(&WallSpec {
            a: (0.0, 0.0),
            b: (6.0, 0.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: t,
            offset0: None,
        })
        .unwrap();
    let door = OpeningSpec {
        along: 1.0,
        width: 0.9,
        sill: 0.0,
        height: 2.1,
        kind: "door".into(),
    };
    let d = m.add_opening(w, &door).unwrap();
    (m, lv, w, d)
}

fn sweep(s0: f64, s1: f64) -> Sweep {
    Sweep {
        profile: vec![v2(0.0, 0.1), v2(0.05, 0.1), v2(0.05, 0.2)],
        s0,
        s1,
        reveal: false,
        left: true,
    }
}

fn runs(m: &Model, w: i64) -> Vec<(f64, f64)> {
    let r = |v: f64| (v * 1e6).round() / 1e6;
    m.wall_sweeps(w)
        .unwrap()
        .iter()
        .map(|x| (r(x.1.s0), r(x.1.s1)))
        .collect()
}

fn us(m: &Model, w: i64) -> (f64, f64) {
    let p = m.wall_profile(w).unwrap().unwrap();
    p.outer
        .iter()
        .fold((f64::MAX, f64::MIN), |a, q| (a.0.min(q.0), a.1.max(q.0)))
}

fn dim(m: &mut Model, lv: i64, w: i64, d: i64) {
    m.add_dim(&DimSpec {
        level: lv,
        kind: DimKind::Linear,
        refs: vec![
            DimRef::WallEnd {
                wall: w,
                face: 0,
                end: 0,
            },
            DimRef::OpeningEdge {
                opening: d,
                edge: 0,
                face: 0,
            },
        ],
        dir: (0.0, 0.0),
        side: 1.0,
        offset: 0.5,
        tier: -1,
        auto: false,
    })
    .unwrap();
}

fn value(m: &Model, lv: i64) -> f64 {
    m.dims(lv).unwrap()[0].geom.value()
}

#[test]
fn a_flipped_wall_keeps_its_door_sweep_end_setting_and_dimension() {
    let (mut m, lv, w, d) = one();
    m.set_opening_swing(
        d,
        Swing {
            side: false,
            hinge: false,
        },
    )
    .unwrap();
    m.add_wall_sweep(w, &sweep(0.0, 2.0)).unwrap();
    let off = EndPrefs {
        allowed: false,
        ..Default::default()
    };
    m.set_wall_join(w, 0, off).unwrap();
    m.set_wall_lean(w, Lean::new(0.05, 1.0)).unwrap();
    dim(&mut m, lv, w, d);
    assert!((value(&m, lv) - 1.0).abs() < 1e-9);
    m.flip_wall(w).unwrap();
    assert_eq!(
        m.opening_swing(d).unwrap(),
        Swing {
            side: true,
            hinge: true
        },
        "the leaf stays"
    );
    assert_eq!(runs(&m, w), vec![(4.0, 6.0)]);
    assert_eq!(m.wall_join(w, 1).unwrap(), off);
    assert_eq!(m.wall_join(w, 0).unwrap(), EndPrefs::default());
    assert_eq!(m.wall_lean(w).unwrap().angle, -0.05);
    assert!((value(&m, lv) - 1.0).abs() < 1e-9, "{}", value(&m, lv));
    m.undo().unwrap();
    assert_eq!(
        m.opening_swing(d).unwrap(),
        Swing {
            side: false,
            hinge: false
        }
    );
    assert_eq!(runs(&m, w), vec![(0.0, 2.0)]);
    assert_eq!(m.wall_join(w, 0).unwrap(), off);
    assert!((value(&m, lv) - 1.0).abs() < 1e-9);
}

#[test]
fn a_mirrored_wall_keeps_its_dimension() {
    let (mut m, lv, w, d) = one();
    dim(&mut m, lv, w, d);
    m.mirror_elements(&[Target::Wall(w)], (10.0, 0.0), (10.0, 1.0), false)
        .unwrap();
    assert!((value(&m, lv) - 1.0).abs() < 1e-9, "{}", value(&m, lv));
    m.undo().unwrap();
    assert!((value(&m, lv) - 1.0).abs() < 1e-9);
}

#[test]
fn the_cut_off_part_of_a_wall_leans_and_keeps_its_profile_and_end_setting() {
    for at_click in [false, true] {
        let (mut m, _, w, _) = one();
        m.set_wall_lean(w, Lean::new(0.05, 1.0)).unwrap();
        let off = EndPrefs {
            allowed: false,
            ..Default::default()
        };
        m.set_wall_join(w, 1, off).unwrap();
        let new = if at_click {
            m.split_wall_at(w, (3.0, 0.0)).unwrap()
        } else {
            m.split_wall(w, 3.0).unwrap()
        };
        assert_eq!(m.wall_lean(new).unwrap(), Lean::new(0.05, 1.0));
        assert_eq!(m.wall_join(new, 1).unwrap(), off);
        assert_eq!(m.wall_join(w, 1).unwrap(), EndPrefs::default());
        m.undo().unwrap();
        assert_eq!(m.wall_join(w, 1).unwrap(), off);
        let (mut m, _, w, _) = one();
        m.set_wall_profile(
            w,
            Some(&ElevationProfile {
                outer: vec![(0.0, 0.0), (6.0, 0.0), (6.0, 2.0), (0.0, 3.0)],
                holes: vec![],
            }),
        )
        .unwrap();
        let new = if at_click {
            m.split_wall_at(w, (3.0, 0.0)).unwrap()
        } else {
            m.split_wall(w, 3.0).unwrap()
        };
        assert_eq!((us(&m, w), us(&m, new)), ((0.0, 3.0), (0.0, 3.0)));
        let top = |m: &Model, id| {
            m.wall_profile(id)
                .unwrap()
                .unwrap()
                .outer
                .iter()
                .fold(0.0_f64, |a, q| a.max(q.1))
        };
        assert_eq!((top(&m, w), top(&m, new)), (3.0, 2.5));
        m.undo().unwrap();
        assert_eq!(us(&m, w), (0.0, 6.0));
        assert!(m.wall_profile(new).unwrap().is_none());
    }
}

#[test]
fn a_trimmed_or_dragged_start_leaves_sweep_and_profile_where_they_stand() {
    for drag in [false, true] {
        let (mut m, _, w, _) = one();
        m.add_wall_sweep(w, &sweep(2.0, 3.0)).unwrap();
        m.add_wall_sweep(w, &sweep(0.0, 6.0)).unwrap();
        m.set_wall_profile(
            w,
            Some(&ElevationProfile {
                outer: vec![(0.0, 0.0), (6.0, 0.0), (6.0, 3.0), (0.0, 3.0)],
                holes: vec![],
            }),
        )
        .unwrap();
        if drag {
            m.reshape_wall(w, (0.5, 0.0), (6.0, 0.0)).unwrap();
        } else {
            m.trim_to(w, Reference::Line((0.5, -1.0), (0.5, 1.0)))
                .unwrap();
        }
        assert_eq!(runs(&m, w), vec![(1.5, 2.5), (0.0, 5.5)]);
        assert_eq!(us(&m, w), (0.0, 5.5));
        m.undo().unwrap();
        assert_eq!(runs(&m, w), vec![(2.0, 3.0), (0.0, 6.0)]);
        assert_eq!(us(&m, w), (0.0, 6.0));
    }
}

#[test]
fn a_cornice_runs_along_both_parts_of_a_split_wall() {
    for at_click in [false, true] {
        let (mut m, _, w, _) = one();
        let s = m
            .add_sweep(&SweepSpec {
                kind: ddc_geom::sweep::SweepKind::Reveal,
                profile: "reveal_20x20".into(),
                host: SweepHost::Walls(vec![w]),
                side: -1,
                z: 2.5,
                dx: 0.0,
                dy: 0.0,
                material: None,
            })
            .unwrap();
        let new = if at_click {
            m.split_wall_at(w, (3.0, 0.0)).unwrap()
        } else {
            m.split_wall(w, 3.0).unwrap()
        };
        assert_eq!(m.sweep(s).unwrap().host, SweepHost::Walls(vec![w, new]));
        assert_eq!(m.sweep_paths(s).unwrap().len(), 1);
        m.undo().unwrap();
        assert_eq!(m.sweep(s).unwrap().host, SweepHost::Walls(vec![w]));
    }
}

/// A wall with a hole 2.5..3.5 x 1..2 in its profile; only an import writes one.
fn holed() -> (Model, i64) {
    let (mut m, _, w, d) = one();
    m.delete_opening(d).unwrap();
    m.set_wall_profile(w, Some(&ElevationProfile::rectangle(6.0, 3.0)))
        .unwrap();
    m.db.execute(
        "UPDATE wall_profile SET data=data||char(10)||'2.5 1 3.5 1 3.5 2 2.5 2' WHERE wall=?1",
        [w],
    )
    .unwrap();
    (m, w)
}

fn profile(m: &Model, w: i64) -> ElevationProfile {
    m.wall_profile(w).unwrap().unwrap()
}

fn volume(m: &Model) -> f64 {
    m.material_volumes().unwrap().iter().map(|v| v.1).sum()
}

#[test]
fn a_split_across_a_profile_hole_leaves_a_recess_in_each_part() {
    let (mut m, w) = holed();
    // the hole was written behind the model's back: two flips recompute and change nothing
    m.flip_wall(w).unwrap();
    m.flip_wall(w).unwrap();
    let (area, vol) = (profile(&m, w).area(), volume(&m));
    assert!((vol - area * 0.2).abs() < 1e-9, "{vol}");
    let new = m.split_wall(w, 3.0).unwrap();
    let (a, b) = (profile(&m, w), profile(&m, new));
    assert!(
        (a.area() - 8.5).abs() < 1e-9 && (b.area() - 8.5).abs() < 1e-9,
        "{a:?} {b:?}"
    );
    assert!((a.area() + b.area() - area).abs() < 1e-9);
    assert!(a.holes.is_empty() && b.holes.is_empty());
    a.validate().unwrap();
    b.validate().unwrap();
    assert!((volume(&m) - vol).abs() < 1e-9, "{} {vol}", volume(&m));
    m.undo().unwrap();
    assert_eq!(profile(&m, w).holes.len(), 1);
}

#[test]
fn a_trim_past_a_profile_hole_leaves_no_ring() {
    // the part past x stays: half of the hole as a recess, then none of it
    for (x, area) in [(3.0, 8.5), (4.0, 6.0)] {
        let (mut m, w) = holed();
        m.trim_to_at(w, Reference::Line((x, -1.0), (x, 1.0)), Some((5.0, 0.0)))
            .unwrap();
        let p = profile(&m, w);
        assert!(p.holes.is_empty(), "{p:?}");
        assert!((p.area() - area).abs() < 1e-9, "{p:?}");
    }
}

fn volume_of(m: &Model, w: i64) -> f64 {
    m.db.query_row("SELECT sum(volume) FROM wall_qty WHERE wall=?1", [w], |r| r.get(0)).unwrap()
}

/// The 6 x 3 outline with a 1 m high niche of depth `d` in its start or end side.
fn niche(end: bool, d: f64) -> ElevationProfile {
    let outer = if end {
        vec![(0.0, 0.0), (6.0, 0.0), (6.0, 1.0), (6.0 - d, 1.0), (6.0 - d, 2.0), (6.0, 2.0), (6.0, 3.0), (0.0, 3.0)]
    } else {
        vec![(0.0, 0.0), (6.0, 0.0), (6.0, 3.0), (0.0, 3.0), (0.0, 2.0), (d, 2.0), (d, 1.0), (0.0, 1.0)]
    };
    ElevationProfile { outer, holes: vec![] }
}

#[test]
fn a_niche_leaves_the_volume_and_the_face_and_a_door_over_it_counts_once() {
    let (mut m, _, w, _) = one();
    m.set_wall_profile(w, Some(&niche(true, 1.0))).unwrap();
    assert!((volume_of(&m, w) - (18.0 - 1.0 - 1.89) * 0.2).abs() < 1e-9);
    let f = m.wall_face(w).unwrap().unwrap();
    assert!((f.gross - 17.0).abs() < 1e-9 && (f.net - 15.11).abs() < 1e-9, "{f:?}");
    // 1.5 m deep from the start: half a square metre of it is already the door
    m.set_wall_profile(w, Some(&niche(false, 1.5))).unwrap();
    assert!((volume_of(&m, w) - (18.0 - 1.5 - 1.89 + 0.5) * 0.2).abs() < 1e-9);
    assert!((m.wall_face(w).unwrap().unwrap().net - 15.11).abs() < 1e-9);
}

#[test]
fn a_niche_at_an_l_corner_takes_its_own_wall_only() {
    let (mut m, lv, w, _) = one();
    let wall_type: i64 = m.db.query_row("SELECT wtype FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
    let other = m
        .add_wall(&WallSpec {
            a: (6.0, 0.0),
            b: (6.0, 4.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type,
            offset0: None,
        })
        .unwrap();
    let (a, b) = (volume_of(&m, w), volume_of(&m, other));
    m.set_wall_profile(w, Some(&niche(true, 1.0))).unwrap();
    assert!((volume_of(&m, w) - (a - 0.2)).abs() < 1e-9);
    assert!((volume_of(&m, other) - b).abs() < 1e-9);
}

#[test]
fn the_body_of_a_wall_has_its_niche() {
    let (mut m, lv, w, d) = one();
    m.delete_opening(d).unwrap();
    let wall_type: i64 = m.db.query_row("SELECT wtype FROM wall WHERE id=?1", [w], |r| r.get(0)).unwrap();
    m.add_wall(&WallSpec {
        a: (6.0, 0.0),
        b: (6.0, 4.0),
        level: lv,
        base_offset: 0.0,
        height: 3.0,
        wall_type,
        offset0: None,
    })
    .unwrap();
    let body = |m: &Model| m.joined_parts("wall", w).unwrap().iter().map(|p| p.1.volume()).sum::<f64>();
    let whole = body(&m);
    m.set_wall_profile(w, Some(&niche(true, 1.0))).unwrap();
    assert!((body(&m) - (whole - 0.2)).abs() < 1e-6, "{} of {whole}", body(&m));
    assert!((body(&m) - volume_of(&m, w)).abs() < 1e-6, "{} drawn, {} counted", body(&m), volume_of(&m, w));
}

#[test]
fn the_plan_has_a_gap_where_the_cut_plane_meets_a_niche() {
    let (mut m, lv, w, _) = one();
    m.set_wall_profile(w, Some(&niche(true, 1.0))).unwrap();
    let cut = |m: &Model, z: f64| {
        let spec = PlanViewSpec { level: lv, cut_height: z, grids: vec![] };
        m.plan_view(&spec)
            .unwrap()
            .prims
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Cut { wall, ring, .. } if *wall == w => {
                    let r: Vec<_> = ring.iter().map(|p| v2(p.0, p.1)).collect();
                    Some(ddc_geom::poly::area(&r).abs())
                }
                _ => None,
            })
            .sum::<f64>()
    };
    // the door is 0.9 wide; the niche from 1 to 2 m takes the last metre
    assert!((cut(&m, 1.2) - (6.0 - 0.9 - 1.0) * 0.2).abs() < 1e-9, "{}", cut(&m, 1.2));
    assert!((cut(&m, 0.5) - (6.0 - 0.9) * 0.2).abs() < 1e-9);
}

#[test]
fn a_curved_wall_refuses_a_niche_it_could_not_show() {
    let (mut m, _, w, d) = one();
    m.delete_opening(d).unwrap();
    m.db.execute("UPDATE wall SET bulge=0.3 WHERE id=?1", [w]).unwrap();
    let told = m.set_wall_profile(w, Some(&niche(true, 1.0))).unwrap_err();
    assert!(format!("{told}").contains("curved wall"), "{told}");
}

#[test]
fn a_wall_with_a_niche_is_not_bent() {
    let (mut m, _, w, d) = one();
    m.delete_opening(d).unwrap();
    m.set_wall_profile(w, Some(&niche(true, 1.0))).unwrap();
    let told = m.set_wall_bulge(w, 0.3).unwrap_err();
    assert!(format!("{told}").contains("curved wall"), "{told}");
    assert_eq!(m.wall_bulge(w).unwrap(), 0.0);
    assert!((volume_of(&m, w) - 17.0 * 0.2).abs() < 1e-9);
}
