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

/// Every table but the journal, without ids of the moment (guid, time).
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

/// `n` diffusers on one main, the first without its run; all then moved along the main.
fn edited(n: usize, together: bool) -> (Vec<(String, Vec<String>)>, (u64, u64), Model, Vec<(i64, i64)>) {
    let (mut m, l, sa, comp, stub) = diffuser_on_main();
    let mut placed = vec![(comp, stub)];
    for k in 1..n {
        let p = m.mep_place(&diffuser(l, sa, [4.0, 5.0, 6.0, 7.0, 1.5][k - 1])).unwrap();
        placed.push((p.comp, p.runs[0]));
    }
    let edits: Vec<(i64, crate::CompSpec)> = placed
        .iter()
        .map(|&(c, _)| {
            let mut s = m.component(c).unwrap();
            s.at.0 += 0.4;
            (c, s)
        })
        .collect();
    let was = crate::regen::stats();
    apply(&mut m, |m| {
        if together {
            m.mep_update_devices(&edits)
        } else {
            edits.iter().try_for_each(|(c, s)| m.mep_update_device(*c, s))
        }
    })
    .unwrap();
    let now = crate::regen::stats();
    (everything(&m), (now.0 - was.0, now.1 - was.1), m, placed)
}

#[test]
fn devices_edited_together_give_the_model_of_one_by_one() {
    let (one, ..) = edited(4, false);
    let (all, _, m, placed) = edited(4, true);
    for ((table, a), (other, b)) in one.iter().zip(&all) {
        assert_eq!((table, a), (other, b), "table {table}");
    }
    assert_eq!(one.len(), all.len());
    for (comp, stub) in placed {
        assert!(joined(&m, comp, stub), "the run of device {comp} followed");
    }
}

#[test]
fn recomputes_of_a_grouped_edit_do_not_grow_with_the_devices() {
    let (_, few, ..) = edited(2, true);
    let (_, many, ..) = edited(6, true);
    assert_eq!(few, many, "(partial, full)");
    let (_, one_by_one, ..) = edited(6, false);
    assert!(one_by_one.0 + one_by_one.1 > many.0 + many.1, "{one_by_one:?} against {many:?}");
}

/// Two diffusers joined by one run of three points, drawn from connector to connector.
fn pair(slope: f64) -> (Model, i64, Vec<i64>, i64) {
    let (mut m, l) = model();
    // the level route is 3 m along x and 2 m along y: the far diffuser hangs lower by the fall
    let drop = slope / 100.0 * 5.0;
    let devices: Vec<i64> = [(2.0, 2.0, 2.7), (5.0, 4.0, 2.7 - drop)]
        .into_iter()
        .map(|(x, y, z)| {
            let mut place = crate::CompSpec::at(l, 0, x, y);
            place.at.2 = z;
            let spec = DeviceSpec {
                family: "Supply Diffuser".into(),
                ty: "600x600".into(),
                place,
                system: None,
                flow: None,
            };
            m.mep_place(&spec).unwrap().comp
        })
        .collect();
    let sa = m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let port = |m: &Model, c: i64| {
        let p = m.component_ports(Some(c)).unwrap()[0].at;
        v3(p.0, p.1, p.2)
    };
    let (a, b) = (port(&m, devices[0]), port(&m, devices[1]));
    let section = Section::new(Domain::Duct, Shape::Round { d: 0.2 });
    let mut spec = RunSpec::new(sa, l, section, vec![(a.x, a.y, a.z), (b.x, a.y, a.z), (b.x, b.y, b.z)]);
    spec.slope = slope;
    let run = m.add_mep_run(&spec).unwrap();
    let before = m.mep_run(run).unwrap().pts();
    assert!((before[2] - b).len() < PORT_TOL, "drawn from port to port: {before:?}");
    (m, l, devices, run)
}

/// Two diffusers joined by one run of three points, both moved in one grouped edit.
fn moved_pair(slope: f64) {
    let (mut m, _, devices, run) = pair(slope);
    let port = |m: &Model, c: i64| {
        let p = m.component_ports(Some(c)).unwrap()[0].at;
        v3(p.0, p.1, p.2)
    };
    let before = m.mep_run(run).unwrap().pts();
    let by = v3(0.4, 0.3, 0.0);
    let edits: Vec<(i64, crate::CompSpec)> = devices
        .iter()
        .map(|&c| {
            let mut s = m.component(c).unwrap();
            s.at.0 += by.x;
            s.at.1 += by.y;
            (c, s)
        })
        .collect();
    apply(&mut m, |m| m.mep_update_devices(&edits)).unwrap();
    assert_eq!(m.mep_runs(None).unwrap(), vec![run], "no run added or lost");
    let r = m.mep_run(run).unwrap();
    let after = r.pts();
    assert!((after[0] - port(&m, devices[0])).len() < PORT_TOL, "start on its connector: {after:?}");
    assert!((after[after.len() - 1] - port(&m, devices[1])).len() < PORT_TOL, "end on its connector: {after:?}");
    assert!((r.slope - slope).abs() < 1e-3, "slope {} kept as {slope}", r.slope);
    assert_eq!(after.len(), 3, "no jog added: {after:?}");
    for (now, was) in after.iter().zip(&before) {
        assert!((*now - (*was + by)).len() < 2e-3, "no point left behind: {before:?} -> {after:?}");
    }
}

#[test]
fn a_run_between_two_devices_moved_together_goes_with_them() {
    moved_pair(0.0);
}

#[test]
fn a_sloped_run_between_two_devices_moved_together_keeps_its_fall() {
    moved_pair(2.0);
}

/// The pair of [`moved_pair`], each diffuser moved by its own amount, in the order `order`.
fn moved_apart(slope: f64, by: [(f64, f64, f64); 2], order: [usize; 2], together: bool) -> (bool, Vec<(String, Vec<String>)>) {
    let (mut m, _, devices, run) = pair(slope);
    let edits: Vec<(i64, crate::CompSpec)> = order
        .iter()
        .map(|&i| {
            let mut s = m.component(devices[i]).unwrap();
            s.at.0 += by[i].0;
            s.at.1 += by[i].1;
            s.at.2 += by[i].2;
            (devices[i], s)
        })
        .collect();
    let was = m.mep_run(run).unwrap().pts();
    let done = apply(&mut m, |m| {
        if together {
            m.mep_update_devices(&edits)
        } else {
            edits.iter().try_for_each(|(c, s)| m.mep_update_device(*c, s))
        }
    });
    if done.is_ok() {
        assert_ne!(was, m.mep_run(run).unwrap().pts(), "the run followed");
    }
    (done.is_ok(), everything(&m))
}

#[test]
fn a_run_between_devices_moved_by_different_amounts_is_the_one_of_single_edits() {
    let cases = [
        [(0.4, 0.3, 0.0), (0.1, -0.2, 0.0)],
        [(0.4, 0.3, 0.0), (0.0, 0.0, 0.0)],
        [(0.0, 0.0, 0.0), (0.3, 0.4, 0.0)],
        [(0.3, 0.2, 0.15), (0.1, 0.1, -0.1)],
    ];
    let mut done = 0;
    for slope in [0.0, 2.0] {
        for by in cases {
            for order in [[0, 1], [1, 0]] {
                let one = moved_apart(slope, by, order, false);
                let all = moved_apart(slope, by, order, true);
                assert_eq!(one.0, all.0, "accepted alike: slope {slope}, {by:?}, {order:?}");
                for ((table, a), (other, b)) in one.1.iter().zip(&all.1) {
                    assert_eq!((table, a), (other, b), "slope {slope}, {by:?}, {order:?}, table {table}");
                }
                assert_eq!(one.1.len(), all.1.len());
                done += usize::from(one.0);
            }
        }
    }
    assert!(done >= 8, "most of the moves are ones a user can make: {done}");
}
