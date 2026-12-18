// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `write_documents`: prose and stated facts of the design description and the outline
//! specification. Figures are the model's: prose names them as `{field}` and a typed one is
//! refused. A call without texts reads the fields with their present values and the gaps.

use ddc_ai::registry::ErrorCode;
use ddc_ai::CallCx;
use ddc_io::sheets as io;
use ddc_model::{DocTexts, Error, Model, Stated};
use serde_json::{json, Value as J};

use super::fmt;
use super::modify_cmds::{add_op, flag};
use super::modify_plan::{Made, ToolAct};
use super::plan::PlanOp;
use super::session::{Core, Done, FromWorker};
use super::sheet_tools::{coded, with_json};

/// Longest value of a field shown in the list.
const VALUE_CHARS: usize = 80;

/// The entries a call adds, changes or (empty) removes.
#[derive(Clone, Debug, PartialEq)]
pub struct DocStep {
    pub add: DocTexts,
}

impl DocStep {
    pub fn run(&self, m: &mut Model) -> Result<Made, Error> {
        let mut t = m.doc_texts()?;
        t.merge(&self.add);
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
        t.stated.insert(word(&x["field"]), Stated { label: word(&x["label"]), value: word(&x["value"]) });
    }
    t
}

fn keys_of(a: &J) -> Vec<&'static str> {
    match a["kind"].as_str() {
        Some("description") => vec![io::DESCRIPTION],
        Some("specification") => vec![io::SPECIFICATION],
        _ => io::DOCUMENTS.to_vec(),
    }
}

pub fn write_documents(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let keys = keys_of(a);
    let add = texts_of(a);
    let pdf = flag(a, "pdf", false)?;
    let e = |e: io::SheetError| e.0;
    let mut done = if add == DocTexts::default() {
        let list = crate::sheet_view::with_doc_ctx(&c.ed, |x| {
            let of = |k: &str| io::document(&c.ed.model, k, x.units, x.text);
            let mut out = vec![];
            for k in &keys {
                let d = of(k)?;
                let sections: Vec<J> = d
                    .sections
                    .iter()
                    .map(|s| {
                        let rows: serde_json::Map<String, J> = s.rows.iter().map(|r| (r.id.clone(), shown(&r.fact))).collect();
                        json!({"section": s.id, "has_text": !s.prose.is_empty(), "fields": rows})
                    })
                    .collect();
                out.push(json!({"document": k, "sections": sections}));
            }
            Ok(out)
        })
        .map_err(e)?;
        let mut done: Done = super::fmt::Out::new(c.max_chars).finish().into();
        with_json(&mut done, "documents", &J::Array(list));
        done
    } else {
        let wrong = crate::sheet_view::with_doc_ctx(&c.ed, |x| io::check_texts(&c.ed.model, &add, x.units, x.text)).map_err(e)?;
        if !wrong.is_empty() {
            let list: Vec<String> = wrong.iter().map(|w| fmt::text(w)).collect();
            return Err(coded(ErrorCode::InvalidArgs, list.join("; ")));
        }
        add_op(c, a, cx, PlanOp::Tool(ToolAct::Documents(Box::new(DocStep { add }))))?
    };
    let gaps = crate::sheet_view::with_doc_ctx(&c.ed, |x| {
        let mut out: Vec<String> = vec![];
        for k in &keys {
            out.extend(io::document(&c.ed.model, k, x.units, x.text)?.gaps().into_iter().map(String::from));
        }
        Ok(out)
    })
    .map_err(e)?;
    with_json(&mut done, "gaps", &json!(gaps));
    if pdf {
        c.send(FromWorker::DocsOffer { keys: keys.iter().map(|k| k.to_string()).collect() });
        with_json(&mut done, "pdf", &json!("offered on a card: the person saves it, with the changes applied by then"));
    }
    let next = format!("gaps print as marked gaps: ask the person, never guess; on sheets: edit_sheets with views {}", json!(keys));
    with_json(&mut done, "next", &json!(next));
    Ok(done)
}

/// A field's present value; a gap is null.
fn shown(f: &io::Fact) -> J {
    match f {
        io::Fact::Known(v) | io::Fact::Stated(v) => json!(v.chars().take(VALUE_CHARS).collect::<String>()),
        io::Fact::Gap => J::Null,
    }
}
