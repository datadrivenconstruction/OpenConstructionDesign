// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::{PipeMaterial, RunSpec, SystemKind};

/// Model with one cold water system.
fn water() -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let sys = m.add_mep_system("CW", SystemKind::ColdWater).unwrap();
    (m, level, sys)
}

fn pipe(m: &mut Model, sys: i64, level: i64, pts: &[(f64, f64, f64)]) -> i64 {
    let s = RunSpec::pipe(sys, level, PipeMaterial::Copper, 15, pts.to_vec()).unwrap();
    m.add_mep_run(&s).unwrap()
}

fn nets(m: &Model, scope: &CheckScope) -> Vec<Finding> {
    let mut f = run_all(m, None, scope, 1000).unwrap();
    f.retain(|f| f.rule == "mep_networks");
    f
}

fn of<'a>(f: &'a [Finding], key: &str) -> Vec<&'a Finding> {
    f.iter().filter(|f| f.msg_key == key).collect()
}

fn run_key(id: i64) -> ElKey {
    ("mep_run".to_string(), id)
}

#[test]
fn a_loose_pipe_is_found_and_both_open_ends_are_one_finding() {
    let (mut m, l, sys) = water();
    let a = pipe(&mut m, sys, l, &[(0.0, 0.0, 1.0), (4.0, 0.0, 1.0)]);
    let found = nets(&m, &CheckScope::All);
    let open = of(&found, "mep.issue.open_end");
    assert_eq!(open.len(), 1, "{found:?}");
    assert_eq!(open[0].elements, [run_key(a)]);
    assert_eq!(open[0].severity, Severity::Warning);
    assert!(open[0].args.contains(&("system", "CW".to_string())));
    let at = open[0].at.unwrap();
    assert!((at[1]).abs() < 1e-6 && (at[2] - 1.0).abs() < 1e-6, "{at:?}");
}

#[test]
fn a_network_in_two_parts_is_an_error_naming_its_runs() {
    let (mut m, l, sys) = water();
    let a = pipe(&mut m, sys, l, &[(0.0, 0.0, 1.0), (4.0, 0.0, 1.0)]);
    let b = pipe(&mut m, sys, l, &[(0.0, 9.0, 1.0), (4.0, 9.0, 1.0)]);
    let found = nets(&m, &CheckScope::All);
    let broken = of(&found, "mep.issue.broken");
    assert_eq!(broken.len(), 1, "{found:?}");
    assert_eq!(broken[0].severity, Severity::Error);
    assert_eq!(broken[0].elements, [run_key(a), run_key(b)]);
    // joined, then taken apart again by undo
    let c = pipe(&mut m, sys, l, &[(4.0, 0.0, 1.0), (4.0, 9.0, 1.0)]);
    let joined = nets(&m, &CheckScope::All);
    assert!(of(&joined, "mep.issue.broken").is_empty(), "{joined:?}");
    assert!(!of(&joined, "mep.issue.open_end").iter().any(|f| f.elements == [run_key(c)]));
    m.undo().unwrap();
    assert_eq!(of(&nets(&m, &CheckScope::All), "mep.issue.broken").len(), 1);
}

#[test]
fn the_scope_keeps_other_networks_and_levels_out() {
    let (mut m, l, sys) = water();
    let l2 = m.add_level("L2", 3.0).unwrap();
    let hot = m.add_mep_system("HW", SystemKind::HotWater).unwrap();
    let a = pipe(&mut m, sys, l, &[(0.0, 0.0, 1.0), (4.0, 0.0, 1.0)]);
    let b = pipe(&mut m, hot, l2, &[(0.0, 9.0, 4.0), (4.0, 9.0, 4.0)]);
    let only = |f: &[Finding], id: i64| {
        !f.is_empty() && f.iter().all(|f| f.elements.contains(&run_key(id)))
    };
    assert!(only(&nets(&m, &CheckScope::Elements(vec![run_key(a)])), a));
    assert!(only(&nets(&m, &CheckScope::Elements(vec![run_key(b)])), b));
    assert!(only(&nets(&m, &CheckScope::Level(l2)), b));
    assert!(nets(&m, &CheckScope::Elements(vec![("wall".into(), 1)])).is_empty());
}

#[test]
fn a_model_without_runs_and_an_empty_system_are_quiet() {
    let (m, _, _) = water();
    assert!(nets(&m, &CheckScope::All).is_empty());
}

#[test]
fn a_damaged_run_is_reported_and_does_not_stop_the_other_rules() {
    let (mut m, l, sys) = water();
    let a = pipe(&mut m, sys, l, &[(0.0, 0.0, 1.0), (4.0, 0.0, 1.0)]);
    m.sql().execute("UPDATE mep_run SET shape='odd' WHERE id=?1", [a]).unwrap();
    let mut out = vec![];
    let rule = rules().iter().find(|r| r.id() == "mep_networks").expect("no network rule");
    rule.run(&m, &CheckScope::All, &mut out).unwrap();
    assert_eq!(of(&out, "mep.issue.network").len(), 1, "{out:?}");
}

/// Two bathrooms of two storeys, each with an exhaust grille on a riser of its own.
fn two_risers() -> (Model, i64, i64, Vec<(f64, f64, f64)>, Vec<(f64, f64, f64)>) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    m.add_level("L2", 3.0).unwrap();
    let f = m.load_library_family("Exhaust Grille").unwrap();
    let t = m.comp_type_id(f, "200x200").unwrap().unwrap();
    let sys = m.add_mep_system("Exhaust air", SystemKind::ExhaustAir).unwrap();
    let mut risers = vec![];
    for x in [0.0, 9.0] {
        let mut s = crate::CompSpec::at(l, t, x, 0.0);
        s.at.2 = 2.0;
        let c = m.add_component(&s).unwrap();
        let at = m.component_ports(Some(c)).unwrap().into_iter().find(|p| p.name == "Air").unwrap().at;
        let up = at.2 + 0.4;
        risers.push(vec![at, (at.0, at.1, up), (at.0 + 2.0, at.1, up), (at.0 + 2.0, at.1, 6.5)]);
    }
    let b = risers.pop().unwrap();
    (m, l, sys, risers.pop().unwrap(), b)
}

fn duct(m: &mut Model, sys: i64, l: i64, pts: Vec<(f64, f64, f64)>) -> i64 {
    use ddc_geom::mep::{Domain, Section, Shape};
    let s = Section::new(Domain::Duct, Shape::Round { d: 0.125 });
    m.add_mep_run(&RunSpec::new(sys, l, s, pts)).unwrap()
}

#[test]
fn bathrooms_on_risers_of_their_own_are_no_error() {
    let (mut m, l, sys, a, b) = two_risers();
    duct(&mut m, sys, l, a);
    duct(&mut m, sys, l, b);
    let found = nets(&m, &CheckScope::All);
    let broken = of(&found, "mep.issue.broken");
    assert_eq!(broken.len(), 1, "{found:?}");
    assert_eq!(broken[0].severity, Severity::Warning, "{found:?}");
}

#[test]
fn a_cut_riser_and_a_cut_branch_stay_errors() {
    let sev = |m: &Model| {
        let found = nets(m, &CheckScope::All);
        let b = of(&found, "mep.issue.broken");
        assert_eq!(b.len(), 1, "{found:?}");
        b[0].severity
    };
    // the second riser lost a piece over the floor of L2
    let (mut m, l, sys, a, b) = two_risers();
    duct(&mut m, sys, l, a);
    let top = b[3];
    let mut low = b.clone();
    low[3].2 = 3.5;
    duct(&mut m, sys, l, low);
    duct(&mut m, sys, l, vec![(top.0, top.1, 4.2), top]);
    assert_eq!(sev(&m), Severity::Error);
    // the branch of the second bathroom stops short of its riser
    let (mut m, l, sys, a, b) = two_risers();
    duct(&mut m, sys, l, a);
    let mid = (b[1].0 + 1.0, b[1].1, b[1].2);
    duct(&mut m, sys, l, vec![b[0], b[1], mid]);
    duct(&mut m, sys, l, vec![(mid.0 + 0.5, mid.1, mid.2), b[2], b[3]]);
    assert_eq!(sev(&m), Severity::Error);
    // a riser cut between two storeys that both have a grille: its ends look at each other
    let (mut m, l, sys, a, b) = two_risers();
    let l2 = m.add_level("L3", 6.0).unwrap();
    let (x, y) = (a[3].0, a[3].1);
    duct(&mut m, sys, l, vec![a[0], a[1], a[2], (x, y, 3.5)]);
    duct(&mut m, sys, l, vec![(x, y, 4.2), (x, y, 7.5)]);
    let up = |p: (f64, f64, f64)| (p.0, p.1, p.2 + 2.6);
    let f = m.load_library_family("Exhaust Grille").unwrap();
    let t = m.comp_type_id(f, "200x200").unwrap().unwrap();
    let mut g = crate::CompSpec::at(l, t, 0.0, 0.0);
    g.at.2 = 4.6;
    m.add_component(&g).unwrap();
    duct(&mut m, sys, l2, vec![up(a[0]), up(a[1]), up(a[2])]);
    assert!(b.len() == 4);
    let found = nets(&m, &CheckScope::All);
    let ends = of(&found, "mep.issue.not_connected");
    assert!(ends.is_empty(), "{found:?}");
    assert_eq!(sev(&m), Severity::Error);
}
