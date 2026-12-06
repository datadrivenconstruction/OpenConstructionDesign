// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Own pen sets: the weights of a chosen set reach the composed sheet, its PDF and its DXF; a
//! bad table is refused in words; the set survives a save and reopen and a template round trip.

use ddc_model::{Model, PENS_FIELD};

use super::dset_fixture::building;
use super::set::{compose_sheet, export_sheets_pdf, Ctx};
use super::table::Table;
use super::*;
use crate::pdf::import::PdfFile;

fn no_tables(_: &str) -> Option<Table> {
    None
}

fn words(k: &str) -> String {
    match k {
        "sheets.paper.warn_pens" => "pen set {title} is gone".into(),
        _ => k.to_string(),
    }
}

fn ctx() -> Ctx<'static> {
    Ctx { units: LengthUnits::Metric, schedules: &no_tables, index: None, paper: None, text: &words, refs: None }
}

/// ISO rows with every cut line 1.4 mm, a weight no built-in profile has.
fn heavy() -> PenSet {
    let mut p = PenSet::from_profile("Heavy", "iso").unwrap();
    for r in &mut p.rows {
        r.w.cut = 1.4;
    }
    p
}

/// A two-floor building with its drawing set drawn with `pens`.
fn drawn(pens: &str, set: Option<&PenSet>) -> (Model, Vec<i64>) {
    let (mut m, _) = building(2).unwrap();
    if let Some(p) = set {
        put_pen_set(&mut m, p).unwrap();
    }
    let opt = DsetOptions { standard: "iso".into(), pens: pens.into(), ..Default::default() };
    let p = plan_drawing_set(&m, &opt, &ctx()).unwrap();
    let ids = m.apply_drawing_set(&p.plan).unwrap().sheets;
    (m, ids)
}

fn cut_weights(m: &Model, ids: &[i64]) -> Vec<f64> {
    let mut out = vec![];
    for &id in ids {
        for (_, mk) in compose_sheet(m, id, &ctx()).unwrap().drawing.marks {
            if let Mark::Line { weight, layer, .. } = mk {
                if layer == CUT {
                    out.push(weight);
                }
            }
        }
    }
    out
}

fn near(v: &[f64], w: f64) -> bool {
    v.iter().any(|x| (x - w).abs() < 1e-3)
}

/// DXF lineweight (code 370) values of a sheet, hundredths of mm.
fn dxf_weights(m: &Model, id: i64) -> Vec<i32> {
    let s = crate::dxf::write_string(&compose_sheet(m, id, &ctx()).unwrap().drawing.to_dxf());
    let lines: Vec<&str> = s.lines().map(str::trim).collect();
    lines.chunks(2).filter(|p| p.len() == 2 && p[0] == "370").filter_map(|p| p[1].parse().ok()).collect()
}

#[test]
fn custom_weights_reach_the_composed_sheet_pdf_and_dxf() {
    let (m, ids) = drawn("Heavy", Some(&heavy()));
    assert!(ids.iter().all(|id| m.sheet(*id).unwrap().fields.get(PENS_FIELD).map(String::as_str) == Some("Heavy")));
    let w = cut_weights(&m, &ids);
    assert!(near(&w, 1.4), "cut weights of the own set: {w:?}");
    let pdf = PdfFile::parse(&export_sheets_pdf(&m, &ids, &ctx()).unwrap()).unwrap();
    let widths: Vec<f64> = (0..pdf.page_count())
        .flat_map(|i| pdf.page(i).unwrap().shapes.into_iter().filter(|s| s.stroke).map(|s| s.width_mm))
        .collect();
    assert!(near(&widths, 1.4), "PDF widths: {widths:?}");
    assert!(ids.iter().any(|id| dxf_weights(&m, *id).contains(&140)), "DXF lineweight 140");
    // the control: the title block's own weights never draw 1.4 mm
    let (m0, ids0) = drawn("", None);
    let w0 = cut_weights(&m0, &ids0);
    assert!(!w0.is_empty() && !near(&w0, 1.4), "{w0:?}");
    assert!(ids0.iter().all(|id| !dxf_weights(&m0, *id).contains(&140)));
}

#[test]
fn a_deleted_set_frees_its_sheets_and_a_missing_one_warns() {
    let (mut m, ids) = drawn("Heavy", Some(&heavy()));
    delete_pen_set(&mut m, "Heavy").unwrap();
    assert!(ids.iter().all(|id| !m.sheet(*id).unwrap().fields.contains_key(PENS_FIELD)));
    assert!(!near(&cut_weights(&m, &ids), 1.4));
    // one undo brings the set and its sheets back
    m.undo().unwrap();
    assert_eq!(pen_set(&m, "Heavy").unwrap(), Some(heavy()));
    assert!(near(&cut_weights(&m, &ids), 1.4));
    // a sheet naming a set the project lacks draws its title block's weights and says so
    for &id in &ids {
        let mut d = m.sheet(id).unwrap();
        d.fields.insert(PENS_FIELD.into(), "Gone".into());
        m.update_sheet(id, &d).unwrap();
    }
    assert!(!near(&cut_weights(&m, &ids), 1.4));
    let c = compose_sheet(&m, ids[0], &ctx()).unwrap();
    assert!(c.warnings.iter().any(|w| w == "pen set Gone is gone"), "{:?}", c.warnings);
}

#[test]
fn an_invalid_table_is_refused_in_words() {
    let (mut m, _) = building(1).unwrap();
    let mut p = heavy();
    p.name = "iso".into();
    p.rows[0].w.cut = 7.0;
    p.rows[1].max = Some(10.0);
    let last = p.rows.len() - 1;
    p.rows[last].max = Some(5000.0);
    let issues = validate_pen_set(&p, &[]);
    let keys: Vec<&str> = issues.iter().map(PenIssue::key).collect();
    for k in ["pens.err.name_builtin", "pens.err.weight", "pens.err.order", "pens.err.last_closed"] {
        assert!(keys.contains(&k), "{k} in {keys:?}");
    }
    let e = save_pen_set(&mut m, None, &p).unwrap_err().0;
    for part in ["name: 'iso' is a built-in profile", "row 1, cut: 7 mm; allowed 0.05..5 mm", "last row, max: 1:5000"] {
        assert!(e.contains(part), "{part} in {e}");
    }
    assert!(pen_sets(&m).unwrap().is_empty(), "nothing saved");
    // a name taken by another set and an empty table
    put_pen_set(&mut m, &heavy()).unwrap();
    let mut q = heavy();
    q.name = " heavy ".into();
    q.rows.clear();
    let e = save_pen_set(&mut m, None, &q).unwrap_err().0;
    assert!(e.contains("'heavy' is already a pen set") && e.contains("rows: none"), "{e}");
    // a sheet may not name a set the project does not have
    let e = check_pens_name(&m, "Nope", None).unwrap_err().0;
    assert!(e.contains("pens: 'Nope'") && e.contains("Heavy"), "{e}");
}

#[test]
fn a_saved_set_survives_save_and_reopen() {
    let (mut m, _) = building(1).unwrap();
    let p = save_pen_set(&mut m, None, &heavy()).unwrap();
    let f = std::env::temp_dir().join(format!("pens_reopen_{}.ddc", std::process::id()));
    let _ = std::fs::remove_file(&f);
    m.snapshot_to(&f).unwrap();
    let back = Model::open(f.to_str().unwrap()).unwrap();
    let got = pen_set(&back, "Heavy").unwrap();
    drop(back);
    let _ = std::fs::remove_file(&f);
    assert_eq!(got, Some(p));
}

#[test]
fn a_template_round_trips_and_bad_files_are_named_in_words() {
    let p = heavy();
    let text = pen_set_template(&p);
    assert_eq!(pen_set_from_template(&text).unwrap(), p);
    assert_eq!(pen_set_from_template(&format!("\u{feff}{text}")).unwrap(), p);
    let cases = [
        ("[]", "format: missing"),
        (r#"{"format":"other","version":1}"#, "format: 'other'"),
        (r#"{"format":"ocd.pen_set","version":9}"#, "version: 9"),
        (r#"{"format":"ocd.pen_set","version":1,"name":"A","base":"iso","rows":[{"max":100}]}"#, "row 1, cut: missing"),
        ("not json", "file: not JSON"),
    ];
    for (t, want) in cases {
        let e = pen_set_from_template(t).unwrap_err().0;
        assert!(e.contains(want), "{want} in {e}");
    }
    let big = " ".repeat(PEN_TEMPLATE_MAX_BYTES + 1);
    assert!(pen_set_from_template(&big).unwrap_err().0.starts_with("file: "));
    // an import under a taken name gets a free one
    let (mut m, _) = building(1).unwrap();
    put_pen_set(&mut m, &p).unwrap();
    assert_eq!(import_pen_set(&mut m, &text).unwrap().name, "Heavy (2)");
}

#[test]
fn a_rename_moves_its_sheets_and_one_undo_takes_it_back() {
    let (mut m, ids) = drawn("Heavy", Some(&heavy()));
    let mut p = heavy();
    p.name = "Bold".into();
    save_pen_set(&mut m, Some("Heavy"), &p).unwrap();
    let on = |m: &Model, n: &str| ids.iter().all(|id| m.sheet(*id).unwrap().fields.get(PENS_FIELD).map(String::as_str) == Some(n));
    assert!(on(&m, "Bold"));
    assert_eq!(pen_sets(&m).unwrap().into_iter().map(|p| p.name).collect::<Vec<_>>(), ["Bold"]);
    m.undo().unwrap();
    assert!(on(&m, "Heavy"));
    assert_eq!(pen_set(&m, "Heavy").unwrap(), Some(heavy()));
    // saving the same set again records nothing: the next undo takes the drawing set away
    save_pen_set(&mut m, Some("Heavy"), &heavy()).unwrap();
    m.undo().unwrap();
    assert!(m.drawing_set_sheets().unwrap().is_empty());
    assert_eq!(pen_set(&m, "Heavy").unwrap(), Some(heavy()));
}

/// Where the viewports of the plan sheets sit when the set is laid out with `pens`; the scale and
/// the paper are fixed, so only the measured label and text widths can move them.
fn plan_centers(pens: &str, set: Option<&PenSet>) -> Vec<(f64, f64)> {
    let (mut m, _) = building(2).unwrap();
    if let Some(p) = set {
        put_pen_set(&mut m, p).unwrap();
    }
    let opt = DsetOptions {
        standard: "iso".into(),
        pens: pens.into(),
        scale: Some(100.0),
        paper: Some("A1".into()),
        ..Default::default()
    };
    let plan = plan_drawing_set(&m, &opt, &ctx()).unwrap().plan;
    plan.sheets.iter().filter(|s| s.key.starts_with("plan:")).flat_map(|s| s.viewports.iter().map(|v| v.center)).collect()
}

/// The layout measures the chosen set's text heights, not the stamp's: a set with the stamp's own
/// rows lays the sheets out as the stamp does, a set with huge texts moves the views.
#[test]
fn the_layout_measures_with_the_chosen_pen_set() {
    let own = plan_centers("", None);
    assert!(!own.is_empty());
    let same = PenSet::from_profile("Same", "iso").unwrap();
    assert_eq!(plan_centers("Same", Some(&same)), own, "a set with the stamp's rows changes the layout");
    let mut big = PenSet::from_profile("Big", "iso").unwrap();
    for r in &mut big.rows {
        r.w.tag = 20.0;
        r.w.dim_text = 20.0;
    }
    assert_ne!(plan_centers("Big", Some(&big)), own, "the layout kept the stamp's text widths");
}
