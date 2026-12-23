// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `write_documents`: prose, stated facts and the choice of chapters of the project's text
//! documents. Figures are the model's: prose names them as `{field}` and a typed one is
//! refused. A call without texts reads the fields with their present values and the gaps.

use ddc_ai::registry::ErrorCode;
use ddc_ai::CallCx;
use ddc_io::sheets as io;
use ddc_model::{DocTexts, Error, Model, OwnDoc, Stated};
use serde_json::{json, Value as J};

use super::fmt;
use super::modify_cmds::{add_op, flag};
use super::modify_plan::{Made, ToolAct};
use super::plan::PlanOp;
use super::session::{Core, Done, FromWorker};
use super::sheet_tools::{coded, with_json};

/// Longest value of a field shown in the list.
const VALUE_CHARS: usize = 80;
/// Fields listed of one section; a room book has a row for every room.
const FIELDS: usize = 40;

/// The entries a call adds, changes or (empty) removes.
#[derive(Clone, Debug, PartialEq)]
pub struct DocStep {
    pub add: DocTexts,
}

impl DocStep {
    pub fn run(&self, m: &mut Model) -> Result<Made, Error> {
        let mut t = m.doc_texts()?;
        t.merge(&self.add);
        let new: Vec<&String> = self.add.texts.keys().collect();
        io::note_seen(m, &mut t, &new).map_err(|e| Error::Invalid(e.0))?;
        m.set_doc_texts(&t)?;
        Ok(vec![])
    }
}

fn texts_of(a: &J) -> DocTexts {
    let word = |v: &J| v.as_str().unwrap_or_default().trim().to_string();
    let mut t = DocTexts::default();
    for x in a["texts"].as_array().into_iter().flatten() {
        t.texts.insert(word(&x["section"]), word(&x["text"]));
    }
    for x in a["stated"].as_array().into_iter().flatten() {
        t.stated.insert(
            word(&x["field"]),
            Stated {
                label: word(&x["label"]),
                value: word(&x["value"]),
            },
        );
    }
    for x in a["documents"].as_array().into_iter().flatten() {
        let chapters: Vec<String> = x["chapters"]
            .as_array()
            .into_iter()
            .flatten()
            .map(word)
            .collect();
        let doc = OwnDoc {
            title: word(&x["title"]),
            chapters,
        };
        // a key alone names the document to read or to offer
        if !x["title"].is_null() || !x["chapters"].is_null() {
            t.documents.insert(key_of(&x["key"]), doc);
        }
    }
    t
}

fn key_of(v: &J) -> String {
    let k = v.as_str().unwrap_or_default().trim();
    format!(
        "{}{}",
        io::DOC_PREFIX,
        k.strip_prefix(io::DOC_PREFIX).unwrap_or(k)
    )
}

pub fn write_documents(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let bare = |x: &J| key_of(&x["key"]) == io::DOC_PREFIX;
    if a["documents"].as_array().into_iter().flatten().any(bare) {
        let what = "documents: a document needs a key, such as doc:permit; call without arguments for the list";
        return Err(coded(ErrorCode::InvalidArgs, what.to_string()));
    }
    let mut add = texts_of(a);
    let e = |e: io::SheetError| e.0;
    if let Some(id) = a["pack"].as_str().map(str::trim).filter(|p| !p.is_empty()) {
        // the pack lies under what the call itself writes
        let mut pack = crate::sheet_view::with_doc_ctx(&c.ed, |x| {
            io::doc_pack_texts(&c.ed.model, id, true, x.units, x.text)
        })
        .map_err(|er| coded(ErrorCode::InvalidArgs, er.0))?;
        pack.merge(&add);
        add = pack;
    }
    let named: Vec<String> = a["documents"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| key_of(&x["key"]))
        .collect();
    let pdf = flag(a, "pdf", false)?;
    let have = io::documents(&c.ed.model).map_err(e)?;
    if let Some(k) = named
        .iter()
        .find(|k| !have.contains(k) && !add.documents.contains_key(*k))
    {
        return Err(coded(
            ErrorCode::InvalidArgs,
            format!("no document '{k}'; documents: {}", have.join(", ")),
        ));
    }
    let mut done = if add == DocTexts::default() {
        let (docs, all) = crate::sheet_view::with_doc_ctx(&c.ed, |x| {
            let all = io::all_sections(&c.ed.model, x.units, x.text)?;
            let mut docs = vec![];
            for k in &have {
                let Some((title, mut chapters)) = io::document_plan(&c.ed.model, k, x.text) else {
                    continue;
                };
                chapters.retain(|c| all.sections.iter().any(|s| s.id == *c));
                docs.push(json!({"document": k, "title": title, "chapters": chapters}));
            }
            Ok((docs, all))
        })
        .map_err(e)?;
        let sections: Vec<J> = all
            .sections
            .iter()
            .map(|s| {
                let rows: serde_json::Map<String, J> = s
                    .rows
                    .iter()
                    .take(FIELDS)
                    .map(|r| (r.id.clone(), shown(&r.fact)))
                    .collect();
                let mut v = json!({"section": s.id, "has_text": s.own, "fields": rows});
                if !s.changed.is_empty() {
                    v["changed_since_text"] =
                        json!(s.changed.iter().take(FIELDS).collect::<Vec<_>>());
                }
                if s.rows.len() > FIELDS {
                    v["more_fields"] = json!(s.rows.len() - FIELDS);
                }
                v
            })
            .collect();
        let mut done: Done = super::fmt::Out::new(c.max_chars).finish().into();
        with_json(&mut done, "documents", &J::Array(docs));
        with_json(&mut done, "sections", &J::Array(sections));
        if all.sections.iter().any(|s| !s.changed.is_empty()) {
            let what = "changed_since_text: the text may no longer fit; write it anew, or send it again when it still holds";
            with_json(&mut done, "outdated", &json!(what));
        }
        if !all.unsourced.is_empty() {
            with_json(&mut done, "numbers_not_in_the_model", &json!(all.unsourced));
        }
        done
    } else {
        let wrong = crate::sheet_view::with_doc_ctx(&c.ed, |x| {
            io::check_texts(&c.ed.model, &add, x.units, x.text)
        })
        .map_err(e)?;
        if !wrong.is_empty() {
            let list: Vec<String> = wrong.iter().map(|w| fmt::text(w)).collect();
            return Err(coded(ErrorCode::InvalidArgs, list.join("; ")));
        }
        add_op(
            c,
            a,
            cx,
            PlanOp::Tool(ToolAct::Documents(Box::new(DocStep { add }))),
        )?
    };
    let have = io::documents(&c.ed.model).map_err(e)?;
    let mut keys: Vec<String> = named.into_iter().filter(|k| have.contains(k)).collect();
    if keys.is_empty() {
        keys = io::DOCUMENTS.map(String::from).to_vec();
    }
    let gaps = crate::sheet_view::with_doc_ctx(&c.ed, |x| {
        let mut out: Vec<String> = vec![];
        for k in &keys {
            for g in io::document(&c.ed.model, k, x.units, x.text)?.gaps() {
                if !out.iter().any(|o| o == g) {
                    out.push(g.to_string());
                }
            }
        }
        Ok(out)
    })
    .map_err(e)?;
    with_json(&mut done, "gaps", &json!(gaps));
    if pdf {
        let titles = crate::sheet_view::with_doc_ctx(&c.ed, |x| {
            let of = |k: &String| io::document_title(&c.ed.model, k, x.text);
            keys.iter().filter_map(of).collect::<Vec<_>>().join(", ")
        });
        c.send(FromWorker::DocsOffer {
            keys: keys.clone(),
            titles,
        });
        with_json(&mut done, "pdf", &json!("offered on a card: the person saves it as PDF or Word, with the changes applied by then"));
    }
    let next = format!(
        "on sheets: edit_sheets with views {}; gaps print as open points at the end: ask the person, never guess",
        json!(keys)
    );
    with_json(&mut done, "next", &json!(next));
    Ok(done)
}

/// A field's present value; a gap is null.
fn shown(f: &io::Fact) -> J {
    match f {
        io::Fact::Known(v) | io::Fact::Stated(v) => {
            json!(v.chars().take(VALUE_CHARS).collect::<String>())
        }
        io::Fact::Absent => json!("none in the model"),
        io::Fact::Gap => J::Null,
    }
}
