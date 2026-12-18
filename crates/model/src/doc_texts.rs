// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a person or the assistant adds to the project's text documents (design description,
//! outline specification): prose by section and facts the model cannot know. Figures of the
//! model are never stored here: prose names them as `{field}` and the document fills them in
//! when it is drawn. One `meta` row, written as a journaled operation.

use std::collections::BTreeMap;

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::ops::Inv;
use crate::{Error, Model};

/// `meta` key of the stored texts.
pub const DOC_TEXTS_KEY: &str = "doc_texts";

/// A fact somebody stated: it fills a gap of the document, never a figure of the model.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stated {
    /// Label of a row the document does not have itself; empty for a known gap.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DocTexts {
    /// Prose by section id (`construction`, `spec.walls`), with `{field}` places.
    #[serde(default)]
    pub texts: BTreeMap<String, String>,
    /// Stated facts by field id (`site.ground`).
    #[serde(default)]
    pub stated: BTreeMap<String, Stated>,
}

impl DocTexts {
    /// Takes over the entries of `more`; an empty text or value removes the entry.
    pub fn merge(&mut self, more: &DocTexts) {
        for (k, v) in &more.texts {
            match v.trim() {
                "" => drop(self.texts.remove(k)),
                t => drop(self.texts.insert(k.clone(), t.to_string())),
            }
        }
        for (k, v) in &more.stated {
            match v.value.trim() {
                "" => drop(self.stated.remove(k)),
                t => {
                    let label = v.label.trim().to_string();
                    self.stated.insert(k.clone(), Stated { label, value: t.to_string() });
                }
            }
        }
    }
}

impl Model {
    /// The stored texts; empty when none were stored or the row is not readable.
    pub fn doc_texts(&self) -> Result<DocTexts, Error> {
        let raw: Option<String> = self
            .db
            .query_row("SELECT CAST(value AS TEXT) FROM meta WHERE key=?1", [DOC_TEXTS_KEY], |r| r.get(0))
            .optional()?;
        Ok(raw.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
    }

    /// Stores the texts in one undo step. `false`: the same texts are stored already.
    pub fn set_doc_texts(&mut self, t: &DocTexts) -> Result<bool, Error> {
        if self.doc_texts()? == *t {
            return Ok(false);
        }
        let text = serde_json::to_string(t).unwrap_or_default();
        let key = [rusqlite::types::Value::Text(DOC_TEXTS_KEY.into())];
        self.op("doc_texts", |db| {
            let inv = Inv::default()
                .sql("DELETE FROM meta WHERE key=?1", key.to_vec())
                .restore_where(db, "meta", "key=?1", &key)?;
            db.execute("INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)", params![DOC_TEXTS_KEY, text])?;
            Ok((true, 0, inv))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stated(value: &str) -> Stated {
        Stated { label: String::new(), value: value.into() }
    }

    #[test]
    fn texts_merge_undo_and_survive_a_second_write() {
        let mut m = Model::open(":memory:").unwrap();
        assert_eq!(m.doc_texts().unwrap(), DocTexts::default());
        let mut t = DocTexts::default();
        t.texts.insert("site".into(), "Beside the road.".into());
        t.stated.insert("site.ground".into(), stated("sand"));
        assert!(m.set_doc_texts(&t).unwrap());
        assert!(!m.set_doc_texts(&t).unwrap());
        let mut more = DocTexts::default();
        more.texts.insert("site".into(), " ".into());
        more.stated.insert("building.use".into(), stated(" offices "));
        let mut merged = m.doc_texts().unwrap();
        merged.merge(&more);
        assert!(merged.texts.is_empty(), "an empty text removes the section's prose");
        assert_eq!(merged.stated["building.use"].value, "offices");
        assert_eq!(merged.stated["site.ground"].value, "sand");
        assert!(m.set_doc_texts(&merged).unwrap());
        m.undo().unwrap();
        assert_eq!(m.doc_texts().unwrap(), t);
        m.undo().unwrap();
        assert_eq!(m.doc_texts().unwrap(), DocTexts::default());
    }
}
