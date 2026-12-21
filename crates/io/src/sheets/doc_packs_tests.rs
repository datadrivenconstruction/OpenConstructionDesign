// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Template packs: every shipped pack parses, fits the documents of a real model, is filled from
//! the model and never overwrites what a person wrote.

use ddc_model::{DocTexts, Model, ProjectInfo};

use super::doc_packs::{apply_doc_pack, doc_packs};
use super::dset_fixture::building;
use super::report::*;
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

#[test]
fn the_shipped_packs_are_german_english_and_russian_in_order() {
    let ids: Vec<String> = doc_packs().into_iter().map(|p| p.id).collect();
    assert_eq!(ids, ["de", "en", "ru"]);
    assert!(doc_packs().iter().all(|p| !p.name.trim().is_empty()));
}

#[test]
fn every_pack_applies_to_a_model_and_fills_its_places_from_it() {
    for p in doc_packs() {
        let (mut m, _) = building(2).unwrap();
        m.set_project_info(&ProjectInfo { name: "House".into(), address: "Main St".into(), client: "Client Ltd".into(), ..m.project_info().unwrap() })
            .unwrap();
        let set = apply_doc_pack(&mut m, &p.id, true, Metric, &text).unwrap_or_else(|e| panic!("{}: {}", p.id, e.0));
        assert!(set.contains(&"doc:description".to_string()) && set.contains(&"summary".to_string()), "{}: {set:?}", p.id);
        let d = document(&m, DESCRIPTION, Metric, &text).unwrap();
        assert!(d.unsourced.is_empty(), "{}: unsourced figures {:?}", p.id, d.unsourced);
        let summary = d.sections.iter().find(|s| s.id == "summary").unwrap();
        assert!(summary.own, "{}: the pack's prose is used", p.id);
        assert!(summary.prose.contains("Main St") && summary.prose.contains("Client Ltd"), "{}: {}", p.id, summary.prose);
        assert!(!summary.prose.contains('{'), "{}: a place left unfilled: {}", p.id, summary.prose);
        let titles: Vec<String> =
            [DESCRIPTION, ROOM_BOOK, REGISTER].iter().map(|k| document_title(&m, k, &text).unwrap()).collect();
        assert!(titles.iter().all(|t| !t.starts_with("doctext.")), "{}: {titles:?}", p.id);
    }
}

#[test]
fn a_pack_changes_the_titles_per_country() {
    let title = |id: &str| {
        let (mut m, _) = building(1).unwrap();
        apply_doc_pack(&mut m, id, true, Metric, &text).unwrap();
        (document_title(&m, DESCRIPTION, &text).unwrap(), document_title(&m, REGISTER, &text).unwrap())
    };
    assert_eq!(title("de"), ("Erläuterungsbericht".to_string(), "Planverzeichnis".to_string()));
    assert_eq!(title("en"), ("Explanatory note".to_string(), "Drawing register".to_string()));
}

#[test]
fn what_a_person_wrote_stays_unless_the_pack_is_asked_to_replace_it() {
    let (mut m, _) = building(1).unwrap();
    let mut mine = DocTexts::default();
    mine.texts.insert("site".into(), "My own words about {site.address}.".into());
    m.set_doc_texts(&mine).unwrap();
    apply_doc_pack(&mut m, "en", true, Metric, &text).unwrap();
    let t = m.doc_texts().unwrap();
    assert_eq!(t.texts["site"], "My own words about {site.address}.");
    assert!(t.texts.contains_key("building"), "the rest of the pack came");
    assert!(apply_doc_pack(&mut m, "en", true, Metric, &text).is_ok());
    assert!(!m.set_doc_texts(&t).unwrap(), "applying it again changes nothing");
    apply_doc_pack(&mut m, "en", false, Metric, &text).unwrap();
    assert_ne!(m.doc_texts().unwrap().texts["site"], "My own words about {site.address}.");
}

#[test]
fn an_unknown_pack_is_refused_with_the_list_and_an_empty_model_is_fine() {
    let (mut m, _) = building(1).unwrap();
    let e = apply_doc_pack(&mut m, "xx", true, Metric, &text).unwrap_err().0;
    assert!(e.contains("de, en, ru"), "{e}");
    assert_eq!(m.doc_texts().unwrap(), DocTexts::default(), "a refused pack stores nothing");
    let mut empty = Model::open(":memory:").unwrap();
    apply_doc_pack(&mut empty, "de", true, Metric, &text).unwrap();
    assert!(document(&empty, DESCRIPTION, Metric, &text).is_ok());
}

#[test]
fn a_pack_is_one_undo_step() {
    let (mut m, _) = building(1).unwrap();
    apply_doc_pack(&mut m, "ru", true, Metric, &text).unwrap();
    assert!(m.doc_texts().unwrap().texts.contains_key("summary"));
    m.undo().unwrap();
    assert_eq!(m.doc_texts().unwrap(), DocTexts::default());
}
