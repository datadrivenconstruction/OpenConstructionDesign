// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_geom::mep::PipeMaterial;

use super::*;
use crate::checks::NormLocale;
use crate::mep::MepIssue;

/// A model with one run of `kind`.
fn one(kind: SystemKind, mat: PipeMaterial, dn: u32, pts: Vec<(f64, f64, f64)>) -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let s = m.add_mep_system("S", kind).unwrap();
    let r = m
        .add_mep_run(&RunSpec::pipe(s, l, mat, dn, pts).unwrap())
        .unwrap();
    (m, s, r)
}

fn drain(dn: u32, pct: f64) -> (Model, i64, i64) {
    let z = 1.0 - 4.0 * pct / 100.0;
    one(SystemKind::Sanitary, PipeMaterial::Pvc, dn, vec![(0.0, 0.0, 1.0), (4.0, 0.0, z)])
}

fn fails(m: &Model, s: i64, key: &str) -> Vec<String> {
    m.mep_check(s)
        .unwrap()
        .issues
        .iter()
        .filter(|i| i.key() == key && matches!(i, MepIssue::RuleFail { .. }))
        .map(|i| i.args().last().unwrap().1.clone())
        .collect()
}

#[test]
fn every_verified_number_has_a_source_and_a_day() {
    for (id, p) in mep_std_profiles() {
        for r in &p.rules {
            assert!(!r.standard.is_empty() && !r.clause.is_empty(), "{id} {}", r.key);
            // a number of a paid standard is asked for, any other is there
            assert_eq!(r.table.is_empty(), r.ask, "{id} {}", r.key);
            assert!(!(r.ask && r.verified), "{id} {}", r.key);
            assert!(r.by == "dn" || r.by == "inner", "{id} {}", r.key);
            if r.verified {
                let sourced = r.url.starts_with("https://") && r.read.is_some();
                assert!(sourced, "{id} {}", r.key);
            }
        }
    }
}

/// Enters a value in the project, as the Country rules window does.
fn enter(m: &mut Model, key: &str, v: f64) {
    m.set_country_value(key, Some(Val::Num(v))).unwrap();
}

#[test]
fn a_value_of_a_paid_standard_is_asked_for_and_judges_once_entered() {
    let (mut m, s, _) = drain(100, 1.2);
    m.set_mep_country("at").unwrap();
    let p = m.mep_profile().unwrap();
    let cites: Vec<String> = p.missing(SystemKind::Sanitary).iter().map(|r| r.cite()).collect();
    assert_eq!(cites, ["OENORM B 2501, ground and collecting pipes"]);
    assert!(p.claim(DRAIN_SLOPE).is_none());
    assert!(fails(&m, s, "mep.issue.rule_slope").is_empty(), "nothing is judged without the number");
    // an example number, not that of the standard
    enter(&mut m, DRAIN_SLOPE, 1.7);
    assert!(m.mep_profile().unwrap().missing(SystemKind::Sanitary).is_empty());
    let f = fails(&m, s, "mep.issue.rule_slope");
    assert!(f.len() == 1 && f[0].contains("OENORM B 2501"), "{f:?}");
    m.undo().unwrap();
    assert!(fails(&m, s, "mep.issue.rule_slope").is_empty());
}

#[test]
fn a_number_of_the_project_is_a_claim_without_a_country_too() {
    let (mut m, s, _) = drain(50, 1.2);
    assert!(m.mep_profile().unwrap().missing(SystemKind::Sanitary).is_empty(), "no country, no question");
    enter(&mut m, DRAIN_SLOPE, 1.7);
    assert_eq!(fails(&m, s, "mep.issue.rule_slope").len(), 1);
}

#[test]
fn drain_fall_is_judged_by_each_country() {
    // (country, DN, fall that passes, fall that fails, example number entered in the project)
    for (c, dn, good, bad, own) in [
        ("de", 100, 0.8, 0.6, Some(0.7)),
        ("at", 100, 1.4, 1.2, Some(1.3)),
        ("fr", 100, 1.4, 1.2, Some(1.3)),
        ("uk", 50, 1.9, 1.7, None),
        ("us", 50, 2.1, 2.0, None),
        ("ru", 50, 2.1, 1.9, None),
    ] {
        let (mut m, s, _) = drain(dn, good);
        m.set_mep_country(c).unwrap();
        own.iter().for_each(|v| enter(&mut m, DRAIN_SLOPE, *v));
        assert!(fails(&m, s, "mep.issue.rule_slope").is_empty(), "{c} good");
        let (mut m, s, _) = drain(dn, bad);
        m.set_mep_country(c).unwrap();
        own.iter().for_each(|v| enter(&mut m, DRAIN_SLOPE, *v));
        let f = fails(&m, s, "mep.issue.rule_slope");
        assert_eq!(f.len(), 1, "{c} bad");
        assert!(f[0].contains(&MepProfile::named(c).rule(DRAIN_SLOPE).unwrap().standard), "{f:?}");
    }
}

#[test]
fn an_unverified_number_is_never_a_claim() {
    let p = MepProfile::named("ch");
    assert!(p.rule(DRAIN_SLOPE).is_some_and(|r| !r.verified));
    assert!(p.claim(DRAIN_SLOPE).is_none());
    let (mut m, s, _) = drain(100, 0.1);
    m.set_mep_country("ch").unwrap();
    assert!(fails(&m, s, "mep.issue.rule_slope").is_empty());
    let low = m.mep_check(s).unwrap();
    assert!(low.issues.iter().any(|i| matches!(i, MepIssue::SlopeLow { .. })));
}

#[test]
fn changing_the_country_changes_the_result() {
    let (mut m, s, _) = drain(50, 2.0);
    for (c, n) in [("us", 1), ("ru", 0), ("us", 1), ("", 0)] {
        m.set_mep_country(c).unwrap();
        assert_eq!(fails(&m, s, "mep.issue.rule_slope").len(), n, "{c}");
    }
}

#[test]
fn a_country_without_a_profile_gets_the_base_and_no_claim() {
    for c in ["es", "jp", "generic", "eu", "zz", ""] {
        let p = MepProfile::named(c);
        assert_eq!((p.id.as_str(), p.national), ("eu", false), "{c}");
        assert_eq!(p.asked, c);
        assert!(p.claim(WATER_SPEED).is_none() && p.claim(DRAIN_SLOPE).is_none());
    }
    for id in ["uk", "us", "ru"] {
        assert!(MepProfile::named(id).rule(INS_WARM).is_none(), "{id} inherits nothing");
    }
}

#[test]
fn a_language_names_a_country_only_when_it_has_one() {
    for (l, c) in [
        ("de", Some("de")),
        ("de-AT", Some("at")),
        ("de-CH", Some("ch")),
        ("fr", Some("fr")),
        ("ru", Some("ru")),
        ("en-GB", Some("uk")),
        ("en-US", Some("us")),
        ("en", None),
        ("es", None),
        ("ar", None),
        ("pt-BR", None),
    ] {
        assert_eq!(mep_country_for_lang(l), c, "{l}");
    }
}

#[test]
fn choosing_the_project_country_hands_it_over_in_one_step() {
    let (mut m, _, _) = drain(50, 2.0);
    m.set_mep_country("de").unwrap();
    let pick = |p: &str| NormLocale { pack: p.into(), ..NormLocale::default() };
    m.set_norm_locale(&pick("us")).unwrap();
    assert_eq!(m.mep_profile().unwrap().id, "us");
    m.undo().unwrap();
    assert_eq!(m.mep_profile().unwrap().id, "de");
    m.set_norm_locale(&pick("es")).unwrap();
    let p = m.mep_profile().unwrap();
    assert_eq!((p.id.as_str(), p.national, p.asked.as_str()), ("eu", false, "es"));
}

#[test]
fn german_warm_pipes_need_insulation_and_the_base_does_not_claim_it() {
    let pts = vec![(0.0, 0.0, 2.5), (4.0, 0.0, 2.5)];
    let (mut m, s, _) = one(SystemKind::Heating, PipeMaterial::Steel, 20, pts);
    assert!(fails(&m, s, "mep.issue.rule_insulation").is_empty());
    m.set_mep_country("de").unwrap();
    assert_eq!(fails(&m, s, "mep.issue.rule_insulation").len(), 1);
    m.mep_set_system_insulation(s, 0.03).unwrap();
    assert!(fails(&m, s, "mep.issue.rule_insulation").is_empty());
}

#[test]
fn german_insulation_follows_the_inner_diameter() {
    let p = MepProfile::named("de");
    let r = p.claim(INS_WARM).unwrap();
    assert_eq!(r.at(22.0), Some(20.0));
    assert_eq!(r.at(35.0), Some(30.0));
    assert_eq!(r.at(80.0), Some(0.0));
    assert_eq!(r.at(120.0), Some(100.0));
}

#[test]
fn hot_under_cold_is_found_and_hot_over_cold_is_not() {
    for (z, n) in [(2.3, 1), (2.7, 0)] {
        let pts = vec![(0.0, 0.0, 2.5), (4.0, 0.0, 2.5)];
        let (mut m, _, cold) = one(SystemKind::ColdWater, PipeMaterial::Copper, 20, pts);
        let l = m.level_list().unwrap()[0].0;
        let h = m.add_mep_system("H", SystemKind::HotWater).unwrap();
        let pts = vec![(0.0, 0.0, z), (4.0, 0.0, z)];
        let run = m
            .add_mep_run(&RunSpec::pipe(h, l, PipeMaterial::Copper, 20, pts).unwrap())
            .unwrap();
        let c = m.mep_check(h).unwrap();
        let hit = MepIssue::HotBelowCold { run, other: cold };
        assert_eq!(c.issues.iter().filter(|i| **i == hit).count(), n, "{z}");
    }
}

/// Findings by the profile for a cold water pipe running at `speed`.
fn speed_findings(profile: &MepProfile, speed: f64) -> Vec<MepIssue> {
    use crate::mep::check::country_checks;
    let pts = vec![(0.0, 0.0, 2.5), (4.0, 0.0, 2.5)];
    let s = RunSpec::pipe(1, 1, PipeMaterial::Copper, 20, pts).unwrap();
    let r = crate::MepRunFlow {
        run: 7,
        size: String::new(),
        length: 4.0,
        flow: 0.0,
        speed: Some(speed),
        insulation: 0.0,
    };
    let low = MepIssue::Undersized { run: 7, speed, limit: 1.5, suggest: String::new() };
    let mut out = vec![low];
    country_checks(&r, &s, SystemKind::ColdWater, profile, &mut out);
    out
}

#[test]
fn water_speed_is_judged_by_each_country() {
    // the last number is an example entered in the project
    for (c, good, bad, own) in [("ru", 1.4, 1.6, None), ("uk", 2.6, 2.8, Some(2.7)), ("de", 2.6, 2.8, Some(2.7))] {
        let p = MepProfile::named(c);
        let p = own.map_or(p.clone(), |v| p.with_value(WATER_SPEED, v));
        let hit = |v| matches!(speed_findings(&p, v)[..], [MepIssue::RuleFail { .. }]);
        assert!(!hit(good), "{c}");
        assert!(hit(bad), "{c}: the finding replaces the guideline remark");
    }
    for c in ["", "us", "uk", "de"] {
        let found = speed_findings(&MepProfile::named(c), 9.0);
        assert!(matches!(found[..], [MepIssue::Undersized { .. }]), "{c}: no number, the guideline remark stays");
    }
}

#[test]
fn runs_side_by_side_need_room_and_crossings_do_not_count() {
    let close = |pts: Vec<(f64, f64, f64)>| {
        let first = vec![(0.0, 0.0, 2.5), (4.0, 0.0, 2.5)];
        let (mut m, _, a) = one(SystemKind::ColdWater, PipeMaterial::Copper, 20, first);
        let l = m.level_list().unwrap()[0].0;
        let h = m.add_mep_system("H", SystemKind::Heating).unwrap();
        m.add_mep_run(&RunSpec::pipe(h, l, PipeMaterial::Steel, 20, pts).unwrap()).unwrap();
        let c = m.mep_check(h).unwrap();
        let hit = |i: &&MepIssue| matches!(i, MepIssue::RunClose { other, .. } if *other == a);
        c.issues.iter().filter(hit).count()
    };
    assert_eq!(close(vec![(0.0, 0.04, 2.5), (4.0, 0.04, 2.5)]), 1);
    assert_eq!(close(vec![(0.0, 0.2, 2.5), (4.0, 0.2, 2.5)]), 0);
    assert_eq!(close(vec![(2.0, -2.0, 2.55), (2.0, 2.0, 2.55)]), 0);
}

#[test]
fn a_russian_pipe_keeps_off_the_wall_and_the_base_claims_nothing() {
    use crate::{LayerSpec, WallSpec};
    for (c, y, n) in [("ru", 0.11, 1), ("ru", 0.16, 0), ("", 0.11, 0), ("de", 0.11, 0)] {
        let pts = vec![(1.0, y, 1.0), (4.0, y, 1.0)];
        let (mut m, s, _) = one(SystemKind::ColdWater, PipeMaterial::Steel, 20, pts);
        let l = m.level_list().unwrap()[0].0;
        let layer = LayerSpec { material: "Concrete".into(), thickness: 0.2 };
        let wt = m.add_wall_type("W200", &[layer]).unwrap();
        let wall = WallSpec {
            a: (0.0, 0.0),
            b: (6.0, 0.0),
            level: l,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: None,
        };
        m.add_wall(&wall).unwrap();
        m.set_mep_country(c).unwrap();
        assert_eq!(fails(&m, s, "mep.issue.rule_wall").len(), n, "{c} {y}");
    }
}

#[test]
fn a_repair_insulates_in_one_undo_step() {
    let pts = vec![(0.0, 0.0, 2.5), (4.0, 0.0, 2.5)];
    let (mut m, s, r) = one(SystemKind::Heating, PipeMaterial::Steel, 20, pts);
    m.set_mep_country("de").unwrap();
    let before = m.journal_len().unwrap();
    let done = m.mep_repair_run(r).unwrap();
    assert_eq!(done.fixed, ["mep.issue.rule_insulation"]);
    assert_eq!(m.journal_len().unwrap(), before + 1);
    assert!(fails(&m, s, "mep.issue.rule_insulation").is_empty());
    m.undo().unwrap();
    assert_eq!(fails(&m, s, "mep.issue.rule_insulation").len(), 1);
}

#[test]
fn a_repair_raises_the_fall_and_keeps_the_low_end() {
    let (mut m, s, r) = drain(50, 1.0);
    m.set_mep_country("us").unwrap();
    let low = m.mep_run(r).unwrap().points[1];
    assert_eq!(m.mep_repair_run(r).unwrap().fixed, ["mep.issue.rule_slope"]);
    assert!(fails(&m, s, "mep.issue.rule_slope").is_empty());
    let now = m.mep_run(r).unwrap().points;
    assert!((now[1].2 - low.2).abs() < 1e-6, "the low end stays: {now:?}");
    assert!(now[0].2 > now[1].2);
}

#[test]
fn a_repair_that_would_part_the_network_is_refused_and_changes_nothing() {
    let (mut m, s, r) = drain(50, 1.0);
    let l = m.level_list().unwrap()[0].0;
    // both ends are held by drains that stand level with them
    for (x0, z, x1, dz) in [(-3.0, 1.0, 0.0, 0.1), (4.0, 0.96, 7.0, -0.1)] {
        let pts = if x1 == 0.0 {
            vec![(x0, 0.0, z + dz), (x1, 0.0, z)]
        } else {
            vec![(x0, 0.0, z), (x1, 0.0, z + dz)]
        };
        m.add_mep_run(&RunSpec::pipe(s, l, PipeMaterial::Pvc, 50, pts).unwrap()).unwrap();
    }
    m.set_mep_country("us").unwrap();
    let (held, n) = (m.mep_run(r).unwrap(), m.journal_len().unwrap());
    let e = m.mep_repair_run(r).unwrap_err().to_string();
    assert!(e.contains("mep.err.repair"), "{e}");
    assert_eq!(m.mep_run(r).unwrap(), held);
    assert_eq!(m.journal_len().unwrap(), n);
    assert_eq!(fails(&m, s, "mep.issue.rule_slope").len(), 1);
}

#[test]
fn a_repair_claims_nothing_without_a_country() {
    let (mut m, _, r) = drain(50, 0.5);
    assert!(m.mep_repair_run(r).is_err());
}

#[test]
fn a_repair_that_would_crowd_another_system_is_refused() {
    let repair = |gap_y: f64| {
        let pts = vec![(0.0, 0.0, 2.5), (4.0, 0.0, 2.5)];
        let (mut m, s, r) = one(SystemKind::Heating, PipeMaterial::Steel, 20, pts);
        let l = m.level_list().unwrap()[0].0;
        let cold = m.add_mep_system("C", SystemKind::ColdWater).unwrap();
        let beside = vec![(0.0, gap_y, 2.5), (4.0, gap_y, 2.5)];
        m.add_mep_run(&RunSpec::pipe(cold, l, PipeMaterial::Copper, 20, beside).unwrap()).unwrap();
        m.set_mep_country("de").unwrap();
        let done = m.mep_repair_run(r).is_ok();
        let all = m.mep_check_all().unwrap();
        let close = all
            .iter()
            .flat_map(|c| &c.issues)
            .filter(|i| matches!(i, MepIssue::RunClose { .. }))
            .count();
        (done, close, fails(&m, s, "mep.issue.rule_insulation").len())
    };
    assert_eq!(repair(0.3), (true, 0, 0), "room for the insulation");
    assert_eq!(repair(0.07), (false, 0, 1), "no room: left as it is");
}

type Pts = Vec<(f64, f64, f64)>;

/// A German drain DN50 with more drains of the same system; the least fall is an example number.
fn drains(all: &[Pts]) -> (Model, i64, Vec<i64>) {
    let (mut m, s, r) = one(SystemKind::Sanitary, PipeMaterial::Pvc, 50, all[0].clone());
    let l = m.level_list().unwrap()[0].0;
    let mut ids = vec![r];
    for p in &all[1..] {
        let spec = RunSpec::pipe(s, l, PipeMaterial::Pvc, 50, p.clone()).unwrap();
        ids.push(m.add_mep_run(&spec).unwrap());
    }
    m.set_mep_country("de").unwrap();
    enter(&mut m, DRAIN_SLOPE, 0.7);
    (m, s, ids)
}

/// Every finding of the model by key, without the fall findings of `run`.
fn other_findings(m: &Model, run: i64) -> Vec<&'static str> {
    let all = m.mep_check_all().unwrap();
    let mut out: Vec<&'static str> = all
        .iter()
        .flat_map(|c| &c.issues)
        .filter(|i| !(i.key() == "mep.issue.rule_slope" && i.run() == Some(run)))
        .map(|i| i.key())
        .collect();
    out.sort();
    out
}

fn ends(m: &Model, run: i64) -> [(f64, f64, f64); 2] {
    let p = m.mep_run(run).unwrap().points;
    [p[0], p[p.len() - 1]]
}

/// Refused with `why`, and nothing changed.
fn refused(m: &mut Model, run: i64, why: &str) {
    let all = |m: &Model| -> Vec<RunSpec> {
        m.mep_runs(None).unwrap().into_iter().map(|r| m.mep_run(r).unwrap()).collect()
    };
    let (held, n) = (all(m), m.journal_len().unwrap());
    let e = m.mep_repair_run(run).unwrap_err();
    assert_eq!(e.to_string(), Error::Invalid(why.into()).to_string());
    assert_eq!(all(m), held);
    assert_eq!(m.journal_len().unwrap(), n);
}

#[test]
fn a_repaired_drain_also_keeps_the_general_least_fall() {
    // 0.7 % is enough for the number entered, 2 % is the general least fall of a small drain
    let (mut m, s, r) = drain(50, 0.2);
    m.set_mep_country("de").unwrap();
    enter(&mut m, DRAIN_SLOPE, 0.7);
    assert_eq!(m.mep_repair_run(r).unwrap().fixed, ["mep.issue.rule_slope"]);
    let c = m.mep_check(s).unwrap();
    assert!(!c.issues.iter().any(|i| matches!(i, MepIssue::SlopeLow { .. })), "{:?}", c.issues);
}

#[test]
fn a_repair_takes_the_fall_from_the_uprights_and_keeps_both_ends() {
    for pts in [
        // an upright at each end
        vec![(0.0, 0.0, 2.0), (0.0, 0.0, 1.0), (4.0, 0.0, 1.0), (4.0, 0.0, 0.7)],
        // drawn from the outlet up
        vec![(4.0, 0.0, 0.7), (4.0, 0.0, 1.0), (0.0, 0.0, 1.0), (0.0, 0.0, 2.0)],
        // the upper end lies on the level leg, only the lower upright can give
        vec![(0.0, 0.0, 1.0), (3.0, 0.0, 1.0), (3.0, 2.0, 1.0), (3.0, 2.0, 0.5)],
        // no upright: the level leg gets a part of the other leg's fall
        vec![(0.0, 0.0, 1.18), (2.0, 0.0, 1.0), (2.0, 2.0, 1.0)],
        // a level stub at the device, two heights
        vec![(0.0, 0.0, 2.0), (0.1, 0.0, 2.0), (0.1, 0.0, 1.0), (4.0, 0.0, 1.0), (4.0, 0.0, 0.5)],
    ] {
        let (mut m, s, ids) = drains(std::slice::from_ref(&pts));
        let (held, others, n) = (ends(&m, ids[0]), other_findings(&m, ids[0]), m.journal_len().unwrap());
        assert_eq!(fails(&m, s, "mep.issue.rule_slope").len(), 1, "{pts:?}");
        let done = m.mep_repair_run(ids[0]).unwrap();
        assert_eq!(done.fixed, ["mep.issue.rule_slope"], "{pts:?}");
        assert_eq!(ends(&m, ids[0]), held, "{pts:?}");
        assert_eq!(other_findings(&m, ids[0]), others, "{pts:?}");
        assert!(fails(&m, s, "mep.issue.rule_slope").is_empty());
        assert_eq!(m.journal_len().unwrap(), n + 1);
        m.undo().unwrap();
        assert_eq!(m.mep_run(ids[0]).unwrap().points, pts);
    }
}

#[test]
fn drains_that_join_a_repaired_drain_follow_it_upward() {
    let (mut m, s, ids) = drains(&[
        vec![(4.0, 0.0, 1.0), (0.0, 0.0, 1.0)],
        // joins the upper end, its own upright gives
        vec![(4.0, 3.0, 2.0), (4.0, 3.0, 1.0605), (4.0, 0.0, 1.0)],
        // joins the middle
        vec![(2.0, 3.0, 2.0), (2.0, 3.0, 1.0605), (2.0, 0.0, 1.0)],
        // the outlet stack
        vec![(0.0, 0.0, 1.0), (0.0, 0.0, 0.0)],
    ]);
    let outlet = m.mep_run(ids[0]).unwrap().points[1];
    let tops = [m.mep_run(ids[1]).unwrap().points[0], m.mep_run(ids[2]).unwrap().points[0]];
    let others = other_findings(&m, ids[0]);
    assert_eq!(m.mep_repair_run(ids[0]).unwrap().fixed, ["mep.issue.rule_slope"]);
    let p = m.mep_run(ids[0]).unwrap().points;
    assert_eq!(p[1], outlet);
    assert!(p[0].2 > 1.08, "{p:?}");
    for (k, at) in [(1, p[0].2), (2, (p[0].2 + p[1].2) / 2.0)] {
        let q = m.mep_run(ids[k]).unwrap().points;
        assert!((q[2].2 - at).abs() < 1e-6, "{k}: {q:?}");
        assert_eq!(q[0], tops[k - 1]);
    }
    assert_eq!(m.mep_check(s).unwrap().parts, 1);
    assert_eq!(other_findings(&m, ids[0]), others);
}

#[test]
fn a_drain_that_climbs_against_the_flow_is_refused_with_that_reason() {
    let (mut m, _, ids) = drains(&[
        vec![(0.0, 0.0, 1.15), (0.0, 0.0, 1.0), (2.0, 0.0, 1.0), (2.0, 0.0, 1.2)],
        vec![(2.0, 0.0, 1.2), (2.0, 0.5, 1.15), (2.0, 0.5, 0.0)],
    ]);
    refused(&mut m, ids[0], "mep.err.repair_climb");
}

#[test]
fn a_drain_with_no_height_between_a_device_and_the_outlet_is_refused_with_that_reason() {
    use crate::{CompHost, CompSpec, LayerSpec, WallSpec};
    let (mut m, s, ids) = drains(&[vec![(50.0, 0.0, 1.0), (50.0, 0.0, 0.0)]]);
    let l = m.level_list().unwrap()[0].0;
    let layers = [LayerSpec { material: "Concrete".into(), thickness: 0.2 }];
    let wall_type = m.add_wall_type("W200", &layers).unwrap();
    let (a, b) = ((0.0, 0.0), (4.0, 0.0));
    let wall = WallSpec { a, b, level: l, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let w = m.add_wall(&wall).unwrap();
    let f = m.load_library_family("WC").unwrap();
    let t = m.comp_type_id(f, "Floor 650").unwrap().unwrap();
    let mut wc = CompSpec::at(l, t, 2.0, 0.1);
    wc.host = CompHost::Wall(w);
    m.add_component(&wc).unwrap();
    let ports = m.component_ports(None).unwrap();
    let p = ports.iter().find(|p| p.system == Some(SystemKind::Sanitary)).unwrap();
    // the pipe stops 12 mm under the connector, as a finished floor leaves it
    let (x, y, z) = (p.at.0, p.at.1, p.at.2 - 0.012);
    let path = vec![(x, y, z), (x + 5.0, y, z)];
    let r = m.add_mep_run(&RunSpec::pipe(s, l, PipeMaterial::Pvc, 50, path).unwrap()).unwrap();
    refused(&mut m, r, "mep.err.repair_height");
    assert!(ids[0] != r);
    // with no device there the upper end is free to rise
    let path = vec![(x, y + 9.0, z), (x + 5.0, y + 9.0, z)];
    let r = m.add_mep_run(&RunSpec::pipe(s, l, PipeMaterial::Pvc, 50, path).unwrap()).unwrap();
    assert_eq!(m.mep_repair_run(r).unwrap().fixed, ["mep.issue.rule_slope"]);
}

#[test]
fn a_repaired_drain_does_not_run_into_a_pipe_that_crosses_it() {
    let repair = |cold: Option<f64>| {
        let pts = vec![(0.0, 0.0, 2.0), (0.0, 0.0, 1.0), (4.0, 0.0, 1.0), (4.0, 0.0, 0.9)];
        let (mut m, _, ids) = drains(&[pts]);
        let l = m.level_list().unwrap()[0].0;
        if let Some(z) = cold {
            let c = m.add_mep_system("C", SystemKind::ColdWater).unwrap();
            let over = vec![(1.0, -1.0, z), (1.0, 1.0, z)];
            m.add_mep_run(&RunSpec::pipe(c, l, PipeMaterial::Copper, 20, over).unwrap()).unwrap();
        }
        let before = ends(&m, ids[0]);
        let ok = m.mep_repair_run(ids[0]).is_ok();
        assert_eq!(ends(&m, ids[0]), before);
        ok
    };
    assert!(repair(None));
    assert!(repair(Some(1.3)), "well above");
    assert!(!repair(Some(1.05)), "in the way");
}

/// Lists of countries rank none of them: alphabetical by id.
#[test]
fn country_lists_are_alphabetical() {
    let set = crate::checks::norm_pack::PackSet::embedded();
    let packs = set.ids();
    assert!(packs.windows(2).all(|w| w[0] < w[1]), "{packs:?}");
    let services: Vec<_> = mep_std_profiles().keys().collect();
    assert!(services.windows(2).all(|w| w[0] < w[1]), "{services:?}");
}
