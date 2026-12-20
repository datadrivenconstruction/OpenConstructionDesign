// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The OpenDocument text file and the drawing register: a package any ODF program opens, with
//! the same chapters, tables and gaps as the Word file, in both reading directions.

use std::collections::BTreeMap;
use std::io::Read;

use ddc_model::{Model, OwnDoc, ProjectInfo, Revision, SheetDef};

use super::dset_fixture::building;
use super::report::*;
use super::report_odt::documents_odt;
use super::LengthUnits::Metric;

fn text(k: &str) -> String {
    match k {
        "doctext.gap" => "[not given: {what}]".into(),
        "doctext.stated" => "{value} (as stated)".into(),
        "doctext.open_see" => "nothing yet, see {chapter}".into(),
        "dset.area.decimal" => ".".into(),
        _ => k.to_string(),
    }
}

fn arabic(k: &str) -> String {
    match k {
        "dset.area.decimal" => ".".into(),
        _ => "وصف المشروع".into(),
    }
}

/// Every part of the package as text (pictures skipped), each parsed as XML on the way.
fn parts(bytes: &[u8]) -> BTreeMap<String, String> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = BTreeMap::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let name = f.name().unwrap().to_string();
        if name.ends_with(".png") {
            continue;
        }
        let mut s = String::new();
        f.read_to_string(&mut s).unwrap();
        if name != "mimetype" {
            roxmltree::Document::parse(&s).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        out.insert(name, s);
    }
    out
}

fn with_sheets() -> Model {
    let (mut m, _) = building(2).unwrap();
    let a = m.add_sheet(&SheetDef::new("A-101", "Ground floor plan")).unwrap();
    m.add_sheet(&SheetDef::new("A-102", "Sections & <elevations>")).unwrap();
    let rev = |mark: &str, date: &str| Revision {
        mark: mark.into(),
        date: date.into(),
        description: "issued".into(),
        author: "AB".into(),
    };
    m.set_revisions(a, &[rev("A", "2026-03-01"), rev("B", "2026-04-02")]).unwrap();
    let mut t = m.doc_texts().unwrap();
    t.documents.insert(REGISTER.into(), OwnDoc { title: "Drawing register".into(), chapters: vec!["register".into()] });
    m.set_doc_texts(&t).unwrap();
    m
}

#[test]
fn the_package_starts_with_its_type_and_lists_every_part() {
    let (m, _) = building(1).unwrap();
    let bytes = documents_odt(&m, &DOCUMENTS, Metric, &text, "en").unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).unwrap();
    let first = z.by_index(0).unwrap();
    assert_eq!(first.name().unwrap(), "mimetype", "the type comes first");
    assert_eq!(first.compression(), zip::CompressionMethod::Stored, "and unpacked");
    drop(first);
    let all = parts(&bytes);
    assert_eq!(all["mimetype"], "application/vnd.oasis.opendocument.text");
    let manifest = roxmltree::Document::parse(&all["META-INF/manifest.xml"]).unwrap();
    let listed: Vec<&str> = manifest
        .descendants()
        .filter_map(|n| n.attributes().find(|a| a.name() == "full-path").map(|a| a.value()))
        .collect();
    for name in all.keys().filter(|n| *n != "mimetype" && !n.starts_with("META-INF/")) {
        assert!(listed.contains(&name.as_str()), "{name} is not in the manifest: {listed:?}");
    }
    for name in &listed {
        assert!(*name == "/" || z.by_name(name).is_ok(), "{name} is in the manifest but not in the file");
    }
}

#[test]
fn the_first_entry_has_no_extra_field_and_the_name_is_where_odf_looks_for_it() {
    let m = with_sheets();
    let bytes = documents_odt(&m, &[DESCRIPTION], Metric, &text, "en").unwrap();
    assert_eq!(&bytes[..4], b"PK\x03\x04");
    assert_eq!(u16::from_le_bytes([bytes[28], bytes[29]]), 0, "no extra field on the mimetype entry");
    assert_eq!(&bytes[30..38], b"mimetype");
    assert_eq!(&bytes[38..38 + 39], b"application/vnd.oasis.opendocument.text", "unpacked, right behind its name");
}

#[test]
fn headings_tables_and_the_project_are_in_the_file_and_escaped() {
    let (mut m, _) = building(2).unwrap();
    m.set_project_info(&ProjectInfo { name: "A & B <House>".into(), ..m.project_info().unwrap() }).unwrap();
    let all = parts(&documents_odt(&m, &DOCUMENTS, Metric, &text, "en").unwrap());
    let content = roxmltree::Document::parse(&all["content.xml"]).unwrap();
    let named = |t: &str| content.descendants().filter(|n| n.tag_name().name() == t).count();
    let d = document(&m, DESCRIPTION, Metric, &text).unwrap();
    let s = document(&m, SPECIFICATION, Metric, &text).unwrap();
    let open = |d: &Document| usize::from(!d.gaps().is_empty());
    assert_eq!(
        named("h"),
        d.sections.len() + s.sections.len() + open(&d) + open(&s),
        "a numbered heading for every chapter and the open points"
    );
    assert!(all["styles.xml"].contains("A &amp; B &lt;House&gt;"), "the header carries the project");
    assert!(all["meta.xml"].contains("<dc:language>en</dc:language>"));
    assert!(all["styles.xml"].contains("<text:page-number"), "page numbers in the footer");
    // every row has as many cells as the table has columns
    for t in content.descendants().filter(|n| n.tag_name().name() == "table") {
        let cols = t.children().filter(|n| n.tag_name().name() == "table-column").count();
        for r in t.descendants().filter(|n| n.tag_name().name() == "table-row") {
            let cells = r.children().filter(|n| n.tag_name().name() == "table-cell").count();
            assert_eq!(cells, cols, "a row of {cells} cells in a table of {cols} columns");
        }
    }
    // the second document starts a page of its own and numbers its headings from one
    assert!(all["content.xml"].contains("text:restart-numbering=\"true\""));
    assert!(all["styles.xml"].contains("fo:break-before=\"page\""));
}

#[test]
fn the_drawing_register_lists_the_sheets_with_their_latest_revision() {
    let m = with_sheets();
    let d = document(&m, REGISTER, Metric, &text).unwrap();
    assert_eq!(d.sections.len(), 1);
    let rows: Vec<&Vec<String>> = d.sections[0].rows.iter().map(|r| &r.cells).collect();
    assert_eq!(rows.len(), 2);
    assert_eq!((rows[0][0].as_str(), rows[0][1].as_str()), ("A-101", "Ground floor plan"));
    assert_eq!((rows[0][3].as_str(), rows[0][4].as_str()), ("B", "2026-04-02"), "the latest revision, not the first");
    assert_eq!(rows[1][3], "", "a sheet nobody revised has no mark");
    let all = parts(&documents_odt(&m, &[REGISTER], Metric, &text, "en").unwrap());
    let c = &all["content.xml"];
    for want in ["A-101", "A-102", "2026-04-02", "Sections &amp; &lt;elevations&gt;"] {
        assert!(c.contains(want), "{want}");
    }
}

#[test]
fn a_project_without_sheets_has_an_empty_register_and_still_a_file() {
    let (mut m, _) = building(1).unwrap();
    let mut t = m.doc_texts().unwrap();
    t.documents.insert(REGISTER.into(), OwnDoc { title: "Drawing register".into(), chapters: vec!["register".into()] });
    m.set_doc_texts(&t).unwrap();
    assert!(document(&m, REGISTER, Metric, &text).unwrap().sections.is_empty());
    let all = parts(&documents_odt(&m, &[REGISTER], Metric, &text, "en").unwrap());
    assert!(all["content.xml"].contains("<office:text>"));
    let empty = Model::open(":memory:").unwrap();
    parts(&documents_odt(&empty, &[DESCRIPTION, ROOM_BOOK], Metric, &text, "en").unwrap());
}

#[test]
fn a_right_to_left_file_turns_pages_paragraphs_and_tables() {
    let m = with_sheets();
    let all = parts(&documents_odt(&m, &DOCUMENTS, Metric, &arabic, "ar").unwrap());
    assert!(all["styles.xml"].contains("style:writing-mode=\"rl-tb\""));
    assert!(all["content.xml"].matches("style:writing-mode=\"rl-tb\"").count() >= 1, "tables turn too");
    assert!(all["styles.xml"].contains("fo:language=\"ar\""));
    let latin = parts(&documents_odt(&m, &DOCUMENTS, Metric, &text, "en").unwrap());
    assert!(!latin["styles.xml"].contains("rl-tb") && !latin["content.xml"].contains("rl-tb"));
}

#[test]
fn spaces_tabs_and_markup_characters_survive_in_a_paragraph() {
    use super::report_odt::documents_odt_ctl;
    let (mut m, _) = building(1).unwrap();
    let mut t = ddc_model::DocTexts::default();
    t.texts.insert("building".into(), "two  spaces\tand a tab, <b> & \u{1} done".into());
    m.set_doc_texts(&t).unwrap();
    let all = parts(&documents_odt_ctl(&m, &[DESCRIPTION], Metric, &text, "de-CH", None).unwrap());
    let c = &all["content.xml"];
    assert!(c.contains("two <text:s text:c=\"1\"/>spaces"), "{c}");
    assert!(c.contains("<text:tab/>") && c.contains("&lt;b&gt; &amp;"));
    assert!(all["styles.xml"].contains("fo:language=\"de\" fo:country=\"CH\""));
}

#[test]
fn pictures_go_into_the_package_with_their_frames() {
    let (m, _) = building(2).unwrap();
    let bytes = documents_odt(&m, &[ROOM_BOOK], Metric, &text, "en").unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).unwrap();
    let mut b = vec![];
    Read::read_to_end(&mut z.by_name("Pictures/image1.png").unwrap(), &mut b).unwrap();
    assert!(b.starts_with(b"\x89PNG"));
    let all = parts(&bytes);
    assert!(all["content.xml"].contains("xlink:href=\"Pictures/image1.png\""));
    assert!(all["META-INF/manifest.xml"].contains("Pictures/image1.png"));
}

/// A sample for the ODF validator of the CI: written where `DDC_ODT_OUT` says.
#[test]
fn odt_sample_for_the_validator() {
    let Ok(dir) = std::env::var("DDC_ODT_OUT") else { return };
    let m = with_sheets();
    let keys = documents(&m).unwrap();
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    std::fs::create_dir_all(&dir).unwrap();
    for (name, f) in [("en", &text as &dyn Fn(&str) -> String), ("ar", &arabic as &dyn Fn(&str) -> String)] {
        let bytes = documents_odt(&m, &keys, Metric, f, name).unwrap();
        std::fs::write(std::path::Path::new(&dir).join(format!("sample_{name}.odt")), bytes).unwrap();
    }
}

#[test]
fn the_contents_is_a_field_for_one_document_and_lines_for_several() {
    let (m, _) = building(2).unwrap();
    let one = parts(&documents_odt(&m, &[DESCRIPTION], Metric, &text, "en").unwrap());
    let c = &one["content.xml"];
    assert!(c.contains("<text:table-of-content ") && c.contains("<text:index-body>"));
    let doc = roxmltree::Document::parse(c).unwrap();
    let entries = doc.descendants().filter(|n| n.tag_name().name() == "p").filter(|n| n.attribute((
        "urn:oasis:names:tc:opendocument:xmlns:text:1.0",
        "style-name",
    )) == Some("ContentsEntry")).count();
    let heads = doc.descendants().filter(|n| n.tag_name().name() == "h").count();
    assert_eq!(entries, heads, "an entry for every heading");
    let two = parts(&documents_odt(&m, &DOCUMENTS, Metric, &text, "en").unwrap());
    assert!(!two["content.xml"].contains("table-of-content") && two["content.xml"].contains("ContentsEntry"));
}
