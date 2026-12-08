// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `classification_lookup` (systems, their licences, the loaded code tables) and
//! `set_classification` (codes on elements or their types). The change is built by
//! [`ddc_model::Model::classify_plan`], as in the Classify window, and lands as plan items.

use super::fmt;
use super::plan::{IdOrNew, PlanOp, Targets};
use super::session::{Core, Done};
use super::tools_write::{added_of, reply, target_of, title_of, why_of};
use crate::query;
use ddc_ai::CallCx;
use ddc_model::classification::{self as cls, ClassRow, SYSTEMS};
use serde_json::{json, Value as J};

const SEARCH_MAX: usize = 50;

/// A `cls.err.*` key as English words; any other error as it is.
fn words(e: ddc_model::Error) -> String {
    match e {
        ddc_model::Error::Invalid(k) if k.starts_with("cls.") => ddc_ui::Catalog::new(ddc_ui::Lang::En).t(&k),
        e => e.to_string(),
    }
}

pub(super) fn classification_lookup(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let m = &c.ed.model;
    let mut systems = vec![];
    for s in &SYSTEMS {
        let rows = m.class_table(s).map_err(|e| e.to_string())?;
        systems.push(json!({
            "system": s.id,
            "name": s.name,
            "parameter": s.param(),
            "table_loaded": rows.as_ref().map_or(0, Vec::len),
            "licence": s.licence,
        }));
    }
    let mut o = super::fmt::Out::new(c.max_chars);
    o.put("systems", &json!(systems));
    if let Some(word) = a["system"].as_str() {
        let s = cls::system(word).ok_or_else(|| format!("unknown system: {}", fmt::text(word)))?;
        if let Some(code) = a["code"].as_str() {
            let ok = m.check_code(word, code);
            o.put("code", &json!({ "code": fmt::text(code), "valid": ok.is_ok(), "why": ok.err().map(words) }));
        }
        if let Some(q) = a["query"].as_str() {
            let limit = a["limit"].as_u64().map_or(20, |n| (n as usize).min(SEARCH_MAX));
            match m.class_table(s).map_err(|e| e.to_string())? {
                Some(rows) => {
                    let hits: Vec<J> = cls::search(&rows, q, limit)
                        .into_iter()
                        .map(|r| json!({ "code": fmt::text(&r.code), "title": fmt::text(&r.title) }))
                        .collect();
                    o.list("matches", &hits);
                }
                None => {
                    o.put("matches_note", &json!("no code table is loaded for this system: the person loads the official table as CSV in the Classify window; until then only the form of a code is checked"));
                }
            }
        }
    }
    Ok(o.finish().into())
}

/// The rows a code goes to: elements named one by one (refs or the selection).
fn rows_of(c: &Core, t: &Targets, on_type: bool) -> Result<Vec<ClassRow>, String> {
    let Targets::Refs(refs) = t else {
        return Err("name the elements by refs or selection; a filter or set is not resolved before Apply".into());
    };
    let els: Vec<(String, i64)> = refs
        .iter()
        .filter_map(|r| match r.id {
            IdOrNew::Id(n) => Some((super::sets::table_of(&r.cat).to_string(), n)),
            IdOrNew::New(_) => None,
        })
        .collect();
    if els.len() < refs.len() {
        return Err("elements of this plan that are not applied yet cannot be classified; apply first".into());
    }
    c.ed.model.class_rows(&els, on_type).map_err(|e| e.to_string())
}

pub(super) fn set_classification(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let system = a["system"].as_str().ok_or("system must be text")?;
    let code = match (a["code"].as_str(), a["clear"].as_bool() == Some(true)) {
        (Some(_), true) => return Err("give a code or clear, not both".into()),
        (Some(s), false) => Some(s.to_string()),
        (None, true) => None,
        (None, false) => return Err("give a code, or clear: true".into()),
    };
    let on_type = a["on_type"].as_bool().unwrap_or(false);
    let target = target_of(c, &a["target"])?;
    let rows = rows_of(c, &target, on_type)?;
    let plan = c.ed.model.classify_plan(system, code.as_deref(), &rows).map_err(words)?;
    if plan.widen.is_some() {
        return Err(format!(
            "{} is not bound to every category named; the Classify window binds it, or name elements of its categories",
            plan.param
        ));
    }
    let title = title_of(a);
    if let Some(spec) = plan.new_param.clone() {
        c.add_item(format!("{title}: {}", plan.param), why_of(a), PlanOp::NewParam(spec), cx.actor)?;
    }
    // the checked code (`KG 331` kept as `331`); clearing writes an empty text
    let value = plan
        .edits
        .first()
        .and_then(|e| match e {
            ddc_model::Edit::ParamValue { value: Some(v), .. } => Some(v.text()),
            _ => None,
        })
        .unwrap_or_default();
    let set = vec![query::Assign { key: plan.param.clone(), val: query::Val::Lit(value) }];
    let added = c.add_item(title, why_of(a), PlanOp::Assign { target, set }, cx.actor)?;
    Ok(reply(c, &added_of(added, vec![])))
}
