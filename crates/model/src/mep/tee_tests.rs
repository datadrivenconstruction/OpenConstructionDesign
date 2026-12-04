// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;

fn model() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    (m, l)
}

fn hw(sys: i64, l: i64, dn: u32, pts: Vec<(f64, f64, f64)>) -> RunSpec {
    RunSpec::pipe(sys, l, PipeMaterial::Steel, dn, pts).unwrap()
}

/// Main DN100 along x at 3 m and a hand-drawn DN50 branch ending on its middle.
fn tee_model() -> (Model, i64, i64, i64, i64) {
    let (mut m, l) = model();
    let main = m
        .mep_draw("HW", SystemKind::Heating, &hw(0, l, 100, vec![(0.0, 0.0, 3.0), (10.0, 0.0, 3.0)]))
        .unwrap();
    let sys = m.mep_systems().unwrap()[0].id;
    let branch = m
        .mep_draw("HW", SystemKind::Heating, &hw(0, l, 50, vec![(5.0, 4.0, 3.0), (5.0, 0.0, 3.0)]))
        .unwrap();
    (m, l, sys, main, branch)
}

fn ends(m: &Model, id: i64) -> ((f64, f64, f64), (f64, f64, f64)) {
    let p = m.mep_run(id).unwrap().points;
    (p[0], *p.last().unwrap())
}

#[test]
fn a_branch_drawn_onto_a_run_cuts_it_and_makes_a_tee_in_one_undo() {
    let (mut m, l, sys, main, branch) = tee_model();
    let runs = m.mep_runs(Some(sys)).unwrap();
    assert_eq!(runs.len(), 3, "main cut in two: {runs:?}");
    let second = *runs.iter().find(|r| ![main, branch].contains(r)).unwrap();
    assert_eq!(ends(&m, main).1, (5.0, 0.0, 3.0));
    assert_eq!(ends(&m, second), ((5.0, 0.0, 3.0), (10.0, 0.0, 3.0)));
    assert_eq!(m.mep_run(second).unwrap().dn, Some(100));
    let net = m.mep_network(Some(sys)).unwrap();
    assert_eq!(net.count(FittingKind::Tee), 1);
    let tee = net.fittings.iter().find(|f| f.kind == FittingKind::Tee).unwrap();
    assert_eq!(tee.size, "DN100x50");
    assert_eq!(net.open_ends.len(), 3, "only the far ends are open");
    assert!(net.nodes.iter().any(|n| n.arms.len() == 3 && n.arms.iter().all(|a| a.1 < 2)));
    // drawing the branch is one step: the cut goes with it
    let ops = m.op_top().unwrap();
    m.mep_draw("HW", SystemKind::Heating, &hw(0, l, 50, vec![(2.0, -3.0, 3.0), (2.0, 0.0, 3.0)]))
        .unwrap();
    assert_eq!(m.op_top().unwrap(), ops + 1);
    assert_eq!(m.mep_runs(Some(sys)).unwrap().len(), 5);
    m.undo().unwrap();
    assert_eq!(m.mep_runs(Some(sys)).unwrap().len(), 3);
}

#[test]
fn a_run_of_another_system_is_not_cut() {
    let (mut m, l, sys, main, _) = tee_model();
    let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let n = m.mep_runs(None).unwrap().len();
    let stray = m
        .mep_add_run(&hw(cw, l, 25, vec![(2.0, 3.0, 3.0), (2.0, 0.0, 3.0)]))
        .unwrap();
    assert_eq!(m.mep_runs(None).unwrap().len(), n + 1, "main untouched");
    assert_eq!(ends(&m, main), ((0.0, 0.0, 3.0), (5.0, 0.0, 3.0)));
    let e = m.mep_tee(stray, 1, main).unwrap_err();
    assert!(e.to_string().contains("mep.err.tee_system"), "{e}");
    assert_eq!(m.mep_runs(Some(sys)).unwrap().len(), 3);
}

#[test]
fn moving_a_run_end_onto_another_run_cuts_it_and_the_ai_path_does_the_same() {
    let (mut m, l, sys, main, _) = tee_model();
    // an AI created run (same path as mep_add_run) ends on the second half of the main
    let a = m
        .mep_add_run(&hw(sys, l, 50, vec![(8.0, 3.0, 3.0), (8.0, 0.0, 3.0)]))
        .unwrap();
    assert_eq!(m.mep_runs(Some(sys)).unwrap().len(), 5);
    assert_eq!(m.mep_network(Some(sys)).unwrap().count(FittingKind::Tee), 2);
    // a free run slid by hand onto the first half
    let free = m.add_mep_run(&hw(sys, l, 50, vec![(2.0, 4.0, 3.0), (2.0, 2.0, 3.0)])).unwrap();
    let mut s = m.mep_run(free).unwrap();
    s.points[1] = (2.0, 0.0, 3.0);
    let ops = m.op_top().unwrap();
    m.mep_edit_run(free, &s).unwrap();
    assert_eq!(m.op_top().unwrap(), ops + 1);
    assert_eq!(ends(&m, main).1, (2.0, 0.0, 3.0), "first half now ends at the new tee");
    assert_eq!(m.mep_network(Some(sys)).unwrap().count(FittingKind::Tee), 3);
    m.undo().unwrap();
    assert_eq!(ends(&m, main).1, (5.0, 0.0, 3.0));
    let _ = a;
}

#[test]
fn moving_either_run_keeps_the_tee_connected() {
    let (mut m, _, sys, main, branch) = tee_model();
    let runs = m.mep_runs(Some(sys)).unwrap();
    let second = *runs.iter().find(|r| ![main, branch].contains(r)).unwrap();
    let joined = |m: &Model| {
        let net = m.mep_network(Some(sys)).unwrap();
        assert_eq!(net.count(FittingKind::Tee), 1);
        assert_eq!(net.open_ends.len(), 3, "{:?}", net.open_ends);
        let at = ends(m, branch).1;
        assert_eq!(ends(m, main).1, at);
        assert_eq!(ends(m, second).0, at);
        at
    };
    // slide the branch along the main: both halves follow the tee point
    let mut s = m.mep_run(branch).unwrap();
    s.points = vec![(6.0, 4.0, 3.0), (6.0, 0.0, 3.0)];
    m.mep_edit_run(branch, &s).unwrap();
    assert_eq!(joined(&m), (6.0, 0.0, 3.0));
    // the second half of the main moves: its end drags the branch and the first half
    let mut s = m.mep_run(second).unwrap();
    s.points = vec![(7.0, 0.0, 3.0), (10.0, 0.0, 3.0)];
    m.mep_edit_run(second, &s).unwrap();
    assert_eq!(joined(&m), (7.0, 0.0, 3.0));
    // the first half of the main moves: the other two follow
    let mut s = m.mep_run(main).unwrap();
    s.points = vec![(0.0, 0.0, 3.0), (4.0, 0.0, 3.0)];
    m.mep_edit_run(main, &s).unwrap();
    assert_eq!(joined(&m), (4.0, 0.0, 3.0));
    m.undo().unwrap();
    assert_eq!(joined(&m), (7.0, 0.0, 3.0));
}

#[test]
fn explicit_tee_snaps_the_end_and_refuses_what_cannot_be_a_tee() {
    let (mut m, l) = model();
    let main = m
        .mep_draw("HW", SystemKind::Heating, &hw(0, l, 80, vec![(0.0, 0.0, 3.0), (6.0, 0.0, 3.0)]))
        .unwrap();
    let sys = m.mep_systems().unwrap()[0].id;
    let br = m.add_mep_run(&hw(sys, l, 32, vec![(3.0, 3.0, 3.0), (3.0, 0.3, 3.0)])).unwrap();
    let ops = m.op_top().unwrap();
    let second = m.mep_tee(br, 1, main).unwrap();
    assert_eq!(m.op_top().unwrap(), ops + 1);
    assert_eq!(ends(&m, br).1, (3.0, 0.0, 3.0), "end snapped onto the axis");
    assert_eq!(ends(&m, main).1, (3.0, 0.0, 3.0));
    assert_eq!(ends(&m, second), ((3.0, 0.0, 3.0), (6.0, 0.0, 3.0)));
    assert_eq!(m.mep_network(Some(sys)).unwrap().count(FittingKind::Tee), 1);
    m.undo().unwrap();
    assert_eq!(m.mep_runs(Some(sys)).unwrap().len(), 2);
    assert_eq!(ends(&m, br).1, (3.0, 0.3, 3.0));
    // at an end of the target, onto itself, too far: refused, nothing written
    let far = m.add_mep_run(&hw(sys, l, 32, vec![(3.0, 9.0, 3.0), (3.0, 5.0, 3.0)])).unwrap();
    let ops = m.op_top().unwrap();
    for (run, t, key) in [(br, br, "tee_self"), (far, main, "tee_far")] {
        let e = m.mep_tee(run, 1, t).unwrap_err();
        assert!(e.to_string().contains(key), "{key}: {e}");
    }
    let end_run = m.add_mep_run(&hw(sys, l, 32, vec![(6.0, 3.0, 3.0), (6.0, 0.2, 3.0)])).unwrap();
    let e = m.mep_tee(end_run, 1, main).unwrap_err();
    assert!(e.to_string().contains("cut_ends"), "{e}");
    assert_eq!(m.op_top().unwrap(), ops + 1, "only the helper run was written");
}

#[test]
fn the_fall_of_a_cut_run_stays_on_both_parts() {
    let (mut m, l) = model();
    let mut s = hw(0, l, 100, vec![(0.0, 0.0, 3.0), (10.0, 0.0, 3.0)]);
    s.slope = 2.0;
    let main = m.mep_draw("SAN", SystemKind::Sanitary, &s).unwrap();
    let sys = m.mep_systems().unwrap()[0].id;
    let br = m.mep_add_run(&hw(sys, l, 50, vec![(4.0, 3.0, 2.92), (4.0, 0.0, 2.92)])).unwrap();
    let runs = m.mep_runs(Some(sys)).unwrap();
    assert_eq!(runs.len(), 3);
    let second = *runs.iter().find(|r| ![main, br].contains(r)).unwrap();
    let (a, b) = (m.mep_run(main).unwrap(), m.mep_run(second).unwrap());
    assert_eq!((a.slope, b.slope), (2.0, 2.0));
    let (pa, pb) = (a.points.last().unwrap(), b.points[0]);
    assert_eq!(*pa, pb);
    assert!((pa.2 - 2.92).abs() < 1e-9, "{pa:?}");
    assert!((b.points[1].2 - 2.8).abs() < 1e-9, "{:?}", b.points);
}

#[test]
fn a_branch_moved_off_the_main_run_is_refused_and_the_main_stays() {
    let (mut m, _, sys, main, branch) = tee_model();
    let before: Vec<_> = m.mep_runs(Some(sys)).unwrap().into_iter().map(|r| m.mep_run(r).unwrap().points).collect();
    let ops = m.op_top().unwrap();
    for new_end in [(5.0, 1.0, 3.0), (5.0, 0.0, 3.5)] {
        let mut s = m.mep_run(branch).unwrap();
        s.points = vec![(5.0, 4.0, 3.0), new_end];
        let e = m.mep_edit_run(branch, &s).unwrap_err();
        assert!(e.to_string().contains("follow_tee_off"), "{e}");
    }
    assert_eq!(m.op_top().unwrap(), ops, "nothing written");
    let after: Vec<_> = m.mep_runs(Some(sys)).unwrap().into_iter().map(|r| m.mep_run(r).unwrap().points).collect();
    assert_eq!(before, after);
    assert_eq!(ends(&m, main).1, (5.0, 0.0, 3.0));
}
