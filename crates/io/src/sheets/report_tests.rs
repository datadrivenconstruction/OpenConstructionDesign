// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The text documents: figures follow the model, gaps stay marked, typed figures are refused,
//! and the same content flows over sheets and A4 pages in both reading directions.

use ddc_model::{DocTexts, Model, OpeningSpec, ProjectInfo, Stated};

use super::dset_fixture::building;
use super::report::*;
use super::LengthUnits::Metric;
use crate::pdf::Item;

fn text(k: &str) -> String {
    match k {
        "doctext.gap" => "[not given: {what}]".into(),
        "doctext.stated" => "{value} (as stated)".into(),
        "dset.area.decimal" => ".".into(),
        _ => k.to_string(),
    }
}

fn arabic(k: &str) -> String {
    match k {
        "doctext.gap" => "[غير محدد: {what}]".into(),
        "doctext.stated" => "{value} (حسب الإفادة)".into(),
        "dset.area.decimal" => ".".into(),
        "unit_fmt.unit.m2" => "م²".into(),
        _ => "وصف المشروع".into(),
    }
}

fn value(d: &Document, id: &str) -> Fact {
    let row = d.sections.iter().flat_map(|s| &s.rows).find(|r| r.id == id);
    row.unwrap_or_else(|| panic!("no row {id}")).fact.clone()
}

fn known(d: &Document, id: &str) -> String {
    match value(d, id) {
        Fact::Known(v) => v,
        f => panic!("{id}: {f:?}"),
    }
}

fn texts(prose: &[(&str, &str)], stated: &[(&str, &str, &str)]) -> DocTexts {
    let mut t = DocTexts::default();
    for (k, v) in prose {
        t.texts.insert(k.to_string(), v.to_string());
    }
    for (k, label, v) in stated {
        t.stated.insert(k.to_string(), Stated { label: label.to_string(), value: v.to_string() });
    }
    t
}

fn description(m: &Model) -> Document {
    document(m, DESCRIPTION, Metric, &text).unwrap()
}

#[test]
fn the_figures_come_from_the_model_and_follow_a_change() {
    let (mut m, made) = building(2).unwrap();
    let prose = "The office has {building.storeys} storeys and {openings.windows} windows.";
    m.set_doc_texts(&texts(&[("building", prose)], &[])).unwrap();
    let d = description(&m);
    assert_eq!(known(&d, "building.storeys"), "2");
    assert_eq!(known(&d, "areas.rooms"), made.rooms.to_string());
    assert!(known(&d, "openings.windows").starts_with(&format!("{}: 1500 × 1500", made.windows)));
    let building = d.sections.iter().find(|s| s.id == "building").unwrap();
    assert!(building.prose.starts_with("The office has 2 storeys and 20: 1500 × 1500"), "{}", building.prose);

    let wall: i64 = m.sql().query_row("SELECT min(wall) FROM opening WHERE kind='window'", [], |r| r.get(0)).unwrap();
    let w = OpeningSpec { along: 5.0, width: 0.6, sill: 0.9, height: 1.2, kind: "window".into() };
    m.add_opening(wall, &w).unwrap();
    let after = description(&m);
    assert!(known(&after, "openings.windows").starts_with(&format!("{}:", made.windows + 1)));
    let building = after.sections.iter().find(|s| s.id == "building").unwrap();
    assert!(building.prose.contains("21: "), "prose names the field, so it follows: {}", building.prose);
}

#[test]
fn an_unknown_fact_is_a_marked_gap_until_somebody_states_it() {
    let (mut m, _) = building(1).unwrap();
    let d = description(&m);
    assert_eq!(value(&d, "site.ground"), Fact::Gap);
    assert!(d.gaps().contains(&"structure.loads"));
    m.set_doc_texts(&texts(&[], &[("site.ground", "", "dense sand"), ("site.access", "Access", "from the north")]))
        .unwrap();
    let d = description(&m);
    assert_eq!(value(&d, "site.ground"), Fact::Stated("dense sand".into()));
    assert_eq!(value(&d, "site.access"), Fact::Stated("from the north".into()), "a row of one's own");
    assert!(!d.gaps().contains(&"site.ground"));
}

#[test]
fn an_empty_model_invents_nothing() {
    let m = Model::open(":memory:").unwrap();
    for key in DOCUMENTS {
        let d = document(&m, key, Metric, &text).unwrap();
        for r in d.sections.iter().flat_map(|s| &s.rows) {
            let figure = matches!(&r.fact, Fact::Known(v) if v.chars().any(|c| c.is_ascii_digit() && c != '0'));
            assert!(!figure, "{}: {:?}", r.id, r.fact);
        }
    }
    let d = description(&m);
    for id in ["building.storeys", "building.size", "areas.net", "construction.walls", "structure.system"] {
        assert_eq!(value(&d, id), Fact::Gap, "{id}");
    }
}

#[test]
fn typed_figures_and_wrong_names_are_refused_with_the_way_out() {
    let (m, _) = building(1).unwrap();
    let problems = |t: &DocTexts| check_texts(&m, t, Metric, &text).unwrap();
    let typed = problems(&texts(&[("building", "The house has 2 storeys.")], &[]));
    assert!(typed.len() == 1 && typed[0].contains("'2'") && typed[0].contains("{field}"), "{typed:?}");
    let arabic_digits = problems(&texts(&[("building", "عدد الطوابق ٢")], &[]));
    assert_eq!(arabic_digits.len(), 1, "digits of any script count");
    let field = problems(&texts(&[("building", "It has {building.floors}.")], &[]));
    assert!(field[0].contains("building.storeys"), "the near fields are listed: {field:?}");
    assert!(problems(&texts(&[("roofing", "x")], &[]))[0].contains("sections: site"));
    let over = problems(&texts(&[], &[("building.storeys", "", "5")]));
    assert!(over[0].contains("read from the model"), "{over:?}");
    let fine = texts(
        &[("structure", "Designed for {structure.loads}.")],
        &[("structure.loads", "", "2.0 kN/m²"), ("structure.frost", "Frost depth", "0.8 m")],
    );
    assert_eq!(problems(&fine), Vec::<String>::new());
}

#[test]
fn the_specification_lists_the_types_in_use_with_their_requirements() {
    let (mut m, made) = building(2).unwrap();
    let d = document(&m, SPECIFICATION, Metric, &text).unwrap();
    let ids: Vec<&str> = d.sections.iter().map(|s| s.id).collect();
    for id in ["spec.walls", "spec.floors", "spec.doors", "spec.windows", "spec.stairs"] {
        assert!(ids.contains(&id), "{id} in {ids:?}");
    }
    assert!(!ids.contains(&"spec.curtain"), "a kind the model does not have gets no section");
    let wall = known(&d, &format!("spec.walls.{}", made.wall_type));
    assert!(wall.contains("unit.mm; ") && wall.contains("unit_fmt.unit.m2"), "build-up and area: {wall}");
    assert_eq!(known(&d, "spec.doors.size.1"), format!("× {}", made.doors));
    assert_eq!(value(&d, "spec.doors.fire"), Fact::Gap);
    let door: i64 = m.sql().query_row("SELECT min(id) FROM opening WHERE kind='door'", [], |r| r.get(0)).unwrap();
    m.sql()
        .execute("INSERT INTO prop(kind,ref,key,value,unit) VALUES('opening',?1,'Fire rating','EI30','')", [door])
        .unwrap();
    let d = document(&m, SPECIFICATION, Metric, &text).unwrap();
    assert_eq!(known(&d, "spec.doors.fire"), "EI30", "a property of the element answers the requirement");
    assert_eq!(value(&d, "spec.windows.thermal"), Fact::Gap);
    m.set_project_info(&ProjectInfo { name: "House".into(), ..m.project_info().unwrap() }).unwrap();
}

fn lines(d: &Document) -> Vec<Vec<(f64, f64, String)>> {
    document_pages(d)
        .iter()
        .map(|p| {
            let one = |i: &Item| match i {
                Item::Text { pos, string, height_mm, .. } => {
                    Some((pos[0], pos[0] + super::text_w(string, *height_mm), string.clone()))
                }
                _ => None,
            };
            p.items.iter().filter_map(one).collect()
        })
        .collect()
}

#[test]
fn the_pages_stay_inside_the_paper_and_read_from_the_right_in_arabic() {
    let (mut m, _) = building(3).unwrap();
    let long = "Walls are {construction.walls}. ".repeat(60);
    m.set_doc_texts(&texts(&[("construction", &long)], &[])).unwrap();
    let pages = lines(&description(&m));
    assert!(pages.len() > 1, "a long document takes several pages");
    for (a, b, s) in pages.iter().flatten() {
        assert!(*a >= 1.9 && *b <= 208.1, "{s}: {a}..{b}");
    }
    let ar = lines(&document(&m, DESCRIPTION, Metric, &arabic).unwrap());
    let title = &ar[0][0];
    assert!((title.1 - 190.0).abs() < 0.1, "the title ends at the right margin: {title:?}");
    for (_, b, s) in ar.iter().flatten().filter(|l| l.2.contains('م')) {
        assert!(crate::pdf::first_strong_is_rtl(s), "{s} reads from the left");
        assert!([190.0, 132.0].iter().any(|e| (b - e).abs() < 0.1), "{s} ends at {b}, off its column");
    }
    for t in [&text as &dyn Fn(&str) -> String, &arabic] {
        let pdf = documents_pdf(&m, &DOCUMENTS, Metric, t).unwrap();
        assert!(pdf.starts_with(b"%PDF-") && pdf.len() > 2000);
    }
}

#[test]
fn a_document_is_a_table_of_a_sheet_and_flows_over_sheets() {
    use super::{flow_tables, Region};
    let (m, _) = building(2).unwrap();
    let t = super::report::table(&m, DESCRIPTION, Metric, &text).unwrap().unwrap();
    assert_eq!(t.header.len(), 2);
    assert!(t.rows.iter().any(|r| r[1].starts_with("[not given: ")));
    let ar = super::report::table(&m, DESCRIPTION, Metric, &arabic).unwrap().unwrap();
    assert!(ar.rows[0][0].is_empty() && ar.rows[0][1].starts_with("1. "), "the columns change sides");
    assert!(super::report::table(&m, "doors", Metric, &text).unwrap().is_none());
    let reg = Region::of("iso", "A4").unwrap();
    let parts = flow_tables(&[(DESCRIPTION.to_string(), t)], &reg, &text);
    assert!(parts.len() > 1 && parts.iter().all(|p| p.key.starts_with(DESCRIPTION)), "{parts:?}");
}
