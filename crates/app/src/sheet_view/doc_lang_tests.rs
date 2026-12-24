// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Document language: sheet words, title blocks, schedules on sheets and tags follow the
//! project setting (else the interface language), for any locale and either standard.
use super::dset::build_drawing_set;
use super::*;
use ddc_io::sheets::dset_fixture::{build_into, build_unmarked_into};

fn editor() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    build_into(&mut ed.model, 1).unwrap();
    ed.reload().unwrap();
    ed
}

fn sheet(ed: &mut Editor, standard: &str) -> i64 {
    let mut d = SheetDef::new(&format!("X-{}", ed.model.sheets().unwrap().len() + 1), "Plan");
    d.standard = standard.into();
    let id = ed.model.add_sheet(&d).unwrap();
    let r = Revision {
        mark: "1".into(),
        date: "01.01.2026".into(),
        description: "issue".into(),
        author: "AB".into(),
    };
    ed.model.set_revisions(id, &[r]).unwrap();
    id
}

/// Texts of the sheet as the canvas, the preview and the PDF/DXF output draw it.
fn words(ed: &Editor, id: i64) -> Vec<String> {
    let c = composed(&mut Sheets::default(), ed, id).unwrap();
    c.drawing
        .marks
        .iter()
        .filter_map(|(_, m)| match m {
            Mark::Text { s, .. } => Some(s.clone()),
            _ => None,
        })
        .collect()
}

/// `f` with the stored document language `code` and the interface in Russian or English.
fn in_lang<R>(ed: &mut Editor, code: Option<&str>, ui_ru: bool, f: impl FnOnce(&Editor) -> R) -> R {
    ed.model.set_document_lang(code).unwrap();
    crate::with_test_lang(ui_ru, || f(ed))
}

fn has(w: &[String], s: &str) -> bool {
    w.iter().any(|x| x == s)
}

#[test]
fn sheet_and_title_block_words_follow_the_document_language() {
    let mut ed = editor();
    let g = sheet(&mut ed, "gost");
    // no setting: the interface language; Russian GOST sheets keep their words
    let ru = in_lang(&mut ed, None, true, |ed| words(ed, g));
    for w in ["Изменения", "Изм.", "Кол.уч.", "№ док.", "Н.контр.", "Стадия", "Листов"] {
        assert!(has(&ru, w), "{w}: {ru:?}");
    }
    let en = in_lang(&mut ed, None, false, |ed| words(ed, g));
    for w in ["Revisions", "Rev.", "Qty", "Doc. No.", "Stage", "Sheets"] {
        assert!(has(&en, w), "{w}: {en:?}");
    }
    assert!(!has(&en, "Изм.") && !has(&en, "Листов"));
    // a stored language wins over the interface, whichever it is
    let de = in_lang(&mut ed, Some("de"), true, |ed| words(ed, g));
    assert!(has(&de, "Revisionen") && has(&de, "Beschreibung"), "{de:?}");
    assert!(!has(&de, "Изменения") && !has(&de, "Изм."));
    let ja = in_lang(&mut ed, Some("ja"), false, |ed| words(ed, g));
    assert!(has(&ja, "改訂") && has(&ja, "内容"), "{ja:?}");
    assert!(!has(&ja, "Revisions"));
}

#[test]
fn iso_title_block_is_written_in_the_document_language_and_fits_its_cells() {
    let mut ed = editor();
    let s = sheet(&mut ed, "iso");
    let cells = io::stamp_cells("iso", "A3", true).unwrap();
    assert!(cells.len() >= 16);
    let mut seen = std::collections::BTreeSet::new();
    // any interface language: the document's own wins
    for (code, lang) in [("en", Lang::En), ("de", Lang::De), ("ar", Lang::Ar)] {
        let all = in_lang(&mut ed, Some(code), true, |ed| words(ed, s));
        for c in &cells {
            let key = format!("sheets.std.iso.{}", c.key);
            let label = crate::tr_in(lang, &key, &[]);
            assert_ne!(label, key, "{code}: no words");
            assert!(has(&all, &label), "{code}: {key} is not \"{label}\": {all:?}");
            assert!(io::text_width(&label, 1.8) <= c.rect[2] - 2.0, "{code}: \"{label}\" is wider than its cell");
            seen.insert((code, label));
        }
        assert!(has(&all, &crate::tr_in(lang, "sheets.paper.revisions", &[])), "{code}: {all:?}");
    }
    let of = |code: &str| seen.iter().filter(|w| w.0 == code).map(|w| w.1.clone()).collect::<std::collections::BTreeSet<_>>();
    assert_eq!(of("de").intersection(&of("en")).cloned().collect::<Vec<_>>(), ["Rev."], "the same word in both");
}

#[test]
fn sheet_schedules_follow_the_document_language() {
    let mut ed = editor();
    for (code, ui_ru, title, width) in [
        (None, false, "Doors", "Width, mm"),
        (None, true, "Двери", "Ширина, мм"),
        (Some("de"), false, "Türen", "Breite, mm"),
        (Some("ja"), true, "ドア", "幅, mm"),
    ] {
        let t = in_lang(&mut ed, code, ui_ru, |ed| schedule_table(ed, "doors").unwrap());
        // doors placed without a scope list the whole building and say so in the document language
        let all = match title {
            "Двери" => "всё здание",
            "Türen" => "ganzes Gebäude",
            "ドア" => "建物全体",
            _ => "whole building",
        };
        assert_eq!(t.title, format!("{title} ({all})"), "{code:?}");
        assert!(t.header.iter().any(|h| h == width), "{code:?}: {:?}", t.header);
    }
}

#[test]
fn drawing_set_tags_follow_the_document_language() {
    for (code, ui_ru, want) in [(None, false, "D1"), (None, true, "Д1"), (Some("de"), false, "T1")] {
        let mut ed = Editor::new_in_memory().unwrap();
        build_unmarked_into(&mut ed.model, 1).unwrap();
        ed.reload().unwrap();
        ed.model.set_document_lang(code).unwrap();
        crate::with_test_lang(ui_ru, || {
            build_drawing_set(&mut ed, DsetDialog::default().options(), ui_ru).unwrap();
        });
        let tb = crate::with_test_lang(ui_ru, || schedule::build_building(&ed, Cat::Doors));
        let tags: Vec<String> = tb
            .rows
            .iter()
            .map(|r| ed.model.mark(ddc_model::TagHost::Opening(r.id)).unwrap())
            .collect();
        assert!(tags.iter().any(|t| t == want), "{code:?}: {tags:?}");
    }
}

#[test]
fn north_and_east_letters_follow_the_document_language() {
    let fmt = |l: Lang, standard: &str| {
        let w = |k: &str| crate::tr_in(l, k, &[]);
        let f = io::anno_fmt(standard, Some(&w));
        (f.north, f.east)
    };
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(fmt(Lang::Ru, "gost"), pair("С", "В"));
    assert_eq!(fmt(Lang::En, "gost"), pair("N", "E"));
    assert_eq!(fmt(Lang::Ru, "iso"), pair("N", "E"));
    assert_eq!(fmt(Lang::Ja, "gost"), pair("北", "東"));
    // a catalog without the word: the norm's own letter, never the key
    let echo = |k: &str| k.to_string();
    assert_eq!(io::anno_fmt("gost", Some(&echo)).north, "С");
    assert_eq!(io::anno_fmt("gost", None).north, "С");
}

#[test]
fn title_block_takes_project_info_in_drawing_language() {
    let mut ed = editor();
    let info = ddc_model::ProjectInfo {
        name: "Haus Müller".into(),
        client: "Familie Müller".into(),
        author: "A. Beispiel".into(),
        ..Default::default()
    };
    ed.model.set_project_info(&info).unwrap();
    let g = sheet(&mut ed, "gost");
    let i = sheet(&mut ed, "iso");
    // drawing language German while the interface is Russian: values from the project
    // information, labels in German; the ISO norm keeps its own fixed labels
    let gw = in_lang(&mut ed, Some("de"), true, |ed| words(ed, g));
    assert!(gw.iter().any(|w| w.contains("Haus Müller")), "{gw:?}");
    assert!(has(&gw, "Revisionen") && !has(&gw, "Изм."), "{gw:?}");
    let iw = in_lang(&mut ed, Some("de"), true, |ed| words(ed, i));
    assert!(has(&iw, "Familie Müller") && has(&iw, "A. Beispiel"), "{iw:?}");
    // an English drawing shows the same values with English labels
    let ew = in_lang(&mut ed, Some("en"), true, |ed| words(ed, g));
    assert!(ew.iter().any(|w| w.contains("Haus Müller")) && has(&ew, "Revisions"), "{ew:?}");
}

#[test]
fn plans_and_files_twice_keeps_one_set() {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.model.add_level("Level 2", 3.0).unwrap();
    let levels: Vec<i64> = ed.model.level_list().unwrap().iter().map(|l| l.0).collect();
    let tpl = SheetDef::new("A-101", "Plan");
    // the sheets-per-level command run again once a level has been added
    let a = ed.model.add_plan_sheets_to_set("Level plans", &tpl, &levels[..1], 100.0, (200.0, 150.0)).unwrap();
    let b = ed.model.add_plan_sheets_to_set("Level plans", &tpl, &levels[1..], 100.0, (200.0, 150.0)).unwrap();
    assert_eq!(a.0, b.0, "the second run joins the first set");
    let sets = ed.model.sheet_sets().unwrap();
    assert_eq!(sets.len(), 1, "{sets:?}");
    assert_eq!(sets[0].1, "Level plans");
    assert_eq!(sets[0].2.len(), 2);
    // the drawing set of Plans and files: two runs in a row give the same sheets
    let mut ed = editor();
    let mut count = vec![];
    for _ in 0..2 {
        crate::with_test_lang(false, || build_drawing_set(&mut ed, super::dset::DsetDialog::default().options(), false)).unwrap();
        count.push((ed.model.sheets().unwrap().len(), ed.model.sheet_sets().unwrap().len()));
    }
    assert_eq!(count[0], count[1], "{count:?}");
}

#[test]
fn the_din277_schedule_on_a_sheet_reads_in_english_and_german() {
    use ddc_model::{LayerSpec, RoomSpec, WallSpec};
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.model.add_level("L1", 0.0).unwrap();
    let wt = ed.model.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let c = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    let specs: Vec<WallSpec> = (0..4)
        .map(|k| WallSpec { a: c[k], b: c[(k + 1) % 4], level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: Some(0.0) })
        .collect();
    ed.model.add_walls(&specs).unwrap();
    ed.model
        .add_room(&RoomSpec { level: lv, name: "Corridor".into(), number: "1".into(), point: (3.0, 2.0), height: 3.0 })
        .unwrap();
    ed.reload().unwrap();
    let s = sheet(&mut ed, "iso");
    place(&mut ed, s, &Payload::Schedule(io::AREA_PLAN.into()), (40.0, 250.0), 0.0).unwrap();
    let en = in_lang(&mut ed, None, false, |ed| words(ed, s));
    for w in ["VF circulation area", "NRF net room area", "BGF gross floor area"] {
        assert!(has(&en, w), "{w}: {en:?}");
    }
    assert!(!has(&en, "VF Verkehrsfläche"), "{en:?}");
    let de = in_lang(&mut ed, Some("de"), false, |ed| words(ed, s));
    for w in ["VF Verkehrsfläche", "NRF Netto-Raumfläche", "BGF Brutto-Grundfläche"] {
        assert!(has(&de, w), "{w}: {de:?}");
    }
    assert!(!has(&de, "VF circulation area"), "{de:?}");
}
