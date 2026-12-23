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
use ddc_model::{Driven, Error, ParamOrigin, ParamRow, PartDim, PartScope, TypeScope};
use serde_json::{json, Value as J};

const ELEM_VALUE_MAX: usize = ddc_ai::limits::ELEM_VALUE.us();

/// `wall:12`, `door:5` or `n3` style references of any family: the family and the row id.
/// The id after the colon: a whole number, or `nK` for the K-th element of this plan.
pub(super) fn bad_id(n: &str) -> String {
    format!("bad id: {}; after the colon give a whole number such as wall:12, or nK such as n1 for an element of this plan", fmt::text(n))
}

const LEVEL_NOT_ELEM: &str = "a level is not an element: rename it or change its elevation with edit_level {level, name, elevation} (load_tools [\"shape\"] if it is not offered)";

fn is_level_word(w: &str) -> bool {
    matches!(
        w.to_lowercase().as_str(),
        "level" | "levels" | "storey" | "storeys" | "story" | "floor_level"
    )
}

/// `elem_set` on `level:2` with Name or Elevation: the same change as `edit_level`.
fn level_edit(a: &J) -> Option<Result<J, String>> {
    let (word, n) = a["ref"].as_str()?.split_once(':')?;
    if !is_level_word(word.trim()) {
        return None;
    }
    let value = a["value"].as_str().map(str::trim).unwrap_or("");
    let mut out = json!({"level": format!("level:{}", n.trim()), "title": a["title"].as_str().unwrap_or("Edit level"), "why": a["why"]});
    match a["name"]
        .as_str()
        .map(|x| x.trim().to_lowercase())
        .as_deref()
    {
        Some("name" | "level name") => out["name"] = json!(value),
        Some("elevation") => match ddc_model::parse_invariant(value.trim_end_matches('m')) {
            Some(v) => out["elevation"] = json!(v),
            None => return Some(Err("elevation of a level is metres such as 3.0".into())),
        },
        _ => return Some(Err(LEVEL_NOT_ELEM.into())),
    }
    Some(Ok(out))
}

pub(super) fn elem_of(c: &Core, a: &J) -> Result<(&'static Family, i64), String> {
    let text = a["ref"]
        .as_str()
        .ok_or("ref must be text such as wall:12")?
        .trim();
    let (word, n) = text
        .split_once(':')
        .ok_or("ref must be table:id such as wall:12")?;
    let word = word.trim();
    if is_level_word(word) {
        return Err(LEVEL_NOT_ELEM.into());
    }
    let f = by_table(word)
        .or_else(|| crate::elem::doc_family(word))
        .or_else(|| norm_cat(word).and_then(|c| by_table(table_of(c))))
        .ok_or_else(|| format!("unknown element kind: {}", fmt::text(word)))?;
    let n = n.trim();
    let id = match n.strip_prefix('n').map(str::parse::<u32>) {
        Some(Ok(slot)) => *c
            .plan
            .slots
            .get(&slot)
            .ok_or_else(|| format!("no new element n{slot}"))?,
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

/// `elem_describe` on `level:2`: the level and how it is changed.
fn level_facts(c: &Core, a: &J) -> Option<Result<J, String>> {
    let (word, n) = a["ref"].as_str()?.split_once(':')?;
    if !matches!(
        word.trim().to_lowercase().as_str(),
        "level" | "storey" | "story"
    ) {
        return None;
    }
    let id = n.trim().parse::<i64>().ok();
    let hit = c.ed.levels().into_iter().find(|l| Some(l.0) == id);
    Some(match hit {
        Some((id, name, z)) => Ok(
            json!({"ref": format!("level:{id}"), "name": fmt::text(&name), "elevation": z,
            "edit": "edit_level {level, name, elevation} (load_tools [\"shape\"] if it is not offered)"}),
        ),
        None => Err(format!("no level {}; list_levels shows them", fmt::text(n))),
    })
}

pub fn elem_describe(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    if let Some(w) = super::mep_net_tools::system_of(a) {
        return super::mep_net_tools::describe(c, w?, cx);
    }
    if let Some(v) = level_facts(c, a) {
        let mut o = Out::new(c.max_chars);
        for (k, x) in v?.as_object().into_iter().flatten() {
            o.put(k, x);
        }
        return Ok(o.finish().into());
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
            let types = m
                .elem_type_options(f.table, id)
                .map_err(|e| e.to_string())?;
            let names: Vec<J> = types
                .iter()
                .map(|t| json!({ "id": t.r.id, "name": fmt::text(&t.name) }))
                .collect();
            o.put("types", &J::Array(names));
            o.put(
                "type_users",
                &json!(m.elem_type_users(f.table, id).map_err(|e| e.to_string())?),
            );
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
    if let (true, Ok(q)) = (f.table == "comp", m.component_quantities(id)) {
        o.put("volume_m3", &fmt::qty(q.volume));
    }
    o.put("edit_by_parts", &json!(matches!(f.edit_parts, Cap::Yes(_))));
    o.list("params", &params);
    if let Some(inst) = part_inst(c, f, id) {
        let dims = m.family_part_dims(inst).unwrap_or_default();
        let sizes: Vec<J> = dims
            .iter()
            .map(|(d, i)| json!({ "name": fmt::text(&d.to_string()), "text": fmt::text(&i.text), "value": i.value }))
            .collect();
        if !sizes.is_empty() {
            o.list("part_sizes", &sizes);
        }
    }
    if let Some(comp) = crate::editor::family_swap::comp_of(m, f.table, id) {
        let nests: Vec<J> = m
            .nest_parts(comp)
            .unwrap_or_default()
            .into_iter()
            .map(|p| {
                let to: Vec<String> = m.nest_swap_choices(comp, &p.name).unwrap_or_default().into_iter().take(NEST_CHOICES).map(|c| fmt::text(&c.0)).collect();
                json!({ "name": fmt::text(&ddc_geom::component::ext::nest_key(&p.name)), "shows": fmt::text(&p.target), "swapped": p.swapped, "can_show": to })
            })
            .collect();
        if !nests.is_empty() {
            o.list("nested_parts", &nests);
        }
    }
    Ok(o.finish().into())
}

fn scope_of(a: &J) -> Result<TypeScope, String> {
    let name = a["new_type_name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match (a["scope"].as_str().unwrap_or("auto"), name) {
        ("auto", None) => Ok(TypeScope::Auto),
        ("all", None) => Ok(TypeScope::All),
        ("new_type", Some(n)) => Ok(TypeScope::NewType(n.to_string())),
        ("new_type", None) => Err("scope new_type needs new_type_name".into()),
        (_, Some(_)) => Err("new_type_name goes with scope new_type".into()),
        (s, None) => Err(format!(
            "scope must be auto, all or new_type, not {}",
            fmt::text(s)
        )),
    }
}

pub fn elem_set(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    if let Some(w) = super::mep_net_tools::system_of(a) {
        return super::mep_net_tools::set(c, a, w?, cx);
    }
    if let Some(args) = level_edit(a) {
        return super::modify_cmds::edit_level(c, &args?, cx);
    }
    let (f, id) = elem_of(c, a)?;
    let mut name = a["name"]
        .as_str()
        .ok_or("name must be text")?
        .trim()
        .to_string();
    let value = a["value"].as_str().ok_or("value must be text")?.to_string();
    if let Some(nest) = name.strip_prefix(ddc_geom::component::ext::NEST_KEY) {
        return nest_set(c, a, cx, f.table, id, nest.trim(), value.trim());
    }
    let listed = crate::elem::api::listed_name(&c.ed.model, f.table, id, &name);
    if let (None, Some(dim)) = (&listed, part_dim(&name)) {
        if let Some(inst) = part_inst(c, f, id) {
            return part_set(c, a, cx, inst, dim);
        }
    }
    let scope = scope_of(a)?;
    if a["driven"].is_string() {
        return Err("driven goes with a family part size such as Top z[1]".into());
    }
    let Cap::Yes(_) = f.set_param else {
        return Err(format!(
            "{} parameters cannot be set: change its fields with update_elements",
            f.table
        ));
    };
    if let Some(n) = listed {
        name = n;
    }
    let rows = list(c, f, id)?;
    let row = rows.iter().find(|r| r.name == name).ok_or_else(|| {
        if let Some(why) = crate::elem::api::unlisted_why(&c.ed.model, f.table, &name) {
            return format!("{} cannot be set: {why}", fmt::text(&name));
        }
        let have: Vec<String> = rows
            .iter()
            .filter(|r| r.editable)
            .map(|r| fmt::text(&r.name))
            .collect();
        let have = ddc_ai::contract::words(&have);
        let route = crate::elem::api::route_why(f.table, &name)
            .map(|w| format!(" ({w})"))
            .unwrap_or_default();
        format!(
            "{}:{id} has no parameter {}{route}; elem_describe lists them: {have}",
            f.table,
            fmt::text(&name)
        )
    })?;
    if !row.editable {
        let why = if row.formula {
            "it is computed by a family formula".to_string()
        } else {
            crate::elem::api::read_only_why(f.table, &name)
        };
        return Err(format!("{} cannot be set: {why}", fmt::text(&name)));
    }
    if !row.instance && scope == TypeScope::Auto {
        let users =
            c.ed.model
                .elem_type_users(f.table, id)
                .map_err(|e| e.to_string())?;
        if users > 1 {
            return Err(format!(
                "{} is a type value shared by {users} elements: ask the person whether to change all \
                 (scope all) or only this one as a new type (scope new_type with new_type_name)",
                fmt::text(&name)
            ));
        }
    }
    add_op(
        c,
        a,
        cx,
        PlanOp::Tool(ToolAct::ElemSet {
            table: f.table,
            id,
            name,
            value,
            scope,
        }),
    )
}

pub fn elem_set_type(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let (f, id) = elem_of(c, a)?;
    if let Cap::No(_) = f.set_type {
        return Err(match crate::elem::api::no_type_why(f.table) {
            Some(why) => format!("{} has no types: {why}", f.table),
            None => format!("{} has no types", f.table),
        });
    }
    let new_name = a["new_type_name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let to = match (a["type"].as_str().map(str::trim), &new_name) {
        (Some(_), Some(_)) => return Err("give type or new_type_name, not both".into()),
        (None, None) => {
            return Err("give type (name or id from elem_describe) or new_type_name".into())
        }
        (None, Some(_)) => None,
        (Some(t), None) => match c.ed.model.resolve_elem_type(f.table, id, t) {
            // the hand command resolves a name with the same function
            Ok(ty) => Some(ty),
            Err(e) => match library_family(c, f.table, id, t) {
                Some(family) => {
                    return add_op(
                        c,
                        a,
                        cx,
                        PlanOp::Tool(ToolAct::FamilySwap {
                            table: f.table,
                            id,
                            family,
                        }),
                    );
                }
                None => return Err(e.to_string()),
            },
        },
    };
    add_op(
        c,
        a,
        cx,
        PlanOp::Tool(ToolAct::ElemType {
            table: f.table,
            id,
            to,
            new_name,
        }),
    )
}

/// The library family named `name` (not loaded yet) that `table:id` may swap to, as the
/// Properties row "Family" offers it.
fn library_family(c: &Core, table: &str, id: i64, name: &str) -> Option<String> {
    let m = &c.ed.model;
    let comp = crate::editor::family_swap::comp_of(m, table, id)?;
    let want = name.trim();
    m.swap_family_choices(comp)
        .ok()?
        .into_iter()
        .find(|(n, loaded)| !*loaded && n.eq_ignore_ascii_case(want))
        .map(|h| h.0)
}

/// Choices of a nested part `elem_describe` lists.
const NEST_CHOICES: usize = 20;

/// `elem_set` of `nest:<part>`: that nested part shows `value` (`Family` or `Family:Type`) on this
/// element only; empty takes the swap back.
fn nest_set(
    c: &mut Core,
    a: &J,
    cx: &CallCx<'_>,
    table: &'static str,
    id: i64,
    nest: &str,
    value: &str,
) -> Result<Done, String> {
    let m = &c.ed.model;
    let comp = crate::editor::family_swap::comp_of(m, table, id)
        .ok_or_else(|| format!("{table}:{id} has no nested parts"))?;
    let parts = m.nest_parts(comp).map_err(|e| e.to_string())?;
    let Some(p) = parts.iter().find(|p| p.name == nest) else {
        let have: Vec<String> = parts
            .iter()
            .map(|p| fmt::text(&ddc_geom::component::ext::nest_key(&p.name)))
            .collect();
        return Err(format!(
            "{table}:{id} has no nested part {}; it has: {}",
            fmt::text(nest),
            ddc_ai::contract::words(&have)
        ));
    };
    let to = match value {
        "" if !p.swapped => {
            return Err(format!(
                "{} is not swapped on this element",
                fmt::text(nest)
            ))
        }
        "" => None,
        v => {
            let choices = m.nest_swap_choices(comp, nest).map_err(|e| e.to_string())?;
            let hit = choices
                .iter()
                .find(|x| x.0.eq_ignore_ascii_case(v))
                .map(|x| x.0.clone());
            Some(hit.ok_or_else(|| {
                let have: Vec<String> = choices
                    .iter()
                    .take(NEST_CHOICES)
                    .map(|x| fmt::text(&x.0))
                    .collect();
                format!(
                    "{} cannot show {}; it can show: {}",
                    fmt::text(nest),
                    fmt::text(v),
                    ddc_ai::contract::words(&have)
                )
            })?)
        }
    };
    add_op(
        c,
        a,
        cx,
        PlanOp::Tool(ToolAct::NestSwap {
            table,
            id,
            nest: nest.to_string(),
            to,
        }),
    )
}

/// `Top z[1]`: argument 1 of clause `z` of the solid `Top`.
fn part_dim(name: &str) -> Option<PartDim> {
    let (solid, rest) = name.trim().rsplit_once(' ')?;
    let (clause, arg) = rest.strip_suffix(']')?.split_once('[')?;
    let arg = arg.parse::<usize>().ok()?;
    Some(PartDim {
        solid: solid.trim().to_string(),
        clause: clause.to_string(),
        arg,
    })
}

/// The component whose family holds the parts of this element, when it has one.
fn part_inst(c: &Core, f: &Family, id: i64) -> Option<i64> {
    let Cap::Yes(_) = f.edit_parts else {
        return None;
    };
    if f.table == "comp" {
        return Some(id);
    }
    c.ed.model.opening_component(id).ok().flatten()
}

/// A question the person answers: the model asks it, then calls again with the answer in `arg`.
fn ask_person(arg: &str, choices: &str, detail: String) -> String {
    use ddc_ai::refusal::{self, Fix, RefusalCode};
    let fix = Fix {
        label_key: "refusal.fix.ask_person",
        command: ddc_ai::catalog::ELEM_SET,
        args: vec![(arg.to_string(), choices.to_string())],
    };
    refusal::wire(
        &refusal::of(RefusalCode::NeedsConfirmation)
            .arg("name", arg)
            .fix(fix)
            .detail(detail),
    )
}

/// `elem_set` of a part size: the open questions (all instances, the type or only this one; keep
/// the formula or a number) come back to the person.
fn part_set(c: &mut Core, a: &J, cx: &CallCx<'_>, inst: i64, dim: PartDim) -> Result<Done, String> {
    let text = a["value"].as_str().ok_or("value must be text")?;
    let value = crate::query::tool_metres("part_size", text, c.ed.tool.units)
        .and_then(|t| ddc_model::parse_invariant(&t))
        .filter(|v| v.is_finite())
        .ok_or_else(|| {
            format!(
                "value {} is not a length; give metres or a unit such as 900mm",
                fmt::text(text)
            )
        })?;
    let name = a["new_type_name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let scope = match (a["scope"].as_str().unwrap_or("auto"), name) {
        ("auto", None) => PartScope::Ask,
        ("all", None) => PartScope::All,
        ("this_type", None) => PartScope::ThisType,
        ("new_type", Some(n)) => PartScope::ThisAsNewType(n.to_string()),
        ("new_type", None) => return Err("scope new_type needs new_type_name".into()),
        (_, Some(_)) => return Err("new_type_name goes with scope new_type".into()),
        (s, None) => {
            return Err(format!(
                "scope must be auto, all, this_type or new_type, not {}",
                fmt::text(s)
            ))
        }
    };
    let driven = match a["driven"].as_str() {
        None => Driven::Ask,
        Some("change_param") => Driven::ChangeParam,
        Some("fix_number") => Driven::FixNumber,
        Some(s) => {
            return Err(format!(
                "driven must be change_param or fix_number, not {}",
                fmt::text(s)
            ))
        }
    };
    match c.ed.model.family_part_question(inst, &dim, &scope, driven) {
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
                "all|this_type|new_type",
                format!(
                    "{} belongs to the type: scope all sets the same value on every type: {}; tell the \
                     person these types and ask: every type (all), only the current type (this_type), or \
                     only this one (new_type with new_type_name)",
                    fmt::text(&param),
                    fmt::text(&types.join(", "))
                ),
            ))
        }
        Err(Error::SharedType { users, .. }) => {
            return Err(ask_person(
                "scope",
                "all|new_type",
                format!(
                    "the family has {users} instances: ask the person whether to change all of them \
                     (scope all) or only this one as a new type (scope new_type with new_type_name)"
                ),
            ))
        }
        Err(e) => return Err(e.to_string()),
    }
    add_op(
        c,
        a,
        cx,
        PlanOp::Tool(ToolAct::FamilyPart {
            inst,
            dim,
            value,
            scope,
            driven,
        }),
    )
}

fn mm_pair(field: &str, s: &str) -> Result<(f64, f64), String> {
    let num = |t: &str| {
        ddc_ui::numparse::parse(t.trim(), crate::units::ui_decimal_mark()).map_err(|_| {
            format!("{field} is '{s}'; give millimetres such as 200 (round) or 300x200")
        })
    };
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
            let t =
                c.ed.model
                    .elem_type_ref(f.table, id)
                    .map_err(|e| e.to_string())?;
            Target::Type(t.ok_or_else(|| format!("{}:{id} has no type; kinds with types: wall, slab, roof, ceiling, col, beam, brace, stair, railing, curtain_wall", f.table))?)
        }
        (None, None) => {
            return Err(format!(
                "give type ({}, then ':' and the id) or ref of an element",
                te::PREFIXES.join(", ")
            ))
        }
    };
    let text = |k: &str| a[k].as_str().map(str::to_string);
    let layers = match a.get("layers").filter(|v| !v.is_null()) {
        None => None,
        Some(v) => {
            let arr = v
                .as_array()
                .ok_or("layers must be a list of {material, thickness_mm, function?, wrap?}")?;
            let mut out = vec![];
            for (i, l) in arr.iter().enumerate() {
                let n = i + 1;
                out.push(LayerIn {
                    material: l["material"]
                        .as_str()
                        .ok_or_else(|| format!("layers[{n}].material must be text"))?
                        .to_string(),
                    thickness_mm: l["thickness_mm"].as_f64().ok_or_else(|| {
                        format!("layers[{n}].thickness_mm must be a number of millimetres")
                    })?,
                    function: l["function"].as_str().map(str::to_string),
                    wrap: l["wrap"].as_bool(),
                });
            }
            Some(out)
        }
    };
    let mut params = vec![];
    for (i, p) in a["params"].as_array().into_iter().flatten().enumerate() {
        let name = p["name"]
            .as_str()
            .ok_or_else(|| format!("params[{}].name must be text", i + 1))?;
        let value = match &p["value"] {
            J::String(s) => s.clone(),
            J::Number(x) => x.to_string(),
            J::Null => String::new(),
            _ => {
                return Err(format!(
                    "params[{}].value must be text or a number; empty removes it",
                    i + 1
                ))
            }
        };
        params.push((name.to_string(), value));
    }
    let mut sizes = vec![];
    for (i, s) in a["sizes"].as_array().into_iter().flatten().enumerate() {
        let n = i + 1;
        let field = |k: &str| {
            s[k].as_str()
                .ok_or_else(|| format!("sizes[{n}].{k} must be text"))
                .map(str::to_string)
        };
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
