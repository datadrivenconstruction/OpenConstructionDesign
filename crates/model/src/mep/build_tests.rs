// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Planned networks written by `mep_build`.
use super::*;

/// A planned pipe and a planned duct, each rising 0.03 m from its port before the first turn:
/// no elbow fits the rise, so its corner goes to the next leg; both ends stay put.
#[test]
fn a_planned_leg_too_short_for_its_elbow_gives_its_corner_to_the_next() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let pts = vec![(6.948, 1.65, 2.17), (6.948, 1.65, 2.2), (5.6115, 1.65, 2.2), (5.6115, 2.4, 2.2)];
    let pipe = RunSpec::new(0, l, Section::new(Domain::Pipe, Shape::Round { d: 0.1 }), pts.clone());
    let duct = RunSpec::new(0, l, Section::new(Domain::Duct, Shape::Round { d: 0.2 }), pts.clone());
    for (kind, spec) in [(SystemKind::ColdWater, pipe), (SystemKind::ExhaustAir, duct)] {
        assert!(spec.radius(false) > 0.03, "{kind:?}: the rise must be too short for the elbow");
        let b = MepBuild {
            systems: vec![(format!("{kind:?}"), kind)],
            runs: vec![(SysRef::New(0), spec)],
            ..MepBuild::default()
        };
        let built = m.mep_build(&b).unwrap_or_else(|e| panic!("{kind:?}: {e:?}"));
        let run = m.mep_run(built.runs[0]).unwrap();
        assert_eq!(run.points.first(), pts.first(), "{kind:?}");
        assert_eq!(run.points.last(), pts.last(), "{kind:?}");
        assert!(run.points.len() < pts.len(), "{kind:?}: {:?}", run.points);
    }
}

/// A duct main and a branch off it, moved together with a third duct built: the two keep their
/// ids and what hangs on them, one undo puts them back, and a missing run fails the whole build.
#[test]
fn a_moved_run_keeps_its_id_and_what_hangs_on_it() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let duct = |pts: &[(f64, f64, f64)]| {
        let sec = Section::new(Domain::Duct, Shape::Round { d: 0.2 });
        (SysRef::New(0), RunSpec::new(0, l, sec, pts.to_vec()))
    };
    let sys = || vec![("S".to_string(), SystemKind::SupplyAir)];
    let first = MepBuild {
        systems: sys(),
        runs: vec![
            duct(&[(0.0, 6.0, 3.0), (5.0, 6.0, 3.0)]),
            duct(&[(5.0, 6.0, 3.0), (5.0, 0.0, 3.0)]),
        ],
        ..MepBuild::default()
    };
    let ids = m.mep_build(&first).unwrap().runs;
    let mark = |m: &Model| m.props("mep_run", ids[1]).unwrap();
    m.set_prop("mep_run", ids[1], "Mark", Some((rusqlite::types::Value::Text("D-7".into()), ""))).unwrap();
    let marked = mark(&m);
    assert_eq!(marked.len(), 1);
    // what hangs on a run here: properties and clash statuses (no dimension or tag refers to a
    // run); deleting the run would drop the status
    let (ka, kb) = (("duct".to_string(), ids[1]), ("duct".to_string(), ids[0]));
    let hit = crate::ClashHit {
        a: ka.clone(),
        b: kb.clone(),
        volume: 1.0,
        lo: [0.0; 3],
        hi: [1.0; 3],
        level: Some(l),
    };
    m.clash_merge("t", &[hit]).unwrap();
    m.clash_set_status("t", &ka, &kb, ClashStatus::Reviewed, "agreed").unwrap();
    let before: Vec<RunSpec> = ids.iter().map(|&i| m.mep_run(i).unwrap()).collect();
    let moved = |id: i64, r: (SysRef, RunSpec)| (id, r.0, r.1);
    let second = MepBuild {
        systems: sys(),
        runs: vec![duct(&[(5.0, 7.0, 3.0), (9.0, 7.0, 3.0)])],
        moved: vec![
            moved(ids[0], duct(&[(0.0, 7.0, 3.0), (5.0, 7.0, 3.0)])),
            moved(ids[1], duct(&[(5.0, 7.0, 3.0), (5.0, 0.0, 3.0)])),
        ],
        ..MepBuild::default()
    };
    let built = m.mep_build(&second).unwrap();
    assert_eq!(built.runs.len(), 1, "the moved runs are not new");
    assert_eq!(m.mep_runs(None).unwrap().len(), 3);
    assert_eq!(m.mep_run(ids[1]).unwrap().points, [(5.0, 7.0, 3.0), (5.0, 0.0, 3.0)]);
    assert_eq!(mark(&m), marked);
    let it = m.clash_items().unwrap();
    assert_eq!((it.len(), it[0].status, it[0].comment.as_str()), (1, ClashStatus::Reviewed, "agreed"));
    assert!(m.mep_network(None).is_ok());
    m.undo().unwrap();
    assert_eq!(ids.iter().map(|&i| m.mep_run(i).unwrap()).collect::<Vec<_>>(), before);
    assert_eq!(m.mep_runs(None).unwrap(), ids);
    let mut lost = second.clone();
    lost.moved[1].0 = 999;
    assert!(m.mep_build(&lost).is_err());
    assert_eq!(m.mep_runs(None).unwrap(), ids, "nothing of a failed build stays");
    assert_eq!(m.mep_run(ids[0]).unwrap(), before[0]);
    // the control: a deleted run loses the status a moved one keeps
    m.delete_mep_run(ids[1]).unwrap();
    assert!(m.clash_items().unwrap().is_empty());
}
