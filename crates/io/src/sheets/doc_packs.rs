// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Template packs of the text documents: per country or language the titles of the documents
//! (explanatory note, room book, drawing register, specification) and the prose of their
//! chapters, with the model's figures as `{field}` places that are filled in each time a document
//! is drawn. A pack is data (`data/doc_packs/*.json`); applying one writes ordinary document
//! texts of the project, which a person can go on editing.

use std::collections::BTreeMap;

use ddc_model::{DocTexts, Model, OwnDoc};
use serde::Deserialize;

use super::report::{check_texts, note_seen};
use super::report_facts::me;
use super::{LengthUnits, SheetError};

#[derive(Clone, Debug, Deserialize)]
struct PackFile {
    id: String,
    name: String,
    #[serde(default)]
    documents: BTreeMap<String, OwnDoc>,
    #[serde(default)]
    texts: BTreeMap<String, String>,
}

/// The packs that ship with the program, by id.
const FILES: [&str; 3] = [
    include_str!("../../data/doc_packs/de.json"),
    include_str!("../../data/doc_packs/en.json"),
    include_str!("../../data/doc_packs/ru.json"),
];

/// Id and own name of a pack, for a list to choose from.
#[derive(Clone, Debug, PartialEq)]
pub struct PackInfo {
    pub id: String,
    pub name: String,
}

fn load() -> Vec<PackFile> {
    // a pack that does not parse is a build error found by the tests, never a half list at run time
    let mut all: Vec<PackFile> = FILES.iter().take(0).filter_map(|s| serde_json::from_str(s).ok()).collect();
    all.sort_by(|a, b| a.id.cmp(&b.id));
    all
}

/// The template packs, ordered by id.
pub fn doc_packs() -> Vec<PackInfo> {
    load().into_iter().map(|p| PackInfo { id: p.id, name: p.name }).collect()
}

/// What a pack would store: the documents and chapter texts it sets. With `keep` what the
/// project has already is left as it is; otherwise the pack replaces it.
fn plan(have: &DocTexts, p: &PackFile, keep: bool) -> DocTexts {
    let mut new = DocTexts::default();
    for (k, d) in &p.documents {
        let taken = have.documents.get(k).is_some_and(|h| !h.title.is_empty() || !h.chapters.is_empty());
        if !(keep && taken) {
            new.documents.insert(k.clone(), d.clone());
        }
    }
    for (k, t) in &p.texts {
        let taken = have.texts.get(k).is_some_and(|h| !h.trim().is_empty());
        if !(keep && taken) {
            new.texts.insert(k.clone(), t.clone());
        }
    }
    new
}

/// What the pack `id` would store in the project's texts. `keep`: titles and prose somebody
/// already wrote stay. A pack that does not fit the project's documents is refused with the reasons.
pub fn doc_pack_texts(
    m: &Model,
    id: &str,
    keep: bool,
    units: LengthUnits,
    text: &dyn Fn(&str) -> String,
) -> Result<DocTexts, SheetError> {
    let all = load();
    let Some(pack) = all.iter().find(|p| p.id == id) else {
        let ids: Vec<&str> = all.iter().map(|p| p.id.as_str()).collect();
        return Err(SheetError(format!("no template pack '{id}'; packs: {}", ids.join(", "))));
    };
    let new = plan(&m.doc_texts().map_err(me)?, pack, keep);
    // a place that names a figure or chapter the model does not have yet is shown as a gap or
    // left out of the document, not refused; a typed figure or a broken document is
    let wrong: Vec<String> = check_texts(m, &new, units, text)?
        .into_iter()
        .filter(|w| !w.contains(": no field '") && !w.starts_with("no section '"))
        .collect();
    if wrong.is_empty() { Ok(new) } else { Err(SheetError(wrong.join("; "))) }
}

/// Applies the pack `id` to the project in one undo step. Returns the keys of the documents and
/// chapters it set (empty: nothing to change).
pub fn apply_doc_pack(
    m: &mut Model,
    id: &str,
    keep: bool,
    units: LengthUnits,
    text: &dyn Fn(&str) -> String,
) -> Result<Vec<String>, SheetError> {
    let new = doc_pack_texts(m, id, keep, units, text)?;
    let mut all = m.doc_texts().map_err(me)?;
    all.merge(&new);
    // what the new words were written against, so that a later change of the model is told
    note_seen(m, &mut all, &new.texts.keys().collect::<Vec<_>>())?;
    m.set_doc_texts(&all).map_err(me)?;
    Ok(new.documents.keys().cloned().chain(new.texts.keys().cloned()).collect())
}
