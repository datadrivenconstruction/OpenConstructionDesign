// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Own title blocks: cells with project values and revision rows on the composed sheet,
//! refusals in words, the project file and the template file.

use super::*;
use ddc_model::{Model, Revision, SheetDef};
use rusqlite::types::Value as Sql;

fn key_text(k: &str) -> String {
    k.to_string()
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
        text: &key_text,
        refs: None,
    }
}

fn project(m: &mut Model, pairs: &[(&str, &str)]) {
    for (k, v) in pairs {
        m.set_prop("project_info", 0, k, Some((Sql::Text((*v).into()), "")))
            .unwrap();
    }
}

fn cell(x: f64, y: f64, w: f64, h: f64, label: &str, source: CellSource) -> TplCell {
    TplCell::new(x, y, w, h, label, source)
}

fn field(f: &str) -> CellSource {
    CellSource::Field(f.into())
}

/// An office stamp 180 × 30 mm: project, client, a fixed line and revision rows.
fn office() -> StampTemplate {
    StampTemplate {
        name: "North".into(),
        w: 180.0,
        h: 30.0,
        cells: vec![
            cell(
                0.0,
                20.0,
                120.0,
                10.0,
                "sheets.stamp_tpl.cap.project",
                field("name"),
            ),
            cell(120.0, 20.0, 60.0, 10.0, "Client", field("client")),
            cell(0.0, 0.0, 100.0, 20.0, "", CellSource::Revisions(2)),
            cell(
                100.0,
                10.0,
                80.0,
                10.0,
                "",
                CellSource::Text("OFFICE NORTH".into()),
            ),
            cell(100.0, 0.0, 80.0, 10.0, "Date", field("date")),
        ],
    }
}

fn select_all(t: StampTemplate) -> StampEdit {
    StampEdit {
        name: t.name.clone(),
        template: Some(t),
        select: Some(SheetScope::All),
        ..Default::default()
    }
}

fn texts(m: &Model, id: i64) -> Vec<([f64; 2], String)> {
    compose_sheet(m, id, &ctx())
        .unwrap()
        .drawing
        .marks
        .into_iter()
        .filter_map(|(_, x)| match x {
            Mark::Text { pos, s, .. } => Some((pos, s)),
            _ => None,
        })
        .collect()
}

#[test]
fn own_stamp_cells_show_project_values_on_the_composed_sheet() {
    let mut m = Model::open(":memory:").unwrap();
    let long = "Q".repeat(300);
    project(&mut m, &[("name", "Riverside Library"), ("client", &long)]);
    let a = m
        .add_sheet(&SheetDef::new("A-101", "Ground floor"))
        .unwrap();
    let profile = texts(&m, a);
    assert!(
        profile.iter().any(|t| t.1 == "Legal owner"),
        "the profile's stamp before"
    );
    apply_stamp_edit(&mut m, &select_all(office())).unwrap();
    let t = texts(&m, a);
    let at = |s: &str| t.iter().find(|x| x.1 == s).map(|x| x.0);
    // A3 landscape, ISO frame right 10 mm: the stamp starts 180 mm left of x = 410
    let p = at("Riverside Library").expect("the project name in its cell");
    assert!(p[0] > 230.0 && p[1] > 30.0 && p[1] < 40.0, "{p:?}");
    assert!(
        at("Project").is_some(),
        "a catalog caption in the document language"
    );
    assert!(at("Client").is_some() && at("OFFICE NORTH").is_some());
    assert!(
        t.iter().all(|x| x.1 != "Legal owner"),
        "the profile's cells are gone"
    );
    let cut = t
        .iter()
        .find(|x| x.1.starts_with("QQQ"))
        .expect("the long client");
    assert!(
        cut.1.ends_with('\u{2026}') && cut.1.chars().count() < 300,
        "fitted like any stamp value"
    );
}

#[test]
fn revision_rows_fill_from_the_issue_history() {
    let mut m = Model::open(":memory:").unwrap();
    let a = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
    let rev = |mark: &str, date: &str| Revision {
        mark: mark.into(),
        date: date.into(),
        description: format!("Issue {mark}"),
        author: "KL".into(),
    };
    m.set_revisions(
        a,
        &[
            rev("A", "2026-01-10"),
            rev("B", "2026-02-10"),
            rev("C", "2026-03-10"),
        ],
    )
    .unwrap();
    apply_stamp_edit(&mut m, &select_all(office())).unwrap();
    let t = texts(&m, a);
    let y = |s: &str| t.iter().find(|x| x.1 == s).map(|x| x.0[1]);
    let (b, c) = (
        y("Issue B").expect("B shown"),
        y("Issue C").expect("C shown"),
    );
    assert!(c > b, "the newest revision is the top row");
    assert!(y("Issue A").is_none(), "two rows: the oldest is left out");
    assert!(y("Rev.").is_some(), "header row");
    assert!(
        y("2026-03-10").is_some(),
        "the date cell takes the latest revision"
    );
    assert!(
        t.iter().all(|x| x.1 != "sheets.paper.rev_mark"),
        "no second revision table above a stamp that shows the rows"
    );
}

#[test]
fn overlapping_or_outside_cells_are_refused_in_words() {
    let mut t = office();
    t.cells
        .push(cell(170.0, 0.0, 20.0, 10.0, "Stamp", CellSource::None));
    t.cells
        .push(cell(10.0, 25.0, 30.0, 4.0, "", field("colour")));
    let words: Vec<String> = t.check().iter().map(ToString::to_string).collect();
    let all = words.join("\n");
    assert!(
        all.contains("Cell 6 \"Stamp\": runs from 170 to 190 mm across, allowed 0 to 180 mm"),
        "{all}"
    );
    assert!(
        all.contains("Cell 6 \"Stamp\": overlaps cell 5 by 10 × 10 mm"),
        "{all}"
    );
    assert!(
        all.contains("Cell 7: value \"colour\" is unknown; allowed: name, number"),
        "{all}"
    );
    assert!(
        all.contains("Cell 7: overlaps cell 1 by 30 × 4 mm"),
        "{all}"
    );
    let mut m = Model::open(":memory:").unwrap();
    m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
    let e = apply_stamp_edit(&mut m, &select_all(t)).unwrap_err();
    assert!(
        matches!(&e, StampFail::Refused(v) if v.len() == words.len()),
        "{e:?}"
    );
    assert!(templates(&m).unwrap().is_empty(), "nothing written");
    // touching cells are fine
    let mut ok = StampTemplate::new("Touch", 100.0, 10.0);
    ok.cells = vec![
        cell(0.0, 0.0, 50.0, 10.0, "", field("title")),
        cell(50.0, 0.0, 50.0, 10.0, "", field("scale")),
    ];
    assert_eq!(ok.check(), vec![]);
    // a stamp wider than the frame of the sheet names the sheet and both sizes
    let mut a4 = SheetDef::new("A-102", "Detail");
    (a4.paper, a4.landscape) = ("A4".into(), false);
    m.add_sheet(&a4).unwrap();
    let mut wide = office();
    wide.w = 185.0;
    let e = plan_stamp_edit(&m, &select_all(wide))
        .unwrap_err()
        .text(None);
    assert!(
        e.contains(
            "Sheet A-102: the stamp is 185 × 30 mm, the frame of A4 holds at most 180 × 277 mm"
        ),
        "{e}"
    );
    assert!(!e.contains("A-101"), "{e}");
    // a file with two sources in one cell and a bad number
    let bad = r#"{"w": 100, "h": 10, "cells": [{"x": 0, "y": 0, "w": "wide", "h": 10, "field": "name", "logo": true}]}"#;
    let e = issues_text(&StampTemplate::from_file(bad).unwrap_err(), None);
    assert!(e.contains("Cell 1: w: came text, allowed a number"), "{e}");
    assert!(
        e.contains("Cell 1: several sources (field, logo); allowed: one per cell"),
        "{e}"
    );
    assert!(StampTemplate::new("iso", 10.0, 10.0)
        .check()
        .iter()
        .any(|i| i.code == "name_reserved"));
}

#[test]
fn templates_survive_save_and_reopen_and_the_json_file_round_trips() {
    let mut t = office();
    t.cells[0].value_h = Some(3.5);
    let mut every = t.clone();
    every
        .cells
        .push(cell(150.0, 0.0, 30.0, 5.0, "", CellSource::Logo));
    every
        .cells
        .push(cell(150.0, 5.0, 30.0, 5.0, "x", CellSource::None));
    let file = every.to_file();
    assert_eq!(
        StampTemplate::from_file(&file).unwrap(),
        every,
        "file round trip"
    );
    assert!(
        file.contains("\"format\": \"ocd.stamp_template\""),
        "{file}"
    );
    let path = std::env::temp_dir().join(format!("ocd_stamp_tpl_{}.ocd", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let p = path.to_str().unwrap();
    {
        let mut m = Model::open(p).unwrap();
        let a = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
        apply_stamp_edit(&mut m, &select_all(t.clone())).unwrap();
        assert_eq!(m.sheet(a).unwrap().fields[STAMP_TEMPLATE_FIELD], "North");
    }
    let mut m = Model::open(p).unwrap();
    assert_eq!(templates(&m).unwrap(), vec![t.clone()], "reopened");
    let a = m.sheets().unwrap()[0].0;
    assert_eq!(
        sheet_template(&m, &m.sheet(a).unwrap()).unwrap(),
        Some(t.clone())
    );
    // the same edit again changes nothing; going back to the profile is one edit
    let again = apply_stamp_edit(&mut m, &select_all(t)).unwrap_err();
    assert!(again.is_no_effect(), "{again:?}");
    let back = StampEdit {
        name: "iso".into(),
        select: Some(SheetScope::All),
        ..Default::default()
    };
    apply_stamp_edit(&mut m, &back).unwrap();
    assert_eq!(sheet_template(&m, &m.sheet(a).unwrap()).unwrap(), None);
    // deleting a template its sheets use leaves them on the profile's stamp
    apply_stamp_edit(&mut m, &select_all(office())).unwrap();
    let del = StampEdit {
        name: "North".into(),
        delete: true,
        ..Default::default()
    };
    assert_eq!(apply_stamp_edit(&mut m, &del).unwrap().sheets.len(), 1);
    assert!(templates(&m).unwrap().is_empty());
    assert!(!m
        .sheet(a)
        .unwrap()
        .fields
        .contains_key(STAMP_TEMPLATE_FIELD));
    drop(m);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn template_cells_are_the_canvas_cells_of_their_sheets() {
    let mut m = Model::open(":memory:").unwrap();
    let a = m.add_sheet(&SheetDef::new("A-101", "Plan")).unwrap();
    apply_stamp_edit(&mut m, &select_all(office())).unwrap();
    let cells = sheet_stamp_cells(&m, &m.sheet(a).unwrap()).unwrap();
    let name = cells.iter().find(|c| c.key == "name").unwrap();
    assert_eq!(name.rect, [230.0, 30.0, 120.0, 10.0]);
    assert_eq!(name.label, "Project");
    assert_eq!(cells.len(), 3, "field cells only");
}
