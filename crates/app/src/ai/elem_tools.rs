// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `elem_describe`, `elem_set`, `elem_set_type`: one set of tools for every element kind over
//! the element API (`elem::api`), the same list the properties panel shows.

use super::fmt::{self, Out};
use super::modify_cmds::add_op;
use super::modify_plan::ToolAct;
use super::plan::PlanOp;
use super::session::{Core, Done};
use super::sets::{norm_cat, table_of};
use crate::elem::{by_table, Cap, Family};
use ddc_ai::CallCx;
use ddc_model::{ParamOrigin, ParamRow, TypeScope};
use serde_json::{json, Value as J};

const ELEM_VALUE_MAX: usize = ddc_ai::limits::ELEM_VALUE.us();

/// `wall:12`, `door:5` or `n3` style references of any family: the family and the row id.
/// The id after the colon: a whole number, or `nK` for the K-th element of this plan.
pub(super) fn bad_id(n: &str) -> String {
    format!("bad id: {}; after the colon give a whole number such as wall:12, or nK such as n1 for an element of this plan", fmt::text(n))
}

pub(super) fn elem_of(c: &Core, a: &J) -> Result<(&'static Family, i64), String> {
    let text = a["ref"].as_str().ok_or("ref must be text such as wall:12")?.trim();
    let (word, n) = text.split_once(':').ok_or("ref must be table:id such as wall:12")?;
    let word = word.trim();
    let f = by_table(word)
        .or_else(|| norm_cat(word).and_then(|c| by_table(table_of(c))))
        .ok_or_else(|| format!("unknown element kind: {}", fmt::text(word)))?;
    let n = n.trim();
    let id = match n.strip_prefix('n').map(str::parse::<u32>) {
        Some(Ok(slot)) => *c.plan.slots.get(&slot).ok_or_else(|| format!("no new element n{slot}"))?,
        _ => n.parse::<i64>().map_err(|_| bad_id(n))?,
    };
    Ok((f, id))
}

fn origin_word(o: ParamOrigin) -> &'static str {
    match o {
        ParamOrigin::Type => "type",
        ParamOrigin::Native => "native",
        ParamOrigin::Family => "family",
        ParamOrigin::Project(_) => "project",
        ParamOrigin::Column => "column",
    }
}

fn list(c: &Core, f: &Family, id: i64) -> Result<Vec<ParamRow>, String> {
    match f.params {
        Cap::Yes(get) => get(&c.ed.model, f.table, id).map_err(|e| e.to_string()),
        Cap::No(_) => Err(format!("{} has no parameter list", f.table)),
    }
}

pub fn elem_describe(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    if let Some(w) = super::mep_net_tools::system_of(a) {
        return super::mep_net_tools::describe(c, w?, cx);
    }
    let (f, id) = elem_of(c, a)?;
    let rows = list(c, f, id)?;
    let params: Vec<J> = rows
        .iter()
        .map(|r| {
            json!({
                "name": fmt::text(&r.name),
                "kind": r.kind,
                "unit": r.unit,
                "instance": r.instance,
                "editable": r.editable,
                "formula": r.formula,
                "origin": origin_word(r.origin),
                "value": r.value.as_deref().map(|v| fmt::clip(v, ELEM_VALUE_MAX)),
            })
        })
        .collect();
    let m = &c.ed.model;
    let mut o = Out::new(c.max_chars);
    o.put("ref", &json!(format!("{}:{id}", f.table)));
    match f.set_type {
        Cap::Yes(_) => {
            let types = m.elem_type_options(f.table, id).map_err(|e| e.to_string())?;
            let names: Vec<J> = types.iter().map(|t| json!({ "id": t.r.id, "name": fmt::text(&t.name) })).collect();
            o.put("types", &J::Array(names));
            o.put("type_users", &json!(m.elem_type_users(f.table, id).map_err(|e| e.to_string())?));
        }
        Cap::No(_) => {
            o.put("types", &json!("this kind has no types"));
        }
    }
    if f.table == "mep_run" {
        if let Some(v) = super::mep_net_tools::run_facts(m, id, cx.lang) {
            o.put("network", &v);
        }
    }
    o.put("edit_by_parts", &json!(matches!(f.edit_parts, Cap::Yes(_))));
    o.list("params", &params);
    Ok(o.finish().into())
}

fn scope_of(a: &J) -> Result<TypeScope, String> {
    let name = a["new_type_name"].as_str().map(str::trim).filter(|s| !s.is_empty());
    match (a["scope"].as_str().unwrap_or("auto"), name) {
        ("auto", None) => Ok(TypeScope::Auto),
        ("all", None) => Ok(TypeScope::All),
        ("new_type", Some(n)) => Ok(TypeScope::NewType(n.to_string())),
        ("new_type", None) => Err("scope new_type needs new_type_name".into()),
        (_, Some(_)) => Err("new_type_name goes with scope new_type".into()),
        (s, None) => Err(format!("scope must be auto, all or new_type, not {}", fmt::text(s))),
    }
}

pub fn elem_set(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    if let Some(w) = super::mep_net_tools::system_of(a) {
        return super::mep_net_tools::set(c, a, w?, cx);
    }
    let (f, id) = elem_of(c, a)?;
    let mut name = a["name"].as_str().ok_or("name must be text")?.trim().to_string();
    let value = a["value"].as_str().ok_or("value must be text")?.to_string();
    let scope = scope_of(a)?;
    let Cap::Yes(_) = f.set_param else { return Err(format!("{} parameters cannot be set", f.table)) };
    if let Some(n) = crate::elem::api::listed_name(&c.ed.model, f.table, id, &name) {
        name = n;
    }
    let rows = list(c, f, id)?;
    let row = rows
        .iter()
        .find(|r| r.name == name)
        .ok_or_else(|| {
            if let Some(why) = crate::elem::api::unlisted_why(&c.ed.model, f.table, &name) {
                return format!("{} cannot be set: {why}", fmt::text(&name));
            }
            let have: Vec<String> = rows.iter().filter(|r| r.editable).map(|r| fmt::text(&r.name)).collect();
            let have = ddc_ai::contract::words(&have);
            format!("{}:{id} has no parameter {}; elem_describe lists them: {have}", f.table, fmt::text(&name))
        })?;
    if !row.editable {
        let why = if row.formula { "it is computed by a family formula".to_string() } else { crate::elem::api::read_only_why(f.table, &name) };
        return Err(format!("{} cannot be set: {why}", fmt::text(&name)));
    }
    if !row.instance && scope == TypeScope::Auto {
        let users = c.ed.model.elem_type_users(f.table, id).map_err(|e| e.to_string())?;
        if users > 1 {
            return Err(format!(
                "{} is a type value shared by {users} elements: ask the person whether to change all \
                 (scope all) or only this one as a new type (scope new_type with new_type_name)",
                fmt::text(&name)
            ));
        }
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::ElemSet { table: f.table, id, name, value, scope }))
}

pub fn elem_set_type(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let (f, id) = elem_of(c, a)?;
    if let Cap::No(_) = f.set_type {
        return Err(format!("{} has no types", f.table));
    }
    let new_name = a["new_type_name"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let to = match (a["type"].as_str().map(str::trim), &new_name) {
        (Some(_), Some(_)) => return Err("give type or new_type_name, not both".into()),
        (None, None) => return Err("give type (name or id from elem_describe) or new_type_name".into()),
        (None, Some(_)) => None,
        (Some(t), None) => {
            let types = c.ed.model.elem_type_options(f.table, id).map_err(|e| e.to_string())?;
            let hit = types
                .iter()
                .find(|x| x.name == t || t.parse::<i64>().ok() == Some(x.r.id))
                .ok_or_else(|| {
                    let have: Vec<String> = types.iter().map(|x| fmt::text(&x.name)).collect();
                    let have = ddc_ai::contract::words(&have);
                    format!("no type {} for {}:{id}; elem_describe lists them: {have}", fmt::text(t), f.table)
                })?;
            Some(hit.r.id)
        }
    };
    add_op(c, a, cx, PlanOp::Tool(ToolAct::ElemType { table: f.table, id, to, new_name }))
}

fn mm_pair(field: &str, s: &str) -> Result<(f64, f64), String> {
    let num = |t: &str| t.trim().parse::<f64>().map_err(|_| format!("{field} is '{s}'; give millimetres such as 200 (round) or 300x200"));
    match s.split_once(['x', 'X', '×']) {
        Some((w, h)) => Ok((num(w)?, num(h)?)),
        None => {
            let w = num(s)?;
            Ok((w, w))
        }
    }
}

/// `edit_type`: the type dialog's edit (copy, name, layers, wrap, parameters, MEP sizes) as one
/// plan item; every value is checked now, so a refusal names what is allowed.
pub fn edit_type(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    use crate::elem::type_edit::{self as te, LayerIn, SizeIn, Target, TypeEdit};
    let target = match (a["type"].as_str(), a.get("ref").filter(|r| !r.is_null())) {
        (Some(_), Some(_)) => return Err("give type or ref, not both".into()),
        (Some(t), None) => te::parse_target(t)?,
        (None, Some(_)) => {
            let (f, id) = elem_of(c, a)?;
            let t = c.ed.model.elem_type_ref(f.table, id).map_err(|e| e.to_string())?;
            Target::Type(t.ok_or_else(|| format!("{}:{id} has no type; kinds with types: wall, slab, roof, ceiling, col, beam, brace, stair, railing, curtain_wall", f.table))?)
        }
        (None, None) => return Err(format!("give type ({}, then ':' and the id) or ref of an element", te::PREFIXES.join(", "))),
    };
    let text = |k: &str| a[k].as_str().map(str::to_string);
    let layers = match a.get("layers").filter(|v| !v.is_null()) {
        None => None,
        Some(v) => {
            let arr = v.as_array().ok_or("layers must be a list of {material, thickness_mm, function?, wrap?}")?;
            let mut out = vec![];
            for (i, l) in arr.iter().enumerate() {
                let n = i + 1;
                out.push(LayerIn {
                    material: l["material"].as_str().ok_or_else(|| format!("layers[{n}].material must be text"))?.to_string(),
                    thickness_mm: l["thickness_mm"].as_f64().ok_or_else(|| format!("layers[{n}].thickness_mm must be a number of millimetres"))?,
                    function: l["function"].as_str().map(str::to_string),
                    wrap: l["wrap"].as_bool(),
                });
            }
            Some(out)
        }
    };
    let mut params = vec![];
    for (i, p) in a["params"].as_array().into_iter().flatten().enumerate() {
        let name = p["name"].as_str().ok_or_else(|| format!("params[{}].name must be text", i + 1))?;
        let value = match &p["value"] {
            J::String(s) => s.clone(),
            J::Number(x) => x.to_string(),
            J::Null => String::new(),
            _ => return Err(format!("params[{}].value must be text or a number; empty removes it", i + 1)),
        };
        params.push((name.to_string(), value));
    }
    let mut sizes = vec![];
    for (i, s) in a["sizes"].as_array().into_iter().flatten().enumerate() {
        let n = i + 1;
        let field = |k: &str| s[k].as_str().ok_or_else(|| format!("sizes[{n}].{k} must be text")).map(str::to_string);
        sizes.push(SizeIn {
            domain: field("domain")?,
            shape: field("shape")?,
            from_mm: mm_pair(&format!("sizes[{n}].from"), &field("from")?)?,
            to_mm: mm_pair(&format!("sizes[{n}].to"), &field("to")?)?,
        });
    }
    let edit = TypeEdit {
        duplicate_as: text("duplicate_as"),
        name: text("name"),
        layers,
        wrap_inserts: text("wrap_inserts"),
        wrap_ends: text("wrap_ends"),
        params,
        sizes,
        allow_pinned: a["allow_pinned"].as_bool().unwrap_or(false),
    };
    te::check(&c.ed.model, target, &edit)?;
    add_op(c, a, cx, PlanOp::Tool(ToolAct::TypeEdit { target, edit }))
}
