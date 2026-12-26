// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a composed sheet prints in place of information it does not have: an empty table, a
//! "not given" line, a text key or a `{field}` left as it is. An export names all of it.

use super::{Mark, SheetDrawing};

/// Prefixes of the catalog keys a sheet prints.
const KEYS: [&str; 5] = ["dset.", "doctext.", "sheets.", "type_dialog.", "data_export."];

fn is_key(word: &str) -> bool {
    KEYS.iter().any(|p| word.starts_with(p) && word.len() > p.len())
        && word.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_')
}

fn has_field(s: &str) -> bool {
    s.split('{').skip(1).any(|rest| {
        rest.split_once('}').is_some_and(|(f, _)| !f.is_empty() && f.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
    })
}

/// The list for one sheet, without repeats, and how many of its first entries are merely empty
/// tables (`empty`); `lost` are the titles of tables that could not be made at all.
pub(super) fn of(dr: &SheetDrawing, empty: Vec<String>, lost: Vec<String>, text: &dyn Fn(&str) -> String) -> (Vec<String>, usize) {
    let gap = text("doctext.gap");
    // the fixed words of a "not given" line, before the field's name or after it
    let mark = gap.split_once("{what}").map(|(a, b)| if a.trim().chars().count() >= 3 { a } else { b }.trim().to_string());
    let mark = mark.filter(|m| m.chars().count() >= 3);
    let none = text("sheets.paper.no_data");
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<String> = empty.into_iter().map(|t| format!("{t}: {none}")).filter(|x| seen.insert(x.clone())).collect();
    let blank = out.len();
    out.extend(lost.into_iter().map(|t| format!("{t}: {none}")).filter(|x| seen.insert(x.clone())));
    for (_, m) in &dr.marks {
        let Mark::Text { s, .. } = m else { continue };
        let word = s.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != '_'));
        let word = word.map(|w| w.trim_end_matches('.')).find(|w| is_key(w));
        let found = match word {
            Some(k) => k.to_string(),
            None if has_field(s) || mark.as_deref().is_some_and(|m| s.contains(m)) => s.trim().to_string(),
            None => continue,
        };
        if seen.insert(found.clone()) {
            out.push(found);
        }
    }
    (out, blank)
}
