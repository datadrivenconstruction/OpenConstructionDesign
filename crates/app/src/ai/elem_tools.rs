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
        _ => n.parse::<i64>().map_err(|_| format!("bad id: {}", fmt::text(n)))?,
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

pub fn elem_describe(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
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

/// A question the person answers before `family_part_set` goes on: the model asks it, then
/// calls again with the answer in `arg`.
fn ask_person(arg: &str, choices: &str, detail: String) -> String {
    use ddc_ai::refusal::{self, Fix, RefusalCode};
    let fix = Fix {
        label_key: "refusal.fix.ask_person",
        command: ddc_ai::catalog::FAMILY_PART_SET,
        args: vec![(arg.to_string(), choices.to_string())],
    };
    refusal::wire(&refusal::of(RefusalCode::NeedsConfirmation).arg("name", arg).fix(fix).detail(detail))
}

/// `family_part_set`: one size of a family part from an instance; the questions (all
/// instances or this one as a new type; keep the formula or a number) come back to the person.
pub fn family_part_set(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    use ddc_model::{Driven, Error, PartDim, PartScope};
    let (f, id) = elem_of(c, a)?;
    let Cap::Yes(_) = f.edit_parts else { return Err(format!("{} has no family parts", f.table)) };
    let m = &c.ed.model;
    let inst = if f.table == "comp" { id } else { m.opening_component(id).map_err(|e| e.to_string())?.ok_or("no family here")? };
    let dim = PartDim {
        solid: a["part"].as_str().ok_or("part must be the solid name")?.trim().to_string(),
        clause: a["clause"].as_str().ok_or("clause must be text such as rect or z")?.trim().to_string(),
        arg: a["arg"].as_u64().ok_or("arg must be the 0-based argument index")? as usize,
    };
    let text = a["value"].as_str().ok_or("value must be text such as 0.9 or 900mm")?;
    let value = ddc_geom::component::expr::parse(text)
        .ok()
        .and_then(|e| e.eval(&|_| None).ok())
        .map(|q| q.v)
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("value {} is not a length", fmt::text(text)))?;
    let name = a["new_type_name"].as_str().map(str::trim).filter(|s| !s.is_empty());
    let scope = match (a["scope"].as_str(), name) {
        (None, None) => PartScope::Ask,
        (Some("all"), None) => PartScope::All,
        (Some("this_type"), None) => PartScope::ThisType,
        (Some("this_as_new_type"), Some(n)) => PartScope::ThisAsNewType(n.to_string()),
        (Some("this_as_new_type"), None) => return Err("scope this_as_new_type needs new_type_name".into()),
        (_, Some(_)) => return Err("new_type_name goes with scope this_as_new_type".into()),
        (Some(s), None) => return Err(format!("scope must be all, this_type or this_as_new_type, not {}", fmt::text(s))),
    };
    let driven = match a["driven"].as_str() {
        None => Driven::Ask,
        Some("change_param") => Driven::ChangeParam,
        Some("fix_number") => Driven::FixNumber,
        Some(s) => return Err(format!("driven must be change_param or fix_number, not {}", fmt::text(s))),
    };
    match m.family_part_question(inst, &dim, &scope, driven) {
        Ok(()) => {}
        Err(Error::DrivenPart { part, params, formula }) => {
            return Err(ask_person(
                "driven",
                "change_param|fix_number",
                format!(
                    "{} is the formula {} of {}: ask the person whether to keep the formula and change \
                     the parameter (driven change_param) or replace it with the number (driven fix_number)",
                    fmt::text(&part),
                    fmt::text(&formula),
                    fmt::text(&params.join(", "))
                ),
            ))
        }
        Err(Error::SharedParam { param, types, .. }) => {
            return Err(ask_person(
                "scope",
                "all|this_type|this_as_new_type",
                format!(
                    "{} belongs to the type: scope all sets the same value on every type: {}; tell the \
                     person these types and ask: every type (all), only the current type (this_type), or \
                     only this one (this_as_new_type with new_type_name)",
                    fmt::text(&param),
                    fmt::text(&types.join(", "))
                ),
            ))
        }
        Err(Error::SharedType { users, .. }) => {
            return Err(ask_person(
                "scope",
                "all|this_as_new_type",
                format!(
                    "the family has {users} instances: ask the person whether to change all of them \
                     (scope all) or only this one as a new type (scope this_as_new_type with new_type_name)"
                ),
            ))
        }
        Err(e) => return Err(e.to_string()),
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::FamilyPart { inst, dim, value, scope, driven }))
}
