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
            assert!(!r.table.is_empty() && !r.standard.is_empty(), "{id} {}", r.key);
            assert!(r.by == "dn" || r.by == "inner", "{id} {}", r.key);
            if r.verified {
                let sourced = r.url.starts_with("https://") && r.read.is_some();
                assert!(sourced, "{id} {}", r.key);
            }
        }
    }
}

#[test]
fn drain_fall_is_judged_by_each_country() {
    // (country, DN, fall that passes, fall that fails)
    for (c, dn, good, bad) in [
        ("de", 100, 0.6, 0.4),
        ("at", 100, 1.1, 0.9),
        ("fr", 100, 1.1, 0.9),
        ("uk", 50, 1.9, 1.7),
        ("us", 50, 2.1, 2.0),
        ("ru", 50, 2.1, 1.9),
    ] {
        let (mut m, s, _) = drain(dn, good);
        m.set_mep_country(c).unwrap();
        assert!(fails(&m, s, "mep.issue.rule_slope").is_empty(), "{c} good");
        let (mut m, s, _) = drain(dn, bad);
        m.set_mep_country(c).unwrap();
        let f = fails(&m, s, "mep.issue.rule_slope");
        assert_eq!(f.len(), 1, "{c} bad");
        assert!(f[0].contains(&MepProfile::named(c).claim(DRAIN_SLOPE).unwrap().standard), "{f:?}");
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
    let r = MepProfile::named("de").claim(INS_WARM).unwrap();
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

/// Findings by the country for a cold water pipe running at `speed`.
fn speed_findings(country: &str, speed: f64) -> Vec<MepIssue> {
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
    country_checks(&r, &s, SystemKind::ColdWater, &MepProfile::named(country), &mut out);
    out
}

#[test]
fn water_speed_is_judged_by_each_country() {
    for (c, good, bad) in [("ru", 1.4, 1.6), ("uk", 1.9, 2.1), ("de", 1.9, 2.1)] {
        let hit = |v| matches!(speed_findings(c, v)[..], [MepIssue::RuleFail { .. }]);
        assert!(!hit(good), "{c}");
        assert!(hit(bad), "{c}: the finding replaces the guideline remark");
    }
    assert!(matches!(speed_findings("", 9.0)[..], [MepIssue::Undersized { .. }]));
    assert!(matches!(speed_findings("us", 9.0)[..], [MepIssue::Undersized { .. }]));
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

/// Lists of countries rank none of them: alphabetical by id.
#[test]
fn country_lists_are_alphabetical() {
    let set = crate::checks::norm_pack::PackSet::embedded();
    let packs = set.ids();
    assert!(packs.windows(2).all(|w| w[0] < w[1]), "{packs:?}");
    let services: Vec<_> = mep_std_profiles().keys().collect();
    assert!(services.windows(2).all(|w| w[0] < w[1]), "{services:?}");
}
