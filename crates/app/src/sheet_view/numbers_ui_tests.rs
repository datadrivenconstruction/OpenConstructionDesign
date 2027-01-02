// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Sheet numbers and DWG layers from their windows: refusals in words, one undo step each.
use super::*;

fn numbers(ed: &Editor) -> Vec<String> {
    ed.model.sheets().unwrap().into_iter().map(|s| s.1.number).collect()
}

#[test]
fn ticked_sheets_get_the_pattern_in_one_undo_step() {
    let mut ed = Editor::new_in_memory().unwrap();
    let ids: Vec<i64> = ["1", "2", "B-002"].iter().map(|n| ed.model.add_sheet(&SheetDef::new(n, "Plan")).unwrap()).collect();
    let mut w = NumbersWin::new(&ed, ids[..2].to_vec());
    w.text = "B".into();
    assert!(w.plan(&ed, false).unwrap_err().contains("A-###"));
    (w.text, w.first) = ("B-###".into(), 1.0);
    assert!(w.plan(&ed, false).unwrap_err().contains("B-002"), "another sheet has it");
    assert!(numbers_ui::apply(&mut ed, false, &w).is_err());
    assert_eq!(numbers(&ed), ["1", "2", "B-002"]);
    w.text = "b-###".into();
    assert!(w.plan(&ed, false).unwrap_err().contains("B-002"), "letter case makes no new number");
    w.text = "B-###".into();
    w.first = 10.0;
    numbers_ui::apply(&mut ed, false, &w).unwrap();
    assert_eq!(numbers(&ed), ["B-010", "B-011", "B-002"]);
    let words = numbers_ui::issue_words(&ed, false);
    assert!(words.len() == 1 && words[0].contains("B-002") && words[0].contains('7'), "{words:?}");
    ed.undo();
    assert_eq!(numbers(&ed), ["1", "2", "B-002"]);
    assert_eq!(ed.model.sheet_number_pattern().unwrap(), None);
}

#[test]
fn a_layer_table_is_saved_in_one_undo_step() {
    let mut ed = Editor::new_in_memory().unwrap();
    let mut w = LayersWin::new(&ed, false);
    for row in 0..ddc_io::sheets::LAYERS.len() {
        let l = layers_ui::row_label(false, row);
        assert!(!l.is_empty() && !l.contains("dwg_layers.") && !l.contains("topo.") && !l.ends_with(':'), "{l}");
    }
    w.table.rows[2].name = "Walls".into();
    layers_ui::save(&mut ed, false, &w.table).unwrap();
    assert_eq!(LayersWin::new(&ed, false).table, w.table);
    w.table.rows[2].name = "a/b".into();
    assert!(!layers_ui::issue_text(false, &w.table.issues()[0]).starts_with("dwg_layers."));
    assert!(layers_ui::save(&mut ed, false, &w.table).is_err());
    ed.undo();
    assert_eq!(io::dwg_layers(&ed.model).unwrap(), None);
}

#[test]
fn an_edited_layer_table_is_not_lost_without_an_answer() {
    use kit::Unsaved::{Discard, Keep, Save};
    use layers_ui::Next;
    let mut ed = Editor::new_in_memory().unwrap();
    let mut w = LayersWin::new(&ed, false);
    assert!(!w.close(), "nothing edited: it closes at once");
    let standard = w.table.clone();
    w.table.rows[2].name = "Walls".into();
    let mine = w.table.clone();
    for next in [Next::Close, Next::Take(standard.clone())] {
        assert!(w.leave(next) && w.ask.is_some());
        assert!(w.answer(&mut ed, false, Keep) && w.ask.is_none());
        assert_eq!(w.table, mine);
    }
    assert_eq!(io::dwg_layers(&ed.model).unwrap(), None, "nothing was written");
    // a refused save keeps window and table
    w.table.rows[2].name = "a/b".into();
    assert!(w.close() && w.answer(&mut ed, false, Save));
    assert_eq!(w.table.rows[2].name, "a/b");
    w.table = mine.clone();
    assert!(w.close() && !w.answer(&mut ed, false, Save), "saved and closed");
    assert_eq!(io::dwg_layers(&ed.model).unwrap(), Some(mine.clone()));
    // a loaded table replaces the edits after Discard, and is itself not saved yet
    w.table.rows[0].name = "Edited".into();
    assert!(w.leave(Next::Take(standard.clone())) && w.answer(&mut ed, false, Discard));
    assert_eq!(w.table, standard);
    assert!(w.dirty());
}

#[test]
fn a_wrong_layer_file_is_named_in_the_language_of_the_window() {
    use ddc_io::sheets::{LayerFileError as E, LayerTable};
    let row = |r: &str| format!(r#"{{"format":"ocd.dwg_layers","version":1,"rows":[{r}]}}"#);
    let files = [
        (" ".repeat(ddc_io::sheets::LAYER_FILE_MAX + 1), E::Size),
        ("{}".into(), E::Format),
        (row("").replace(":1", ":3"), E::Version("3".into())),
        (row(r#"{"part":"x","name":"y"}"#), E::Part(1, "x".into())),
        (row(r#"{"part":"Cut"}"#), E::Value(2)),
    ];
    for (text, want) in files {
        let e = LayerTable::from_text(&text).unwrap_err();
        assert_eq!(e, want);
        let (en, ru) = (layers_ui::file_error_text(false, &e), layers_ui::file_error_text(true, &e));
        assert!(!en.starts_with("dwg_layers.") && en != ru, "{en} / {ru}");
        assert!(ru.chars().any(|c| ('а'..='я').contains(&c)), "{ru}");
    }
}

#[test]
fn every_layer_row_has_a_name_in_the_language_of_the_window() {
    let mut ed = Editor::new_in_memory().unwrap();
    let mut w = LayersWin::new(&ed, false);
    let rows = w.table.rows.len();
    for i in 0..rows + w.table.cats.len() {
        let (en, ru) = (layers_ui::row_label(false, i), layers_ui::row_label(true, i));
        assert!(!en.contains("dwg_layers.") && !en.contains("view_gfx.") && en != ru, "{en} / {ru}");
    }
    w.table = io::LayerTable::by_category();
    layers_ui::save(&mut ed, false, &w.table).unwrap();
    assert_eq!(LayersWin::new(&ed, false).table, w.table);
    w.table.cats[0].name = "a/b".into();
    let why = layers_ui::issue_text(false, &w.table.issues()[0]);
    assert!(why.starts_with(&layers_ui::row_label(false, rows)), "{why}");
    ed.undo();
    assert_eq!(io::dwg_layers(&ed.model).unwrap(), None);
}
