// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a person or the assistant adds to the project's text documents (design description,
//! outline specification): prose by section and facts the model cannot know. Figures of the
//! model are never stored here: prose names them as `{field}` and the document fills them in
//! when it is drawn. One property of the project information, so a change of it is a change of the
//! project: it shows in drafts, is undone and travels with copies.

use std::collections::BTreeMap;

use rusqlite::params;
use rusqlite::types::Value;
use serde::{Deserialize, Serialize};

use crate::project_info::KIND;
use crate::{Error, Model};

/// Property of the stored texts.
pub const DOC_TEXTS_KEY: &str = "doc_texts";

/// A fact somebody stated: it fills a gap of the document, never a figure of the model.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stated {
    /// Label of a row the document does not have itself; empty for a known gap.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub value: String,
}

/// A document of the project's own, or a built-in one with its chapters chosen anew.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OwnDoc {
    /// Empty: the title of the built-in document stays.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// Section ids in order; any other text is the heading of a chapter of its own.
    #[serde(default)]
    pub chapters: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DocTexts {
    /// Prose by section id (`construction`, `spec.walls`), with `{field}` places.
    #[serde(default)]
    pub texts: BTreeMap<String, String>,
    /// Stated facts by field id (`site.ground`).
    #[serde(default)]
    pub stated: BTreeMap<String, Stated>,
    /// Documents by key (`doc:rooms`, `doc:permit`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub documents: BTreeMap<String, OwnDoc>,
    /// For each text the fingerprints of the facts it was written against, by field: what
    /// differs today may no longer fit the words.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub seen: BTreeMap<String, BTreeMap<String, String>>,
}

impl DocTexts {
    /// Takes over the entries of `more`; an empty text or value removes the entry.
    pub fn merge(&mut self, more: &DocTexts) {
        for (k, v) in &more.texts {
            match v.trim() {
                "" => {
                    self.texts.remove(k);
                    self.seen.remove(k);
                }
                t => drop(self.texts.insert(k.clone(), t.to_string())),
            }
        }
        for (k, v) in &more.documents {
            match v.title.is_empty() && v.chapters.is_empty() {
                true => drop(self.documents.remove(k)),
                false => drop(self.documents.insert(k.clone(), v.clone())),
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
        let raw = self.props(KIND, 0)?.into_iter().find(|p| p.0 == DOC_TEXTS_KEY).map(|p| p.1);
        Ok(match raw {
            Some(Value::Text(t)) => serde_json::from_str(&t).unwrap_or_default(),
            _ => DocTexts::default(),
        })
    }

    /// Stores the texts in one undo step, none of them removes the property. `false`: the same
    /// texts are stored already.
    pub fn set_doc_texts(&mut self, t: &DocTexts) -> Result<bool, Error> {
        if self.doc_texts()? == *t {
            return Ok(false);
        }
        let text = serde_json::to_string(t).unwrap_or_default();
        self.op("doc_texts", |db| {
            let inv = crate::imported::prop_restore(db, KIND, 0, DOC_TEXTS_KEY)?;
            db.execute("DELETE FROM prop WHERE kind=?1 AND ref=0 AND key=?2", params![KIND, DOC_TEXTS_KEY])?;
            if *t != DocTexts::default() {
                db.execute(
                    "INSERT INTO prop(kind,ref,key,value,unit) VALUES (?1,0,?2,?3,'')",
                    params![KIND, DOC_TEXTS_KEY, text],
                )?;
            }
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
        let head = m.change_head();
        assert!(m.set_doc_texts(&t).unwrap());
        assert!(!m.changes_since(head).is_empty(), "a draft with texts alone is not empty");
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
