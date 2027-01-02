// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::follow::{move_end, take_follow_problems, with_deferred_follow};
use super::*;

fn close(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() <= eps
}

fn model() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    (m, l)
}

fn duct(s: i64, l: i64, pts: Vec<(f64, f64, f64)>) -> RunSpec {
    RunSpec::new(s, l, Section::new(Domain::Duct, Shape::Round { d: 0.1 }), pts)
}

fn pipe(s: i64, l: i64, pts: Vec<(f64, f64, f64)>) -> RunSpec {
    RunSpec::pipe(s, l, PipeMaterial::Pvc, 100, pts).unwrap()
}

fn axis_legs(p: &[(f64, f64, f64)]) -> bool {
    p.windows(2).all(|w| {
        let d = [w[1].0 - w[0].0, w[1].1 - w[0].1, w[1].2 - w[0].2];
        d.iter().filter(|c| c.abs() > 1e-6).count() == 1
    })
}

fn reason(e: &Error) -> String {
    e.to_string()
}

fn refusal(key: &str) -> String {
    Error::Invalid(key.into()).to_string()
}

#[test]
fn moving_an_end_sideways_inserts_elbows_instead_of_a_diagonal() {
    // up from the end, then along y; the end slides along x
    let p = [v3(5.0, 0.0, 3.0), v3(5.0, 0.0, 4.0), v3(5.0, 6.0, 4.0)];
    let out = move_end(&p, v3(6.0, 0.0, 3.0), true).unwrap();
    let t: Vec<_> = out.iter().map(|q| (q.x, q.y, q.z)).collect();
    assert!(axis_legs(&t), "{t:?}");
    assert_eq!(t.first(), Some(&(6.0, 0.0, 3.0)));
    assert_eq!(t.last(), Some(&(5.0, 6.0, 4.0)), "the far end stays");
    assert_eq!(t.len(), 4, "{t:?}");
    // without the option the old behaviour: the corner just shifts
    let plain = move_end(&p, v3(6.0, 0.0, 3.0), false).unwrap();
    assert_eq!(plain.len(), 3);
}

#[test]
fn a_diagonal_shift_keeps_its_part_along_the_next_leg_without_folding_back() {
    let p = [v3(5.0, 0.0, 3.0), v3(5.0, 0.0, 4.0), v3(5.0, 6.0, 4.0)];
    let out = move_end(&p, v3(6.0, 1.0, 3.0), true).unwrap();
    let t: Vec<_> = out.iter().map(|q| (q.x, q.y, q.z)).collect();
    assert_eq!(t, vec![(6.0, 1.0, 3.0), (6.0, 1.0, 4.0), (5.0, 1.0, 4.0), (5.0, 6.0, 4.0)]);
}

#[test]
fn a_shift_along_the_next_leg_needs_no_elbow_and_overshoot_is_refused() {
    let p = [v3(5.0, 0.0, 3.0), v3(5.0, 0.0, 4.0), v3(5.0, 6.0, 4.0)];
    let out = move_end(&p, v3(5.0, 2.0, 3.0), true).unwrap();
    assert_eq!(out.len(), 3);
    assert!(close(out[1].y, 2.0, 1e-9));
    let e = move_end(&p, v3(5.0, 7.0, 3.0), true).unwrap_err();
    assert_eq!(reason(&e), refusal("mep.err.follow_blocked"));
}

#[test]
fn a_diagonal_stub_keeps_its_old_corner_behaviour() {
    let p = [v3(0.0, 0.0, 3.0), v3(1.0, 1.0, 3.0), v3(1.0, 5.0, 3.0)];
    let out = move_end(&p, v3(0.0, 0.0, 3.5), true).unwrap();
    assert_eq!(out.len(), 3);
}

#[test]
fn branch_with_a_corner_keeps_orthogonal_legs_when_the_main_slides() {
    let (mut m, l) = model();
    let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let main = m
        .add_mep_run(&duct(sa, l, vec![(0.0, 0.0, 3.0), (8.0, 0.0, 3.0)]))
        .unwrap();
    let br = m
        .add_mep_run(&duct(sa, l, vec![(4.0, 0.0, 3.0), (4.0, 0.0, 4.0), (4.0, 5.0, 4.0)]))
        .unwrap();
    let mut s = m.mep_run(main).unwrap();
    s.points.iter_mut().for_each(|p| p.0 += 1.0);
    m.mep_edit_run(main, &s).unwrap();
    let b = m.mep_run(br).unwrap().points;
    assert!(axis_legs(&b), "{b:?}");
    assert_eq!(b[0], (5.0, 0.0, 3.0));
    assert_eq!(*b.last().unwrap(), (4.0, 5.0, 4.0));
    m.undo().unwrap();
    assert_eq!(m.mep_run(br).unwrap().points.len(), 3);
}

/// Sanitary branch falling 2 % from x=0 to the main at x=10; returns (model, main, branch).
fn drain(stack_at_start: bool) -> (Model, i64, i64) {
    let (mut m, l) = model();
    let san = m.add_mep_system("S", SystemKind::Sanitary).unwrap();
    let mut br = pipe(san, l, vec![(0.0, 0.0, 3.0), (10.0, 0.0, 3.0)]);
    br.slope = 2.0;
    let br = m.add_mep_run(&br).unwrap();
    let end = m.mep_run(br).unwrap().points[1];
    assert!(close(end.2, 2.8, 1e-9));
    let main = m
        .add_mep_run(&pipe(san, l, vec![(10.0, -5.0, 2.8), (10.0, 5.0, 2.8)]))
        .unwrap();
    if stack_at_start {
        m.add_mep_run(&pipe(san, l, vec![(0.0, 0.0, 3.0), (0.0, 0.0, 4.5)]))
            .unwrap();
    }
    (m, main, br)
}

fn lift(m: &mut Model, main: i64, dz: f64) -> Result<(), Error> {
    let mut s = m.mep_run(main).unwrap();
    s.points.iter_mut().for_each(|p| p.2 += dz);
    m.mep_edit_run(main, &s)
}

#[test]
fn a_run_with_a_fall_follows_and_keeps_its_slope_by_moving_the_free_end() {
    let (mut m, main, br) = drain(false);
    lift(&mut m, main, 0.05).unwrap();
    let b = m.mep_run(br).unwrap();
    assert!(close(b.slope, 2.0, 1e-9), "{}", b.slope);
    assert!(close(b.points[1].2, 2.85, 1e-6), "{:?}", b.points);
    assert!(close(b.points[0].2, 3.05, 1e-6), "the free end takes the change: {:?}", b.points);
    m.undo().unwrap();
    let b = m.mep_run(br).unwrap();
    assert!(close(b.points[0].2, 3.0, 1e-9) && close(b.points[1].2, 2.8, 1e-9));
}

#[test]
fn a_held_far_end_refits_the_fall_and_refuses_below_the_least() {
    let (mut m, main, br) = drain(true);
    lift(&mut m, main, 0.05).unwrap();
    let b = m.mep_run(br).unwrap();
    assert!(close(b.points[0].2, 3.0, 1e-9), "the held end stays");
    assert!(close(b.points[1].2, 2.85, 1e-6));
    assert!(close(b.slope, 1.5, 1e-6), "{}", b.slope);
    m.undo().unwrap();
    let before = m.mep_run(br).unwrap();
    // 0.15 up leaves 0.5 %: below the 1 % least of a drain
    let e = lift(&mut m, main, 0.15).unwrap_err();
    assert_eq!(reason(&e), refusal("mep.err.follow_slope"));
    assert_eq!(m.mep_run(br).unwrap(), before, "nothing is left torn");
    // lowering steepens the fall and is fine
    lift(&mut m, main, -0.1).unwrap();
    assert!(close(m.mep_run(br).unwrap().slope, 3.0, 1e-6));
}

#[test]
fn ghosts_equal_the_committed_result_and_write_nothing() {
    let (mut m, main, br) = drain(true);
    let before = m.mep_run(br).unwrap();
    let mut s = m.mep_run(main).unwrap();
    s.points.iter_mut().for_each(|p| p.2 += 0.05);
    let g = m.mep_follow_ghosts_run(main, &s).unwrap();
    assert_eq!(g.len(), 1);
    assert_eq!(g[0].run, br);
    assert_eq!(m.mep_run(br).unwrap(), before, "a preview writes nothing");
    m.mep_edit_run(main, &s).unwrap();
    let after = m.mep_run(br).unwrap().points;
    assert_eq!(g[0].points.len(), after.len());
    for (a, b) in g[0].points.iter().zip(&after) {
        assert!(close(a.0, b.0, 1e-9) && close(a.1, b.1, 1e-9) && close(a.2, b.2, 1e-9));
    }
    // the refusal shows in the preview too
    let mut s2 = m.mep_run(main).unwrap();
    s2.points.iter_mut().for_each(|p| p.2 += 0.2);
    assert!(m.mep_follow_ghosts_run(main, &s2).is_err());
}

#[test]
fn a_clean_follow_reports_no_problems_and_reports_are_taken_once() {
    let (mut m, main, _) = drain(true);
    take_follow_problems();
    lift(&mut m, main, -0.05).unwrap();
    let first = take_follow_problems();
    assert!(
        first.iter().all(|(_, i)| i.key() != "mep.issue.slope_reverse"),
        "{first:?}"
    );
    assert!(take_follow_problems().is_empty());
}

/// A diffuser beside a main duct with the stub its placement drew: (model, level, system, comp, stub).
fn diffuser_on_main() -> (Model, i64, i64, i64, i64) {
    let (mut m, l) = model();
    let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let main = Section::new(Domain::Duct, Shape::Round { d: 0.4 });
    m.add_mep_run(&RunSpec::new(sa, l, main, vec![(0.0, 0.0, 2.9), (8.0, 0.0, 2.9)])).unwrap();
    let p = m.mep_place(&diffuser(l, sa, 3.0)).unwrap();
    (m, l, sa, p.comp, p.runs[0])
}

fn diffuser(l: i64, sa: i64, x: f64) -> DeviceSpec {
    let mut place = crate::CompSpec::at(l, 0, x, 2.0);
    place.at.2 = 2.7;
    DeviceSpec {
        family: "Supply Diffuser".into(),
        ty: "600x600".into(),
        place,
        system: Some(sa),
        flow: None,
    }
}

fn joined(m: &Model, comp: i64, run: i64) -> bool {
    let start = m.mep_run(run).unwrap().pts()[0];
    m.component_ports(Some(comp)).unwrap().iter().any(|p| (start - v3(p.at.0, p.at.1, p.at.2)).len() < PORT_TOL)
}

fn duct_port(m: &Model, comp: i64) -> crate::WorldPort {
    m.component_ports(Some(comp)).unwrap().into_iter().find(|p| p.domain == Domain::Duct).unwrap()
}

/// An assistant plan applies like this: one step, derived tables recomputed once at its end.
fn apply<T>(
    m: &mut Model,
    f: impl FnOnce(&mut Model) -> Result<T, Error>,
) -> Result<T, Error> {
    m.step(|m| m.with_derived_held(f)).map(|(v, _)| v)
}

#[test]
fn a_device_moved_while_derived_tables_are_held_takes_its_run_along() {
    let (mut m, _, _, comp, stub) = diffuser_on_main();
    assert!(joined(&m, comp, stub));
    let before = m.mep_run(stub).unwrap();
    apply(&mut m, |m| m.move_elements(&[crate::Target::Component(comp)], (1.0, 0.0))).unwrap();
    assert_eq!(m.component(comp).unwrap().at.0, 4.0);
    assert!(joined(&m, comp, stub), "{:?}", m.mep_run(stub).unwrap().points);
    m.undo().unwrap();
    assert_eq!(m.mep_run(stub).unwrap(), before, "one undo step");
    assert_eq!(m.component(comp).unwrap().at.0, 3.0);
    assert!(joined(&m, comp, stub));
}

#[test]
fn two_moves_and_a_new_device_in_one_held_plan_stay_joined() {
    let (mut m, l, sa, comp, stub) = diffuser_on_main();
    let new = apply(&mut m, |m| {
        let p = m.mep_place(&diffuser(l, sa, 6.0))?;
        for c in [comp, p.comp, comp] {
            m.move_elements(&[crate::Target::Component(c)], (0.5, 0.0))?;
        }
        Ok(p)
    })
    .unwrap();
    assert!(joined(&m, comp, stub));
    assert!(joined(&m, new.comp, new.runs[0]));
    assert_eq!(m.component(comp).unwrap().at.0, 4.0);
}

#[test]
fn a_device_edited_while_derived_tables_are_held_takes_its_run_along() {
    let (mut m, _, _, comp, stub) = diffuser_on_main();
    let mut s = m.component(comp).unwrap();
    s.at.0 += 1.0;
    apply(&mut m, |m| m.mep_update_device(comp, &s)).unwrap();
    assert!(joined(&m, comp, stub));
}

#[test]
fn a_held_move_the_run_cannot_follow_is_refused_and_tears_nothing() {
    let (mut m, _, _, comp, stub) = diffuser_on_main();
    let before = m.mep_run(stub).unwrap();
    // onto the main: the stub would have no length left
    let e = apply(&mut m, |m| m.move_elements(&[crate::Target::Component(comp)], (0.0, -2.0)))
        .unwrap_err();
    assert_eq!(reason(&e), refusal("mep.err.follow_blocked"));
    assert_eq!(m.mep_run(stub).unwrap(), before);
    assert!(joined(&m, comp, stub));
}

// Inside a plan the run may be moved or removed by a later step: the step goes through and the
// run that still stands open at the end is named.
#[test]
fn a_plan_step_the_run_cannot_follow_goes_through_and_the_run_is_named() {
    let (mut m, _, _, comp, stub) = diffuser_on_main();
    let before = m.mep_run(stub).unwrap();
    let (r, torn) = with_deferred_follow(|| apply(&mut m, |m| m.move_elements(&[crate::Target::Component(comp)], (0.0, -2.0))));
    r.unwrap();
    assert_eq!(m.mep_run(stub).unwrap(), before, "the run keeps its place");
    let open = m.torn_runs(&torn).unwrap();
    assert_eq!(open.iter().map(|t| (t.run, t.comp, t.gone)).collect::<Vec<_>>(), [(Some(stub), comp, false)]);
    m.undo().unwrap();
    assert!(joined(&m, comp, stub), "one undo step");
    assert!(m.torn_runs(&torn).unwrap().is_empty(), "back on its connector");
}

#[test]
fn a_run_a_later_step_of_the_plan_removes_is_not_named() {
    let (mut m, _, _, comp, stub) = diffuser_on_main();
    let (r, torn) = with_deferred_follow(|| {
        apply(&mut m, |m| {
            m.move_elements(&[crate::Target::Component(comp)], (0.0, -2.0))?;
            m.delete_mep_run(stub)
        })
    });
    r.unwrap();
    assert!(!torn.is_empty());
    assert!(m.torn_runs(&torn).unwrap().is_empty());
}

/// Two ducts joined at (5,0,3): the first runs along x, the second along y.
fn two_ducts() -> (Model, i64, i64) {
    let (mut m, l) = model();
    let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let a = m.add_mep_run(&duct(sa, l, vec![(0.0, 0.0, 3.0), (5.0, 0.0, 3.0)])).unwrap();
    let b = m.add_mep_run(&duct(sa, l, vec![(5.0, 0.0, 3.0), (5.0, 5.0, 3.0)])).unwrap();
    (m, a, b)
}

#[test]
fn a_lifted_device_takes_its_run_along_in_one_undo_step() {
    let (mut m, _, _, comp, stub) = diffuser_on_main();
    let before = m.mep_run(stub).unwrap();
    m.lift_elements(&[crate::Target::Component(comp)], -0.1).unwrap();
    assert!(close(m.component(comp).unwrap().at.2, 2.6, 1e-9));
    assert!(joined(&m, comp, stub), "{:?}", m.mep_run(stub).unwrap().points);
    m.undo().unwrap();
    assert_eq!(m.mep_run(stub).unwrap(), before);
    assert!(joined(&m, comp, stub));
}

#[test]
fn a_run_moved_as_a_target_drags_the_run_joined_to_its_end() {
    let (mut m, a, b) = two_ducts();
    m.move_elements(&[crate::Target::MepRun(a)], (0.0, 2.0)).unwrap();
    assert_eq!(m.mep_run(a).unwrap().points[1], (5.0, 2.0, 3.0));
    let nb = m.mep_run(b).unwrap().points;
    assert_eq!(nb[0], (5.0, 2.0, 3.0), "{nb:?}");
    assert_eq!(nb[nb.len() - 1], (5.0, 5.0, 3.0));
    m.undo().unwrap();
    assert_eq!(m.mep_run(a).unwrap().points[1], (5.0, 0.0, 3.0));
    assert_eq!(m.mep_run(b).unwrap().points[0], (5.0, 0.0, 3.0));
}

#[test]
fn a_lifted_run_drags_the_run_joined_to_its_end() {
    let (mut m, a, b) = two_ducts();
    m.lift_elements(&[crate::Target::MepRun(a)], 0.5).unwrap();
    assert!(close(m.mep_run(b).unwrap().points[0].2, 3.5, 1e-9));
    m.undo().unwrap();
    assert!(close(m.mep_run(b).unwrap().points[0].2, 3.0, 1e-9));
}

#[test]
fn two_runs_moved_together_drag_the_run_joined_to_them() {
    let (mut m, a, b) = two_ducts();
    let spec = m.mep_run(a).unwrap();
    let c = m.add_mep_run(&duct(spec.system, spec.level, vec![(5.0, 5.0, 3.0), (9.0, 5.0, 3.0)])).unwrap();
    m.move_elements(&[crate::Target::MepRun(a), crate::Target::MepRun(b)], (0.0, 2.0)).unwrap();
    assert_eq!(m.mep_run(b).unwrap().points[1], (5.0, 7.0, 3.0));
    let p = m.mep_run(c).unwrap().points;
    assert_eq!(p[0], (5.0, 7.0, 3.0), "{p:?}");
    assert_eq!(p[p.len() - 1], (9.0, 5.0, 3.0));
    m.undo().unwrap();
    assert_eq!(m.mep_run(c).unwrap().points[0], (5.0, 5.0, 3.0));
}

#[test]
fn several_runs_are_not_moved_off_a_device() {
    let (mut m, _, _, comp, stub) = diffuser_on_main();
    let all: Vec<crate::Target> = m.mep_runs(None).unwrap().into_iter().map(crate::Target::MepRun).collect();
    assert!(all.len() > 1);
    let before = m.mep_run(stub).unwrap();
    let e = m.move_elements(&all, (0.0, 1.0)).unwrap_err();
    assert_eq!(reason(&e), refusal("mep.err.follow_device"));
    assert_eq!(m.mep_run(stub).unwrap(), before);
    assert!(joined(&m, comp, stub));
}

#[test]
fn typing_a_length_moves_the_end_and_the_joined_run_follows() {
    let (mut m, a, b) = two_ducts();
    m.mep_set_length(a, 1, 7.0).unwrap();
    assert_eq!(m.mep_run(a).unwrap().points[1], (7.0, 0.0, 3.0));
    assert_eq!(m.mep_run(b).unwrap().points[0], (7.0, 0.0, 3.0));
    assert!(close(run_axis_length(&m.mep_run(a).unwrap()), 7.0, 1e-9));
    assert!(m.mep_set_length(a, 1, 0.0).is_err());
    m.undo().unwrap();
    assert_eq!(m.mep_run(a).unwrap().points[1], (5.0, 0.0, 3.0));
    assert_eq!(m.mep_run(b).unwrap().points[0], (5.0, 0.0, 3.0));
}

#[test]
fn a_riser_moved_in_plan_keeps_the_column_vertical() {
    let (mut m, l) = model();
    let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let ids: Vec<i64> = [(0.0, 3.0), (3.0, 6.0), (6.0, 9.0)]
        .iter()
        .map(|&(a, b)| m.add_mep_run(&pipe(cw, l, vec![(0.0, 0.0, a), (0.0, 0.0, (a + b) / 2.0), (0.0, 0.0, b)])).unwrap())
        .collect();
    let branch = m.add_mep_run(&pipe(cw, l, vec![(0.0, 0.0, 9.0), (3.0, 0.0, 9.0)])).unwrap();
    m.move_elements(&[crate::Target::MepRun(ids[1])], (0.0, 0.3)).unwrap();
    for id in ids {
        let p = m.mep_run(id).unwrap().points;
        assert!(p.iter().all(|q| close(q.0, 0.0, 1e-6) && close(q.1, 0.3, 1e-6)), "{id}: {p:?}");
    }
    let p = m.mep_run(branch).unwrap().points;
    assert!(close(p[0].1, 0.3, 1e-6) && close(p[1].1, 0.0, 1e-6), "{p:?}");
}

#[test]
fn a_branch_on_the_body_of_the_riser_above_goes_with_the_column() {
    let (mut m, l) = model();
    let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let low = m.add_mep_run(&pipe(cw, l, vec![(0.0, 0.0, 0.0), (0.0, 0.0, 3.0)])).unwrap();
    m.add_mep_run(&pipe(cw, l, vec![(0.0, 0.0, 3.0), (0.0, 0.0, 6.0)])).unwrap();
    let branch = m.add_mep_run(&pipe(cw, l, vec![(0.0, 0.0, 4.5), (3.0, 0.0, 4.5)])).unwrap();
    m.move_elements(&[crate::Target::MepRun(low)], (0.0, 0.3)).unwrap();
    let p = m.mep_run(branch).unwrap().points;
    assert!(close(p[0].1, 0.3, 1e-6), "{p:?}");
}

/// Every row of every table but the history, without stamps and unique ids.
fn everything(m: &Model) -> Vec<(String, Vec<String>)> {
    let strings = |sql: &str| -> Vec<String> {
        let mut st = m.sql().prepare(sql).unwrap();
        let r = st.query_map([], |r| r.get(0)).unwrap();
        r.map(Result::unwrap).collect()
    };
    let skip = |n: &str| ["guid", "uid", "time", "stamp", "created"].iter().any(|w| n.contains(w));
    strings("SELECT name FROM sqlite_master WHERE type='table' AND sql NOT LIKE '%VIRTUAL%' AND name NOT LIKE 'sqlite%' ORDER BY name")
        .into_iter()
        .filter(|t| t != "op" && t != "meta" && !t.starts_with("ai_") && !skip(t))
        .map(|t| {
            let mut cols = strings(&format!("SELECT name FROM pragma_table_info('{t}')"));
            cols.retain(|c| !skip(c));
            let list = cols.iter().map(|c| format!("quote(\"{c}\")")).collect::<Vec<_>>().join("||'|'||");
            let rows = strings(&format!("SELECT {list} FROM \"{t}\" ORDER BY 1"));
            (t, rows)
        })
        .collect()
}

/// Five diffusers with stubs on one main, then each edited in a step of its own inside one plan.
/// `dy` moves them; the recompute counters are those of the steps alone.
fn planned_steps(dy: f64, grouped: bool) -> (Vec<(String, Vec<String>)>, (u64, u64)) {
    let (mut m, l, sa, comp, _) = diffuser_on_main();
    let mut comps = vec![comp];
    for x in [4.0, 5.0, 6.0, 7.0] {
        comps.push(m.mep_place(&diffuser(l, sa, x)).unwrap().comp);
    }
    let edits: Vec<(i64, crate::CompSpec)> = comps
        .iter()
        .map(|&c| {
            let mut s = m.component(c).unwrap();
            s.at.1 += dy;
            (c, s)
        })
        .collect();
    let mut spent = (0, 0);
    let steps = |m: &mut Model| -> Result<(), Error> {
        let was = crate::regen::stats();
        edits.iter().try_for_each(|(c, s)| m.mep_update_device(*c, s))?;
        let now = crate::regen::stats();
        spent = (now.0 - was.0, now.1 - was.1);
        Ok(())
    };
    if grouped {
        let (r, torn) = with_deferred_follow(|| apply(&mut m, steps));
        r.unwrap();
        assert!(torn.is_empty());
    } else {
        m.step(steps).unwrap();
    }
    (everything(&m), spent)
}

#[test]
fn device_steps_of_a_plan_wait_for_one_recompute_and_give_the_same_model() {
    for dy in [0.0, 0.3] {
        let (one_by_one, _) = planned_steps(dy, false);
        let (planned, spent) = planned_steps(dy, true);
        assert_eq!(spent, (0, 0), "(partial, full) recomputes between the steps, moved {dy}");
        for ((table, a), (other, b)) in one_by_one.iter().zip(&planned) {
            assert_eq!((table, a), (other, b), "moved {dy}, table {table}");
        }
        assert_eq!(one_by_one.len(), planned.len());
    }
}

#[test]
fn a_disjoined_move_of_a_run_or_a_device_leaves_the_joined_runs() {
    let (mut m, l) = model();
    let cw = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    let main = m.add_mep_run(&pipe(cw, l, vec![(0.0, 0.0, 1.0), (4.0, 0.0, 1.0)])).unwrap();
    let branch = m.add_mep_run(&pipe(cw, l, vec![(2.0, 0.0, 1.0), (2.0, 2.0, 1.0)])).unwrap();
    let was = m.mep_run(branch).unwrap();
    m.move_disjoined(&[crate::Target::MepRun(main)], (0.0, -1.0)).unwrap();
    assert_eq!(m.mep_run(branch).unwrap(), was);
    assert_eq!(m.mep_run(main).unwrap().points[0], (0.0, -1.0, 1.0));
    let (mut m, _, _, comp, stub) = diffuser_on_main();
    let was = m.mep_run(stub).unwrap();
    m.move_disjoined(&[crate::Target::Component(comp)], (1.0, 0.0)).unwrap();
    assert_eq!(m.mep_run(stub).unwrap(), was);
    assert_eq!(m.component(comp).unwrap().at.0, 4.0);
}

/// A wall changed in the properties or a table carries its devices: their runs and level go along.
#[test]
fn a_wall_edit_takes_the_runs_and_the_level_of_its_devices_along() {
    let (mut m, l) = model();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let layer = crate::LayerSpec { material: "Brick".into(), thickness: 0.2 };
    let wt = m.add_wall_type("W", &[layer]).unwrap();
    let was = crate::WallSpec {
        a: (0.0, 0.0),
        b: (6.0, 0.0),
        level: l,
        base_offset: 0.0,
        height: 3.0,
        wall_type: wt,
        offset0: None,
    };
    let wall = m.add_wall(&was).unwrap();
    let pw = m.add_mep_system("PW", SystemKind::Power).unwrap();
    let mut place = crate::CompSpec::at(l, 0, 3.0, 0.5);
    (place.host, place.at.2) = (crate::CompHost::Wall(wall), 0.3);
    let socket = DeviceSpec { family: "Socket Outlet".into(), ty: "Single".into(), place, system: None, flow: None };
    let comp = m.mep_place(&socket).unwrap().comp;
    let port = m.component_ports(Some(comp)).unwrap()[0].clone();
    let at = v3(port.at.0, port.at.1, port.at.2);
    let end = at + v3(port.dir.0, port.dir.1, port.dir.2) * 1.0;
    let conduit = Section::new(Domain::Conduit, Shape::Round { d: 0.02 });
    let run = m.add_mep_run(&RunSpec::new(pw, l, conduit, vec![port.at, (end.x, end.y, end.z)])).unwrap();
    assert!(joined(&m, comp, run));
    let edit = |m: &mut Model, spec: crate::WallSpec| {
        m.apply_edits(&[crate::Edit::Wall { id: wall, spec, bulge: 0.0 }]).unwrap();
    };
    edit(&mut m, crate::WallSpec { base_offset: 0.2, ..was.clone() });
    assert!(joined(&m, comp, run), "{:?}", m.mep_run(run).unwrap().points);
    m.undo().unwrap();
    assert!(joined(&m, comp, run), "undo");
    edit(&mut m, crate::WallSpec { level: l2, ..was.clone() });
    assert_eq!(m.component(comp).unwrap().level, l2);
    assert!(joined(&m, comp, run), "{:?}", m.mep_run(run).unwrap().points);
    m.undo().unwrap();
    assert_eq!(m.component(comp).unwrap().level, l);
    assert!(joined(&m, comp, run), "undo of the level");
}

/// An air handling unit on a host, with a duct on one of its duct connectors.
fn hosted(m: &mut Model, l: i64, host: crate::CompHost) -> (i64, i64) {
    let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let mut place = crate::CompSpec::at(l, 0, 3.0, 2.0);
    place.host = host;
    let unit = DeviceSpec { family: "Air Handling Unit".into(), ty: "2000x1000".into(), place, system: None, flow: None };
    let comp = m.mep_place(&unit).unwrap().comp;
    let port = duct_port(m, comp);
    let at = v3(port.at.0, port.at.1, port.at.2);
    let end = at + v3(port.dir.0, port.dir.1, port.dir.2) * 1.0;
    let run = m.add_mep_run(&duct(sa, l, vec![port.at, (end.x, end.y, end.z)])).unwrap();
    assert!(joined(m, comp, run));
    (comp, run)
}

#[test]
fn a_slab_edit_takes_the_runs_and_the_level_of_its_devices_along() {
    let (mut m, l) = model();
    let l2 = m.add_level("L2", 0.5).unwrap();
    let layer = crate::LayerSpec { material: "Concrete".into(), thickness: 0.2 };
    let stype = m.add_slab_type("S", &[layer]).unwrap();
    let outer = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    let slab = m.add_slab(&crate::SlabSpec { level: l, slab_type: stype, offset: 0.0, outer, holes: vec![] }).unwrap();
    let (comp, run) = hosted(&mut m, l, crate::CompHost::Floor(slab));
    let edit = |m: &mut Model, level: i64, offset: f64| {
        m.apply_edits(&[crate::Edit::Slab { id: slab, level, slab_type: stype, offset }]).unwrap();
    };
    edit(&mut m, l, 0.2);
    assert!(joined(&m, comp, run), "{:?}", m.mep_run(run).unwrap().points);
    m.undo().unwrap();
    assert!(joined(&m, comp, run), "undo");
    edit(&mut m, l2, 0.0);
    assert_eq!(m.component(comp).unwrap().level, l2);
    assert!(joined(&m, comp, run), "{:?}", m.mep_run(run).unwrap().points);
    m.undo().unwrap();
    assert_eq!(m.component(comp).unwrap().level, l);
}

#[test]
fn a_roof_edit_takes_the_runs_of_its_devices_along() {
    let (mut m, l) = model();
    let layer = crate::LayerSpec { material: "Wood".into(), thickness: 0.2 };
    let stype = m.add_slab_type("R", &[layer]).unwrap();
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    let was = crate::RoofSpec {
        level: l,
        slab_type: stype,
        offset: 0.0,
        overhang: 0.0,
        fascia: 0.0,
        kind: crate::RoofKind::Footprint { ring, slopes: vec![Some(30.0), None, None, None], mansard: None },
    };
    let roof = m.add_roof(&was).unwrap();
    let (comp, run) = hosted(&mut m, l, crate::CompHost::Roof { id: roof, plumb: Some(true) });
    m.update_roof(roof, &crate::RoofSpec { offset: 0.2, ..was.clone() }).unwrap();
    assert!(joined(&m, comp, run), "{:?}", m.mep_run(run).unwrap().points);
    m.undo().unwrap();
    assert!(joined(&m, comp, run), "undo");
    m.apply_edits(&[crate::Edit::Roof { id: roof, offset: 0.3, overhang: 0.0, fascia: 0.0 }]).unwrap();
    assert!(joined(&m, comp, run), "{:?}", m.mep_run(run).unwrap().points);
}

/// A device on a sloped floor stands on the slab top under it, and its duct goes along.
#[test]
fn a_device_on_a_sloped_slab_stands_on_its_top() {
    let (mut m, l) = model();
    let layer = crate::LayerSpec { material: "Concrete".into(), thickness: 0.2 };
    let stype = m.add_slab_type("S", &[layer]).unwrap();
    let outer = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    let slab = m.add_slab(&crate::SlabSpec { level: l, slab_type: stype, offset: 0.0, outer, holes: vec![] }).unwrap();
    let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let mut place = crate::CompSpec::at(l, 0, 3.0, 2.0);
    place.host = crate::CompHost::Floor(slab);
    let unit = DeviceSpec { family: "Air Handling Unit".into(), ty: "2000x1000".into(), place, system: None, flow: None };
    let comp = m.mep_place(&unit).unwrap().comp;
    let port = |m: &Model| m.component_ports(Some(comp)).unwrap().into_iter().find(|p| p.domain == Domain::Duct).unwrap();
    let was = port(&m);
    let at = v3(was.at.0, was.at.1, was.at.2);
    let end = at + v3(was.dir.0, was.dir.1, was.dir.2) * 1.0;
    let run = m.add_mep_run(&duct(sa, l, vec![was.at, (end.x, end.y, end.z)])).unwrap();
    let slope = ddc_geom::slope::Plane { p0: ddc_geom::v2(0.0, 0.0), gx: 0.05, gy: 0.0 };
    m.set_slab_slope(slab, Some(slope)).unwrap();
    // 3 m along a 5 % slope
    assert!((port(&m).at.2 - was.at.2 - 0.15).abs() < 1e-6, "{} {}", was.at.2, port(&m).at.2);
    let start = m.mep_run(run).unwrap().pts()[0];
    let now = port(&m).at;
    assert!((start - v3(now.0, now.1, now.2)).len() < PORT_TOL, "{start:?}");
    m.undo().unwrap();
    assert!((port(&m).at.2 - was.at.2).abs() < 1e-9);
}

/// A device on a floor with raised points stands on the shaped top under it.
#[test]
fn a_device_on_a_shaped_slab_stands_on_its_top() {
    use ddc_geom::shape_edit::{SlabShape, Thickness};
    let (mut m, l) = model();
    let layer = crate::LayerSpec { material: "Concrete".into(), thickness: 0.3 };
    let stype = m.add_slab_type("S", &[layer]).unwrap();
    let outer = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
    let slab = m.add_slab(&crate::SlabSpec { level: l, slab_type: stype, offset: 0.0, outer, holes: vec![] }).unwrap();
    let mut place = crate::CompSpec::at(l, 0, 3.0, 2.0);
    place.host = crate::CompHost::Floor(slab);
    let unit = DeviceSpec { family: "Air Handling Unit".into(), ty: "2000x1000".into(), place, system: None, flow: None };
    let comp = m.mep_place(&unit).unwrap().comp;
    let z = |m: &Model| m.component_ports(Some(comp)).unwrap()[0].at.2;
    let was = z(&m);
    // the edge at x = 10 raised 20 cm: 6 cm at x = 3
    let shape = SlabShape { ring_dz: vec![vec![0.0, 0.2, 0.2, 0.0]], points: vec![], lines: vec![], mode: Thickness::Constant };
    m.set_slab_shape(slab, Some(&shape)).unwrap();
    assert!((z(&m) - was - 0.06).abs() < 1e-6, "{was} {}", z(&m));
    m.undo().unwrap();
    assert!((z(&m) - was).abs() < 1e-9);
}

/// The diffuser on its main: the model, the main, the stub and the device.
fn diffuser_net() -> (Model, i64, i64, i64) {
    let (m, _, _, comp, stub) = diffuser_on_main();
    let main = m.mep_runs(None).unwrap().into_iter().find(|&r| r != stub).unwrap();
    (m, main, stub, comp)
}

fn along(p: &[(f64, f64, f64)], q: &[(f64, f64, f64)], d: (f64, f64)) -> bool {
    p.len() == q.len()
        && p.iter().zip(q).all(|(a, b)| close(a.0 + d.0, b.0, 1e-9) && close(a.1 + d.1, b.1, 1e-9) && close(a.2, b.2, 1e-9))
}

#[test]
fn a_run_moved_with_its_device_takes_the_branch_left_out_of_the_selection() {
    use crate::Target::{Component, MepRun};
    let (mut m, main, stub, comp) = diffuser_net();
    let old = m.mep_run(main).unwrap();
    let branch = m
        .add_mep_run(&RunSpec::new(old.system, old.level, old.section, vec![(6.0, 0.0, 2.9), (6.0, -4.0, 2.9)]))
        .unwrap();
    let was = m.mep_run(stub).unwrap().points;
    m.move_elements(&[MepRun(main), MepRun(stub), Component(comp)], (0.0, 1.0)).unwrap();
    assert_eq!(m.mep_run(main).unwrap().points, [(0.0, 1.0, 2.9), (8.0, 1.0, 2.9)]);
    assert_eq!(m.mep_run(branch).unwrap().points, [(6.0, 1.0, 2.9), (6.0, -4.0, 2.9)]);
    assert!(along(&was, &m.mep_run(stub).unwrap().points, (0.0, 1.0)));
    assert!(joined(&m, comp, stub));
    m.undo().unwrap();
    assert_eq!(m.mep_run(branch).unwrap().points[0], (6.0, 0.0, 2.9), "one step");
    assert_eq!(m.mep_run(stub).unwrap().points, was);
}

#[test]
fn a_run_moved_with_a_wall_does_not_leave_its_device() {
    let (mut m, main, stub, comp) = diffuser_net();
    let level = m.mep_run(main).unwrap().level;
    let ty = m.add_wall_type("W200", &[crate::LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let spec = crate::WallSpec {
        a: (0.0, 9.0),
        b: (8.0, 9.0),
        level,
        base_offset: 0.0,
        height: 3.0,
        wall_type: ty,
        offset0: None,
    };
    let w = m.add_walls(&[spec]).unwrap()[0];
    let was = m.mep_run(stub).unwrap();
    let e = m.move_elements(&[crate::Target::Wall(w), crate::Target::MepRun(stub)], (0.5, 0.0)).unwrap_err();
    assert_eq!(reason(&e), refusal("mep.err.follow_device"));
    assert_eq!(m.mep_run(stub).unwrap(), was);
    assert!(joined(&m, comp, stub));
}

#[test]
fn runs_written_before_their_device_moves_take_the_branch_along() {
    let (mut m, main, stub, comp) = diffuser_net();
    let old = m.mep_run(main).unwrap();
    let branch = m
        .add_mep_run(&RunSpec::new(old.system, old.level, old.section, vec![(6.0, 0.0, 2.9), (6.0, -4.0, 2.9)]))
        .unwrap();
    let up = |m: &Model, id: i64| {
        let mut s = m.mep_run(id).unwrap();
        s.points.iter_mut().for_each(|p| p.1 += 1.0);
        (id, s)
    };
    let set = [up(&m, main), up(&m, stub)];
    let e = m.mep_edit_runs(&set).unwrap_err();
    assert_eq!(reason(&e), refusal("mep.err.follow_device"));
    let dev = [crate::Target::Component(comp)];
    m.mep_edit_runs_with(&set, &dev).unwrap();
    m.move_elements(&dev, (0.0, 1.0)).unwrap();
    assert_eq!(m.mep_run(branch).unwrap().points[0], (6.0, 1.0, 2.9));
    assert_eq!(m.mep_run(stub).unwrap().points, set[1].1.points);
    assert!(joined(&m, comp, stub));
}
