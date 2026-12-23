// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Shape of the translated texts: plural forms per language, the layout characters of the
//! English source, and a base locale that lags behind its regional variant.

use ddc_ui::i18n::{plural_category, Catalog, Lang};
use serde_json::Value;
use std::collections::BTreeSet;

fn report(bad: Vec<String>) {
    assert!(bad.is_empty(), "{} texts:\n{}", bad.len(), bad.join("\n"));
}

/// A missing form falls back to `other`, which is the wrong case of the noun after 2, 3 or 4.
#[test]
fn every_plural_text_has_every_form_its_language_asks_for() {
    let en = Catalog::new(Lang::En);
    let mut bad = Vec::new();
    for &lang in Lang::ALL {
        let asked: BTreeSet<&str> = (0..=200).map(|n| plural_category(lang, n)).collect();
        for (key, value) in en.table(lang) {
            let Value::Object(forms) = value else { continue };
            let missing: Vec<&str> = asked.iter().copied().filter(|c| !forms.contains_key(*c)).collect();
            if !missing.is_empty() {
                bad.push(format!("{}: {key} lacks {missing:?}", lang.code()));
            }
        }
    }
    report(bad);
}

/// Tabs split the cells of an exported sheet and `|` the fields of a template row; a `\n` or
/// `\t` escaped twice in the JSON file is shown as two letters.
#[test]
fn a_translation_keeps_the_tabs_bars_and_line_breaks_of_english() {
    let cat = Catalog::new(Lang::En);
    let en = cat.table(Lang::En);
    let mut bad = Vec::new();
    for &lang in Lang::ALL {
        for (key, value) in cat.table(lang) {
            let (Some(Value::String(src)), Value::String(text)) = (en.get(key), value) else { continue };
            let count = |s: &str, c: char| s.matches(c).count();
            let cells = ['\t', '|'].iter().any(|&c| count(src, c) != count(text, c));
            let lines = src.contains('\n') != text.contains('\n');
            let literal = ["\\n", "\\t"].iter().any(|e| text.contains(e) && !src.contains(e));
            if cells || lines || literal {
                bad.push(format!("{}: {key} = {text:?}", lang.code()));
            }
        }
    }
    report(bad);
}

/// Brazilian Portuguese is an overlay on Portuguese: a sentence translated only there leaves
/// the European reader with English.
#[test]
fn portuguese_has_no_english_sentence_that_the_brazilian_overlay_translated() {
    let cat = Catalog::new(Lang::En);
    let (en, pt, br) = (cat.table(Lang::En), cat.table(Lang::Pt), cat.table(Lang::PtBr));
    let bad = pt
        .iter()
        .filter(|(key, text)| {
            let Some(Value::String(src)) = en.get(*key) else { return false };
            text.as_str() == Some(src.as_str()) && src.split_whitespace().count() >= 4 && br.get(*key).is_some_and(|b| b != *text)
        })
        .map(|(key, _)| key.clone())
        .collect();
    report(bad);
}
