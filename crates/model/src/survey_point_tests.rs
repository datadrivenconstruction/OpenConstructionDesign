// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;

fn pt(at: (f64, f64, f64), real: (f64, f64, f64)) -> SurveyPoint {
    SurveyPoint { name: String::new(), at, real }
}

fn named() -> GeoEdit {
    GeoEdit { crs_name: Some("Site grid".into()), ..Default::default() }
}

fn near(a: (f64, f64, f64), b: (f64, f64, f64), eps: f64) {
    let d = (a.0 - b.0).abs().max((a.1 - b.1).abs()).max((a.2 - b.2).abs());
    assert!(d < eps, "{a:?} / {b:?}");
}

#[test]
fn one_point_with_a_north_angle() {
    let mut m = Model::open(":memory:").unwrap();
    let p = pt((12.0, -3.0, 1.5), (691_234.567, 5_334_987.654, 520.25));
    let e = GeoEdit { north_deg: Some(30.0), ..named() };
    let err = m.set_survey(std::slice::from_ref(&p), &e).unwrap();
    assert_eq!(err, SurveyError::default());
    let s = m.site().unwrap();
    assert_eq!(s.north_deg, 30.0);
    near(s.to_map(p.at), p.real, 1e-8);
    // true north is counter-clockwise from +y: with 90 degrees a step to -x goes north
    let west = SiteProps { north_deg: 90.0, ..Default::default() };
    near(west.to_map((-10.0, 0.0, 0.0)), (0.0, 10.0, 0.0), 1e-12);
}

#[test]
fn two_points_give_north_and_show_the_remaining_error() {
    let mut m = Model::open(":memory:").unwrap();
    let truth = SiteProps { north_deg: -17.25, base: (500_000.0, 4_649_776.0, 88.0), ..Default::default() };
    let (a, b) = ((5.0, 5.0, 0.0), (85.0, 45.0, 3.0));
    let exact = [pt(a, truth.to_map(a)), pt(b, truth.to_map(b))];
    let err = m.set_survey(&exact, &named()).unwrap();
    assert!(err.plan < 1e-6 && err.height.abs() < 1e-6, "{err:?}");
    let s = m.site().unwrap();
    assert!((s.north_deg + 17.25).abs() < 1e-8, "{}", s.north_deg);
    near(s.to_map((40.0, 20.0, 1.0)), truth.to_map((40.0, 20.0, 1.0)), 1e-6);

    // the second point measured 30 mm further along the line and 12 mm higher
    let (sn, cs) = (45.0f64 - 5.0).atan2(80.0).sin_cos();
    let far = (b.0 + 0.030 * cs, b.1 + 0.030 * sn, b.2 + 0.012);
    let off = [exact[0].clone(), pt(b, truth.to_map(far))];
    let err = m.set_survey(&off, &named()).unwrap();
    assert!((err.plan - 0.030).abs() < 1e-6 && (err.height - 0.012).abs() < 1e-6, "{err:?}");
    near(m.site().unwrap().to_map(a), exact[0].real, 1e-8);
    assert!(m.site().unwrap().fits_survey(&off), "a remaining error is no contradiction");
}

#[test]
fn coordinates_go_there_and_back_with_scale_and_large_numbers() {
    let s = SiteProps { north_deg: 123.4, base: (32_691_000.0, 5_335_000.0, 520.0), scale: 0.9996, ..Default::default() };
    for p in [(0.0, 0.0, 0.0), (123.456, -78.9, 12.3), (-900.0, 1500.0, -4.0)] {
        near(s.from_map(s.to_map(p)), p, 1e-6);
    }
    // the scale acts in plan and leaves heights alone
    let (a, b) = (s.to_map((0.0, 0.0, 0.0)), s.to_map((1000.0, 0.0, 10.0)));
    assert!(((b.0 - a.0).hypot(b.1 - a.1) - 999.6).abs() < 1e-6);
    assert_eq!(b.2 - a.2, 10.0);
}

#[test]
fn bad_points_are_refused_and_change_nothing() {
    let mut m = Model::open(":memory:").unwrap();
    let p = pt((0.0, 0.0, 0.0), (1000.0, 2000.0, 10.0));
    // no name of a system
    assert!(m.set_survey(std::slice::from_ref(&p), &GeoEdit::default()).is_err());
    // no points, points on one spot, not a number
    assert!(m.set_survey(&[], &named()).is_err());
    assert!(m.set_survey(&[p.clone(), pt((0.01, 0.0, 0.0), (1100.0, 2000.0, 10.0))], &named()).is_err());
    assert!(m.set_survey(&[p.clone(), pt((50.0, 0.0, 0.0), p.real)], &named()).is_err());
    assert!(m.set_survey(&[pt((f64::NAN, 0.0, 0.0), p.real)], &named()).is_err());
    assert_eq!(m.site().unwrap(), SiteProps::default());
    assert!(m.survey_points().unwrap().is_empty());
}

#[test]
fn points_and_site_are_one_undo_step() {
    let mut m = Model::open(":memory:").unwrap();
    let a = pt((0.0, 0.0, 0.0), (1000.0, 2000.0, 10.0));
    let b = pt((10.0, 0.0, 0.0), (1000.0, 2010.0, 10.0));
    m.set_survey(&[a.clone(), b.clone()], &named()).unwrap();
    let two = m.site().unwrap();
    m.set_survey(std::slice::from_ref(&a), &GeoEdit { north_deg: Some(5.0), ..Default::default() }).unwrap();
    assert_eq!(m.survey_points().unwrap(), [a.clone()]);
    m.undo().unwrap();
    assert_eq!((m.site().unwrap(), m.survey_points().unwrap()), (two.clone(), vec![a.clone(), b.clone()]));
    m.undo().unwrap();
    assert_eq!((m.site().unwrap(), m.survey_points().unwrap()), (SiteProps::default(), vec![]));
    m.set_survey(&[a, b], &named()).unwrap();
    assert_eq!(m.site().unwrap(), two);
    m.clear_survey().unwrap();
    assert_eq!((m.site().unwrap(), m.survey_points().unwrap().len()), (two, 0));
    m.undo().unwrap();
    assert_eq!(m.survey_points().unwrap().len(), 2);
}

#[test]
fn a_later_edit_of_the_site_is_noticed() {
    let mut m = Model::open(":memory:").unwrap();
    let one = [pt((0.0, 0.0, 0.0), (1000.0, 2000.0, 10.0))];
    let two = [one[0].clone(), pt((10.0, 0.0, 0.0), (1010.0, 2000.0, 10.0))];
    m.set_survey(&two, &named()).unwrap();
    m.edit_georef(&GeoEdit { north_deg: Some(1.0), ..Default::default() }).unwrap();
    assert!(!m.site().unwrap().fits_survey(&two));
    m.set_survey(&one, &named()).unwrap();
    assert!(m.site().unwrap().fits_survey(&one));
    m.edit_georef(&GeoEdit { height: Some(9.0), ..Default::default() }).unwrap();
    assert!(!m.site().unwrap().fits_survey(&one));
}

#[test]
fn a_file_without_the_table_gains_it_and_keeps_its_site() {
    let dir = std::env::temp_dir().join(format!("ddc_survey_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("old.ocd");
    let site = SiteProps { north_deg: 7.0, base: (100.0, 200.0, 3.0), crs_name: "Grid".into(), ..Default::default() };
    {
        let mut m = Model::open(p.to_str().unwrap()).unwrap();
        m.set_site(&site).unwrap();
        m.db.execute_batch("DROP TABLE survey_point").unwrap();
    }
    let mut m = Model::open(p.to_str().unwrap()).unwrap();
    assert_eq!(m.site().unwrap(), site);
    assert!(m.survey_points().unwrap().is_empty());
    m.set_survey(&[pt((0.0, 0.0, 0.0), (1.0, 2.0, 3.0))], &GeoEdit::default()).unwrap();
    assert_eq!(m.survey_points().unwrap().len(), 1);
    drop(m);
    std::fs::remove_dir_all(&dir).ok();
}
