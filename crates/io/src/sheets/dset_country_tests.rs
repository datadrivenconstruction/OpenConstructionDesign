// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The drawing set follows the country of the project, and nothing changes without one.

use ddc_model::{Model, WallSpec};

use super::dset_fixture::building;
use super::set::{compose_sheet, Ctx};
use super::table::Table;
use super::{check_set, plan_drawing_set, DsetOptions, LengthUnits, Mark, Planned, TITLES};

fn words(k: &str) -> String {
    match k {
        "dset.title.plan" => "{level} plan".into(),
        "dset.warn.country_scale" => "coarser than {scale}".into(),
        _ => k.to_string(),
    }
}

fn no_tables(_: &str) -> Option<Table> {
    None
}

fn ctx() -> Ctx<'static> {
    Ctx {
        units: LengthUnits::Metric,
        schedules: &no_tables,
        index: None,
        paper: None,
        text: &words,
        refs: None,
    }
}

fn iso() -> DsetOptions {
    DsetOptions { standard: "iso".into(), ..Default::default() }
}

/// A small building with a wall 92 m high beside it: low plans, tall elevations.
fn tall() -> Model {
    let (mut m, made) = building(2).unwrap();
    let w = WallSpec {
        a: (19.0, 0.0),
        b: (19.0, 12.0),
        level: made.levels[0],
        base_offset: 0.0,
        height: 92.0,
        wall_type: made.wall_type,
        offset0: None,
    };
    m.add_walls(&[w]).unwrap();
    m
}

fn planned(m: &Model, opt: &DsetOptions) -> Planned {
    plan_drawing_set(m, opt, &ctx()).unwrap()
}

/// Every mark of the sheets of a planned set.
fn marks(m: &mut Model, p: &Planned) -> Vec<(i64, Vec<(Option<usize>, Mark)>)> {
    let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;
    ids.into_iter().map(|id| (id, compose_sheet(m, id, &ctx()).unwrap().drawing.marks)).collect()
}

/// Corner points of the filled arrow halves beside the titles; the title block has none there.
fn arrows(marks: &[(Option<usize>, Mark)]) -> Vec<Vec<[f64; 2]>> {
    let fill = |m: &Mark| match m {
        Mark::Fill { rings, layer, .. } if *layer == TITLES => Some(rings[0].clone()),
        _ => None,
    };
    marks.iter().filter(|(v, _)| v.is_some()).filter_map(|(_, m)| fill(m)).collect()
}

#[test]
fn no_country_draws_the_same_set_as_before_and_after_one() {
    let mut m = tall();
    // the sheets exist already, so a later plan differs only by what the country asks
    let first = planned(&m, &iso());
    marks(&mut m, &first);
    let before = planned(&m, &iso());
    let drawn = marks(&mut m, &before);
    assert!(drawn.iter().any(|(_, k)| !arrows(k).is_empty()), "every plan sheet has its north arrow");
    // a tall building without a country draws its elevations coarser than its plans
    assert_eq!(before.plan_scale, 100.0);
    assert!(before.view_scale > 200.0, "{}", before.view_scale);
    m.set_project_country("ie").unwrap();
    assert!(planned(&m, &iso()) != before || marks(&mut m, &before) != drawn);
    m.set_project_country("").unwrap();
    let after = planned(&m, &iso());
    assert_eq!(after, before);
    assert_eq!(marks(&mut m, &after), drawn);
}

#[test]
fn a_country_limit_takes_a_larger_paper_instead_of_a_coarser_scale() {
    let mut m = tall();
    let small = planned(&m, &iso()).paper;
    m.set_project_country("ie").unwrap();
    let p = planned(&m, &iso());
    assert_eq!((p.plan_scale, p.view_scale), (100.0, 200.0));
    assert_ne!(p.paper, small);
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;
    let rep = check_set(&m, &ids, &ctx()).unwrap();
    assert!(rep.outside.is_empty() && rep.overlaps.is_empty(), "{:?} {:?}", rep.outside, rep.overlaps);
}

#[test]
fn undo_of_the_choice_takes_the_limit_away() {
    let mut m = tall();
    let before = planned(&m, &iso());
    m.set_project_country("ie").unwrap();
    assert_eq!(planned(&m, &iso()).view_scale, 200.0);
    m.undo().unwrap();
    assert_eq!(planned(&m, &iso()), before);
}

#[test]
fn a_limit_for_some_buildings_only_is_not_taken_for_all() {
    let mut m = tall();
    let before = planned(&m, &iso());
    m.set_project_country("nl").unwrap();
    assert_eq!(planned(&m, &iso()).view_scale, before.view_scale);
}

#[test]
fn a_scale_named_by_the_user_wins_over_the_country() {
    let (mut m, _) = building(2).unwrap();
    m.set_project_country("ie").unwrap();
    let p = planned(&m, &DsetOptions { scale: Some(400.0), ..iso() });
    assert_eq!((p.plan_scale, p.view_scale), (400.0, 400.0));
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
}

#[test]
fn a_set_that_fits_no_paper_within_the_limit_says_so() {
    let mut m = tall();
    m.set_project_country("ie").unwrap();
    let p = planned(&m, &DsetOptions { paper: Some("A4".into()), ..iso() });
    assert!(p.warnings.contains(&"coarser than 1:200".to_string()), "{:?}", p.warnings);
}

#[test]
fn plans_show_true_north_where_the_country_asks() {
    for (country, deg, want) in [("ie", 0.0, 1), ("ie", 90.0, 1), ("jp", 30.0, 1), ("fr", 0.0, 1)] {
        let (mut m, made) = building(2).unwrap();
        m.set_project_country(country).unwrap();
        let mut site = m.site().unwrap();
        site.north_deg = deg;
        m.set_site(&site).unwrap();
        let p = planned(&m, &iso());
        let plans = p.plan.sheets.iter().filter(|s| s.key.starts_with("plan:")).count();
        assert!(plans > 0 && plans <= made.levels.len());
        let drawn = marks(&mut m, &p);
        let found: Vec<_> = drawn.iter().flat_map(|(_, k)| arrows(k)).collect();
        assert_eq!(found.len(), plans * want, "{country}");
        for f in found {
            // from the middle of the circle to the tip: counter-clockwise from the top
            let (dx, dy) = (f[0][0] - f[2][0], f[0][1] - f[2][1]);
            let (s, c) = f64::to_radians(deg).sin_cos();
            assert!((dx + 5.0 * s).abs() < 1e-3 && (dy - 5.0 * c).abs() < 1e-3, "{country} {deg}");
        }
        let ids: Vec<i64> = drawn.iter().map(|x| x.0).collect();
        let rep = check_set(&m, &ids, &ctx()).unwrap();
        assert!(rep.outside.is_empty() && rep.overlaps.is_empty(), "{:?} {:?}", rep.outside, rep.overlaps);
    }
}

#[test]
fn a_us_project_gets_ansi_sheets_and_the_architects_scales() {
    let (mut m, _) = building(2).unwrap();
    m.set_project_country("us").unwrap();
    let p = planned(&m, &iso());
    assert!([48.0, 96.0, 192.0, 384.0].contains(&p.plan_scale), "{}", p.plan_scale);
    assert!(p.paper.starts_with("ANSI"), "{}", p.paper);
    assert!(p.view_scale >= p.plan_scale);
    let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;
    let rep = check_set(&m, &ids, &ctx()).unwrap();
    assert!(rep.outside.is_empty() && rep.overlaps.is_empty(), "{:?} {:?}", rep.outside, rep.overlaps);
    // another country and none keep the metric series
    m.set_project_country("ie").unwrap();
    assert!(planned(&m, &iso()).paper.starts_with('A') && !planned(&m, &iso()).paper.starts_with("ANSI"));
}

#[test]
fn imperial_units_alone_take_the_us_series() {
    let (m, _) = building(2).unwrap();
    let c = Ctx { units: LengthUnits::Imperial, ..ctx() };
    let p = plan_drawing_set(&m, &iso(), &c).unwrap();
    assert!(p.paper.starts_with("ANSI"), "{}", p.paper);
}
