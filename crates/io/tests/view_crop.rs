// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A plan view's crop region on its sheets and prints: the sheet draws only what is inside it,
//! a viewport's own crop and the view's meet in the part they share, clearing it gives the sheet back.

use ddc_io::sheets::dset_fixture::building;
use ddc_io::sheets::{effective_crop, plan_drawing_set, print_composed, Ctx, DsetOptions, LengthUnits};
use ddc_model::{Model, ViewKey, ViewRef};

fn ctx_text(k: &str) -> String {
    k.to_string()
}

/// Sorted drawn items of every sheet, hashed, and their number.
fn fingerprint(m: &Model) -> (u64, usize) {
    let none = |_: &str| -> Option<ddc_io::sheets::Table> { None };
    let ctx = Ctx { units: LengthUnits::Metric, schedules: &none, index: None, paper: None, text: &ctx_text, refs: None };
    let mut items = vec![];
    for (id, def) in m.sheets().unwrap() {
        let c = print_composed(m, id, &ctx).unwrap();
        let svg = ddc_io::svg::write(&c.drawing.to_pdf_sheet(), &ddc_io::svg::Options::default()).unwrap();
        for l in svg.lines().map(str::trim) {
            if l.starts_with("<path") || l.starts_with("<polyline") || l.starts_with("<line") || l.starts_with("<text") {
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
fn a_plan_crop_region_cuts_its_sheet_and_meets_a_viewport_crop() {
    let (mut m, made) = building(1).unwrap();
    let l = made.levels[0];
    let none = |_: &str| -> Option<ddc_io::sheets::Table> { None };
    let ctx = Ctx { units: LengthUnits::Metric, schedules: &none, index: None, paper: None, text: &ctx_text, refs: None };
    let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx).unwrap();
    m.apply_drawing_set(&p.plan).unwrap();
    let whole = fingerprint(&m);

    m.set_view_crop(ViewKey::Plan(l), Some([0.0, 0.0, 6.0, 6.0])).unwrap();
    let cropped = fingerprint(&m);
    assert_ne!(whole.0, cropped.0, "the plan sheet follows the view's crop region");
    assert!(cropped.1 < whole.1, "a sixth of the plan draws fewer lines: {whole:?} {cropped:?}");

    let (_, mut vp) = m
        .sheets()
        .unwrap()
        .into_iter()
        .flat_map(|(id, _)| m.viewports(id).unwrap())
        .find(|(_, v)| matches!(v.view, ViewRef::Plan { level, .. } if level == l))
        .expect("a plan viewport of the level");
    assert_eq!(effective_crop(&m, &vp).unwrap(), Some([0.0, 0.0, 6.0, 6.0]), "the view's crop when the viewport has none");
    vp.crop = Some([3.0, -1.0, 9.0, 4.0]);
    assert_eq!(effective_crop(&m, &vp).unwrap(), Some([3.0, 0.0, 6.0, 4.0]), "both: the part they share");
    vp.crop = Some([20.0, 20.0, 25.0, 25.0]);
    assert_eq!(effective_crop(&m, &vp).unwrap(), vp.crop, "no overlap: the viewport's own");

    m.set_view_crop(ViewKey::Plan(l), None).unwrap();
    assert_eq!(fingerprint(&m), whole, "cleared, the sheet is whole again");
}
