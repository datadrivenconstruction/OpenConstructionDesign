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
    let port = m.component_ports(Some(comp)).unwrap()[0].at;
    (m.mep_run(run).unwrap().pts()[0] - v3(port.0, port.1, port.2)).len() < PORT_TOL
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

/// Two diffusers on a main, edited by one plan that also changes the routes: with the runs kept
/// and read anew each time.
fn one_plan(kept: bool, change: fn(&mut Model, i64, i64, i64)) -> (Vec<RunSpec>, u64) {
    let (mut m, l, sa, comp, _) = diffuser_on_main();
    let other = m.mep_place(&diffuser(l, sa, 6.0)).unwrap();
    super::follow::OFF.with(|o| o.set(!kept));
    let before = RUN_READS.with(std::cell::Cell::get);
    let torn = with_deferred_follow(|| {
        apply(&mut m, |m| {
            let shift = |m: &mut Model, c: i64, dx: f64| -> Result<_, Error> {
                let mut s = m.component(c)?;
                s.at.0 += dx;
                m.mep_update_device(c, &s)
            };
            shift(m, comp, 0.5)?;
            change(m, l, sa, other.runs[0]);
            shift(m, comp, 0.25)?;
            shift(m, other.comp, 0.5)
        })
        .unwrap();
    })
    .1;
    let reads = RUN_READS.with(std::cell::Cell::get) - before;
    super::follow::OFF.with(|o| o.set(false));
    assert!(torn.is_empty(), "{torn:?}");
    let runs = m.mep_runs(None).unwrap().into_iter().map(|id| m.mep_run(id).unwrap()).collect();
    (runs, reads)
}

#[test]
fn the_runs_a_plan_keeps_give_what_reading_them_again_gives() {
    let plans: [fn(&mut Model, i64, i64, i64); 3] = [
        // a route added at a device that moves next
        |m, l, sa, _| {
            m.mep_place(&diffuser(l, sa, 4.5)).unwrap();
        },
        // a route deleted first
        |m, _, _, stub| m.delete_mep_run(stub).unwrap(),
        // a route changed by hand
        |m, _, _, stub| {
            let mut s = m.mep_run(stub).unwrap();
            s.section.insulation = 0.02;
            m.update_mep_run(stub, &s).unwrap();
        },
    ];
    for (i, change) in plans.into_iter().enumerate() {
        let (slow, all) = one_plan(false, change);
        let (fast, few) = one_plan(true, change);
        assert_eq!(fast, slow, "plan {i}");
        assert!(few < all, "plan {i}: {few} reads against {all}");
    }
}

#[test]
fn a_new_plan_reads_what_another_connection_wrote() {
    let path = std::env::temp_dir().join(format!("ddc_run_cache_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let file = path.to_string_lossy().into_owned();
    let mut a = Model::open(&file).unwrap();
    let l = a.add_level("L1", 0.0).unwrap();
    let sa = a.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let id = a.add_mep_run(&duct(sa, l, vec![(0.0, 0.0, 2.9), (8.0, 0.0, 2.9)])).unwrap();
    let first = with_deferred_follow(|| a.run_now(id).unwrap()).0;
    let mut b = Model::open_copy(&file).unwrap();
    let mut s = first.clone();
    s.section.insulation = 0.02;
    b.update_mep_run(id, &s).unwrap();
    let second = with_deferred_follow(|| a.run_now(id).unwrap()).0;
    assert_eq!(second, b.mep_run(id).unwrap());
    assert_ne!(second, first);
    drop((a, b));
    let _ = std::fs::remove_file(&path);
}

/// The plan moves a free device, draws a run by hand from it and moves it again.
fn draw_between_moves(kept: bool) -> Vec<RunSpec> {
    let (mut m, l, sa, comp, _) = diffuser_on_main();
    let mut free = m.component(comp).unwrap();
    free.at.0 = 6.0;
    let other = m.add_component(&free).unwrap();
    super::follow::OFF.with(|o| o.set(!kept));
    let (drawn, torn) = with_deferred_follow(|| {
        apply(&mut m, |m| {
            let shift = |m: &mut Model, dx: f64| -> Result<_, Error> {
                let mut s = m.component(other)?;
                s.at.0 += dx;
                m.mep_update_device(other, &s)
            };
            shift(m, 0.25)?;
            let q = m.component_ports(Some(other))?[0].at;
            let pts = vec![q, (q.0, q.1, q.2 + 0.3), (q.0 + 2.0, q.1, q.2 + 0.3)];
            let drawn = m.add_mep_run(&duct(sa, l, pts))?;
            shift(m, 0.5)?;
            Ok(drawn)
        })
        .unwrap()
    });
    super::follow::OFF.with(|o| o.set(false));
    assert!(torn.is_empty(), "{torn:?}");
    assert!(joined(&m, other, drawn), "{:?}", m.mep_run(drawn).unwrap().points);
    m.mep_runs(None).unwrap().into_iter().map(|id| m.mep_run(id).unwrap()).collect()
}

#[test]
fn a_run_drawn_by_hand_in_the_middle_of_a_plan_is_followed_by_the_next_move() {
    assert_eq!(draw_between_moves(true), draw_between_moves(false));
}

/// A second read in one plan answers for what was written since the first.
fn reread<T>(m: &mut Model, read: impl Fn(&Model) -> T, write: impl FnOnce(&mut Model)) -> (T, T) {
    with_deferred_follow(|| {
        let first = read(m);
        write(m);
        (first, read(m))
    })
    .0
}

fn sql(m: &mut Model, text: &str) {
    m.sql().execute_batch(text).unwrap();
}

#[test]
fn kept_port_links_see_a_link_written_in_the_plan() {
    let (mut m, _, _, comp, _) = diffuser_on_main();
    let text = format!("INSERT INTO mep_port(comp,connector) VALUES ({comp},'spare')");
    let (first, second) = reread(&mut m, |m| m.links_now().unwrap(), |m| sql(m, &text));
    assert_eq!(*second, m.mep_port_links(None).unwrap());
    assert_eq!(second.len(), first.len() + 1);
}

#[test]
fn kept_cable_points_see_a_cable_written_in_the_plan() {
    let (mut m, _, _, _, _) = diffuser_on_main();
    let text = format!(
        "INSERT INTO elec_cable(circuit,level,points) VALUES (7,1,'{}')",
        points_text(&[(1.0, 1.0, 2.0), (3.0, 1.0, 2.0)])
    );
    let (first, second) = reread(&mut m, |m| m.cables_now().unwrap(), |m| sql(m, &text));
    assert_eq!(second.len(), m.cable_points().unwrap().len());
    assert!(second.len() > first.len());
}

#[test]
fn kept_ends_and_links_see_an_undo_in_the_plan() {
    let (mut m, _, _, _, _) = diffuser_on_main();
    let read = |m: &Model| (m.run_ends().unwrap(), m.links_now().unwrap());
    let (first, second) = reread(&mut m, read, |m| m.undo().unwrap());
    assert!(second.0 == m.run_ends().unwrap() && second.0 != first.0);
    assert_eq!(*second.1, m.mep_port_links(None).unwrap());
    assert_ne!(second.1, first.1);
}

#[test]
fn kept_answers_are_dropped_when_a_savepoint_is_taken_back() {
    let (mut m, _, _, comp, stub) = diffuser_on_main();
    let read = |m: &Model| (m.run_ends().unwrap(), m.links_now().unwrap(), m.run_now(stub).unwrap());
    let before = (m.run_ends().unwrap(), m.mep_port_links(None).unwrap(), m.mep_run(stub).unwrap());
    let mut moved = before.2.clone();
    moved.section.insulation = 0.02;
    sql(&mut m, "SAVEPOINT t");
    m.update_mep_run(stub, &moved).unwrap();
    sql(&mut m, &format!("INSERT INTO mep_port(comp,connector) VALUES ({comp},'spare')"));
    let (first, second) = reread(&mut m, read, |m| sql(m, "ROLLBACK TO t; RELEASE t"));
    assert_eq!(first.2.section.insulation, 0.02);
    assert!(second.0 == before.0);
    assert_eq!(*second.1, before.1);
    assert_eq!(second.2, before.2);
}

#[test]
fn kept_run_ids_see_a_run_added_and_one_deleted_in_the_plan() {
    let (mut m, l, sa, _, _) = diffuser_on_main();
    let run = duct(sa, l, vec![(0.0, 5.0, 2.9), (2.0, 5.0, 2.9)]);
    let (first, second) = reread(&mut m, |m| m.run_ids_now().unwrap(), |m| {
        m.add_mep_run(&run).unwrap();
    });
    assert_eq!(*second, m.mep_runs(None).unwrap());
    assert_eq!(second.len(), first.len() + 1);
    let text = format!("DELETE FROM mep_run WHERE id={}", second[0]);
    let (first, third) = reread(&mut m, |m| m.run_ids_now().unwrap(), |m| sql(m, &text));
    assert_eq!(*third, m.mep_runs(None).unwrap());
    assert_eq!(third.len(), first.len() - 1);
}

#[test]
fn kept_ends_see_a_run_drawn_by_hand_in_the_same_step() {
    let (mut m, l, sa, _, _) = diffuser_on_main();
    let run = duct(sa, l, vec![(0.0, 5.0, 2.9), (2.0, 5.0, 2.9)]);
    // a rollback would drop everything kept and hide a missing reset
    let epoch = |m: &Model| m.tracker.lock().unwrap().runs_after(0, 0).0;
    with_deferred_follow(|| {
        apply(&mut m, |m| {
            let before = epoch(m);
            assert!(!m.run_ends()?.any_at(v3(0.0, 5.0, 2.9)));
            m.add_mep_run(&run)?;
            assert_eq!(epoch(m), before);
            assert!(m.run_ends()?.any_at(v3(0.0, 5.0, 2.9)));
            Ok(())
        })
        .unwrap()
    });
}

#[test]
fn a_move_with_nothing_to_pull_keeps_what_the_plan_has_read() {
    let (mut m, _, _, comp, _) = diffuser_on_main();
    let mut free = m.component(comp).unwrap();
    free.at.0 = 6.0;
    let other = m.add_component(&free).unwrap();
    let epoch = |m: &Model| m.tracker.lock().unwrap().runs_after(0, 0).0;
    with_deferred_follow(|| {
        apply(&mut m, |m| {
            let before = epoch(m);
            let mut s = m.component(other)?;
            s.at.0 += 0.25;
            m.mep_update_device(other, &s)?;
            assert_eq!(epoch(m), before, "a step of one operation rolls nothing back");
            Ok(())
        })
        .unwrap()
    });
}

/// A plan that moves a device whose stub it holds, with the pass-by on or off; `drawn` adds a run
/// by hand from the same connector first. The model, what was noted and the moves passed by.
fn held_move(follow_all: bool, drawn: bool) -> (Vec<(String, Vec<String>)>, Vec<Torn>, u64) {
    let (mut m, l, sa, comp, stub) = diffuser_on_main();
    // the plan's own: what stood before the hand drew
    let held = m.mep_runs(None).unwrap();
    assert!(held.contains(&stub));
    if drawn {
        let q = m.component_ports(Some(comp)).unwrap()[0].at;
        let pts = vec![q, (q.0, q.1, q.2 + 0.3), (q.0 + 2.0, q.1, q.2 + 0.3)];
        m.add_mep_run(&duct(sa, l, pts)).unwrap();
    }
    super::follow::FOLLOW_ALL.with(|f| f.set(follow_all));
    let before = super::follow::PASSED_BY.with(std::cell::Cell::get);
    let (_, torn) = with_deferred_follow(|| {
        with_held_runs(held, || {
            apply(&mut m, |m| {
                let mut s = m.component(comp)?;
                s.at.0 += 0.5;
                m.mep_update_device(comp, &s)
            })
            .unwrap()
        })
    });
    super::follow::FOLLOW_ALL.with(|f| f.set(false));
    let passed = super::follow::PASSED_BY.with(std::cell::Cell::get) - before;
    let torn = m.torn_runs(&torn).unwrap();
    (everything(&m), torn, passed)
}

#[test]
fn a_move_with_only_held_runs_is_passed_by_and_gives_the_same_model() {
    let (fast, slow) = (held_move(false, false), held_move(true, false));
    assert_eq!((&fast.0, &fast.1), (&slow.0, &slow.1));
    assert_eq!((fast.2, slow.2), (1, 0));
}

#[test]
fn a_run_drawn_by_hand_at_a_held_device_still_follows_it() {
    let (fast, slow) = (held_move(false, true), held_move(true, true));
    assert_eq!((&fast.0, &fast.1), (&slow.0, &slow.1));
    assert_eq!(fast.2, 0, "a run that is not held was passed by");
}
