// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A family type named by `family` + `type` on a `create_elements` component item, and the
//! instance parameter values of that item. Types and families made earlier in the same turn
//! are in the draft model already, so a name resolves to them.

use super::plan::{ElRef, IdOrNew, PlanOp};
use super::session::Core;
use super::{fmt, rows};
use ddc_geom::component::Value;
use serde_json::Value as J;

/// The family type an item names: `type` as a ref, `type` as a name, `family` + `type`, or
/// `type: "Family/Type"`. A family without a type takes its first type.
pub(super) fn comp_type(c: &Core, o: &J) -> Result<ElRef, String> {
    let ty = o["type"].as_str().map(str::trim).filter(|s| !s.is_empty());
    let mut fam = o["family"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut name = ty;
    if let (None, Some(t)) = (fam, ty) {
        if !t.contains(':') {
            if let Some((f, n)) = t.split_once('/') {
                if family_row(c, f).is_some() {
                    (fam, name) = (Some(f.trim()), Some(n.trim()));
                }
            }
        }
    }
    let Some(fam) = fam else {
        return super::tools_write::type_ref(c, o, "comp_type")?
            .ok_or_else(|| "type must name a family type: a comp_type ref, its name, or family + type names (list_types)".to_string());
    };
    if let Some(t) = name.filter(|t| t.contains(':')) {
        return ElRef::parse(t).map_err(|e| e.0);
    }
    let (fid, fname) = family_row(c, fam).ok_or_else(|| {
        format!(
            "no family named {}: define or load it first",
            fmt::text(fam)
        )
    })?;
    let types = c.ed.model.comp_types(fid).map_err(|e| e.to_string())?;
    let want = match name {
        Some(n) => n.to_lowercase(),
        None => match c
            .ed
            .model
            .asked_type(fid)
            .map_err(|e| e.to_string())?
            .or_else(|| types.first().cloned())
            .as_ref()
        {
            Some(t) => t.1.to_lowercase(),
            None => {
                return Err(format!(
                    "family {} has no type: create one with create_elements cat comp_type",
                    fmt::text(&fname)
                ))
            }
        },
    };
    if let Some(slot) = planned(c, &fname, &want) {
        return Ok(ElRef {
            cat: "comp_type".into(),
            id: IdOrNew::New(slot),
        });
    }
    match types.iter().find(|t| t.1.to_lowercase() == want) {
        Some(t) => Ok(ElRef {
            cat: "comp_type".into(),
            id: IdOrNew::Id(t.0),
        }),
        None => {
            let names: Vec<String> = types.iter().map(|t| fmt::text(&t.1)).collect();
            Err(format!(
                "family {} has no type {}: it has {}",
                fmt::text(&fname),
                fmt::text(name.unwrap_or_default()),
                names.join(", ")
            ))
        }
    }
}

/// Family and type names of a type row in the model; `None` for a type the plan makes (its slot
/// is the identity) or one that is not there.
pub(super) fn names_of(c: &Core, ctype: &ElRef) -> Option<(String, String)> {
    let IdOrNew::Id(id) = ctype.id else {
        return None;
    };
    let q = format!("SELECT f.name, t.name FROM comp_type t JOIN comp_family f ON f.id=t.family WHERE t.id={id}");
    rows::sql_rows(&c.ed.model, &q, |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })
    .into_iter()
    .next()
}

fn family_row(c: &Core, name: &str) -> Option<(i64, String)> {
    let want = name.trim().to_lowercase();
    c.ed.model
        .families()
        .ok()?
        .into_iter()
        .find(|f| f.1.to_lowercase() == want)
}

/// Slot of a type of this family and name that the plan creates (the last one wins).
fn planned(c: &Core, family: &str, want: &str) -> Option<u32> {
    c.plan.items.iter().rev().find_map(|i| match &i.op {
        PlanOp::NewType(t)
            if t.cat == "comp"
                && t.name.trim().to_lowercase() == want
                && t.family
                    .as_deref()
                    .is_some_and(|f| f.trim().eq_ignore_ascii_case(family)) =>
        {
            Some(t.slot)
        }
        _ => None,
    })
}

/// The `values` of a component item as instance parameter values, each checked against the
/// instance parameters of the type's family (a type parameter, an unknown name, a wrong kind
/// or a value out of range is refused with what the family does take).
pub(super) fn instance_values(
    c: &Core,
    ctype: &ElRef,
    o: &J,
) -> Result<Vec<(String, Value)>, String> {
    let given = match &o["values"] {
        J::Null => return Ok(vec![]),
        J::Object(m) => m,
        _ => return Err("values must be an object {parameter: value}".into()),
    };
    let mut out = vec![];
    for (k, v) in given {
        out.push((
            k.clone(),
            match v {
                J::Number(n) => Value::Num(
                    n.as_f64()
                        .filter(|x| x.is_finite())
                        .ok_or_else(|| format!("{}: not a finite number", fmt::text(k)))?,
                ),
                J::String(s) => Value::Text(fmt::visible(s)),
                _ => {
                    return Err(format!(
                        "{}: give a number (SI: metres, radians) or a text",
                        fmt::text(k)
                    ))
                }
            },
        ));
    }
    let id = match ctype.id {
        IdOrNew::Id(i) => i,
        IdOrNew::New(s) => *c.plan.slots.get(&s).ok_or("the type is not in the plan")?,
    };
    let fid = rows::sql_rows(
        &c.ed.model,
        &format!("SELECT family FROM comp_type WHERE id={id}"),
        |r| r.get::<_, i64>(0),
    )
    .into_iter()
    .next()
    .ok_or_else(|| format!("no family type {id}"))?;
    let fam = c.ed.model.family(fid).map_err(|e| e.to_string())?;
    let tv = c.ed.model.comp_type_values(id).map_err(|e| e.to_string())?;
    for x in &mut out {
        if let Some(p) = fam.param_shown(&x.0) {
            x.0 = p.name.clone();
        }
    }
    fam.resolve(&tv, &out).map_err(|e| {
        let list: Vec<&str> = fam
            .params
            .iter()
            .filter(|p| p.instance && p.formula.is_none())
            .map(|p| fam.label(&p.name))
            .collect();
        let takes = if list.is_empty() {
            "it has no instance parameter".to_string()
        } else {
            format!("instance parameters: {}", list.join(", "))
        };
        format!("values of family {}: {e}; {takes}", fmt::text(&fam.name))
    })?;
    Ok(out)
}

/// A type of this family and name that is there already: `Some(ref)` when it has the values asked
/// (or none were asked), so asking again changes nothing; an error when its values differ.
pub(super) fn existing_type(c: &Core, fields: &J, name: &str) -> Result<Option<String>, String> {
    let Some((fid, fname)) = fields["family"].as_str().and_then(|f| family_row(c, f)) else {
        return Ok(None);
    };
    let Some(id) =
        c.ed.model
            .comp_type_id(fid, name)
            .map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    let asked: Vec<(String, Value)> = fields["values"]
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| match v {
                    J::Number(n) => n.as_f64().map(|x| (k.clone(), Value::Num(x))),
                    J::String(s) => Some((k.clone(), Value::Text(fmt::visible(s)))),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    if !asked.is_empty() {
        let f = c.ed.model.family(fid).map_err(|e| e.to_string())?;
        let have = c.ed.model.comp_type_values(id).map_err(|e| e.to_string())?;
        let (a, h) = (f.assignments_text(&asked), f.assignments_text(&have));
        if a != h {
            return Err(format!(
                "type {} of family {} exists with other values: it has [{h}], you asked [{a}]; give another name, or change the type with elem_set",
                fmt::text(name),
                fmt::text(&fname)
            ));
        }
    }
    Ok(Some(
        match planned(c, &fname, &name.trim().to_lowercase()) {
            Some(slot) => format!("comp_type:n{slot}"),
            None => format!("comp_type:{id}"),
        },
    ))
}

#[cfg(test)]
#[path = "fam_inst_tests.rs"]
mod tests;
