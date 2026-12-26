// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! No table name, key or word of the element API reaches a person: the titles and values of the
//! bar over a selection, in every language, and everything drawn with each kind selected.

use super::*;
use crate::geom_props::tests::fixture;
use crate::shell::EditorApp;
use ddc_ui::i18n::Lang;

/// Words the element API writes; a person reads a translation of each.
const WORDS: &[&str] = &["center", "exterior", "interior", "butt", "miter", "square", "none", "path", "straight"];

fn raw(text: &str) -> bool {
    let t = text.trim();
    let token = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.';
    let key = t.len() > 3
        && t.starts_with(|c: char| c.is_ascii_lowercase())
        && t.chars().all(token)
        && (t.contains('_') || t.matches('.').count() > 1);
    WORDS.contains(&t) || crate::elem::FAMILIES.iter().any(|f| f.table == t) || key
}

#[test]
fn every_kind_and_every_listed_word_has_a_name_in_every_language() {
    for &lang in Lang::ALL {
        crate::with_test_locale(lang, || {
            for f in crate::elem::FAMILIES {
                let name = kind_title(f.table);
                assert!(!name.contains('_') && !name.contains("elem.") && name != f.table, "{lang:?} {}: {name}", f.table);
            }
            for &(field, value, key) in CHOICES {
                let label = choices(field).into_iter().find(|c| c.0 == value).map(|c| c.1).unwrap_or_default();
                assert!(!label.is_empty() && label != key && label != value, "{lang:?} {field}={value}: {label}");
            }
            for host in ["stair 5 left", "slab 2 edge", "path"] {
                assert!(!raw(&host_title(host)) && !host_title(host).contains("elem."), "{lang:?} {host}");
            }
        });
    }
}

/// A new text value on the bar is either free text of a person or a translated list.
#[test]
fn a_text_value_of_the_bar_is_free_text_or_a_translated_list() {
    let fx = fixture();
    for (table, id) in fx.ids.iter() {
        let Some(f) = by_table(table) else { continue };
        for field in fields(&fx.ed.model, &[(f.table, *id)]) {
            let known = FREE_TEXT.contains(&field.name) || !choices(field.name).is_empty() || field.name == "host";
            assert!(field.kind != "text" || known, "{table}.{}: a raw word would be shown", field.name);
        }
    }
}

fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
    match shape {
        egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
        egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
        _ => {}
    }
}

/// The raw words drawn with `table` selected, in `lang`; `planted` is painted over the app as
/// a label that leaked would be.
fn raw_over(lang: Lang, table: &str, sel: Sel, planted: Option<&str>) -> Vec<String> {
    let mut bad = vec![];
    crate::with_test_locale(lang, || {
        let mut fx = fixture();
        fx.ed.set_mode(crate::wall_tool::Mode::Select);
        fx.ed.selection = vec![sel];
        let mut app = EditorApp::new(fx.ed, None, "test".into());
        app.prefs.start_screen = false;
        app.prefs.onboarded = true;
        app.prefs.props_open = true;
        app.prefs.ctx_bar = "full".into();
        let ctx = egui::Context::default();
        ddc_ui::theme::install_fonts(&ctx);
        for i in 0..8u32 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1080.0))),
                time: Some(1.0 + f64::from(i) * 0.1),
                ..Default::default()
            };
            let out = ctx.run(input, |c| {
                app.ui(c, None);
                if let Some(word) = planted {
                    egui::Area::new(egui::Id::new("planted")).show(c, |ui| ui.label(word));
                }
            });
            if i == 7 {
                let mut seen = vec![];
                out.shapes.iter().for_each(|c| texts(&c.shape, &mut seen));
                bad.extend(seen.into_iter().filter(|t| raw(t)).map(|t| format!("{table}: {t}")));
            }
        }
    });
    bad
}

#[test]
fn nothing_drawn_over_a_selected_element_is_a_raw_word() {
    let kinds: Vec<(String, i64)> = fixture().ids.iter().map(|(t, id)| (t.to_string(), *id)).collect();
    let mut bad = vec![];
    let mut drawn = vec![];
    for (table, id) in kinds {
        let Some(sel) = crate::clip_tools::sel_of(&table, id) else { continue };
        bad.extend(raw_over(Lang::Ru, &table, sel, None));
        drawn.push(table);
    }
    assert!(["wall", "grid"].iter().all(|k| drawn.iter().any(|t| t == k)), "not drawn: {drawn:?}");
    assert!(bad.is_empty(), "raw words on screen: {bad:?}");
}

/// A wall and a grid selected draw no raw word in any language.
#[test]
fn a_selected_wall_or_grid_draws_no_raw_word_in_any_language() {
    let fx = fixture();
    let mut bad = vec![];
    for table in ["wall", "grid"] {
        let sel = crate::clip_tools::sel_of(table, fx.ids[table]).unwrap();
        for &lang in Lang::ALL {
            bad.extend(raw_over(lang, table, sel, None));
        }
    }
    assert!(bad.is_empty(), "raw words on screen: {bad:?}");
}

/// The check above is able to fail: a table name or an API word on screen is reported.
#[test]
fn a_planted_raw_word_is_reported() {
    let fx = fixture();
    for (table, word) in [("grid", "grid"), ("wall", "center")] {
        let sel = crate::clip_tools::sel_of(table, fx.ids[table]).unwrap();
        let bad = raw_over(Lang::Ru, table, sel, Some(word));
        assert!(bad.contains(&format!("{table}: {word}")), "{word} planted, {bad:?}");
    }
}
