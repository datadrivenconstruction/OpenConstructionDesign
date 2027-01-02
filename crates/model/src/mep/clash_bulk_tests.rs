// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::super::*;
use crate::{CeilingSpec, LayerSpec, Model, SlabSpec, WallSpec};

fn openings(m: &Model) -> i64 {
    m.sql().query_row("SELECT count(*) FROM opening", [], |r| r.get(0)).unwrap()
}

fn pipe(m: &mut Model, s: i64, l: i64, pts: Vec<(f64, f64, f64)>) -> i64 {
    m.add_mep_run(&RunSpec::pipe(s, l, PipeMaterial::Steel, 50, pts).unwrap()).unwrap()
}

/// Wall W200 at x = 3; three cold-water pipes and one hot-water pipe through it.
fn partition_scene() -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let wt = m
        .add_wall_type("W200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }])
        .unwrap();
    m.add_wall(&WallSpec {
        a: (3.0, -5.0),
        b: (3.0, 5.0),
        level: l,
        base_offset: 0.0,
        height: 3.0,
        wall_type: wt,
        offset0: None,
    })
    .unwrap();
    let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let hw = m.add_mep_system("HW", SystemKind::HotWater).unwrap();
    for y in [-2.0, 0.0, 2.0] {
        pipe(&mut m, cw, l, vec![(0.0, y, 1.0), (8.0, y, 1.0)]);
    }
    pipe(&mut m, hw, l, vec![(0.0, 4.0, 1.0), (8.0, 4.0, 1.0)]);
    (m, cw, hw)
}

fn pipe_wall() -> ClashParams {
    ClashParams { a: ClashSide::cats(&["pipe"]), b: ClashSide::cats(&["wall"]), ..Default::default() }
}

#[test]
fn repeated_crossings_group_by_system_and_wall_type() {
    let (m, cw, hw) = partition_scene();
    let hits = m.clash_find(&pipe_wall()).unwrap();
    assert_eq!(hits.len(), 4);
    // the wall first in the pair still lands in the same group
    let pairs: Vec<_> = hits
        .iter()
        .enumerate()
        .map(|(i, h)| if i == 0 { (h.b.clone(), h.a.clone()) } else { (h.a.clone(), h.b.clone()) })
        .collect();
    let g = m.clash_groups(&pairs).unwrap();
    assert_eq!(g.len(), 2, "{g:?}");
    assert_eq!((g[0].items.len(), g[0].key.a.of, g[0].key.a.cat.as_str()), (3, Some(cw), "pipe"));
    assert_eq!((g[1].items.len(), g[1].key.a.of), (1, Some(hw)));
    assert_eq!(g[0].key.b.cat, "wall");
    assert_eq!(m.clash_side_name(&g[0].key.a).unwrap().as_deref(), Some("CW"));
    assert_eq!(m.clash_side_name(&g[0].key.b).unwrap().as_deref(), Some("W200"));
}

#[test]
fn a_pipe_through_a_solid_wall_is_a_crossing_until_it_has_an_opening() {
    let (mut m, cw, _) = partition_scene();
    let met = m.mep_crossings().unwrap();
    assert_eq!(met.len(), 4, "{met:?}");
    assert!(met.iter().all(|h| h.a.0 == "wall" || h.b.0 == "wall"));
    let first = met.iter().find(|h| m.clash_group_side(&h.a).unwrap().of == Some(cw)).unwrap();
    let key = m.clash_group_key(&first.a, &first.b).unwrap();
    m.clash_bulk_apply(&key, BulkMode::Sleeve, 0.03).unwrap();
    assert_eq!(m.mep_crossings().unwrap().len(), 1);
}

#[test]
fn bulk_sleeves_open_one_system_through_one_wall_type_in_one_undo() {
    let (mut m, cw, _) = partition_scene();
    let hits = m.clash_find(&pipe_wall()).unwrap();
    let first = hits.iter().find(|h| m.clash_group_side(&h.a).unwrap().of == Some(cw)).unwrap();
    let key = m.clash_group_key(&first.a, &first.b).unwrap();
    let pre = m.clash_bulk_preview(&key, BulkMode::Sleeve, 0.03).unwrap();
    assert_eq!((pre.found, pre.fixed, pre.skipped.len()), (3, 3, 0));
    assert_eq!(openings(&m), 0, "preview changes nothing");
    let done = m.clash_bulk_apply(&key, BulkMode::Sleeve, 0.03).unwrap();
    assert_eq!((done.found, done.fixed), (3, 3));
    assert_eq!(openings(&m), 3);
    // only the hot-water pipe still crosses the wall
    assert_eq!(m.clash_find(&pipe_wall()).unwrap().len(), 1);
    assert_eq!(m.clash_group_hits(&key).unwrap().len(), 0);
    m.undo().unwrap();
    assert_eq!(openings(&m), 0);
    assert_eq!(m.clash_find(&pipe_wall()).unwrap().len(), 4);
    // a second bulk fix on a group with nothing left is an error, not an empty undo step
    m.clash_bulk_apply(&key, BulkMode::Sleeve, 0.03).unwrap();
    assert!(m.clash_bulk_apply(&key, BulkMode::Sleeve, 0.03).is_err());
    assert_eq!(openings(&m), 3);
}

#[test]
fn crossing_pipes_jog_past_each_other_single_and_bulk() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let hw = m.add_mep_system("HW", SystemKind::HotWater).unwrap();
    let main = pipe(&mut m, cw, l, vec![(0.0, 0.0, 2.0), (10.0, 0.0, 2.0)]);
    for x in [2.0, 5.0, 8.0] {
        pipe(&mut m, hw, l, vec![(x, -3.0, 2.0), (x, 3.0, 2.0)]);
    }
    let pp = ClashParams { a: ClashSide::cats(&["pipe"]), b: ClashSide::cats(&["pipe"]), ..Default::default() };
    let hits = m.clash_find(&pp).unwrap();
    assert!(!hits.is_empty());
    // single: a short hump at the crossing, not over the whole other run
    let it = super::item_of(&hits[0]);
    let fix = m.clash_fix_reroute(&it, false, 0.05).unwrap();
    let ClashFix::Reroute { spec, .. } = &fix else { panic!("{fix:?}") };
    let low = spec.points.iter().filter(|p| p.2 < 2.0).count();
    assert!(low >= 2, "{spec:?}");
    let lows: Vec<_> = spec.points.iter().filter(|p| p.2 < 2.0).collect();
    let span = lows
        .iter()
        .flat_map(|p| lows.iter().map(move |q| ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt()))
        .fold(0.0, f64::max);
    assert!(span < 1.0, "hump spans {span} m");
    // bulk: every CW x HW crossing, one undo
    let key = m.clash_group_key(&hits[0].a, &hits[0].b).unwrap();
    let r = m.clash_bulk_apply(&key, BulkMode::JogDown, 0.05).unwrap();
    assert_eq!((r.found, r.fixed), (3, 3), "{r:?}");
    assert!(m.clash_find(&pp).unwrap().is_empty());
    m.undo().unwrap();
    assert_eq!(m.mep_run(main).unwrap().points.len(), 2);
    assert_eq!(m.clash_group_hits(&key).unwrap().len(), 3);
}

#[test]
fn a_riser_through_a_pipe_reports_why_it_cannot_jog() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let hw = m.add_mep_system("HW", SystemKind::HotWater).unwrap();
    pipe(&mut m, cw, l, vec![(0.0, 0.0, 2.0), (10.0, 0.0, 2.0)]);
    pipe(&mut m, hw, l, vec![(5.0, 0.0, 0.0), (5.0, 0.0, 3.0)]);
    let pp = ClashParams { a: ClashSide::cats(&["pipe"]), b: ClashSide::cats(&["pipe"]), ..Default::default() };
    let hits = m.clash_find(&pp).unwrap();
    assert!(!hits.is_empty());
    let e = m.clash_fix_reroute(&super::item_of(&hits[0]), true, 0.05).unwrap_err().to_string();
    assert!(e.contains("not horizontal") || e.contains("neither run"), "{e}");
}

fn run(m: &mut Model, s: i64, l: i64, sec: Section, pts: Vec<(f64, f64, f64)>) -> i64 {
    m.add_mep_run(&RunSpec::new(s, l, sec, pts)).unwrap()
}

fn rect(d: Domain, w: f64, h: f64) -> Section {
    Section::new(d, Shape::Rect { w, h })
}

fn hits(m: &Model, a: &str, b: &str) -> usize {
    let p = ClashParams { a: ClashSide::cats(&[a]), b: ClashSide::cats(&[b]), ..Default::default() };
    m.clash_find(&p).unwrap().len()
}

/// A tower slice: 8 storeys of 4 m under 0.3 m slabs; per storey ten W100 partitions,
/// 25 cold-water pipes through all of them and three supply ducts across the pipes.
fn tower_slice() -> (Model, Vec<i64>) {
    let mut m = Model::open(":memory:").unwrap();
    let wt = m.add_wall_type("W100", &[LayerSpec { material: "Gypsum".into(), thickness: 0.1 }]).unwrap();
    let st = m.add_slab_type("S300", &[LayerSpec { material: "Concrete".into(), thickness: 0.3 }]).unwrap();
    let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let mut ducts = vec![];
    for f in 0..8 {
        let e = 4.0 * f as f64;
        let l = m.add_level(&format!("L{f}"), e).unwrap();
        let outer = vec![(-1.0, -1.0), (23.0, -1.0), (23.0, 14.0), (-1.0, 14.0)];
        m.add_slab(&SlabSpec { level: l, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
        for k in 1..=10 {
            let x = 2.0 * k as f64;
            m.add_wall(&WallSpec {
                a: (x, 0.0),
                b: (x, 12.0),
                level: l,
                base_offset: 0.0,
                height: 3.7,
                wall_type: wt,
                offset0: None,
            })
            .unwrap();
        }
        for k in 0..25 {
            let y = 0.5 + 0.45 * k as f64;
            pipe(&mut m, cw, l, vec![(1.0, y, e + 2.9), (21.0, y, e + 2.9)]);
        }
        for x in [3.0, 7.0, 11.0] {
            ducts.push(run(&mut m, sa, l, rect(Domain::Duct, 0.4, 0.25), vec![(x, -0.5, e + 2.9), (x, 12.5, e + 2.9)]));
        }
    }
    (m, ducts)
}

#[test]
fn a_tower_slice_opens_two_thousand_crossings_as_one_step_and_clears_pipes_off_ducts() {
    let (mut m, ducts) = tower_slice();
    assert_eq!(hits(&m, "pipe", "wall"), 2000);
    assert_eq!(hits(&m, "duct", "pipe"), 600);
    // "open all CW through W100": the group by names, sleeves sized by rule
    let key = m.clash_group_named("CW", None, Some("W100"), None).unwrap();
    assert_eq!((key.a.cat.as_str(), key.b.cat.as_str()), ("pipe", "wall"));
    let r = m.clash_bulk_apply(&key, BulkMode::Sleeve, 0.01).unwrap();
    assert_eq!((r.found, r.fixed, r.skipped.len()), (2000, 2000, 0), "{:?}", r.skipped.first());
    assert_eq!(hits(&m, "pipe", "wall"), 0);
    // DN50 steel (60 mm) + 2 x 25 mm = 110 mm, cut as 150 mm
    let (w, h): (f64, f64) =
        m.sql().query_row("SELECT MAX(width), MAX(height) FROM opening", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert!((w - 0.15).abs() < 1e-6 && (h - 0.15).abs() < 1e-6, "{w} x {h}");
    m.undo().unwrap();
    assert_eq!((openings(&m), hits(&m, "pipe", "wall")), (0, 2000), "one undo step");
    assert_eq!(m.clash_bulk_apply(&key, BulkMode::Sleeve, 0.01).unwrap().fixed, 2000);
    // CW x SA: the pipes give way to the ducts inside the void under the slab above
    let key = m.clash_group_named("CW", None, None, Some("SA")).unwrap();
    let before: Vec<_> = ducts.iter().map(|d| m.mep_run(*d).unwrap().points).collect();
    let r = m.clash_bulk_apply(&key, BulkMode::Jog, 0.05).unwrap();
    assert_eq!((r.found, r.fixed, r.skipped.len()), (600, 600, 0), "{:?}", r.skipped.first());
    assert_eq!(hits(&m, "duct", "pipe"), 0);
    assert_eq!(hits(&m, "pipe", "wall"), 0, "humps stay clear of the sleeves");
    let after: Vec<_> = ducts.iter().map(|d| m.mep_run(*d).unwrap().points).collect();
    assert_eq!(before, after, "ducts have priority and stay");
}

#[test]
fn names_that_do_not_exist_or_do_not_fit_are_refused_with_the_choices() {
    let (m, _) = tower_slice();
    let e = m.clash_group_named("XX", None, Some("W100"), None).unwrap_err().to_string();
    assert!(e.contains("no system named XX") && e.contains("CW") && e.contains("SA"), "{e}");
    let e = m.clash_group_named("CW", None, Some("W999"), None).unwrap_err().to_string();
    assert!(e.contains("W100") && e.contains("S300"), "{e}");
    assert!(m.clash_group_named("CW", None, None, None).is_err());
    assert!(m.clash_group_named("CW", None, Some("W100"), Some("SA")).is_err());
    // a system carries one kind of run; a wrong category is named with the right one
    let e = m.clash_group_named("CW", Some("duct"), Some("W100"), None).unwrap_err().to_string();
    assert!(e.contains("no duct runs") && e.contains("pipe"), "{e}");
    let k = m.clash_group_named("CW", Some("pipe"), Some("S300"), None).unwrap();
    assert_eq!(k.b.cat, "slab");
}

fn one_crossing(m: &Model, a: &str, b: &str) -> ClashItem {
    let p = ClashParams { a: ClashSide::cats(&[a]), b: ClashSide::cats(&[b]), ..Default::default() };
    let h = m.clash_find(&p).unwrap();
    assert_eq!(h.len(), 1, "{h:?}");
    super::item_of(&h[0])
}

#[test]
fn the_lower_priority_run_gives_way_whatever_its_size() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let pw = m.add_mep_system("PW", SystemKind::Power).unwrap();
    let sw = m.add_mep_system("SW", SystemKind::Sanitary).unwrap();
    let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    // a big tray against a small pipe: the tray moves
    pipe(&mut m, cw, l, vec![(0.0, 0.0, 2.5), (10.0, 0.0, 2.5)]);
    let tray = run(&mut m, pw, l, rect(Domain::CableTray, 0.6, 0.1), vec![(5.0, -3.0, 2.5), (5.0, 3.0, 2.5)]);
    let f = m.clash_fix_give_way(&one_crossing(&m, "pipe", "tray"), None, 0.05).unwrap();
    assert!(matches!(f, ClashFix::Reroute { run, .. } if run == tray), "{f:?}");
    // a falling drain against a duct: the duct moves, the drain keeps its fall
    let mut d = RunSpec::pipe(sw, l, PipeMaterial::Steel, 50, vec![(20.0, 0.0, 2.5), (30.0, 0.0, 2.5)]).unwrap();
    d.slope = 1.0;
    m.add_mep_run(&d).unwrap();
    let duct = run(&mut m, sa, l, rect(Domain::Duct, 0.2, 0.2), vec![(25.0, -3.0, 2.45), (25.0, 3.0, 2.45)]);
    let it = one_crossing(&m, "duct", "pipe");
    assert_eq!(m.give_way_rank(&it.b).unwrap(), 0);
    let f = m.clash_fix_give_way(&it, None, 0.05).unwrap();
    assert!(matches!(f, ClashFix::Reroute { run, .. } if run == duct), "{f:?}");
}

#[test]
fn no_room_in_the_ceiling_void_is_refused_with_the_reason() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let l1 = m.add_level("L1", 3.0).unwrap();
    let st = m.add_slab_type("S200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    let ct = m.add_slab_type("C20", &[LayerSpec { material: "Gypsum".into(), thickness: 0.02 }]).unwrap();
    let outer = vec![(-5.0, -5.0), (5.0, -5.0), (5.0, 5.0), (-5.0, 5.0)];
    for l in [l0, l1] {
        m.add_slab(&SlabSpec { level: l, slab_type: st, offset: 0.0, outer: outer.clone(), holes: vec![] }).unwrap();
    }
    let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    // slab underside at 2.8 m; the duct fills 2.55..2.75
    pipe(&mut m, cw, l0, vec![(-4.0, 0.0, 2.65), (4.0, 0.0, 2.65)]);
    run(&mut m, sa, l0, rect(Domain::Duct, 0.3, 0.2), vec![(0.0, -4.0, 2.65), (0.0, 4.0, 2.65)]);
    let it = one_crossing(&m, "duct", "pipe");
    let up = m.clash_fix_give_way(&it, Some(true), 0.05).unwrap_err().to_string();
    assert!(up.contains("no room in the ceiling void") && up.contains("2.800"), "{up}");
    // no ceiling: the pipe may drop as long as 2.1 m stay clear above the floor
    assert!(m.clash_fix_give_way(&it, None, 0.05).is_ok());
    let ceiling = CeilingSpec { level: l0, slab_type: ct, height: 2.5, outer, holes: vec![] };
    m.add_ceiling(&ceiling).unwrap();
    let e = m.clash_fix_give_way(&it, None, 0.05).unwrap_err().to_string();
    assert!(e.contains("gives way") && e.contains("ceiling top at 2.520"), "{e}");
    let key = m.clash_group_named("CW", None, None, Some("SA")).unwrap();
    let r = m.clash_bulk_preview(&key, BulkMode::Jog, 0.05).unwrap();
    assert_eq!((r.found, r.fixed, r.skipped.len()), (1, 0, 1));
    assert!(m.clash_bulk_apply(&key, BulkMode::Jog, 0.05).unwrap_err().to_string().contains("no room"));
}

#[test]
fn the_void_is_measured_by_this_storeys_ceiling_and_the_slab_outline() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let l1 = m.add_level("L1", 3.0).unwrap();
    let st = m.add_slab_type("S200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    let ct = m.add_slab_type("C20", &[LayerSpec { material: "Gypsum".into(), thickness: 0.02 }]).unwrap();
    let sq = vec![(-5.0, -5.0), (5.0, -5.0), (5.0, 5.0), (-5.0, 5.0)];
    m.add_slab(&SlabSpec { level: l0, slab_type: st, offset: 0.0, outer: sq.clone(), holes: vec![] }).unwrap();
    m.add_slab(&SlabSpec { level: l1, slab_type: st, offset: 0.0, outer: sq.clone(), holes: vec![] }).unwrap();
    // a ceiling only on the lower storey: the storey above has none of its own
    m.add_ceiling(&CeilingSpec { level: l0, slab_type: ct, height: 2.5, outer: sq, holes: vec![] }).unwrap();
    let (below, _) = m.service_void((0.0, 0.0), 3.6).unwrap();
    let (z, why) = below.expect("the floor of this storey");
    assert!((z - 5.1).abs() < 1e-6 && why.contains("floor"), "{z} {why}");
    // under the lower storey's own ceiling it still counts
    let (below, _) = m.service_void((0.0, 0.0), 2.65).unwrap();
    assert!((below.unwrap().0 - 2.52).abs() < 1e-6);

    // an L-shaped roof slab over L1: the notch has nothing above it
    let l2 = m.add_level("L2", 6.0).unwrap();
    let ell = vec![(-5.0, -5.0), (5.0, -5.0), (5.0, 0.0), (0.0, 0.0), (0.0, 5.0), (-5.0, 5.0)];
    m.add_slab(&SlabSpec { level: l2, slab_type: st, offset: 0.0, outer: ell, holes: vec![] }).unwrap();
    let (_, under) = m.service_void((-2.0, 2.0), 4.0).unwrap();
    assert!(under.is_some_and(|a| (a - 5.8).abs() < 1e-6), "{under:?}");
    let (_, notch) = m.service_void((2.0, 2.0), 4.0).unwrap();
    assert_eq!(notch, None, "the courtyard has no slab above it");
}

/// A riser comes down into a duct and a wall stands just past the joint: a jog over it would
/// leave the riser almost back on itself, with no room for the elbow.
fn riser_into_a_duct_by_a_wall() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let wt = m
        .add_wall_type("W200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }])
        .unwrap();
    // past the bend of the riser, which would else stand in it as well: a second clash
    let wall = WallSpec { a: (0.62, -2.0), b: (0.62, 2.0), level: l, base_offset: 0.0, height: 3.2, wall_type: wt, offset0: None };
    m.add_wall(&wall).unwrap();
    let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let mut add = |pts: Vec<(f64, f64, f64)>| {
        let section = ddc_geom::mep::Section::new(
            ddc_geom::mep::Domain::Duct,
            ddc_geom::mep::Shape::Rect { w: 0.4, h: 0.25 },
        );
        let spec = RunSpec {
            system: sa,
            level: l,
            section,
            material: None,
            dn: None,
            bend: None,
            slope: 0.0,
            points: pts,
            caps: (false, false),
            roll: None,
        };
        m.add_mep_run(&spec).unwrap()
    };
    add(vec![(0.0, 0.0, 4.5), (0.0, 0.0, 2.7)]);
    let duct = add(vec![(0.0, 0.0, 2.7), (4.0, 0.0, 2.7)]);
    m.mep_network(None).unwrap();
    (m, duct)
}

#[test]
fn a_jog_whose_route_cannot_be_built_is_refused_and_nothing_is_stored() {
    let (mut m, duct) = riser_into_a_duct_by_a_wall();
    let item = one_crossing(&m, "duct", "wall");
    let fix = m.clash_fix_reroute(&item, true, 0.05).unwrap();
    let (points, top) = (m.mep_run(duct).unwrap().points, m.op_top().unwrap());
    let e = m.apply_clash_fix(&fix).unwrap_err().to_string();
    assert!(e.contains("cannot be built") && e.contains("too short for bends"), "{e}");
    assert_eq!((m.mep_run(duct).unwrap().points, m.op_top().unwrap()), (points.clone(), top));
    m.mep_network(None).unwrap();
    // the bulk fix of the group counts it as skipped, with the reason
    let key = m.clash_group_key(&item.a, &item.b).unwrap();
    let r = m.clash_bulk_preview(&key, BulkMode::Jog, 0.05).unwrap();
    assert_eq!((r.found, r.fixed), (1, 0), "{r:?}");
    assert!(r.skipped[0].2.contains("cannot be built"), "{r:?}");
    assert!(m.clash_bulk_apply(&key, BulkMode::Jog, 0.05).is_err());
    assert_eq!(m.mep_run(duct).unwrap().points, points);
}

#[test]
fn a_stored_route_that_cannot_be_built_is_reported_by_the_clash_check() {
    let (m, duct) = riser_into_a_duct_by_a_wall();
    // turned back on itself, as an import may leave it: no corner to give up, no fitting fits
    let back = crate::mep::points_text(&[(0.0, 0.0, 2.7), (4.0, 0.0, 2.7), (2.0, 0.0, 2.7)]);
    m.db.execute("UPDATE mep_run SET points=?2 WHERE id=?1", rusqlite::params![duct, back]).unwrap();
    assert!(m.mep_network(None).is_err());
    for rule in ["clashes", "mep_networks"] {
        let found = crate::checks::run_all(&m, Some(&[rule]), &crate::checks::CheckScope::All, 100).unwrap();
        let hit = found.iter().find(|f| f.msg_key == "mep.issue.network");
        let hit = hit.unwrap_or_else(|| panic!("{rule}: {found:?}"));
        assert_eq!(hit.severity, crate::checks::Severity::Error, "{rule}");
        assert!(hit.args.iter().any(|a| a.1.contains("reversal")), "{rule}: {hit:?}");
    }
}

#[test]
fn a_fall_in_the_system_puts_every_run_of_it_in_the_jog_check() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let sw = m.add_mep_system("SW", SystemKind::Sanitary).unwrap();
    let mover = pipe(&mut m, sw, l, vec![(0.0, 0.0, 2.5), (5.0, 0.0, 2.5)]);
    // its end lies over the start of the first run in plan, not at its height
    let mut falling = RunSpec::pipe(sw, l, PipeMaterial::Steel, 50, vec![(-5.0, 0.0, 2.6), (0.0, 0.0, 2.55)]).unwrap();
    falling.slope = 1.0;
    let falling = m.add_mep_run(&falling).unwrap();
    let points = m.mep_run(mover).unwrap().points;
    let near = m.jog_near(mover, sw, &points).unwrap();
    assert_eq!(near, vec![mover, falling]);
}

#[test]
fn a_jog_that_only_trades_one_clash_for_another_is_refused() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let wall = m.add_wall_type("W200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    m.add_wall(&WallSpec { a: (3.0, -1.0), b: (3.0, 1.0), level: l, base_offset: 0.0, height: 3.0, wall_type: wall, offset0: None }).unwrap();
    let run = pipe(&mut m, cw, l, vec![(0.0, 0.0, 2.9), (6.0, 0.0, 2.9)]);
    // a slab just over the wall: the only way over runs through it
    let slab = m.add_slab_type("S", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    m.add_slab(&SlabSpec { level: l, slab_type: slab, offset: 3.25, outer: vec![(0.0, -1.0), (6.0, -1.0), (6.0, 1.0), (0.0, 1.0)], holes: vec![] }).unwrap();
    let hit = m.mep_crossings().unwrap().into_iter().find(|h| h.a.0 == "wall" || h.b.0 == "wall").unwrap();
    let fix = m.clash_fix_reroute(&super::item_of(&hit), true, 0.05).unwrap();
    let e = m.apply_clash_fix(&fix).unwrap_err().to_string();
    assert!(e.contains("jog refused"), "{e}");
    assert_eq!(m.mep_run(run).unwrap().points.len(), 2);
}

#[test]
fn a_pipe_in_a_niche_of_the_wall_outline_is_no_clash() {
    let (mut m, _, _) = partition_scene();
    let w: i64 = m.sql().query_row("SELECT min(id) FROM wall", [], |r| r.get(0)).unwrap();
    // the wall runs from y = -5: the niche at its far end is around the pipe at y = 4
    let outer = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 0.5), (8.0, 0.5), (8.0, 1.5), (10.0, 1.5), (10.0, 3.0), (0.0, 3.0)];
    m.set_wall_profile(w, Some(&ddc_geom::sketch::ElevationProfile { outer, holes: vec![] })).unwrap();
    assert_eq!(m.clash_find(&pipe_wall()).unwrap().len(), 3);
}

#[test]
fn a_door_over_a_niche_is_taken_out_of_the_wall_once() {
    let (mut m, cw, _) = partition_scene();
    let w: i64 = m.sql().query_row("SELECT min(id) FROM wall", [], |r| r.get(0)).unwrap();
    let door = crate::OpeningSpec { along: 7.5, width: 1.0, sill: 0.0, height: 2.0, kind: "door".into() };
    m.add_opening(w, &door).unwrap();
    let outer = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 0.5), (8.0, 0.5), (8.0, 1.5), (10.0, 1.5), (10.0, 3.0), (0.0, 3.0)];
    m.set_wall_profile(w, Some(&ddc_geom::sketch::ElevationProfile { outer, holes: vec![] })).unwrap();
    assert_eq!(m.clash_find(&pipe_wall()).unwrap().len(), 3);
    // along the wall from u = 7: half a metre in solid wall, then the door over the niche
    let level: i64 = m.sql().query_row("SELECT level FROM wall", [], |r| r.get(0)).unwrap();
    pipe(&mut m, cw, level, vec![(3.0, 2.0, 1.0), (3.0, 3.5, 1.0)]);
    assert_eq!(m.clash_find(&pipe_wall()).unwrap().len(), 4);
}

#[test]
fn a_jog_does_not_leave_a_branch_behind() {
    for (x, held) in [(5.1, true), (8.0, false)] {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
        let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
        let main = pipe(&mut m, cw, l, vec![(0.0, 0.0, 2.0), (10.0, 0.0, 2.0)]);
        run(&mut m, sa, l, rect(Domain::Duct, 0.4, 0.25), vec![(5.0, -3.0, 2.0), (5.0, 3.0, 2.0)]);
        let p = ClashParams { a: ClashSide::cats(&["pipe"]), b: ClashSide::cats(&["duct"]), ..Default::default() };
        let hit = m.clash_find(&p).unwrap().into_iter().find(|h| h.a.1 == main || h.b.1 == main).unwrap();
        let fix = m.clash_fix_reroute(&super::item_of(&hit), false, 0.05).unwrap();
        // the branch goes up out of the main: under the duct's edge, or two metres beside it
        let branch = pipe(&mut m, cw, l, vec![(x, 0.0, 2.0), (x, 0.0, 3.0)]);
        let was = m.mep_run(main).unwrap().points;
        let r = m.apply_clash_fix(&fix);
        if held {
            // with the branch there no such fix is proposed, and the one made before it is refused
            let now = m.clash_fix_reroute(&super::item_of(&hit), false, 0.05).unwrap_err().to_string();
            assert!(now.contains(&format!("pipe:{branch} joins the stretch")), "{now}");
            let e = r.unwrap_err().to_string();
            assert!(e.contains(&format!("pipe:{branch} joins the stretch")), "{e}");
            assert_eq!(m.mep_run(main).unwrap().points, was);
        } else {
            r.unwrap();
            assert!(m.mep_run(main).unwrap().points.iter().any(|q| q.2 < 1.99));
            assert_eq!(m.mep_network(Some(cw)).unwrap().parts(), 1, "the branch is still on the main");
        }
    }
}
