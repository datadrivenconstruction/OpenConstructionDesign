// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Pen set window: row actions keep the table valid, refusals read in the interface language,
//! save, import and delete are one undo step each and the drawing set window follows the set.
use super::dset::DsetDialog;
use super::pens_ui::{delete, import_text, issue_text, save, PenEditor};
use super::*;
use ddc_io::sheets::{PenIssue, PEN_ROWS_MAX};

#[test]
fn row_actions_keep_the_table_valid_up_to_its_limit() {
    let ed = Editor::new_in_memory().unwrap();
    let mut e = PenEditor::fresh(&ed.model, "iso", false);
    assert!(e.issues(&ed.model).is_empty(), "{:?}", e.issues(&ed.model));
    for _ in 0..PEN_ROWS_MAX + 2 {
        e.add_row();
    }
    assert_eq!(e.set.rows.len(), PEN_ROWS_MAX);
    assert!(e.issues(&ed.model).is_empty(), "{:?}", e.issues(&ed.model));
    let last = e.set.rows.len() - 1;
    e.remove_row(last);
    assert!(e.set.rows.last().unwrap().max.is_none(), "the row before takes every coarser scale");
    while e.set.rows.len() > 1 {
        e.remove_row(0);
    }
    e.remove_row(0);
    assert_eq!(e.set.rows.len(), 1, "the last row stays");
    assert!(e.issues(&ed.model).is_empty());
    e.reset_rows();
    assert_eq!(e.set.rows, ddc_io::sheets::PenSet::from_profile("x", "iso").unwrap().rows);
}

#[test]
fn refusals_name_the_column_in_the_interface_language() {
    let i = PenIssue::Value { row: 1, col: "dim_text", got: 40.0 };
    let en = crate::with_test_lang(false, || issue_text(false, &i));
    assert_eq!(en, "Row 2, Dimension text: 40 mm; allowed from 1 to 20 mm");
    let ru = crate::with_test_lang(true, || issue_text(true, &i));
    assert!(ru.contains("Текст размеров") && ru.contains("40"), "{ru}");
}

#[test]
fn save_import_and_delete_are_one_undo_step_each() {
    let mut ed = Editor::new_in_memory().unwrap();
    let mut e = PenEditor::fresh(&ed.model, "gost", false);
    e.set.name = "Site".into();
    e.set.rows[0].w.cut = 1.2;
    assert_eq!(save(&mut ed, &e, false).unwrap(), "Site");
    let text = ddc_io::sheets::pen_set_template(&e.set);
    assert_eq!(import_text(&mut ed, &text, false).unwrap(), "Site (2)");
    let names = |ed: &Editor| -> Vec<String> { io::pen_sets(&ed.model).unwrap().into_iter().map(|p| p.name).collect() };
    assert_eq!(names(&ed), ["Site", "Site (2)"]);
    delete(&mut ed, "Site", false).unwrap();
    assert_eq!(names(&ed), ["Site (2)"]);
    ed.undo();
    assert_eq!(names(&ed), ["Site", "Site (2)"]);
    ed.undo();
    assert_eq!(names(&ed), ["Site"]);
    // a bad template is refused in words and adds nothing
    let e = import_text(&mut ed, "{\"format\":\"ocd.pen_set\",\"version\":1}", false).unwrap_err();
    assert!(e.contains("name: missing"), "{e}");
    assert_eq!(names(&ed), ["Site"]);
    // a refused save names the issue and writes nothing
    let mut bad = PenEditor::of(io::pen_set(&ed.model, "Site").unwrap().unwrap());
    bad.set.rows[0].w.thin = 0.0;
    assert!(save(&mut ed, &bad, false).unwrap_err().contains("thin: 0 mm"));
    assert_eq!(io::pen_set(&ed.model, "Site").unwrap().unwrap().rows[0].w.cut, 1.2);
}

#[test]
fn the_drawing_set_button_stands_before_the_preview_is_there() {
    fn has(sh: &egui::Shape, s: &str) -> bool {
        match sh {
            egui::Shape::Text(t) => t.galley.text().contains(s),
            egui::Shape::Vec(v) => v.iter().any(|x| has(x, s)),
            _ => false,
        }
    }
    let ed = Editor::new_in_memory().unwrap();
    let mut app = crate::shell::EditorApp::new(ed, None, "test".into());
    let mut d = DsetDialog::default();
    d.preview = Some(Err("not ready".into()));
    let ctx = crate::layout_contract::font_ctx();
    let mut seen = false;
    for _ in 0..4 {
        let size = egui::vec2(1280.0, 900.0);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        let out = ctx.run(input, |c| {
            super::dset::dset_window(c, &mut app, false, &mut d);
        });
        let label = super::msg(false, "dset.dlg.apply", &[]);
        seen = out.shapes.iter().any(|c| has(&c.shape, &label));
    }
    assert!(seen, "the window shows the button that makes the set");
}

/// While the preview is being made the button stands but is off: a click starts nothing.
#[test]
fn a_click_on_the_drawing_set_button_waits_for_the_preview() {
    fn find(sh: &egui::Shape, s: &str) -> Option<egui::Pos2> {
        match sh {
            egui::Shape::Text(t) if t.galley.text() == s => Some(t.visual_bounding_rect().center()),
            egui::Shape::Vec(v) => v.iter().find_map(|x| find(x, s)),
            _ => None,
        }
    }
    let ed = Editor::new_in_memory().unwrap();
    let mut app = crate::shell::EditorApp::new(ed, None, "test".into());
    let mut d = DsetDialog::default();
    let ctx = crate::layout_contract::font_ctx();
    let label = super::msg(false, "dset.dlg.apply", &[]);
    let mut at = None;
    // the job waits on its worker: the preview is being made for as long as the test needs
    let go = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    crate::export_job::HOLD.with(|h| *h.borrow_mut() = Some(go.clone()));
    for i in 0..9 {
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let events = match (i, at) {
            (5, Some(p)) => vec![egui::Event::PointerMoved(p)],
            (6, Some(p)) => vec![press(p, true)],
            (7, Some(p)) => vec![press(p, false)],
            _ => vec![],
        };
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0));
        let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        let mut open = false;
        let out = ctx.run(input, |c| {
            open = super::dset::dset_window(c, &mut app, false, &mut d);
        });
        assert!(d.preview.is_none(), "the preview is still being made");
        assert!(open && d.err.is_empty(), "frame {i}: the click did something: {}", d.err);
        if i < 5 {
            at = out.shapes.iter().find_map(|c| find(&c.shape, &label));
        }
    }
    go.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(at.is_some(), "the button stands while the preview is made");
}

#[test]
fn the_drawing_set_window_passes_the_chosen_set() {
    let mut d = DsetDialog::default();
    assert_eq!(d.options().pens, "");
    d.set_pens("Site");
    assert_eq!(d.options().pens, "Site");
    assert!(d.options().pen_set.is_none());
}
