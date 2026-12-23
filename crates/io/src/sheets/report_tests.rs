// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The text documents: figures follow the model, gaps stay marked, typed figures are refused,
//! and the same content flows over sheets and A4 pages in both reading directions.

use ddc_model::{DocTexts, Model, OpeningSpec, OwnDoc, ProjectInfo, Stated};

use super::dset_fixture::building;
use super::report::*;
use super::report_docx::documents_docx;
use super::LengthUnits::Metric;
use crate::pdf::Item;

fn text(k: &str) -> String {
    match k {
        "doctext.gap" => "[not given: {what}]".into(),
        "doctext.stated" => "{value} (as stated)".into(),
        "doctext.open_see" => "nothing yet, see {chapter}".into(),
        "mat.brick" => "Ziegel".into(),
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
fn open_points_stand_in_one_list_at_the_end() {
    let (m, _) = building(2).unwrap();
    for key in DOCUMENTS {
        let d = document(&m, key, Metric, &text).unwrap();
        let missing: Vec<&str> =
            d.sections.iter().flat_map(|s| &s.rows).filter(|r| r.fact == Fact::Gap).map(|r| r.label.as_str()).collect();
        assert!(!missing.is_empty());
        let t = super::report::table(&m, key, Metric, &text).unwrap().unwrap();
        let head = format!("{}. doctext.open", d.sections.len() + 1);
        let at = t.rows.iter().position(|r| r[0] == head).unwrap_or_else(|| panic!("no list in {key}"));
        assert!(t.rows[..at].iter().all(|r| !r[1].contains("[not given")), "{key}: a gap inside the text");
        assert!(t.rows[at + 1..].iter().all(|r| r[1].starts_with("[not given: ")), "{key}: {:?}", &t.rows[at..]);
        let list: String = t.rows[at..].iter().map(|r| r[1].as_str()).collect();
        assert!(missing.iter().all(|l| list.contains(l)), "{key}: {missing:?} in {list}");
        let printed: Vec<String> = lines(&d).into_iter().flatten().map(|l| l.2).collect();
        let at = printed.iter().rposition(|s| *s == head);
        // the contents name the chapter first
        let at = at.filter(|_| printed.iter().filter(|s| **s == head).count() == 2).expect("the list on the pages");
        assert!(printed[..at].iter().all(|s| !s.contains("[not given")), "{key}: a gap inside the pages");
        assert!(printed[at..].iter().any(|s| s.starts_with("[not given")));
    }
    let t = super::report::table(&m, DESCRIPTION, Metric, &text).unwrap().unwrap();
    assert!(t.rows.iter().any(|r| r[1] == "nothing yet, see 10. doctext.open"), "a chapter of gaps points to the list");
}

#[test]
fn what_the_model_has_none_of_is_not_called_not_given() {
    let (mut m, _) = building(1).unwrap();
    let roofs: i64 = m.sql().query_row("SELECT count(*) FROM roof", [], |r| r.get(0)).unwrap();
    assert_eq!(roofs, 0);
    let d = description(&m);
    for id in ["construction.roof", "services.heating", "services.power"] {
        assert_eq!(value(&d, id), Fact::Absent, "{id}");
        assert!(!d.gaps().contains(&id));
    }
    assert_eq!(value(&d, "site.ground"), Fact::Gap, "a fact nobody gave stays an open point");
    let told = texts(&[], &[("services.heating", "", "district heating")]);
    assert_eq!(check_texts(&m, &told, Metric, &text).unwrap(), Vec::<String>::new());
    m.set_doc_texts(&told).unwrap();
    assert_eq!(value(&description(&m), "services.heating"), Fact::Stated("district heating".into()));
}

#[test]
fn volumes_heights_and_rules_are_called_what_they_are() {
    let (m, _) = building(2).unwrap();
    let d = description(&m);
    let sum: f64 = m.sql().query_row("SELECT total(volume) FROM room_qty", [], |r| r.get(0)).unwrap();
    assert!(known(&d, "areas.volume").starts_with(&format!("{sum:.2} ")), "the figure is the sum over the rooms");
    let words = concat!(env!("CARGO_MANIFEST_DIR"), "/../ui/data/i18n/en/doc_text.json");
    let words: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(words).unwrap()).unwrap();
    assert_eq!(words["doctext.volume"], "Sum of room volumes");
    assert_eq!(words["doctext.height"], "Wall height");
    assert_eq!(known(&d, "assumptions.areas"), "Dset.area.std.net", "no name of a rule file beside the rule");
}

#[test]
fn materials_are_named_in_the_language_of_the_document() {
    let (m, made) = building(1).unwrap();
    m.sql().execute("UPDATE wall_type_layer SET material='brick'", []).unwrap();
    let wall = known(&description(&m), &format!("buildups.wall.{}", made.wall_type));
    assert!(wall.contains("Ziegel ") && !wall.contains("brick"), "{wall}");
    m.sql().execute("UPDATE wall_type_layer SET material='Own clay'", []).unwrap();
    let wall = known(&description(&m), &format!("buildups.wall.{}", made.wall_type));
    assert!(wall.contains("Own clay "), "a material of the project keeps its name: {wall}");
}

#[test]
fn a_flight_of_stairs_is_described_once() {
    let (m, _) = building(2).unwrap();
    let d = description(&m);
    let stairs: Vec<&str> = d.sections.iter().flat_map(|s| &s.rows).map(|r| r.id.as_str()).filter(|i| i.contains("stair")).collect();
    assert_eq!(stairs, ["construction.stairs"]);
    let s = document(&m, SPECIFICATION, Metric, &text).unwrap();
    let flights = s.sections.iter().find(|s| s.id == "spec.stairs").unwrap();
    let Fact::Known(flight) = &flights.rows[0].fact else { panic!("{:?}", flights.rows[0]) };
    let told = known(&d, "construction.stairs");
    assert!(flight.contains(" × ") && !told.contains(" × "), "{flight} / {told}");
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
    let ids: Vec<&str> = d.sections.iter().map(|s| s.id.as_str()).collect();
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
    let doc = document(&m, DESCRIPTION, Metric, &arabic).unwrap();
    // columns of the tables count from the right margin; one of figures is flush at its left end
    let (mut starts, mut ends) = (vec![190.0, 132.0], vec![]);
    for b in doc.sections.iter().flat_map(|s| doc.blocks(s, &[])) {
        let Block::Grid { head, rows } = b else { continue };
        let mut x = 190.0;
        for (k, w) in col_widths(&head, &rows, 2.9, 170.0).into_iter().enumerate() {
            match k > 0 && figures(&rows, k) {
                true => ends.push(x - w + 3.0),
                false => starts.push(x),
            }
            x -= w;
        }
    }
    let ar = lines(&doc);
    let title = &ar[0][0];
    assert!((title.1 - 190.0).abs() < 0.1, "the title ends at the right margin: {title:?}");
    for (a, b, s) in ar.iter().flatten().filter(|l| l.2.contains('م')) {
        assert!(crate::pdf::first_strong_is_rtl(s), "{s} reads from the left");
        let flush = starts.iter().any(|e: &f64| (b - e).abs() < 0.1) || ends.iter().any(|e: &f64| (a - e).abs() < 0.1);
        assert!(flush, "{s} stands at {a}..{b}, off its column");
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

/// The parts of a Word file, each checked to be well-formed XML.
fn word_parts(bytes: &[u8]) -> std::collections::BTreeMap<String, String> {
    use std::io::Read;
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = std::collections::BTreeMap::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        if f.name().unwrap().ends_with(".png") {
            continue;
        }
        let mut s = String::new();
        f.read_to_string(&mut s).unwrap();
        let name = f.name().unwrap().to_string();
        roxmltree::Document::parse(&s).unwrap_or_else(|e| panic!("{name}: {e}"));
        out.insert(name, s);
    }
    out
}

#[test]
fn the_word_file_has_styles_numbering_contents_and_every_fact() {
    let (mut m, _) = building(2).unwrap();
    m.set_project_info(&ProjectInfo { name: "A & B <House>".into(), ..m.project_info().unwrap() }).unwrap();
    m.set_doc_texts(&texts(&[("building", "A house with {building.storeys} storeys.")], &[])).unwrap();
    let parts = word_parts(&documents_docx(&m, &DOCUMENTS, Metric, &text, "en").unwrap());
    assert_eq!(super::report_docx::esc("a\u{1}<b>"), "a &lt;b&gt;", "nothing XML has no place for");
    let body = &parts["word/document.xml"];
    let x = roxmltree::Document::parse(body).unwrap();
    let is = |n: &roxmltree::Node, t: &str| n.tag_name().name() == t;
    let words: String = x.descendants().filter(|n| is(n, "t")).filter_map(|n| n.text()).collect::<Vec<_>>().join("\n");
    let mut heads = 0;
    for key in DOCUMENTS {
        let d = document(&m, key, Metric, &text).unwrap();
        heads += d.sections.len() + 1;
        for r in d.sections.iter().flat_map(|s| &s.rows) {
            if let Fact::Known(v) = &r.fact {
                let shown = if r.cells.is_empty() { std::slice::from_ref(v) } else { &r.cells[..] };
                assert!(shown.iter().all(|v| words.contains(v.as_str())), "{}: {shown:?}", r.id);
            }
        }
    }
    assert!(words.contains("A house with 2 storeys.") && words.contains("A & B <House>"));
    let styled = |s: &str| body.matches(&format!("<w:pStyle w:val=\"{s}\"/>")).count();
    assert_eq!((styled("Title"), styled("Heading1"), styled("TOC1")), (2, heads, heads));
    // every entry of the contents leads to a heading, and every style used is defined
    for n in x.descendants().filter(|n| is(n, "hyperlink")) {
        let to = n.attributes().find(|a| a.name() == "anchor").unwrap().value();
        assert!(body.contains(&format!("w:name=\"{to}\"")), "{to}");
    }
    for n in x.descendants().filter(|n| is(n, "pStyle") || is(n, "rStyle") || is(n, "tblStyle")) {
        let id = n.attributes().find(|a| a.name() == "val").unwrap().value();
        assert!(parts["word/styles.xml"].contains(&format!("w:styleId=\"{id}\"")), "{id}");
    }
    assert!(parts["word/footer1.xml"].contains("NUMPAGES") && parts["word/header1.xml"].contains("A &amp; B"));
    assert!(!body.contains("<w:bidi/>"), "a left-to-right document");
    // an imported file may carry what the project form refuses
    let odd = "UPDATE prop SET value='Old' || char(1) || 'House' WHERE kind='project_info' AND key='name'";
    assert_eq!(m.sql().execute(odd, []).unwrap(), 1);
    assert!(m.project_info().unwrap().name.contains('\u{1}'));
    let parts = word_parts(&documents_docx(&m, &DOCUMENTS, Metric, &text, "en").unwrap());
    assert!(parts["word/document.xml"].contains("Old House"), "still a file Word can read");
}

#[test]
fn a_right_to_left_word_file_turns_paragraphs_and_tables() {
    let (m, _) = building(1).unwrap();
    let parts = word_parts(&documents_docx(&m, &DOCUMENTS, Metric, &arabic, "ar").unwrap());
    let body = &parts["word/document.xml"];
    assert!(body.contains("<w:bidi/>") && body.contains("<w:rtl/>"));
    use super::report_docx::rtl_run;
    assert!(rtl_run("المستوى 1") && rtl_run("גיליון") && !rtl_run("2026-12-09") && !rtl_run("House 12 × 9"));
    assert!(parts["word/footer1.xml"].contains("<w:bidi w:val=\"0\"/>"), "page numbers in their order");
    assert_eq!(body.matches("<w:tbl>").count(), body.matches("<w:bidiVisual/>").count());
}

/// The texts of a language as the application gives them.
fn words(lang: &str) -> impl Fn(&str) -> String {
    let file = format!("{}/../ui/data/i18n/{lang}/doc_text.json", env!("CARGO_MANIFEST_DIR"));
    let all: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    move |k| all[k].as_str().map_or_else(|| text(k), String::from)
}

#[test]
fn the_summary_is_made_of_the_figures_of_the_model_in_every_language() {
    let (mut m, _) = building(2).unwrap();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../ui/data/i18n");
    let langs = std::fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().join("doc_text.json").exists());
    let langs: Vec<String> = langs.map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(langs.len() >= 45, "{}", langs.len());
    for l in &langs {
        let w = words(l);
        let d = document(&m, DESCRIPTION, Metric, &w).unwrap();
        let s = &d.sections[0];
        assert_eq!((s.id.as_str(), s.own), ("summary", false), "{l}");
        for id in ["building.size", "building.storeys", "areas.net", "areas.usable", "construction.walls"] {
            assert!(s.prose.contains(&known(&d, id)), "{l}: {id} in {}", s.prose);
        }
        assert!(!s.prose.contains('{') && d.unsourced.is_empty(), "{l}: {} {:?}", s.prose, d.unsourced);
    }
    let en = words("en");
    let before = document(&m, DESCRIPTION, Metric, &en).unwrap().sections[0].prose.clone();
    m.set_doc_texts(&texts(&[("summary", "An office of {building.storeys} storeys.")], &[])).unwrap();
    let d = document(&m, DESCRIPTION, Metric, &en).unwrap();
    assert_eq!((d.sections[0].own, d.sections[0].prose.as_str()), (true, "An office of 2 storeys."));
    assert_ne!(before, d.sections[0].prose);
}

#[test]
fn a_number_the_model_does_not_have_is_found_in_the_text() {
    let (mut m, _) = building(2).unwrap();
    // stored past the check of the tool, as an old or a foreign file may hold it
    m.set_doc_texts(&texts(&[("building", "It has {building.storeys} storeys and 777.5 m of fence.")], &[])).unwrap();
    assert_eq!(description(&m).unsourced, ["777.5"]);
    let empty = Model::open(":memory:").unwrap();
    let d = document(&empty, DESCRIPTION, Metric, &words("en")).unwrap();
    assert!(d.sections.iter().all(|s| s.id != "summary"), "nothing known, nothing said");
}

#[test]
fn the_contents_name_the_page_every_chapter_is_on() {
    let (mut m, _) = building(2).unwrap();
    let long = "Walls are {construction.walls}. ".repeat(60);
    m.set_doc_texts(&texts(&[("construction", &long)], &[])).unwrap();
    let d = description(&m);
    let pages = document_pages(&d);
    let drawn = |k: usize| -> Vec<(String, [f64; 2], f64)> {
        let one = |i: &Item| match i {
            Item::Text { string, pos, height_mm, .. } => Some((string.clone(), *pos, *height_mm)),
            _ => None,
        };
        pages[k].items.iter().filter_map(one).collect()
    };
    let first = drawn(0);
    for (i, s) in d.sections.iter().enumerate() {
        let title = format!("{}. {}", i + 1, s.title);
        // a heading is taller than the entry of the contents
        let on = (0..pages.len()).find(|k| drawn(*k).iter().any(|t| t.0 == title && t.2 > 4.0)).unwrap();
        let entry = first.iter().find(|t| t.0 == title && t.2 < 4.0).unwrap_or_else(|| panic!("{title} not in the contents"));
        let number = first.iter().find(|t| t.1[1] == entry.1[1] && t.0 != title).unwrap();
        assert_eq!(number.0, (on + 1).to_string(), "{title}");
    }
    assert!(pages.len() > 1 && drawn(1).iter().any(|t| t.0 == d.title), "a running header after the first page");
    let pdf = documents_pdf(&m, &DOCUMENTS, Metric, &text).unwrap();
    let pdf = String::from_utf8_lossy(&pdf);
    let chapters: usize = DOCUMENTS
        .iter()
        .map(|k| document(&m, k, Metric, &text).unwrap())
        .map(|d| d.sections.len() + usize::from(!d.gaps().is_empty()))
        .sum();
    assert_eq!(pdf.matches("/Subtype /Link").count(), chapters, "every entry leads to its chapter");
}

fn strings(d: &Document) -> Vec<String> {
    lines(d).into_iter().flatten().map(|l| l.2).collect()
}

#[test]
fn the_room_book_has_every_room_with_its_area_and_where_its_finish_comes_from() {
    let (m, made) = building(2).unwrap();
    let short = |k: &str| match k {
        "unit_fmt.unit.m2" => "m²".to_string(),
        "doctext.gap" | "dset.area.decimal" => text(k),
        _ => k.rsplit('.').next().unwrap_or(k).to_string(),
    };
    let d = document(&m, ROOM_BOOK, Metric, &short).unwrap();
    let book = d.sections.iter().find(|s| s.id == "rooms").expect("a chapter of rooms");
    let rooms: Vec<&Row> = book.rows.iter().filter(|r| !r.cells.is_empty()).collect();
    assert_eq!(rooms.len().to_string(), made.rooms.to_string());
    assert_eq!(book.rows.len() - rooms.len(), 2, "a row over the rooms of each storey");
    let printed = strings(&d);
    let heads = printed.iter().filter(|s| *s == "basis").count();
    assert!(heads >= 2, "the header of the table stands over each storey");
    for r in &rooms {
        assert!(r.cells[2].ends_with("m²"), "{:?}", r.cells);
        assert!(["param", "pack", "rule"].contains(&r.cells[6].as_str()), "a finish by rule says so: {:?}", r.cells);
        assert!(printed.contains(&r.cells[0]), "room {} is on the pages", r.cells[0]);
    }
}

#[test]
fn every_kind_opens_and_takes_its_chapters_from_one_pool() {
    let (m, _) = building(2).unwrap();
    let all = all_sections(&m, Metric, &text).unwrap();
    for (key, title, chapters) in KINDS {
        let d = document(&m, key, Metric, &text).unwrap();
        assert_eq!(d.title, title);
        assert!(d.sections.len() > 1, "{key}");
        for s in &d.sections {
            assert!(chapters.contains(&s.id.as_str()));
            let same = all.sections.iter().find(|x| x.id == s.id).unwrap();
            assert_eq!(s.rows, same.rows, "{key} {}: one fact, one value in every document", s.id);
        }
        assert!(super::report::table(&m, key, Metric, &text).unwrap().is_some(), "{key} goes on a sheet");
    }
    assert!(document(&m, "doc:permit", Metric, &text).is_err());
    assert!(super::report::table(&m, "doc:permit", Metric, &text).unwrap().is_none());
}

#[test]
fn a_document_of_the_project_s_own_is_made_of_chapters_and_new_headings() {
    let (mut m, _) = building(1).unwrap();
    let mut t = texts(&[], &[("Fire safety.class", "Class", "3")]);
    let chapters = ["building", "Fire safety", "Access"].map(String::from).to_vec();
    t.documents.insert("doc:permit".into(), OwnDoc { title: "Permit report".into(), chapters: chapters.clone() });
    assert_eq!(check_texts(&m, &t, Metric, &text).unwrap(), Vec::<String>::new());
    m.set_doc_texts(&t).unwrap();
    assert!(documents(&m).unwrap().contains(&"doc:permit".to_string()));
    let d = document(&m, "doc:permit", Metric, &text).unwrap();
    assert_eq!((d.title.as_str(), d.sections.len()), ("Permit report", 3));
    assert_eq!(value(&d, "Fire safety.class"), Fact::Stated("3".into()));
    assert!(d.gaps().contains(&"Access"), "a chapter nobody filled is an open point, not left out");
    let own = OwnDoc { title: String::new(), chapters: vec!["site".into()] };
    let mut t = DocTexts::default();
    t.documents.insert(DESCRIPTION.into(), own.clone());
    m.set_doc_texts(&t).unwrap();
    assert_eq!(description(&m).sections.len(), 1, "the chapters of a built-in document may be chosen anew");
    t.documents.insert("doc:nameless".into(), own);
    let wrong = check_texts(&m, &t, Metric, &text).unwrap();
    assert!(wrong.len() == 1 && wrong[0].contains("title"), "{wrong:?}");
}

#[test]
fn types_stand_in_columns_and_figures_at_the_far_edge() {
    let (m, _) = building(2).unwrap();
    let d = document(&m, SPECIFICATION, Metric, &text).unwrap();
    let windows = d.sections.iter().find(|s| s.id == "spec.windows").unwrap();
    let row = windows.rows.iter().find(|r| !r.cells.is_empty()).unwrap();
    let per_storey: u32 = row.cells[2].split("; ").map(|s| s.rsplit(' ').next().unwrap().parse::<u32>().unwrap()).sum();
    assert_eq!(row.cells[1], per_storey.to_string(), "the storeys add up: {:?}", row.cells);
    let head = ["a".to_string(), "b".into()];
    let rows = [vec!["x".to_string(), "24.50 m²".into()], vec!["a long text ".repeat(20), "3.00 m²".into()]];
    let w = super::report::col_widths(&head, &rows, 2.9, 170.0);
    assert!((w.iter().sum::<f64>() - 170.0).abs() < 0.1, "{w:?}");
    assert!(w[1] > super::text_w("24.50 m²", 2.9), "a figure is not broken for a long text: {w:?}");
    assert!(super::report::figures(&rows, 1) && !super::report::figures(&rows, 0));
}

#[test]
fn the_title_page_names_who_and_when_as_far_as_known() {
    let (mut m, _) = building(1).unwrap();
    m.set_project_info(&ProjectInfo::default()).unwrap();
    assert!(description(&m).cover.is_empty(), "nothing given, nothing printed");
    let info = ProjectInfo { author: "A. Planner".into(), issue_date: "2026-12-09".into(), ..Default::default() };
    m.set_project_info(&info).unwrap();
    let d = description(&m);
    let labels: Vec<&str> = d.cover.iter().map(|c| c.0.as_str()).collect();
    assert_eq!(labels, ["sheets.stamp_tpl.field.author", "sheets.stamp_tpl.field.issue_date"]);
    assert!(strings(&d).contains(&"A. Planner".to_string()));
    let pdf = documents_pdf(&m, &DOCUMENTS, Metric, &text).unwrap();
    assert!(String::from_utf8_lossy(&pdf).contains("/CreationDate (D:20261209)"));
}

#[test]
fn plans_stand_in_the_room_book_with_scale_and_sheet() {
    use super::report_pics::pictures;
    let (mut m, _) = building(2).unwrap();
    let level = m.level_list().unwrap()[0].0;
    let sheet = m.add_sheet(&ddc_model::SheetDef::new("A-101", "Plan")).unwrap();
    let view = ddc_model::ViewRef::Plan { level, cut: ddc_model::DEFAULT_CUT };
    let on = ddc_model::ViewportDef { sheet, view, scale: 100.0, center: (200.0, 150.0), crop: None, title: "P".into() };
    m.add_viewport(&on).unwrap();
    let w = words("en");
    let d = document(&m, ROOM_BOOK, Metric, &w).unwrap();
    let pics = pictures(&m, &d, Metric, &w, None).unwrap();
    assert_eq!(pics.len(), 2, "a plan for each storey");
    assert!(pics[0].caption.starts_with("Figure 1. ") && pics[0].caption.ends_with("(sheet A-101)"), "{}", pics[0].caption);
    assert!(!pics[1].caption.contains("sheet"), "no reference to a sheet that is not there: {}", pics[1].caption);
    for p in &pics {
        assert!(p.sheet.width_mm <= 170.0 && p.sheet.height_mm <= 130.0);
        let b = super::report_pics::bounds(&p.sheet).unwrap();
        let inside = b[0] >= -1e-6 && b[1] >= -1e-6 && b[2] <= p.sheet.width_mm + 1e-6 && b[3] <= p.sheet.height_mm + 1e-6;
        assert!(inside, "grid heads and dimensions stay in the picture: {b:?} in {} x {}", p.sheet.width_mm, p.sheet.height_mm);
        assert!(p.caption.contains("1:200") || p.caption.contains("1:100"), "a plan stays readable: {}", p.caption);
        let ink = crate::pdf::picture(&p.sheet, 4.0).rgba.chunks_exact(4).filter(|c| c[0] < 128).count();
        assert!(ink > 500, "walls are drawn: {ink}");
    }
    let file = documents_docx(&m, &[ROOM_BOOK], Metric, &w, "en").unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
    for n in ["word/media/image1.png", "word/media/image2.png"] {
        let mut b = vec![];
        std::io::Read::read_to_end(&mut z.by_name(n).unwrap(), &mut b).unwrap();
        assert!(b.starts_with(b"\x89PNG"), "{n}");
    }
    let empty = Model::open(":memory:").unwrap();
    let d = document(&empty, DESCRIPTION, Metric, &w).unwrap();
    assert!(pictures(&empty, &d, Metric, &w, None).unwrap().is_empty());
}

#[test]
fn a_change_of_the_model_marks_the_texts_written_before_it() {
    let (mut m, _) = building(2).unwrap();
    let mut t = texts(&[("openings", "Large windows all round."), ("site", "On a slope, {building.storeys} storeys.")], &[]);
    let both: Vec<String> = t.texts.keys().cloned().collect();
    note_seen(&m, &mut t, &both.iter().collect::<Vec<_>>()).unwrap();
    m.set_doc_texts(&t).unwrap();
    assert!(description(&m).outdated().is_empty(), "as it was written");
    let german = document(&m, DESCRIPTION, super::LengthUnits::Imperial, &words("de")).unwrap();
    assert!(german.outdated().is_empty(), "another language or unit is no change");

    let wall: i64 = m.sql().query_row("SELECT min(wall) FROM opening WHERE kind='window'", [], |r| r.get(0)).unwrap();
    let w = OpeningSpec { along: 5.0, width: 0.6, sill: 0.9, height: 1.2, kind: "window".into() };
    m.add_opening(wall, &w).unwrap();
    let d = description(&m);
    let old = d.outdated();
    assert_eq!(old.len(), 1, "only the text about openings: {old:?}");
    assert_eq!(old[0].1, ["flt.cat.window"]);
    let kept = d.sections.iter().find(|s| s.id == "openings").unwrap();
    assert_eq!(kept.prose, "Large windows all round.", "the words of a person stay");

    let mut t = m.doc_texts().unwrap();
    note_seen(&m, &mut t, &both.iter().collect::<Vec<_>>()).unwrap();
    m.set_doc_texts(&t).unwrap();
    assert!(description(&m).outdated().is_empty(), "read again and kept");
}

#[test]
fn the_pictures_are_counted_and_a_cancel_stops_before_the_next() {
    use super::{documents_docx_ctl, documents_pdf_ctl, pictures_drawn_here};
    use crate::job::{Progress, CANCELLED};
    let (m, _) = building(2).unwrap();
    let keys = [ROOM_BOOK, TECHNICAL];
    let p = Progress::new();
    let pdf = documents_pdf_ctl(&m, &keys, Metric, &text, Some(&p)).unwrap();
    assert!(pdf.starts_with(b"%PDF"));
    assert_eq!(p.counts(), (4, 4), "two storeys in each of two documents");
    let p = Progress::new();
    documents_docx_ctl(&m, &keys, Metric, &text, "en", Some(&p)).unwrap();
    assert_eq!(p.counts(), (4, 4));

    let (p, before) = (Progress::new(), pictures_drawn_here());
    p.cancel();
    assert_eq!(documents_pdf_ctl(&m, &keys, Metric, &text, Some(&p)).unwrap_err().0, CANCELLED);
    assert_eq!(documents_docx_ctl(&m, &keys, Metric, &text, "en", Some(&p)).unwrap_err().0, CANCELLED);
    assert_eq!(pictures_drawn_here(), before, "nothing is drawn after a cancel");
}

#[test]
fn a_building_of_any_length_finds_a_scale() {
    use super::report_pics::pictures;
    let (mut m, made) = building(1).unwrap();
    let far = ddc_model::WallSpec {
        a: (18.0, 0.0),
        b: (6000.0, 0.0),
        level: made.levels[0],
        base_offset: 0.0,
        height: 3.0,
        wall_type: made.wall_type,
        offset0: None,
    };
    m.add_wall(&far).unwrap();
    let w = words("en");
    let d = document(&m, ROOM_BOOK, Metric, &w).unwrap();
    let pics = pictures(&m, &d, Metric, &w, None).unwrap();
    assert_eq!(pics.len(), 1, "six kilometres are drawn, not left out");
    let scale: f64 = pics[0].caption.rsplit("1:").next().unwrap().trim().parse().unwrap();
    assert!(pics[0].sheet.width_mm <= 170.0 && scale >= 50_000.0, "{}", pics[0].caption);
}

#[test]
fn a_calculation_result_in_the_report_carries_its_engineer_check_status() {
    let (mut m, _) = building(1).unwrap();
    assert!(description(&m).sections.iter().all(|s| s.rows.iter().all(|r| !r.id.contains(".review."))), "no result, no row");
    let run = ddc_model::CalcRun {
        id: 0,
        created: 0,
        input_hash: "h1".into(),
        fem_version: "fem".into(),
        status: "ok".into(),
        stats: serde_json::json!({}),
        pinned: false,
        src: "manual".into(),
        note: String::new(),
    };
    let id = m.add_calc_run(&run, &[]).unwrap();
    let row = format!("structure.review.calc.{id}");
    assert_eq!(known(&description(&m), &row), "calc.review.unchecked");
    m.review_mark(&ddc_model::scope_run(id), "A. Engineer", "2026-12-20", "h1").unwrap();
    assert_eq!(known(&description(&m), &row), "calc.review.report.checked: A. Engineer, 2026-12-20");
    m.review_clear(&ddc_model::scope_run(id), "B", "2026-12-21", "wrong input").unwrap();
    assert_eq!(known(&description(&m), &row), "calc.review.unchecked");
}

fn modal_run(m: &mut Model, sturm_ok: bool) -> i64 {
    let stats = serde_json::json!({ "modal": {
        "check": "Check by a qualified engineer before use.",
        "converged": true,
        "sturm": { "ok": sturm_ok },
        "total_mass": 1000.0,
        "mass": { "bars": 400.0, "slabs": 600.0, "loads": 0.0, "walls": 2000.0, "lost": 0.0 },
        "cum_ratio": [0.921, 0.874, 0.0],
        "modes": [
            { "period": 0.5123, "freq": 1.952, "ratio": [0.8, 0.0, 0.0], "eff_mass": [800.0, 0.0, 0.0] },
            { "period": 0.4, "freq": 2.5, "ratio": [0.0, 0.7, 0.0], "eff_mass": [0.0, 700.0, 0.0] },
            { "period": 0.2, "freq": 5.0, "ratio": [0.1, 0.1, 0.0], "eff_mass": [100.0, 100.0, 0.0] },
            { "period": 0.1, "freq": 10.0, "ratio": [0.0, 0.0, 0.0], "eff_mass": [0.0, 0.0, 0.0] }
        ],
        "seismic": [
            { "dir": "X", "base_shear": 123456.0, "storeys": [
                { "drift_ratio": 0.0012 }, { "drift_ratio": -0.0042 } ] },
            { "dir": "Y", "base_shear": 98000.0, "storeys": [ { "drift_ratio": 0.003 } ] }
        ]
    }});
    let run = ddc_model::CalcRun {
        id: 0,
        created: 0,
        input_hash: "h1".into(),
        fem_version: "fem".into(),
        status: "ok".into(),
        stats,
        pinned: false,
        src: "manual".into(),
        note: String::new(),
    };
    m.add_calc_run(&run, &[]).unwrap()
}

#[test]
fn modal_figures_of_the_newest_run_stand_in_the_report_with_the_check_note() {
    let (mut m, _) = building(1).unwrap();
    assert!(description(&m).sections.iter().all(|s| s.rows.iter().all(|r| !r.id.contains(".modal."))), "no run, no row");
    let id = modal_run(&mut m, true);
    let d = description(&m);
    let note = " (calc.modal.note. calc.modal.mass_basis)";
    assert_eq!(
        known(&d, "structure.modal.periods"),
        format!("T1 0.512 calc.modal.unit.s, T2 0.400 calc.modal.unit.s, T3 0.200 calc.modal.unit.s{note}")
    );
    assert_eq!(known(&d, "structure.modal.mass"), format!("X 92.1 %, Y 87.4 %{note}"));
    assert_eq!(known(&d, "structure.modal.shear"), format!("X 123.5 calc.modal.unit.kn, Y 98.0 calc.modal.unit.kn{note}"));
    assert_eq!(known(&d, "structure.modal.drift"), format!("0.0042{note}"));
    assert_eq!(known(&d, "structure.modal.sturm"), format!("calc.modal.sturm_ok{note}"));
    // the modal figures come before the engineer's check of the same run
    let ids: Vec<&str> = d.sections.iter().flat_map(|s| &s.rows).map(|r| r.id.as_str()).collect();
    let at = |x: &str| ids.iter().position(|i| *i == x).unwrap();
    assert!(at("structure.modal.sturm") < at(&format!("structure.review.calc.{id}")));
    modal_run(&mut m, false);
    assert_eq!(known(&description(&m), "structure.modal.sturm"), format!("calc.modal.sturm_fail{note}"));
}

#[test]
fn figures_of_a_run_with_other_material_values_are_called_outdated() {
    let mut m = Model::open(":memory:").unwrap();
    let l0 = m.add_level("L0", 0.0).unwrap();
    let t = m.add_member_type("S", &ddc_geom::member::Shape::Rect { b: 0.2, h: 0.2 }, "Steel").unwrap();
    let c = ddc_model::ColumnSpec {
        level: l0,
        top_level: None,
        member_type: t,
        structural: true,
        at: (0.0, 0.0),
        base_offset: 0.0,
        top_offset: 3.0,
        rotation: 0.0,
        top_at: None,
    };
    m.add_column(&c).unwrap();
    let id = modal_run(&mut m, true);
    assert!(known(&description(&m), "structure.modal.mass").contains(" materials.run_unknown"));
    let run = m.calc_run(id).unwrap().unwrap();
    let with = |materials: serde_json::Value| {
        let mut r = run.clone();
        r.stats["materials"] = materials;
        r
    };
    let now = with(serde_json::json!(m.frame_materials().unwrap()));
    m.add_calc_run(&now, &[]).unwrap();
    assert!(!known(&description(&m), "structure.modal.mass").contains("materials.run_"));
    let id = m.add_calc_run(&with(serde_json::json!({ "Steel": [1.0, 1.0, 1.0] })), &[]).unwrap();
    let d = description(&m);
    for row in ["structure.modal.mass".to_string(), format!("structure.review.calc.{id}")] {
        let v = known(&d, &row);
        assert!(v.contains("materials.run_outdated") && !v.contains("materials.run_no_density"), "{row}: {v}");
    }
    let id = m.add_calc_run(&with(serde_json::json!({ "Steel": [1.0, 1.0, 0.0] })), &[]).unwrap();
    let d = description(&m);
    for row in ["structure.modal.mass".to_string(), format!("structure.review.calc.{id}")] {
        assert!(known(&d, &row).contains("materials.run_no_density"), "{row}: {}", known(&d, &row));
    }
}

#[test]
fn modal_figures_say_when_the_run_is_old_or_suspect() {
    let (mut m, _) = building(1).unwrap();
    let id = modal_run(&mut m, true);
    let mut run = m.calc_run(id).unwrap().unwrap();
    let shear = |m: &Model| known(&description(m), "structure.modal.shear");
    run.status = "suspect".into();
    run.stats["lost"] = 17300.0.into();
    run.stats["no_density"] = serde_json::json!(["Zz9"]);
    m.add_calc_run(&run, &[]).unwrap();
    assert!(shear(&m).ends_with("note. calc.suspect_lost calc.no_density calc.modal.mass_basis)"), "{}", shear(&m));
    run.stats["modal"].as_object_mut().unwrap().remove("mass");
    run.status = "ok".into();
    m.add_calc_run(&run, &[]).unwrap();
    assert!(shear(&m).contains("calc.modal.old_mass"), "{}", shear(&m));
    assert!(!shear(&m).contains("mass_basis"));
}

#[test]
fn a_run_without_modal_analysis_adds_no_modal_rows() {
    let (mut m, _) = building(1).unwrap();
    modal_run(&mut m, true);
    let run = ddc_model::CalcRun { stats: serde_json::json!({ "modal": null }), ..m.calc_runs().unwrap()[0].clone() };
    m.add_calc_run(&ddc_model::CalcRun { id: 0, ..run }, &[]).unwrap();
    assert!(description(&m).sections.iter().all(|s| s.rows.iter().all(|r| !r.id.contains(".modal."))), "newest run counts");
}

#[test]
fn load_combinations_are_listed_with_rule_and_never_as_checked() {
    use ddc_model::{LoadCase, LoadCombo};
    let mut m = Model::open(":memory:").unwrap();
    let mut ids = vec![];
    for (n, cat) in [("G", "permanent"), ("Q", "imposed_office")] {
        let c = LoadCase {
            id: 0,
            name: n.into(),
            category: cat.into(),
            self_weight: false,
            note: String::new(),
            locked: false,
            src: "manual".into(),
        };
        ids.push(m.add_load_case(&c).unwrap());
    }
    let c = LoadCombo {
        id: 0,
        name: "ULS 1".into(),
        state: "uls".into(),
        generated: true,
        rule: Some("en1990-uk:6.10b lead=imposed".into()),
        locked: false,
        src: "generated".into(),
        terms: vec![(ids[0], 1.25), (ids[1], 1.5)],
    };
    let id = m.add_load_combo(&c).unwrap();
    let d = description(&m);
    let v = known(&d, &format!("structure.combo.{id}"));
    assert_eq!(v, "1.25 G + 1.5 Q; combo.report.rule; combo.report.check");
    let row = d.sections.iter().flat_map(|s| &s.rows).find(|r| r.id == format!("structure.combo.{id}")).unwrap();
    assert_eq!(row.label, "combo.report.label ULS 1 (combo.state.uls)");
    assert_eq!(value(&d, "structure.system"), Fact::Gap);
}
