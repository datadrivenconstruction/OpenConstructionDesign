// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use ddc_model::{SectionSpec, ViewKind, ViewportDef};

use super::*;
use crate::sheets::dset::{plan_drawing_set, DsetOptions, Region};
use crate::sheets::dset_fixture::building;
use crate::sheets::set::compose_sheet;
use crate::sheets::table::Table;
use crate::sheets::LengthUnits;

fn words(k: &str) -> String {
    match k {
        "dset.part.title" => "{name} {n} of {total}".into(),
        "dset.part.match" => "Match line {ref}".into(),
        "dset.note.parts" => "{view} {scale} in {n}".into(),
        _ => k.to_string(),
    }
}

fn no_tables(_: &str) -> Option<Table> {
    None
}

fn ctx() -> Ctx<'static> {
    Ctx { units: LengthUnits::Metric, schedules: &no_tables, index: None, paper: None, text: &words, refs: None }
}

/// A building of 18 x 12 m asked for at 1:50 on A3, where no plan of it fits whole.
fn set() -> (Model, Vec<String>, Vec<i64>) {
    let (mut m, _) = building(2).unwrap();
    let opt = DsetOptions { standard: "iso".into(), paper: Some("A3".into()), scale: Some(50.0), schedules: false, ..Default::default() };
    let p = plan_drawing_set(&m, &opt, &ctx()).unwrap();
    let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;
    (m, p.warnings, ids)
}

/// The viewports of the first plan's parts, with their sheets.
fn first_plan(m: &Model, ids: &[i64]) -> Vec<(i64, i64, ViewportDef)> {
    let all: Vec<_> = ids.iter().flat_map(|&s| m.viewports(s).unwrap().into_iter().map(move |(v, d)| (s, v, d))).collect();
    let view = all.iter().find(|v| matches!(v.2.view, ViewRef::Plan { .. })).unwrap().2.view;
    all.into_iter().filter(|v| v.2.view == view).collect()
}

fn texts(m: &Model, sheet: i64) -> Vec<String> {
    let c = compose_sheet(m, sheet, &ctx()).unwrap();
    let on = c.drawing.marks.into_iter();
    on.filter_map(|(v, k)| match k {
        Mark::Text { s, .. } if v.is_some() => Some(s),
        _ => None,
    })
    .collect()
}

#[test]
fn a_plan_too_large_for_its_sheet_is_drawn_in_parts_of_one_scale() {
    let (m, notes, ids) = set();
    let on = first_plan(&m, &ids);
    assert!(on.len() > 1, "the plan is not in parts");
    assert!(on.iter().all(|v| (v.2.scale - 50.0).abs() < 1e-9 && v.2.center == on[0].2.center), "one scale, one place on the sheet");
    assert!(!notes.iter().any(|n| n == "dset.warn.too_big"), "{notes:?}");
    assert!(notes.iter().any(|n| n.contains("1:50 in")), "{notes:?}");
    // sections and elevations keep the scale as well
    for &s in &ids {
        assert!(m.viewports(s).unwrap().iter().all(|v| (v.1.scale - 50.0).abs() < 1e-9));
    }
}

#[test]
fn nothing_of_a_part_runs_off_the_sheet() {
    let (m, _, ids) = set();
    let f = Region::of("iso", "A3").unwrap().frame;
    for (s, ..) in first_plan(&m, &ids) {
        let c = compose_sheet(&m, s, &ctx()).unwrap();
        for (_, k) in c.drawing.marks.iter().filter(|x| x.0.is_some()) {
            let b = mark_box(k);
            assert!(b[0] >= f[0] - 1e-6 && b[1] >= f[1] - 1e-6 && b[2] <= f[2] + 1e-6 && b[3] <= f[3] + 1e-6, "{k:?} is off the frame {f:?}");
        }
    }
}

#[test]
fn each_room_is_named_once_and_each_part_names_its_neighbour() {
    let (m, _, ids) = set();
    let on = first_plan(&m, &ids);
    let shown: Vec<Vec<String>> = on.iter().map(|v| texts(&m, v.0)).collect();
    for r in ["101", "102", "103", "104", "105", "106"] {
        let n = shown.iter().flatten().filter(|s| s.split(' ').any(|w| w == r)).count();
        assert_eq!(n, 1, "room {r} is named {n} times");
    }
    for (k, v) in on.iter().enumerate() {
        let own = m.sheet(v.0).unwrap().number;
        let to: Vec<&String> = shown[k].iter().filter(|s| s.starts_with("Match line ")).collect();
        assert!(!to.is_empty(), "part {} has no match line", k + 1);
        for t in to {
            let other = on.iter().any(|o| o.0 != v.0 && t.ends_with(&m.sheet(o.0).unwrap().number));
            assert!(other && !t.ends_with(&format!("/{own}")), "{t} on sheet {own}");
        }
    }
}

#[test]
fn a_renumbered_sheet_changes_the_match_label() {
    let (mut m, _, ids) = set();
    let on = first_plan(&m, &ids);
    let mut s = m.sheet(on[1].0).unwrap();
    s.number = "Z-77".into();
    m.update_sheet(on[1].0, &s).unwrap();
    assert!(texts(&m, on[0].0).iter().any(|t| t.starts_with("Match line ") && t.ends_with("Z-77")));
}

#[test]
fn a_view_that_fits_is_left_whole() {
    let (mut m, _) = building(2).unwrap();
    let opt = DsetOptions { standard: "iso".into(), ..Default::default() };
    let p = plan_drawing_set(&m, &opt, &ctx()).unwrap();
    assert!(!p.warnings.iter().any(|n| n.contains(" in ")), "{:?}", p.warnings);
    m.apply_drawing_set(&p.plan).unwrap();
    assert!(placed(&m).unwrap().is_empty());
}

#[test]
fn an_elevation_is_marked_on_one_part_and_a_section_on_all_it_cuts() {
    let part = |own: [f64; 4], next: [Option<usize>; 4]| Part { own, crop: own, next };
    let (w, e) = (part([0.0, 0.0, 10.0, 8.0], [None, None, Some(1), None]), part([10.0, 0.0, 20.0, 8.0], [Some(0), None, None, None]));
    let v = |kind| SectionSpec { kind, name: "1".into(), a: (0.0, -3.0), b: (18.0, -3.0), depth: 0.0, far_clip: false, steps: vec![] };
    let on = |s: &SectionSpec| [w, e].map(|p| super::super::output::on_part(s, &p));
    assert_eq!(on(&v(ViewKind::Elevation)), [true, false]);
    assert_eq!(on(&v(ViewKind::Section)), [true, true]);
}

#[test]
fn a_stepped_section_shows_its_jogs_on_the_plan() {
    let (mut m, made) = building(1).unwrap();
    let s = SectionSpec { kind: ViewKind::Section, name: "J".into(), a: (-1.0, 3.0), b: (19.0, 3.0), depth: 5.0, far_clip: true, steps: vec![(8.0, 4.0)] };
    m.add_view_def(&s).unwrap();
    let sheet = m
        .add_sheet(&ddc_model::SheetDef { number: "1".into(), name: "P".into(), paper: "A1".into(), landscape: true, standard: "iso".into(), fields: Default::default() })
        .unwrap();
    let v = ViewportDef { sheet, view: ddc_model::ViewRef::Plan { level: made.levels[0], cut: 1.2 }, scale: 100.0, center: (300.0, 300.0), crop: None, title: "P".into() };
    m.add_viewport(&v).unwrap();
    let dr = compose_sheet(&m, sheet, &ctx()).unwrap().drawing;
    let (sc, mc, k) = dr.transforms[0];
    let at = |p: (f64, f64)| [sc[0] + (p.0 - mc[0]) / k, sc[1] + (p.1 - mc[1]) / k];
    for c in [at((7.0, 3.0)), at((7.0, 7.0))] {
        let corner = dr.marks.iter().any(|(_, x)| match x {
            Mark::Line { pts, closed: false, layer, .. } if *layer == TAGS && pts.len() == 3 => (pts[1][0] - c[0]).hypot(pts[1][1] - c[1]) < 1e-6,
            _ => false,
        });
        assert!(corner, "no corner at {c:?}");
    }
}
