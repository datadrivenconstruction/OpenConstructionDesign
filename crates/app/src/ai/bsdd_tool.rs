// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `bsdd_search` and `bsdd_assign`: buildingSMART Data Dictionary classes. Both go through
//! `ddc_model::bsdd::run`, the function the Classifications dialog calls too.

use super::fmt::Out;
use super::modify_cmds::{add_op, bad};
use super::modify_plan::ToolAct;
use super::plan::PlanOp;
use super::session::{Core, Done};
use ddc_ai::CallCx;
use ddc_model::bsdd::{self, Op, OnlineState, Source};
use serde_json::{json, Value as J};
use std::collections::BTreeMap;

/// What a plan item does to the classes of its elements.
#[derive(Clone, Debug, PartialEq)]
pub enum BsddEdit {
    Assign { uri: String, props: BTreeMap<String, String> },
    /// `None`: every dictionary.
    Clear { dictionary: Option<String> },
}

impl BsddEdit {
    pub fn op(&self, targets: &[(String, i64)]) -> Op {
        let targets = targets.to_vec();
        match self {
            BsddEdit::Assign { uri, props } => Op::Assign { targets, uri: uri.clone(), props: props.clone() },
            BsddEdit::Clear { dictionary } => Op::Clear { targets, dictionary: dictionary.clone() },
        }
    }
}

/// True when the edit would write what is there already.
pub fn is_noop(model: &ddc_model::Model, targets: &[(String, i64)], edit: &BsddEdit) -> bool {
    match edit {
        BsddEdit::Assign { uri, props } => {
            props.is_empty() && targets.iter().all(|(k, id)| bsdd::assigned(model, k, *id).iter().any(|a| a.uri == uri.trim()))
        }
        BsddEdit::Clear { .. } => false,
    }
}

fn text(a: &J, k: &str) -> Option<String> {
    a[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// Read: classes for a search text. The reply says where each came from and whether the
/// online lookup answered.
pub fn bsdd_search(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let q = text(a, "text").ok_or_else(|| bad("text", "needs the words to look for, such as fire door"))?;
    let limit = a["limit"].as_u64().map_or(bsdd::LIMIT_DEFAULT, |n| n as usize);
    let op = Op::Search { text: q, dictionary: text(a, "dictionary"), limit };
    let (hits, online) = match bsdd::run(&mut c.ed.model, op) {
        Ok(bsdd::Out::Found { hits, online }) => (hits, online),
        Ok(_) => return Err("bsdd_search: unexpected answer".into()),
        Err(e) => return Err(e.to_string()),
    };
    let rows: Vec<J> = hits
        .iter()
        .map(|h| {
            let props: Vec<String> = h.class.properties.iter().take(12).map(|p| p.key()).collect();
            json!({
                "uri": h.class.uri,
                "code": h.class.code,
                "name": h.class.name,
                "dictionary": h.class.dictionary,
                "source": match h.source { Source::Bundled => "bundled", Source::Online => "online" },
                "properties": props,
            })
        })
        .collect();
    let mut o = Out::new(c.max_chars);
    o.put("total", &json!(rows.len()));
    o.put(
        "online",
        &json!(match &online {
            OnlineState::Off => "off".to_string(),
            OnlineState::Used => "used".to_string(),
            OnlineState::Failed(e) => format!("failed: {e}"),
        }),
    );
    if online == OnlineState::Off {
        o.put_text("note", "Bundled subset only; the person can turn the online lookup on in the Classifications window for more classes.");
    }
    o.list("classes", &rows);
    Ok(o.finish().into())
}

/// Plan: assign a class (with property values) to elements, or clear it.
pub fn bsdd_assign(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let list = a["refs"].as_array().filter(|l| !l.is_empty()).ok_or_else(|| bad("refs", "needs element references such as wall:12"))?;
    if list.len() > ddc_model::bsdd::TARGETS_MAX.min(200) {
        return Err(bad("refs", "at most 200 elements per call; call again for the rest"));
    }
    let mut targets: Vec<(String, i64)> = vec![];
    for r in list {
        let r = r.as_str().ok_or_else(|| bad("refs", "each is text such as wall:12"))?;
        let (table, id) = super::qspatial::parse_ref(r).map_err(|e| bad("refs", &e))?;
        let t = (table.to_string(), id);
        if !targets.contains(&t) {
            targets.push(t);
        }
    }
    let edit = if a["clear"].as_bool().unwrap_or(false) {
        BsddEdit::Clear { dictionary: text(a, "dictionary") }
    } else {
        let uri = text(a, "uri").ok_or_else(|| bad("uri", "needs the class uri from bsdd_search, or clear: true"))?;
        let mut props = BTreeMap::new();
        for p in a["props"].as_array().into_iter().flatten() {
            let name = text(p, "name").ok_or_else(|| bad("props", "each property needs a name such as Pset_WallCommon.FireRating"))?;
            let value = p["value"].as_str().ok_or_else(|| bad("props", "each property needs a value as text"))?;
            props.insert(name, value.to_string());
        }
        BsddEdit::Assign { uri, props }
    };
    add_op(c, a, cx, PlanOp::Tool(ToolAct::Bsdd { targets, edit }))
}
