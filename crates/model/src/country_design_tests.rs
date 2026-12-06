// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;

/// The countries of the owner's choice (the HVAC set), alphabetical.
const SEVENTEEN: [&str; 17] = ["ar", "at", "au", "ca", "cz", "es", "fi", "fr", "ie", "it", "jp", "nl", "no", "tw", "uk", "us", "uy"];

fn model(country: &str) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    m.add_level("L0", 0.0).unwrap();
    if !country.is_empty() {
        assert!(m.set_project_country(country).unwrap(), "{country}");
    }
    m
}

#[test]
fn no_country_keeps_the_program_numbers() {
    let m = model("");
    assert_eq!(m.design_defaults(), DesignDefaults::default());
    let r = m.country_railing(1, RailingHost::Path(vec![]));
    assert_eq!(r, RailingSpec::new(1, RailingHost::Path(vec![])));
    assert_eq!(m.country_stair(1, 2, (0.0, 0.0), 0.0), StairSpec::straight(1, 2, (0.0, 0.0), 0.0));
}

#[test]
fn each_country_value_names_its_norm_and_clause() {
    let mut seen = 0;
    for c in SEVENTEEN {
        let d = model(c).design_defaults();
        let all = [&d.guard_height, &d.guard_gap, &d.riser_max, &d.going_min];
        for s in all.into_iter().flatten() {
            assert!(s.value > 0.0 && s.source.contains(", ") && s.source.len() > 6, "{c}: {s:?}");
            seen += 1;
        }
        if let Some((lo, hi, src)) = &d.stride {
            assert!(lo < hi && !src.is_empty(), "{c}");
        }
    }
    assert!(seen >= 20, "values over the 17 countries: {seen}");
}

#[test]
fn a_railing_and_a_stair_take_the_country_numbers() {
    let m = model("fi");
    let d = m.design_defaults();
    let r = m.country_railing(1, RailingHost::Path(vec![]));
    assert_eq!(r.height, d.height());
    assert!((r.baluster_spacing - r.baluster - d.gap()).abs() < 1e-12, "clear gap");
    let s = m.country_stair(1, 2, (0.0, 0.0), 0.0);
    assert_eq!((s.max_riser, s.tread), (d.riser(), Some(d.going())));
}

/// A default is a number the norm allows, not its extreme: every country's railing and stair
/// pass that country's own limits, and 2R+G lands near 63 cm.
#[test]
fn every_country_default_passes_its_own_limits() {
    for c in SEVENTEEN {
        let m = model(c);
        let d = m.design_defaults();
        let r = m.country_railing(1, RailingHost::Path(vec![]));
        let s = m.country_stair(1, 2, (0.0, 0.0), 0.0);
        let (riser, going) = (s.max_riser, s.tread.unwrap());
        let gap = r.baluster_spacing - r.baluster;
        assert_eq!(d.breaks(riser, going, r.height, gap), None, "{c}: riser {riser} going {going} height {} gap {gap}", r.height);
        let sum = 2.0 * riser + going;
        assert!((0.55..=0.70).contains(&sum), "{c}: 2R+G {sum}");
        assert!(going >= 0.22 && riser <= 0.19, "{c}: a comfortable step, riser {riser} going {going}");
    }
}

#[test]
fn a_default_sits_inside_the_limits_not_on_them() {
    let jp = DesignDefaults {
        riser_max: Some(Sourced { value: 0.23, source: "x, 1".into() }),
        going_min: Some(Sourced { value: 0.15, source: "x, 2".into() }),
        ..DesignDefaults::default()
    };
    assert_eq!(jp.riser(), 0.18);
    assert!((jp.going() - 0.27).abs() < 1e-12, "2R+G = 63 cm, not the least going");
    let tight = DesignDefaults {
        riser_max: Some(Sourced { value: 0.17, source: "x, 1".into() }),
        going_min: Some(Sourced { value: 0.30, source: "x, 2".into() }),
        stride: Some((0.6, 0.65, "x, 3".into())),
        stride_rec: Some(Sourced { value: 0.62, source: "x, 4".into() }),
        ..DesignDefaults::default()
    };
    assert_eq!(tight.riser(), 0.17);
    assert!((tight.going() - 0.30).abs() < 1e-12, "the least going wins over the stride");
    assert_eq!(tight.breaks(0.17, 0.30, 0.9, 0.1), None);
    assert_eq!(tight.breaks(0.18, 0.30, 0.9, 0.1).as_deref(), Some("x, 1"));
    assert_eq!(tight.breaks(0.17, 0.35, 0.9, 0.1).as_deref(), Some("x, 3"));
}

#[test]
fn the_project_own_value_wins_and_a_placed_railing_keeps_its_height() {
    let mut m = model("uk");
    let r = m.country_railing(1, RailingHost::Path(vec![(0.0, 0.0, 0.0), (3.0, 0.0, 0.0)]));
    let id = m.add_railing(&r).unwrap();
    let before = m.railing(id).unwrap().height;
    m.set_country_value("guard.height_min", Some(crate::country_profile::Val::Num(1.25))).unwrap();
    assert_eq!(m.design_defaults().guard_height.unwrap().value, 1.25);
    assert_eq!(m.country_railing(1, RailingHost::Path(vec![])).height, 1.25);
    assert_eq!(m.railing(id).unwrap().height, before, "a placed railing is not changed");
}
