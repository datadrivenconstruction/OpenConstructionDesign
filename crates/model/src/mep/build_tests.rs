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

#[test]
fn a_deleted_run_takes_its_parameters_and_undo_brings_them_back() {
    let (mut m, l, ids) = two_ducts();
    let notes = |m: &Model, id: i64| m.props("mep_run", id).unwrap().len();
    let (id, note) = (ids[1], rusqlite::types::Value::Text("by hand".into()));
    m.set_prop("mep_run", id, "Note", Some((note, ""))).unwrap();
    m.delete_mep_run(id).unwrap();
    assert_eq!(notes(&m, id), 0);
    m.undo().unwrap();
    assert_eq!((m.mep_run(id).is_ok(), notes(&m, id)), (true, 1));
    m.delete_mep_run(id).unwrap();
    let b = MepBuild {
        systems: vec![("Supply".into(), SystemKind::SupplyAir)],
        runs: vec![(SysRef::New(0), round(l, 0.2, &[(0.0, 4.0, 2.5), (5.0, 4.0, 2.5)]))],
        above: id,
        ..MepBuild::default()
    };
    assert_eq!(m.mep_build(&b).unwrap().runs, [id + 1], "the number stays unused");
}

type P3 = (f64, f64, f64);

fn round(level: i64, d: f64, pts: &[P3]) -> RunSpec {
    RunSpec::new(0, level, Section::new(Domain::Duct, Shape::Round { d }), pts.to_vec())
}

/// Two ducts end to end in "Supply".
fn two_ducts() -> (Model, i64, Vec<i64>) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let b = MepBuild {
        systems: vec![("Supply".into(), SystemKind::SupplyAir)],
        runs: vec![
            (SysRef::New(0), round(l, 0.2, &[(0.0, 0.0, 2.5), (5.0, 0.0, 2.5)])),
            (SysRef::New(0), round(l, 0.2, &[(5.0, 0.0, 2.5), (9.0, 0.0, 2.5)])),
        ],
        ..MepBuild::default()
    };
    let ids = m.mep_build(&b).unwrap().runs;
    (m, l, ids)
}

/// Both ducts moved, wider, into another system, with a new one after them.
fn revised(l: i64, ids: &[i64]) -> MepBuild {
    MepBuild {
        systems: vec![("Extract".into(), SystemKind::ExhaustAir)],
        runs: vec![
            (SysRef::New(0), round(l, 0.25, &[(0.0, 1.0, 2.5), (5.0, 1.0, 2.5)])),
            (SysRef::New(0), round(l, 0.25, &[(9.0, 1.0, 2.5), (13.0, 1.0, 2.5)])),
            (SysRef::New(0), round(l, 0.25, &[(5.0, 1.0, 2.5), (9.0, 1.0, 2.5)])),
        ],
        standing: [(0, ids[0]), (2, ids[1])].into(),
        ..MepBuild::default()
    }
}

/// Notes on their own run, and parameter locks.
fn hung(m: &Model) -> (i64, i64) {
    let n = |sql: &str| m.sql().query_row(sql, [], |r| r.get(0)).unwrap();
    let own = "SELECT count(*) FROM prop WHERE kind='mep_run' AND key='Note' AND value='n'||ref";
    (n(own), n("SELECT count(*) FROM param_lock WHERE tbl='mep_run'"))
}

fn all(m: &Model) -> Vec<(i64, RunSpec)> {
    m.mep_runs(None).unwrap().into_iter().map(|i| (i, m.mep_run(i).unwrap())).collect()
}

#[test]
fn a_build_writes_standing_runs_in_place_with_new_ones_as_one_step() {
    let (mut m, l, ids) = two_ducts();
    let before = all(&m);
    for id in &ids {
        m.set_prop("mep_run", *id, "Note", Some((rusqlite::types::Value::Text(format!("n{id}")), ""))).unwrap();
        m.set_param_lock(&[("mep_run", *id, "Note")]).unwrap();
    }
    let built = m.mep_build(&revised(l, &ids)).unwrap();
    assert_eq!(built.changed, ids);
    assert_eq!(built.runs.len(), 1);
    assert!(built.keys().iter().all(|k| k.0 != "mep_run" || !ids.contains(&k.1)), "nothing was made there");
    let now = m.mep_run(ids[0]).unwrap();
    assert_eq!(now.system, built.systems[0]);
    assert_eq!(now.points, vec![(0.0, 1.0, 2.5), (5.0, 1.0, 2.5)]);
    assert_eq!(now.section.shape, Shape::Round { d: 0.25 });
    assert_eq!(hung(&m), (2, 2));
    m.undo().unwrap();
    assert_eq!(all(&m), before);
    assert_eq!(hung(&m), (2, 2));
}

#[test]
fn a_build_of_standing_runs_alone_is_written() {
    let (mut m, l, ids) = two_ducts();
    let mut b = revised(l, &ids);
    b.runs.truncate(1);
    b.standing = [(0, ids[0])].into();
    let built = m.mep_build(&b).unwrap();
    assert!(built.runs.is_empty());
    assert_eq!(m.mep_run(ids[0]).unwrap().points[0], (0.0, 1.0, 2.5));
}

/// Place, section and system each on their own; the same run planned again is no change.
#[test]
fn a_build_that_would_change_a_pinned_run_is_refused_whole() {
    let (mut m, l, ids) = two_ducts();
    m.pin(&[("mep_run", ids[0])]).unwrap();
    let before = all(&m);
    let was = before[0].1.clone();
    let own = [(0.0, 0.0, 2.5), (5.0, 0.0, 2.5)];
    let tries = [
        ("Supply", SystemKind::SupplyAir, round(l, 0.2, &[(0.0, 0.5, 2.5), (5.0, 0.5, 2.5)])),
        ("Supply", SystemKind::SupplyAir, round(l, 0.25, &own)),
        ("Extract", SystemKind::ExhaustAir, round(l, 0.2, &own)),
    ];
    for (name, kind, spec) in tries {
        let b = MepBuild {
            systems: vec![(name.into(), kind)],
            // the second run would move too: it stays with the pinned one
            runs: vec![
                (SysRef::New(0), round(l, 0.2, &[(5.0, 3.0, 2.5), (9.0, 3.0, 2.5)])),
                (SysRef::New(0), spec),
            ],
            standing: [(0, ids[1]), (1, ids[0])].into(),
            ..MepBuild::default()
        };
        let e = m.mep_build(&b).expect_err(name);
        assert!(e.to_string().contains("element is pinned"), "{e}");
        assert_eq!(all(&m), before);
        assert_eq!(m.mep_systems().unwrap().len(), 1, "the system of a refused build stays behind");
    }
    let b = MepBuild {
        runs: vec![(SysRef::Id(was.system), was)],
        standing: [(0, ids[0])].into(),
        ..MepBuild::default()
    };
    m.mep_build(&b).unwrap();
    assert_eq!(all(&m), before);
}

#[test]
fn a_build_names_each_standing_run_once_and_only_real_ones() {
    let (mut m, l, ids) = two_ducts();
    let before = all(&m);
    for standing in [vec![(0, ids[0]), (1, ids[0])], vec![(7, ids[0])], vec![(0, 9001)]] {
        let mut b = revised(l, &ids);
        b.standing = standing.into_iter().collect();
        assert!(m.mep_build(&b).is_err(), "{:?}", b.standing);
        assert_eq!(all(&m), before);
    }
}

#[test]
fn appended_builds_keep_their_standing_runs() {
    let (_, l, ids) = two_ducts();
    let mut a = revised(l, &ids);
    a.standing.clear();
    a.append(MepBuild { standing: [(1, ids[1])].into(), ..revised(l, &ids) });
    assert_eq!(a.standing, std::collections::BTreeMap::from([(4, ids[1])]));
}

/// The write of an importer itself is not refused: whether the place stays is for its merge.
/// Storeys of one new system planned together are written at once.
#[test]
fn appended_builds_share_a_system_they_both_make() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let part = |name: &str, y: f64| MepBuild {
        systems: vec![(name.into(), SystemKind::SupplyAir)],
        runs: vec![(SysRef::New(0), round(l, 0.2, &[(0.0, y, 2.5), (5.0, y, 2.5)]))],
        ..MepBuild::default()
    };
    let mut b = part("Supply", 0.0);
    b.append(part("Kitchen", 2.0));
    b.append(part("Supply", 4.0));
    let built = m.mep_build(&b).unwrap();
    assert_eq!((built.systems.len(), built.runs.len()), (2, 3));
    let of = |i: usize| m.mep_run(built.runs[i]).unwrap().system;
    assert_eq!((of(0), of(1)), (of(2), built.systems[1]));
}

#[test]
fn an_import_rewrites_a_pinned_run() {
    let (mut m, _, ids) = two_ducts();
    m.pin(&[("mep_run", ids[0])]).unwrap();
    let mut s = m.mep_run(ids[0]).unwrap();
    s.points = vec![(0.0, 1.0, 2.5), (5.0, 1.0, 2.5)];
    super::replace_mep_run(&m.db, ids[0], &s).unwrap();
}

/// A rectangular duct that rises and turns lies flat in plan and in section; turned by a right
/// angle it stands on its edge.
#[test]
fn a_duct_that_rises_and_turns_lies_flat_in_plan_and_section() {
    for (roll, wide, high) in [(0.0, 0.6, 0.25), (std::f64::consts::FRAC_PI_2, 0.25, 0.6)] {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let sys = m.add_mep_system("Supply", SystemKind::SupplyAir).unwrap();
        let rect = Section::new(Domain::Duct, Shape::Rect { w: 0.6, h: 0.25 });
        let mut s = RunSpec::new(sys, l, rect, vec![(0.0, 0.0, 0.0), (0.0, 0.0, 2.0), (4.0, 0.0, 2.0), (4.0, 4.0, 2.0)]);
        assert_eq!(s.roll, Some(0.0), "a new run lies flat");
        s.roll = Some(roll);
        m.add_mep_run(&s).unwrap();
        let span = |v: &[f64]| v.iter().copied().fold(f64::MIN, f64::max) - v.iter().copied().fold(f64::MAX, f64::min);
        for (n, c) in [((1.0, 0.0, 0.0), 2.0), ((0.0, 1.0, 0.0), 2.0)] {
            let cut = m.mep_section(n, c).unwrap();
            let of = |f: &dyn Fn(&P3) -> f64| span(&cut[0].1.iter().map(f).collect::<Vec<_>>());
            assert!((of(&|q| q.2) - high).abs() < 1e-9, "{n:?}: {cut:?}");
            assert!((of(&|q| if n.0 > 0.0 { q.1 } else { q.0 }) - wide).abs() < 1e-9, "{n:?}: {cut:?}");
        }
        // the two sides of the leg along x, as the plan draws them
        let sides: Vec<f64> = m
            .mep_plan_lines(l)
            .unwrap()
            .iter()
            .filter_map(|p| match p {
                crate::views::ViewPrim::Edge { class: crate::views::LineClass::Projection, a, b, .. }
                    if (a.1 - b.1).abs() < 1e-9 && (a.0 - b.0).abs() > 1.0 => Some(a.1),
                _ => None,
            })
            .collect();
        assert!((span(&sides) - wide).abs() < 1e-9, "{sides:?}");
    }
}

/// Size of the cut at height `z`, (along x, along y), of every duct it meets.
fn cut_at(m: &Model, z: f64) -> Vec<(f64, f64)> {
    let span = |v: Vec<f64>| v.iter().copied().fold(f64::MIN, f64::max) - v.iter().copied().fold(f64::MAX, f64::min);
    let cut = m.mep_section((0.0, 0.0, 1.0), z).unwrap();
    cut.iter().map(|c| (span(c.1.iter().map(|q| q.0).collect()), span(c.1.iter().map(|q| q.1).collect()))).collect()
}

/// A 600x250 duct that rises and leaves along x keeps its section up the whole riser: below a
/// tee, below a cut and after a turn or a mirror in plan.
#[test]
fn a_riser_keeps_its_section_through_a_tee_a_cut_and_a_move() {
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01;
    let rect = Section::new(Domain::Duct, Shape::Rect { w: 0.6, h: 0.25 });
    let build = |roll: f64| {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let sys = m.add_mep_system("Supply", SystemKind::SupplyAir).unwrap();
        let mut s = RunSpec::new(sys, l, rect, vec![(0.0, 0.0, 0.0), (0.0, 0.0, 6.0), (5.0, 0.0, 6.0)]);
        s.roll = Some(roll);
        let id = m.add_mep_run(&s).unwrap();
        (m, l, sys, id)
    };
    let (mut m, l, sys, _) = build(0.0);
    m.add_mep_run(&RunSpec::new(sys, l, rect, vec![(0.0, 0.0, 2.5), (0.0, 4.0, 2.5)])).unwrap();
    for z in [0.5, 4.5] {
        let c = cut_at(&m, z);
        assert!(c.len() == 1 && near(c[0], (0.25, 0.6)), "tee, z {z}: {c:?}");
    }
    let (mut m, _, _, id) = build(0.0);
    let up = m.mep_insert_transition(id, 2.5, NewSize::Shape(Shape::Rect { w: 0.5, h: 0.25 })).unwrap();
    assert!(m.mep_run(id).unwrap().roll != Some(0.0) && m.mep_run(up).unwrap().roll == Some(0.0));
    let c = (cut_at(&m, 0.5), cut_at(&m, 4.5));
    assert!(near(c.0[0], (0.25, 0.6)) && near(c.1[0], (0.25, 0.5)), "cut: {c:?}");

    let (mut m, _, _, id) = build(0.5);
    let was = cut_at(&m, 0.5)[0];
    let t = [crate::Target::MepRun(id)];
    m.mirror_elements(&t, (10.0, 0.0), (10.0, 1.0), false).unwrap();
    assert_eq!(m.mep_run(id).unwrap().roll, Some(-0.5), "a mirror turns the other way");
    assert!(near(cut_at(&m, 0.5)[0], was));
    m.rotate_elements(&t, (0.0, 0.0), std::f64::consts::FRAC_PI_2, false).unwrap();
    assert_eq!(m.mep_run(id).unwrap().roll, Some(-0.5), "a turn in plan takes the section along");
    assert!(near(cut_at(&m, 0.5)[0], (was.1, was.0)));
    m.undo().unwrap();
    m.undo().unwrap();
    assert_eq!(m.mep_run(id).unwrap().roll, Some(0.5));

    // a riser alone has no level leg to lie flat by: its own roll follows the turn
    let (mut m, l, sys, _) = build(0.0);
    let alone = m.add_mep_run(&RunSpec::new(sys, l, rect, vec![(20.0, 0.0, 0.0), (20.0, 0.0, 3.0)])).unwrap();
    m.rotate_elements(&[crate::Target::MepRun(alone)], (20.0, 0.0), std::f64::consts::FRAC_PI_2, false).unwrap();
    let c = cut_at(&m, 1.0);
    assert!(c.len() == 2 && c.iter().all(|c| near(*c, (0.25, 0.6))), "{c:?}");
}
