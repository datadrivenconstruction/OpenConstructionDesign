// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The graphic standard of the project's country reaches every drawing of the set: a hierarchy of
//! line weights (cut, seen, thin), the weights of its own tradition, and the same weights in the
//! PDF and the CAD file. With `DDC_SHEETS_OUT` set, each set is also written there as a PDF.

use std::collections::BTreeSet;

use ddc_io::dxf::Entity;
use ddc_io::sheets::dset_fixture::typical_building;
use ddc_io::sheets::{export_sheets_pdf, plan_drawing_set, print_composed, Ctx, DsetOptions, LengthUnits, Mark};

/// Weights (hundredths of mm) of the view lines of every sheet, and of each sheet's DXF.
struct Set {
    sheets: Vec<(String, BTreeSet<i64>, BTreeSet<i32>)>,
    /// Every view line's weight, sorted: the same set of weights in other proportions differs.
    lines: Vec<i64>,
}

fn drawn(country: &str) -> Set {
    let text = |k: &str| k.to_string();
    let none = |_: &str| -> Option<ddc_io::sheets::Table> { None };
    let ctx = Ctx { units: LengthUnits::Metric, schedules: &none, index: None, paper: None, text: &text, refs: None };
    let (mut m, _) = typical_building(2).unwrap();
    if !country.is_empty() {
        m.set_project_country(country).unwrap();
    }
    // the ISO title block, as new projects get it; the country, when set, picks the graphic standard
    let opt = DsetOptions { standard: "iso".into(), ..Default::default() };
    let p = plan_drawing_set(&m, &opt, &ctx).unwrap();
    let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;
    if let Ok(dir) = std::env::var("DDC_SHEETS_OUT") {
        let name = if country.is_empty() { "none" } else { country };
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/std_{name}.pdf"), export_sheets_pdf(&m, &ids, &ctx).unwrap()).unwrap();
    }
    let (mut sheets, mut lines) = (vec![], vec![]);
    for id in ids {
        let c = print_composed(&m, id, &ctx).unwrap();
        let all: Vec<i64> = c
            .drawing
            .marks
            .iter()
            .filter_map(|(v, mk)| match mk {
                Mark::Line { weight, .. } if v.is_some() => Some((weight * 100.0).round() as i64),
                _ => None,
            })
            .collect();
        let w: BTreeSet<i64> = all.iter().copied().collect();
        lines.extend(all);
        let lw: BTreeSet<i32> = c
            .drawing
            .to_dxf()
            .blocks
            .iter()
            .flat_map(|b| b.entities.iter())
            .filter_map(|e| match e {
                Entity::Line(l) => l.common.lineweight,
                Entity::LwPolyline(l) => l.common.lineweight,
                _ => None,
            })
            .collect();
        sheets.push((m.sheet(id).unwrap().number, w, lw));
    }
    lines.sort_unstable();
    Set { sheets, lines }
}

#[test]
fn every_drawing_has_a_hierarchy_of_line_weights_in_its_pdf_and_cad_file() {
    for country in ["", "de", "us"] {
        let s = drawn(country);
        let mut views = 0;
        for (number, w, lw) in &s.sheets {
            if w.is_empty() {
                continue;
            }
            views += 1;
            let (lo, hi) = (*w.first().unwrap(), *w.last().unwrap());
            assert!(w.len() >= 3, "{country} {number}: only {w:?} line weights");
            assert!(hi as f64 >= 2.5 * lo as f64, "{country} {number}: heaviest {hi} and finest {lo} too close");
            assert!(lw.len() >= 3, "{country} {number}: CAD lineweights {lw:?}");
        }
        assert!(views > 0, "{country}: no view on any sheet");
    }
}

#[test]
fn the_country_picks_its_drafting_tradition() {
    let iso = drawn("").lines;
    let din = drawn("de").lines;
    let ncs = drawn("us").lines;
    assert_ne!(iso, din, "DIN 1356 draws with the ISO pens");
    assert_ne!(iso, ncs, "the US National CAD Standard draws with the ISO pens");
    // DIN 1356-1 line group for 1:100 sees edges at 0.35 mm
    let n35 = |v: &[i64]| v.iter().filter(|w| **w == 35).count();
    assert!(n35(&din) > n35(&iso), "DIN {} lines of 0.35 mm, ISO {}", n35(&din), n35(&iso));
}

fn ctx_parts() -> (impl Fn(&str) -> String, impl Fn(&str) -> Option<ddc_io::sheets::Table>) {
    (|k: &str| k.to_string(), |_: &str| -> Option<ddc_io::sheets::Table> { None })
}

#[test]
fn a_new_set_takes_the_title_block_of_the_country_and_iso_without_one() {
    let (text, none) = ctx_parts();
    let ctx = Ctx { units: LengthUnits::Metric, schedules: &none, index: None, paper: None, text: &text, refs: None };
    for (country, want) in [("", "iso"), ("de", "iso"), ("kz", "gost")] {
        let (mut m, _) = typical_building(1).unwrap();
        if !country.is_empty() {
            m.set_project_country(country).unwrap();
        }
        let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx).unwrap();
        let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;
        assert!(ids.iter().all(|id| m.sheet(*id).unwrap().standard == want), "{country}: not {want}");
    }
}

#[test]
fn hatching_is_grey_and_dashed_lines_reach_cad_as_linetypes() {
    let (text, none) = ctx_parts();
    let ctx = Ctx { units: LengthUnits::Metric, schedules: &none, index: None, paper: None, text: &text, refs: None };
    let (mut m, _) = typical_building(2).unwrap();
    let p = plan_drawing_set(&m, &DsetOptions::default(), &ctx).unwrap();
    let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;
    let (mut grey, mut typed, mut defined) = (0, 0, 0);
    for id in ids {
        let c = print_composed(&m, id, &ctx).unwrap();
        for it in c.drawing.to_pdf_sheet().items {
            if let ddc_io::pdf::Item::Polyline { rgb, layer, .. } = it {
                if ddc_io::sheets::LAYERS.get(layer) == Some(&"Hatch") {
                    assert!(rgb[0] > 100 && rgb[0] < 200 && rgb[0] == rgb[1] && rgb[1] == rgb[2], "hatch ink {rgb:?}");
                    grey += 1;
                }
            }
        }
        let doc = c.drawing.to_dxf();
        defined += doc.ltypes.iter().filter(|t| t.name.starts_with("OCD_") && t.pattern.len() >= 2).count();
        typed += doc
            .blocks
            .iter()
            .flat_map(|b| b.entities.iter())
            .filter(|e| matches!(e, Entity::Line(l) if l.common.linetype.as_deref().is_some_and(|n| doc.ltypes.iter().any(|t| t.name == n))))
            .count();
    }
    assert!(grey > 0, "no hatching on the set");
    assert!(defined > 0 && typed > 0, "dashed lines left as segments: {defined} linetypes, {typed} lines");
}
