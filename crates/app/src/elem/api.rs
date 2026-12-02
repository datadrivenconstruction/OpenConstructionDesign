// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The element API of every family: the model's list (`ddc_model::elem_api`) plus the kind's own
//! editable values from the properties panel (`geom_props`), set through the same edits as the
//! panel. The properties panel and the AI tools read this one list.

use crate::geom_props::{rows, Row, Unit};
use ddc_model::{Error, InPlace, Model, ParamOrigin, ParamRow, TypeScope};

/// Name of a panel row in the list: its i18n key without the `geom.` prefix.
fn native_name(r: &Row) -> &'static str {
    r.key.strip_prefix("geom.").unwrap_or(r.key)
}

fn native_rows(table: &str) -> Vec<Row> {
    // a type pick is the Type row of the model list
    rows()
        .into_iter()
        .filter(|r| r.kind == table && !matches!(r.unit, Unit::Type(_)))
        .collect()
}

fn unit_of(u: Unit) -> (&'static str, &'static str) {
    match u {
        Unit::Len => ("length", "m"),
        Unit::Deg => ("angle", "deg"),
        Unit::Pct => ("number", "%"),
        Unit::Count => ("int", ""),
        Unit::Choice(_) => ("choice", ""),
        Unit::Type(_) => ("type", ""),
    }
}

fn shown(u: Unit, v: f64) -> String {
    match u {
        Unit::Deg => ddc_model::PVal::Num(v.to_degrees()).text(),
        Unit::Choice(keys) => keys
            .get(v as usize)
            .map_or_else(|| v.to_string(), |k| choice_word(k).to_string()),
        _ => ddc_model::PVal::Num(v).text(),
    }
}

/// The last segment of a choice key: the word the AI writes back.
fn choice_word(key: &str) -> &str {
    key.rsplit('.').next().unwrap_or(key)
}

/// Every parameter of element `id` of `table`.
pub fn describe(m: &Model, table: &str, id: i64) -> Result<Vec<ParamRow>, Error> {
    let mut out = m.elem_params(table, id)?;
    let native = native_rows(table);
    out.retain(|p| {
        p.origin != ParamOrigin::Column
            || !native.iter().any(|r| r.fields.iter().any(|f| *f == p.name))
    });
    let mut head = vec![];
    for r in &native {
        let (kind, unit) = unit_of(r.unit);
        head.push(ParamRow {
            name: native_name(r).into(),
            kind,
            unit: unit.into(),
            instance: true,
            editable: true,
            formula: false,
            origin: ParamOrigin::Native,
            value: (r.get)(m, id).ok().map(|v| shown(r.unit, v)),
        });
    }
    // the type first, then the kind's own values, then the rest
    let at = usize::from(out.first().is_some_and(|p| p.origin == ParamOrigin::Type));
    out.splice(at..at, head);
    Ok(out)
}

fn parse_native(r: &Row, text: &str) -> Result<f64, Error> {
    let t = text.trim();
    let bad = || Error::Invalid(format!("'{}': not a value: '{t}'", native_name(r)));
    let v = match r.unit {
        Unit::Choice(keys) => match keys.iter().position(|k| choice_word(k) == t || *k == t) {
            Some(i) => i as f64,
            None => t
                .parse::<usize>()
                .ok()
                .filter(|i| *i < keys.len())
                .ok_or_else(bad)? as f64,
        },
        Unit::Deg => ddc_model::num_text::parse_stored(t)
            .ok_or_else(bad)?
            .to_radians(),
        _ => ddc_model::num_text::parse_stored(t).ok_or_else(bad)?,
    };
    if !matches!(r.unit, Unit::Choice(_) | Unit::Deg) && !(r.lo..=r.hi).contains(&v) {
        return Err(Error::Invalid(format!(
            "'{}' must be from {} to {}",
            native_name(r),
            r.lo,
            r.hi
        )));
    }
    Ok(v)
}

/// Sets one parameter from text in SI units (angles in degrees): a panel value through the
/// panel's own edit, anything else through the model API. One undo step.
pub fn set(
    m: &mut Model,
    table: &str,
    id: i64,
    name: &str,
    value: &str,
    scope: &TypeScope,
) -> Result<(), Error> {
    if let Some(r) = native_rows(table)
        .into_iter()
        .find(|r| native_name(r) == name)
    {
        let v = parse_native(&r, value)?;
        return (r.set)(m, id, v);
    }
    m.elem_set(table, id, name, value, scope)
}

pub fn set_type(m: &mut Model, table: &str, id: i64, ty: i64) -> Result<(), Error> {
    m.elem_set_type(table, id, ty)
}

pub fn edit_parts(m: &mut Model, table: &str, id: i64) -> Result<InPlace, Error> {
    m.elem_edit_parts(table, id)
}

#[cfg(test)]
#[path = "api_tests.rs"]
mod tests;
