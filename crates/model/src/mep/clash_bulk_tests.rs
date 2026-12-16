// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::super::*;
use crate::{LayerSpec, Model, WallSpec};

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
