// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! MEP on the sheets of a drawing set: a duct and an exhaust grille with its connector are drawn
//! on the plan sheet, each category moves the sheet's fingerprint, and hiding a category in the
//! plan view takes exactly its lines off the sheet.

use ddc_geom::mep::{Domain, Section, Shape};
use ddc_io::sheets::dset_fixture::building;
use ddc_io::sheets::{plan_drawing_set, print_composed, Ctx, DsetOptions, LengthUnits};
use ddc_model::{CompSpec, Model, RunSpec, SystemKind, ViewKey};

/// FNV-1a of every drawn item of every sheet, sorted, and the number of items.
fn fingerprint(m: &Model) -> (u64, usize) {
    let none = |_: &str| -> Option<ddc_io::sheets::Table> { None };
    let text = |k: &str| k.to_string();
    let ctx = Ctx { units: LengthUnits::Metric, schedules: &none, index: None, paper: None, text: &text, refs: None };
    let mut items = vec![];
    for (id, def) in m.sheets().unwrap() {
        let c = print_composed(m, id, &ctx).unwrap();
        let svg = ddc_io::svg::write(&c.drawing.to_pdf_sheet(), &ddc_io::svg::Options::default()).unwrap();
        for l in svg.lines().map(str::trim) {
            if l.starts_with("<path") || l.starts_with("<polyline") || l.starts_with("<line") {
                items.push(format!("{} {l}", def.number));
            }
        }
    }
    items.sort();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in items.join("\n").bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    (h, items.len())
}

#[test]
fn the_plan_sheet_draws_runs_fixtures_and_connectors_and_each_hides_with_its_category() {
    let (mut m, made) = building(1).unwrap();
    let l = made.levels[0];
    let sys = m.add_mep_system("Exhaust air", SystemKind::ExhaustAir).unwrap();
    let s = Section::new(Domain::Duct, Shape::Rect { w: 0.4, h: 0.2 });
    m.add_mep_run(&RunSpec::new(sys, l, s, vec![(2.0, 2.0, 2.6), (8.0, 2.0, 2.6), (8.0, 5.0, 2.6)])).unwrap();
    let f = m.load_library_family("Exhaust Grille").unwrap();
    let t = m.comp_type_id(f, "200x200").unwrap().unwrap();
    let mut c = CompSpec::at(l, t, 12.0, 4.0);
    c.at.2 = 2.0;
    m.add_component(&c).unwrap();
    let none = |_: &str| -> Option<ddc_io::sheets::Table> { None };
    let text = |k: &str| k.to_string();
    let ctx = Ctx { units: LengthUnits::Metric, schedules: &none, index: None, paper: None, text: &text, refs: None };
    let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx).unwrap();
    m.apply_drawing_set(&p.plan).unwrap();

    let all = fingerprint(&m);
    m.set_view_category_visible(ViewKey::Plan(l), "mep_run", false).unwrap();
    let no_runs = fingerprint(&m);
    m.set_view_category_visible(ViewKey::Plan(l), "comp", false).unwrap();
    let neither = fingerprint(&m);
    assert_ne!(all.0, no_runs.0, "the duct is on the plan sheet");
    assert!(all.1 > no_runs.1, "the duct's lines leave with its category: {all:?} {no_runs:?}");
    assert_ne!(no_runs.0, neither.0, "the grille and its connector mark are on the plan sheet");
    assert!(no_runs.1 > neither.1, "{no_runs:?} {neither:?}");

    m.set_view_category_visible(ViewKey::Plan(l), "mep_run", true).unwrap();
    m.set_view_category_visible(ViewKey::Plan(l), "comp", true).unwrap();
    assert_eq!(fingerprint(&m), all, "shown again, the sheets are as they were");
}
