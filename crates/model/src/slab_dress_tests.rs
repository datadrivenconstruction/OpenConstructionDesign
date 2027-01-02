// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What stands on a roof or slab besides its own row goes with it: profiles along the edges,
//! the eaves soffit, tapered insulation with its drains.

use crate::{Edit, LayerSpec, Model, OpeningHost, PasteOpts, PlaceLevel, RoofKind, RoofSpec, SkylightSpec, SlabSpec, SweepHost, SweepSpec, Target};
use ddc_geom::sketch::{Sketch, SketchCurve};
use ddc_geom::slope::Plane;
use ddc_geom::sweep::SweepKind;
use ddc_geom::v2;

fn setup() -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let t = m.add_slab_type("S", &[LayerSpec { material: "C".into(), thickness: 0.2 }]).unwrap();
    (m, l, t)
}

fn count(m: &Model, sql: &str) -> i64 {
    m.sql().query_row(sql, [], |r| r.get(0)).unwrap()
}

fn sweep(kind: SweepKind, profile: &str, host: SweepHost) -> SweepSpec {
    SweepSpec { kind, profile: profile.into(), host, side: -1, z: 0.0, dx: 0.0, dy: 0.0, material: None }
}

/// A 6 x 4 m flat slab at `level + 3` with 2 % insulation toward one drain.
fn wedged(m: &mut Model, l: i64, t: i64) -> (i64, i64) {
    let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    let slab = m.add_slab(&SlabSpec { level: l, slab_type: t, offset: 3.0, outer, holes: vec![] }).unwrap();
    let w = m.add_taper_on_slab(slab, 0.02, 0.03).unwrap();
    m.add_drain(w, (1.0, 2.0)).unwrap();
    (slab, w)
}

#[test]
fn a_skylight_pasted_with_an_offset_stays_on_its_roof_where_it_fits() {
    let (mut m, l, t) = setup();
    let ring = vec![(0.0, 0.0), (12.0, 0.0), (12.0, 8.0), (0.0, 8.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![Some(30.0); 4], mansard: None };
    let roof = m.add_roof(&RoofSpec { level: l, slab_type: t, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
    let k = m.add_skylight(&SkylightSpec { roof, center: (3.0, 1.5), width: 1.0, length: 1.2, curb: 0.15 }).unwrap();
    let clip = m.clip_copy(&[("skylight", k)]).unwrap();
    let at = |dx| PasteOpts { dx, dy: 0.0, level: PlaceLevel::Same };

    let r = m.clip_paste(&clip, &at(4.0)).unwrap();
    assert!(r.skipped.is_empty(), "{:?}", r.skipped);
    assert_eq!(m.skylights(roof).unwrap().len(), 2);
    assert!(m.clip_paste(&clip, &at(20.0)).is_err(), "off the roof");
    assert!(m.clip_paste(&clip, &at(4.3)).is_err(), "over the one just pasted");
    assert_eq!(m.skylights(roof).unwrap().len(), 2);
}

#[test]
fn a_copied_roof_takes_its_gutter_fascia_and_soffit() {
    let (mut m, l, t) = setup();
    let ring = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![Some(30.0), None, Some(30.0), None], mansard: None };
    let roof = m.add_roof(&RoofSpec { level: l, slab_type: t, offset: 3.0, overhang: 0.4, fascia: 0.0, kind }).unwrap();
    let host = SweepHost::Roof { roof, rakes: false };
    let g = m.add_sweep(&sweep(SweepKind::Gutter, "gutter_half_round_150", host.clone())).unwrap();
    m.add_sweep(&sweep(SweepKind::Fascia, "fascia_200", host)).unwrap();
    m.add_soffit(roof, 0.1, 0.02, None).unwrap();
    let length = m.sweep_quantities(g).unwrap().length;

    let new = m.copy_elements(&[Target::Roof(roof)], &[(20.0, 0.0)]).unwrap();
    let Target::Roof(n) = new[0] else { panic!("{new:?}") };
    assert_eq!(m.soffits(n).unwrap().len(), 1, "the copy has its soffit");
    let on_copy: Vec<i64> = m
        .sweeps(None)
        .unwrap()
        .into_iter()
        .filter(|&s| matches!(m.sweep(s).unwrap().host, SweepHost::Roof { roof, .. } if roof == n))
        .collect();
    assert_eq!(on_copy.len(), 2, "gutter and fascia on the copy");
    let copied = on_copy.iter().find(|&&s| m.sweep(s).unwrap().kind == SweepKind::Gutter).unwrap();
    assert!((m.sweep_quantities(*copied).unwrap().length - length).abs() < 1e-6);
    m.undo().unwrap();
    assert_eq!(count(&m, "SELECT count(*) FROM sweep"), 2);
    assert_eq!(count(&m, "SELECT count(*) FROM soffit"), 1);
}

#[test]
fn a_copied_slab_takes_its_edge_and_insulation() {
    let (mut m, l, t) = setup();
    let (slab, w) = wedged(&mut m, l, t);
    m.add_sweep(&sweep(SweepKind::SlabEdge, "slab_edge_200x450", SweepHost::Slab(slab))).unwrap();
    let volume = m.taper_quantities(w).unwrap().volume;

    let new = m.copy_elements(&[Target::Slab(slab)], &[(20.0, 0.0)]).unwrap();
    let Target::Slab(n) = new[0] else { panic!("{new:?}") };
    let c = m.tapers(l).unwrap().into_iter().find(|&k| m.taper(k).unwrap().0.slab == Some(n)).expect("insulation");
    let (spec, drains) = m.taper(c).unwrap();
    assert!(spec.ring.iter().all(|p| p.0 >= 20.0 - 1e-9), "{:?}", spec.ring);
    assert_eq!(drains.iter().map(|d| d.1).collect::<Vec<_>>(), vec![(21.0, 2.0)]);
    assert!((m.taper_quantities(c).unwrap().volume - volume).abs() < 1e-9);
    assert_eq!(count(&m, "SELECT count(*) FROM sweep"), 2);
    m.undo().unwrap();
    assert_eq!(m.tapers(l).unwrap(), vec![w]);
    assert_eq!(count(&m, "SELECT count(*) FROM sweep"), 1);
    assert_eq!(count(&m, "SELECT count(*) FROM roof_drain"), 1);
}

#[test]
fn insulation_and_drains_follow_a_moved_and_turned_slab() {
    let (mut m, l, t) = setup();
    let (slab, w) = wedged(&mut m, l, t);
    let before = m.taper(w).unwrap();
    let volume = m.taper_quantities(w).unwrap().volume;
    m.move_elements(&[Target::Slab(slab)], (10.0, 5.0)).unwrap();
    let (spec, drains) = m.taper(w).unwrap();
    assert_eq!(drains[0].1, (11.0, 7.0));
    assert!(spec.ring.contains(&(16.0, 9.0)), "{:?}", spec.ring);
    m.rotate_elements(&[Target::Slab(slab)], (10.0, 5.0), std::f64::consts::FRAC_PI_2, false).unwrap();
    let d = m.taper(w).unwrap().1[0].1;
    assert!((d.0 - 8.0).abs() < 1e-9 && (d.1 - 6.0).abs() < 1e-9, "{d:?}");
    assert!((m.taper_quantities(w).unwrap().volume - volume).abs() < 1e-9);
    m.undo().unwrap();
    m.undo().unwrap();
    assert_eq!(m.taper(w).unwrap(), before);
}

#[test]
fn insulation_follows_the_height_and_outline_of_its_slab() {
    let (mut m, l, t) = setup();
    let (slab, w) = wedged(&mut m, l, t);
    let low = |m: &Model| m.taper_mesh(w).unwrap().positions.iter().fold(f64::MAX, |z, p| z.min(p.z));
    assert!((low(&m) - 3.0).abs() < 1e-9);
    m.apply_edits(&[Edit::Slab { id: slab, level: l, slab_type: t, offset: 4.5 }]).unwrap();
    assert!((low(&m) - 4.5).abs() < 1e-9, "{}", low(&m));
    m.set_slab_boundary(slab, &[(0.0, 0.0), (8.0, 0.0), (8.0, 4.0), (0.0, 4.0)], &[]).unwrap();
    assert!((m.taper_quantities(w).unwrap().area - 32.0).abs() < 1e-6);
    // a drain left outside a smaller outline is kept, not counted
    m.set_slab_boundary(slab, &[(3.0, 0.0), (8.0, 0.0), (8.0, 4.0), (3.0, 4.0)], &[]).unwrap();
    assert!((m.taper_quantities(w).unwrap().area - 20.0).abs() < 1e-6);
    assert_eq!(m.taper(w).unwrap().1.len(), 1);
    m.undo().unwrap();
    m.undo().unwrap();
    assert!((m.taper_quantities(w).unwrap().area - 24.0).abs() < 1e-6);
    m.undo().unwrap();
    assert!((low(&m) - 3.0).abs() < 1e-9);
}

/// 6 x 4 redrawn to an L of 15 m² that leaves the old drain outside. Around a drain at (5, 0.5) the
/// water path is max(|x - 5|, |y - 0.5|), its integral over the L is 10.5 + 21.1667 = 31.6667 m³.
#[test]
fn an_l_slab_that_lost_a_drain_takes_a_new_one() {
    let (mut m, l, t) = setup();
    let (slab, w) = wedged(&mut m, l, t);
    m.set_slab_boundary(slab, &[(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (3.0, 4.0), (3.0, 1.0), (0.0, 1.0)], &[]).unwrap();
    let flat = m.taper_quantities(w).unwrap();
    assert!((flat.area - 15.0).abs() < 1e-9 && (flat.volume - 0.45).abs() < 1e-9, "{flat:?}");

    let d = m.add_drain(w, (5.0, 0.5)).unwrap();
    let q = m.taper_quantities(w).unwrap();
    assert!((q.area - 15.0).abs() < 1e-9, "{q:?}");
    assert!((q.volume - (0.45 + 0.02 * 95.0 / 3.0)).abs() < 1e-9, "{q:?}");
    assert!((q.t_min - 0.03).abs() < 1e-9 && (q.t_max - 0.13).abs() < 1e-9, "{q:?}");
    // neither a new nor a moved drain goes into the notch
    assert!(m.add_drain(w, (1.0, 3.0)).is_err());
    assert!(m.move_drain(d, (1.0, 3.0)).is_err());
    assert_eq!(m.taper(w).unwrap().1[1], (d, (5.0, 0.5)));
    m.undo().unwrap();
    assert_eq!(m.taper(w).unwrap().1.len(), 1);
}

fn number(m: &Model, sql: &str) -> f64 {
    m.sql().query_row(sql, [], |r| r.get(0)).unwrap()
}

fn lowest(m: &Model, taper: i64) -> f64 {
    m.taper_mesh(taper).unwrap().positions.iter().fold(f64::MAX, |z, p| z.min(p.z))
}

/// 6 x 4 m, drain at (1, 2), 2 % on 0.03 m: 0.03 x 24 + 0.02 x 57 = 1.86 m³, bottom at 3.0. Copied
/// up by 3.0 the insulation lies at 6.0, with a level there or without.
#[test]
fn insulation_goes_up_with_a_copied_slab() {
    for above in [true, false] {
        let (mut m, l, t) = setup();
        let up = if above { m.add_level("L2", 3.0).unwrap() } else { l };
        let (slab, w) = wedged(&mut m, l, t);
        m.add_sweep(&sweep(SweepKind::SlabEdge, "slab_edge_200x450", SweepHost::Slab(slab))).unwrap();
        let made = m.copy_elements_z(&[Target::Slab(slab)], &[(0.0, 0.0, 3.0)]).unwrap();
        let Target::Slab(n) = made[0] else { panic!("{made:?}") };

        let c = m.tapers(up).unwrap().into_iter().find(|&k| m.taper(k).unwrap().0.slab == Some(n)).expect("on its storey");
        let (spec, drains) = m.taper(c).unwrap();
        assert_eq!((spec.level, spec.offset), if above { (up, 3.0) } else { (l, 6.0) });
        assert_eq!(drains[0].1, (1.0, 2.0));
        assert!((lowest(&m, c) - 6.0).abs() < 1e-9 && (lowest(&m, w) - 3.0).abs() < 1e-9, "{above}: {}", lowest(&m, c));
        for k in [w, c] {
            assert!((m.taper_quantities(k).unwrap().volume - 1.86).abs() < 1e-9, "{above}");
        }
        // the edge profile: 20 m around the copy, listed on its level
        let edge = m.sweeps(Some(up)).unwrap().into_iter().find(|&k| m.sweep(k).unwrap().host == SweepHost::Slab(n)).expect("on its storey");
        assert!((m.sweep_quantities(edge).unwrap().length - 20.0).abs() < 1e-9);
        assert!(m.sweep_paths(edge).unwrap()[0].pts.iter().all(|p| (p.z - 6.0).abs() < 1e-9));
        m.undo().unwrap();
        assert_eq!((count(&m, "SELECT count(*) FROM roof_taper"), count(&m, "SELECT count(*) FROM sweep")), (1, 1));
        assert!((lowest(&m, w) - 3.0).abs() < 1e-9);
    }
}

/// Gable roof 6 x 4 m with 0.4 m overhang: two eaves of 6.8 m, 0.4 x tan 30 below the wall line.
#[test]
fn a_gutter_goes_up_with_a_copied_roof() {
    for above in [true, false] {
        let (mut m, l, t) = setup();
        let up = if above { m.add_level("L2", 3.0).unwrap() } else { l };
        let ring = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
        let kind = RoofKind::Footprint { ring, slopes: vec![Some(30.0), None, Some(30.0), None], mansard: None };
        let roof = m.add_roof(&RoofSpec { level: l, slab_type: t, offset: 3.0, overhang: 0.4, fascia: 0.0, kind }).unwrap();
        m.add_sweep(&sweep(SweepKind::Gutter, "gutter_half_round_150", SweepHost::Roof { roof, rakes: false })).unwrap();
        let made = m.copy_elements_z(&[Target::Roof(roof)], &[(0.0, 0.0, 3.0)]).unwrap();
        let Target::Roof(n) = made[0] else { panic!("{made:?}") };
        let on_copy = SweepHost::Roof { roof: n, rakes: false };
        let g = m.sweeps(Some(up)).unwrap().into_iter().find(|&k| m.sweep(k).unwrap().host == on_copy).expect("on its storey");
        assert!((m.sweep_quantities(g).unwrap().length - 13.6).abs() < 1e-9);
        let z = 6.0 - 0.4 * 30f64.to_radians().tan();
        assert!(m.sweep_paths(g).unwrap().iter().flat_map(|p| p.pts.iter()).all(|p| (p.z - z).abs() < 1e-9));
        assert_eq!(m.sweeps(Some(l)).unwrap().len(), if above { 1 } else { 2 });
    }
}

/// A 20 x 20 mm groove 1.0 m up two walls, 6.1 + 4.1 m along their faces: 0.0004 x 10.2 less
/// 0.02 x 0.0004 at the corner = 0.004072 m³.
#[test]
fn a_reveal_cuts_the_copied_walls_on_their_new_storey() {
    for above in [true, false] {
        let (mut m, l, _) = setup();
        let up = if above { m.add_level("L2", 3.0).unwrap() } else { l };
        let wt = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
        let mut wall = |a, b| {
            let spec = crate::WallSpec { a, b, level: l, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
            m.add_wall(&spec).unwrap()
        };
        let ws = vec![wall((0.0, 0.0), (6.0, 0.0)), wall((6.0, 0.0), (6.0, 4.0))];
        m.add_sweep(&SweepSpec { z: 1.0, ..sweep(SweepKind::Reveal, "reveal_20x20", SweepHost::Walls(ws.clone())) }).unwrap();
        let ts: Vec<Target> = ws.iter().map(|&w| Target::Wall(w)).collect();
        m.copy_elements_z(&ts, &[(0.0, 0.0, 3.0)]).unwrap();

        if above {
            assert_eq!(grooves(&m, l), [0.99, 0.99]);
            assert_eq!(grooves(&m, up), [3.99, 3.99]);
        } else {
            assert_eq!(grooves(&m, l), [0.99, 0.99, 3.99, 3.99]);
        }
        for k in m.sweeps(None).unwrap() {
            assert!((m.sweep_quantities(k).unwrap().volume - 0.004072).abs() < 1e-9, "{above}");
        }
    }
}

/// Heights of the grooves cut on `level`, from elevation 0, to the millimetre.
fn grooves(m: &Model, level: i64) -> Vec<f64> {
    let mut z: Vec<f64> = m.reveal_cutters(level, 0.0).unwrap().iter().map(|c| (c.z0 * 1000.0).round() / 1000.0).collect();
    z.sort_by(f64::total_cmp);
    z
}

/// Two walls at a corner on `level` with a 20 x 20 mm groove 1.0 m up.
fn grooved(m: &mut Model, level: i64) -> Vec<i64> {
    let wt = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let ws: Vec<i64> = [((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0))]
        .into_iter()
        .map(|(a, b)| {
            let spec = crate::WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
            m.add_wall(&spec).unwrap()
        })
        .collect();
    m.add_sweep(&SweepSpec { z: 1.0, ..sweep(SweepKind::Reveal, "reveal_20x20", SweepHost::Walls(ws.clone())) }).unwrap();
    ws
}

/// The storeys stand 3.0 m apart: the groove is cut at 3.99 m instead of 0.99 m.
#[test]
fn profiles_go_to_the_storey_their_host_is_moved_to() {
    let (mut m, l, t) = setup();
    let up = m.add_level("L2", 3.0).unwrap();
    let ws = grooved(&mut m, l);
    let moved = |m: &Model, id: i64| {
        let (a, b, wall_type, height) = m
            .sql()
            .query_row("SELECT ax,ay,bx,by,wtype,height FROM wall WHERE id=?1", [id], |r| {
                Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?), r.get(4)?, r.get(5)?))
            })
            .unwrap();
        let spec = crate::WallSpec { a, b, level: up, base_offset: 0.0, height, wall_type, offset0: None };
        Edit::Wall { id, spec, bulge: 0.0 }
    };
    let edits: Vec<Edit> = ws.iter().map(|&w| moved(&m, w)).collect();
    m.apply_edits(&edits).unwrap();
    assert_eq!((grooves(&m, l), grooves(&m, up)), (vec![], vec![3.99, 3.99]));
    m.undo().unwrap();
    assert_eq!((grooves(&m, l), grooves(&m, up)), (vec![0.99, 0.99], vec![]));

    let (slab, _) = wedged(&mut m, l, t);
    let edge = m.add_sweep(&sweep(SweepKind::SlabEdge, "slab_edge_200x450", SweepHost::Slab(slab))).unwrap();
    m.apply_edits(&[Edit::Slab { id: slab, level: up, slab_type: t, offset: 3.0 }]).unwrap();
    assert_eq!(m.sweeps(Some(up)).unwrap(), [edge]);
    assert!(m.sweep_paths(edge).unwrap()[0].pts.iter().all(|p| (p.z - 6.0).abs() < 1e-9));
    m.undo().unwrap();
    assert!(m.sweeps(Some(up)).unwrap().is_empty());

    let ring = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    let kind = RoofKind::Footprint { ring, slopes: vec![Some(30.0), None, Some(30.0), None], mansard: None };
    let mut spec = RoofSpec { level: l, slab_type: t, offset: 3.0, overhang: 0.4, fascia: 0.0, kind };
    let roof = m.add_roof(&spec).unwrap();
    let gutter = m.add_sweep(&sweep(SweepKind::Gutter, "gutter_half_round_150", SweepHost::Roof { roof, rakes: false })).unwrap();
    spec.level = up;
    m.update_roof(roof, &spec).unwrap();
    assert_eq!(m.sweeps(Some(up)).unwrap(), [gutter]);
    m.undo().unwrap();
    assert!(m.sweeps(Some(up)).unwrap().is_empty());
}

#[test]
fn a_reveal_goes_down_with_copied_walls() {
    let (mut m, l, _) = setup();
    let up = m.add_level("L2", 3.0).unwrap();
    let ts: Vec<Target> = grooved(&mut m, up).into_iter().map(Target::Wall).collect();
    m.copy_elements_z(&ts, &[(0.0, 0.0, -3.0)]).unwrap();
    assert_eq!((grooves(&m, l), grooves(&m, up)), (vec![0.99, 0.99], vec![3.99, 3.99]));
    m.undo().unwrap();
    assert_eq!((grooves(&m, l), grooves(&m, up)), (vec![], vec![3.99, 3.99]));
}

/// Three storeys, each walls and groove made from those below.
#[test]
fn a_copy_of_a_copy_takes_its_reveal_along() {
    let (mut m, l, _) = setup();
    let up = m.add_level("L2", 3.0).unwrap();
    let top = m.add_level("L3", 6.0).unwrap();
    let ts: Vec<Target> = grooved(&mut m, l).into_iter().map(Target::Wall).collect();
    let made = m.copy_elements_z(&ts, &[(0.0, 0.0, 3.0)]).unwrap();
    m.copy_elements_z(&made, &[(0.0, 0.0, 3.0)]).unwrap();
    for (level, z) in [(l, 0.99), (up, 3.99), (top, 6.99)] {
        assert_eq!(grooves(&m, level), [z, z]);
        assert_eq!(m.sweeps(Some(level)).unwrap().len(), 1);
    }
    m.undo().unwrap();
    assert_eq!((m.sweeps(None).unwrap().len(), grooves(&m, top).len()), (2, 0));
}

/// The wall rows of a spline wall are written anew from it: it has to stand where they stand.
#[test]
fn a_spline_wall_copied_up_stays_up_when_it_is_edited() {
    for above in [true, false] {
        let (mut m, l, _) = setup();
        let up = if above { m.add_level("L2", 3.0).unwrap() } else { l };
        let wt = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.3 }]).unwrap();
        let axis = [(0.0, 0.0), (4.0, 1.0), (8.0, -1.0), (12.0, 0.0)];
        let old = m.add_spline_wall(&crate::SplineWallSpec::through(l, wt, &axis, 3.0).unwrap()).unwrap();
        let ts: Vec<Target> = m.spline_wall_pieces(old).unwrap().into_iter().map(Target::Wall).collect();
        m.copy_elements_z(&ts, &[(0.0, 0.0, 3.0)]).unwrap();
        let (new, mut spec) = m.spline_walls(None).unwrap().into_iter().find(|s| s.0 != old).unwrap();
        assert_eq!((spec.level, spec.base_offset), if above { (up, 0.0) } else { (l, 3.0) });

        spec.height = 3.5;
        m.update_spline_wall(new, &spec).unwrap();
        for (id, z) in [(old, 0.0), (new, 3.0)] {
            let of = format!(
                "(l.elevation+w.base_offset) FROM wall w JOIN level l ON l.id=w.level \
                 JOIN wall_spline_piece p ON p.wall=w.id WHERE p.spline={id}"
            );
            let (lo, hi) = (number(&m, &format!("SELECT min{of}")), number(&m, &format!("SELECT max{of}")));
            assert!((lo - z).abs() < 1e-9 && (hi - z).abs() < 1e-9, "{above}: {lo} {hi}");
        }
    }
}

#[test]
fn insulation_stops_at_openings_cut_into_the_slab() {
    let (mut m, l, t) = setup();
    let (slab, w) = wedged(&mut m, l, t);
    let square = |x: f64, y: f64| {
        let p = [(x, y), (x + 1.0, y), (x + 1.0, y + 1.0), (x, y + 1.0)].map(|p| v2(p.0, p.1));
        Sketch { curves: (0..4).map(|i| SketchCurve::Line { a: p[i], b: p[(i + 1) % 4] }).collect() }
    };
    m.add_host_opening(OpeningHost::Slab(slab), &square(3.0, 1.0), false).unwrap();
    assert!((m.taper_quantities(w).unwrap().area - 23.0).abs() < 1e-6);
    // over the drain: the drain stays stored and the insulation still builds
    m.add_host_opening(OpeningHost::Slab(slab), &square(0.5, 1.5), false).unwrap();
    assert!((m.taper_quantities(w).unwrap().area - 22.0).abs() < 1e-6);
    assert_eq!(m.taper(w).unwrap().1.len(), 1);
}

#[test]
fn a_split_slab_has_no_edge_profile_along_the_cut() {
    let (mut m, l, t) = setup();
    let (slab, _) = wedged(&mut m, l, t);
    m.add_sweep(&sweep(SweepKind::SlabEdge, "slab_edge_200x450", SweepHost::Slab(slab))).unwrap();
    m.split_slab(slab, (2.0, -1.0), (2.0, 5.0)).unwrap();
    let length: f64 = m.sweeps(None).unwrap().into_iter().map(|s| m.sweep_quantities(s).unwrap().length).sum();
    assert!((length - 20.0).abs() < 1e-6, "{length}");
}

#[test]
fn tapered_insulation_is_refused_on_a_sloped_slab() {
    let (mut m, l, t) = setup();
    let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    let slab = m.add_slab(&SlabSpec { level: l, slab_type: t, offset: 3.0, outer, holes: vec![] }).unwrap();
    m.set_slab_slope(slab, Some(Plane { p0: v2(0.0, 0.0), gx: 0.02, gy: 0.0 })).unwrap();
    let e = m.add_taper_on_slab(slab, 0.02, 0.03).unwrap_err().to_string();
    assert!(e.contains("sloped"), "{e}");
}

#[test]
fn a_split_slab_gives_no_insulation_where_there_was_none() {
    let (mut m, l, t) = setup();
    let (slab, w) = wedged(&mut m, l, t);
    let mut part = m.taper(w).unwrap().0;
    m.delete_taper(w).unwrap();
    part.ring = vec![(3.0, 0.0), (6.0, 0.0), (6.0, 4.0), (3.0, 4.0)];
    let k = m.add_taper(&part).unwrap();
    m.split_slab(slab, (2.0, -1.0), (2.0, 5.0)).unwrap();
    assert_eq!(m.tapers(l).unwrap(), vec![k]);
    let under = m.taper(k).unwrap().0.slab.unwrap();
    let ring = m.slab_rings(under).unwrap().remove(0);
    assert!(ring.iter().all(|p| p.0 >= 2.0 - 1e-9), "bound to the part under it: {ring:?}");
    assert!((m.taper_quantities(k).unwrap().area - 12.0).abs() < 1e-6);
}

#[test]
fn both_parts_of_a_split_slab_keep_their_own_insulation() {
    let (mut m, l, t) = setup();
    let (slab, _) = wedged(&mut m, l, t);
    let n = m.split_slab(slab, (2.0, -1.0), (2.0, 5.0)).unwrap();
    let mut areas: Vec<f64> = m.tapers(l).unwrap().into_iter().map(|k| m.taper_quantities(k).unwrap().area).collect();
    areas.sort_by(f64::total_cmp);
    assert_eq!(areas.len(), 2, "part {n} has its insulation");
    assert!((areas[0] - 8.0).abs() < 1e-6 && (areas[1] - 16.0).abs() < 1e-6, "{areas:?}");
}
