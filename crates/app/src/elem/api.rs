// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The element API of every family: the model's list (`ddc_model::elem_api`) plus the kind's own
//! editable values from the properties panel (`geom_props`, `fields`), set through the same edits
//! as the panel. The properties panel and the AI tools read this one list.

use super::fields;
use crate::geom_props::{rows, Row, Unit};
use ddc_model::{Error, InPlace, Model, ParamOrigin, ParamRow, PhaseStatus, TypeScope};

/// Renovation phases of an element: listed and set like any value, written by the phase panel's call.
pub const PHASE_CREATED: &str = "phase.created";
pub const PHASE_DEMOLISHED: &str = "phase.demolished";
pub const PHASE_STATUS: &str = "phase.status";
const STATUS_WHY: &str = "it follows from phase.created and phase.demolished at the current phase: set those";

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
        Unit::Choice(keys) => keys.get(v as usize).map_or_else(|| v.to_string(), |k| choice_word(k).to_string()),
        _ => ddc_model::PVal::Num(v).text(),
    }
}

/// The last segment of a choice key: the word the AI writes back.
fn choice_word(key: &str) -> &str {
    key.rsplit('.').next().unwrap_or(key)
}

/// The panel's type pick that holds the stored columns of field `f`: a type set by name goes
/// through its setter, so the AI meets the panel's checks (a duct system takes no pipe).
pub fn type_row(table: &str, f: &fields::Field) -> Option<Row> {
    rows()
        .into_iter()
        .find(|r| r.kind == table && matches!(r.unit, Unit::Type(_)) && r.fields == f.cols)
}

/// Kinds whose `type` in update_elements is the panel's type pick, by name or id.
const PANEL_TYPE: &[&str] = &["col", "beam", "roof", "ceiling"];

/// The panel's type pick that `name` (`type` or its stored column) means on `table`.
fn panel_type(table: &str, name: &str) -> Option<Row> {
    if !PANEL_TYPE.contains(&table) {
        return None;
    }
    let n = name.trim();
    rows().into_iter().find(|r| {
        r.kind == table && r.in_panel && matches!(r.unit, Unit::Type(_)) && (n == "type" || r.fields.contains(&n))
    })
}

/// The id of the type `text` names, from the list the panel offers.
fn panel_type_id(m: &Model, r: &Row, id: i64, text: &str) -> Result<f64, Error> {
    let Unit::Type(tt) = r.unit else {
        return Err(Error::Invalid(format!("{} {id}: not a type pick", r.kind)));
    };
    let opts = crate::geom_props::type_options(m, tt);
    let t = text.trim();
    let hit = opts.iter().find(|o| o.1.eq_ignore_ascii_case(t) || t.parse::<i64>().ok() == Some(o.0));
    match hit {
        Some(o) => Ok(o.0 as f64),
        None => {
            let have: Vec<&str> = opts.iter().map(|o| o.1.as_str()).collect();
            Err(Error::Invalid(format!("no type '{t}' for {} {id}: use one of {}", r.kind, have.join(", "))))
        }
    }
}

/// Every parameter of element `id` of `table`.
pub fn describe(m: &Model, table: &str, id: i64) -> Result<Vec<ParamRow>, Error> {
    // a material, sheet or view has no element parameters: its own values only
    let mut out = if fields::is_doc(table) { vec![] } else { m.elem_params(table, id)? };
    let native = native_rows(table);
    // a property this element does not have is not listed
    let own: Vec<(&fields::Field, String)> =
        fields::of(table).filter_map(|f| (f.get)(m, id).ok().map(|v| (f, v))).collect();
    out.retain(|p| {
        p.origin != ParamOrigin::Column
            || !(native.iter().any(|r| r.fields.iter().any(|f| *f == p.name))
                || own.iter().any(|(f, _)| f.cols.contains(&p.name.as_str()))
                || fields::stands_for(table, &p.name).is_some())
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
    for (f, v) in own {
        head.push(ParamRow {
            name: f.name.into(),
            kind: f.kind,
            unit: f.unit.into(),
            instance: true,
            editable: true,
            formula: false,
            origin: ParamOrigin::Native,
            value: Some(v),
        });
    }
    head.extend(phase_rows(m, table, id));
    // the type first, then the kind's own values, then the rest
    let at = usize::from(out.first().is_some_and(|p| p.origin == ParamOrigin::Type));
    out.splice(at..at, head);
    Ok(out)
}

/// One of the kind's own values without reading the whole list, as `describe` lists it:
/// what a quick editor reads over many elements. `None` when this element does not have it.
pub fn own_value(m: &Model, table: &str, id: i64, name: &str) -> Option<ParamRow> {
    let row = |name: &str, kind, unit: &str, value| ParamRow {
        name: name.into(),
        kind,
        unit: unit.into(),
        instance: true,
        editable: true,
        formula: false,
        origin: ParamOrigin::Native,
        value: Some(value),
    };
    if let Some(r) = native_rows(table).into_iter().find(|r| native_name(r) == name) {
        let (kind, unit) = unit_of(r.unit);
        let v = (r.get)(m, id).ok()?;
        return Some(row(name, kind, unit, shown(r.unit, v)));
    }
    let f = fields::of(table).find(|f| f.name == name)?;
    let v = (f.get)(m, id).ok()?;
    Some(row(f.name, f.kind, f.unit, v))
}

/// [`own_value`] of many elements of one kind, the row looked up once: its kind and the text
/// of each element (`None` where it has none). `None` when the kind does not list `name`.
pub fn own_values(m: &Model, table: &str, ids: &[i64], name: &str) -> Option<(&'static str, Vec<Option<String>>)> {
    if let Some(r) = native_rows(table).into_iter().find(|r| native_name(r) == name) {
        let vals = ids.iter().map(|&id| (r.get)(m, id).ok().map(|v| shown(r.unit, v))).collect();
        return Some((unit_of(r.unit).0, vals));
    }
    let f = fields::of(table).find(|f| f.name == name)?;
    Some((f.kind, ids.iter().map(|&id| (f.get)(m, id).ok()).collect()))
}

fn parse_native(r: &Row, text: &str) -> Result<f64, Error> {
    let t = match r.unit {
        Unit::Pct => fields::bare(text, &["%"]),
        Unit::Deg => fields::bare(text, &["deg", "\u{b0}"]),
        Unit::Len => fields::bare(text, &[" m"]),
        _ => text.trim(),
    };
    let bad = || Error::Invalid(format!("'{}': not a value: '{t}'", native_name(r)));
    let v = match r.unit {
        Unit::Choice(keys) => match keys.iter().position(|k| choice_word(k).eq_ignore_ascii_case(t) || *k == t) {
            Some(i) => i as f64,
            None => t.parse::<usize>().ok().filter(|i| *i < keys.len()).ok_or_else(bad)? as f64,
        },
        Unit::Deg => ddc_model::num_text::parse_stored(t).ok_or_else(bad)?.to_radians(),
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

/// The listed name for `name`: itself, or the one property whose last part it is, so `slope`
/// is `mep.row.slope`.
pub fn listed_name(m: &Model, table: &str, id: i64, name: &str) -> Option<String> {
    let name = name.trim();
    let list = describe(m, table, id).ok()?;
    if let Some(r) = list.iter().find(|r| r.name == name) {
        return Some(r.name.clone());
    }
    if let Some(other) = fields::stands_for(table, name) {
        return Some(other.to_string());
    }
    // the query language calls the base offset just offset
    if name == "offset" && list.iter().any(|r| r.name == "base_offset") {
        return Some("base_offset".into());
    }
    let mut short = list.iter().filter(|r| r.name.rsplit('.').next() == Some(name));
    if let (Some(r), None) = (short.next(), short.next()) {
        return Some(r.name.clone());
    }
    phase_alias(name).filter(|n| list.iter().any(|r| r.name == *n)).map(str::to_string)
}

/// `Phase Created`, `phase`, `demolished`, `status`: the phase row they mean.
fn phase_alias(name: &str) -> Option<&'static str> {
    let n: String = name.trim().to_lowercase().chars().map(|c| if matches!(c, ' ' | '_' | '-') { '.' } else { c }).collect();
    match n.as_str() {
        "phase" | "created" | "phase.created" | "created.phase" | "creation.phase" | "phase.creation" => Some(PHASE_CREATED),
        "demolished" | "demolition" | "phase.demolished" | "demolished.phase" | "demolition.phase"
        | "phase.demolition" => Some(PHASE_DEMOLISHED),
        "status" | "phase.status" | "renovation.status" | "renovation" => Some(PHASE_STATUS),
        _ => None,
    }
}

fn status_word(s: PhaseStatus) -> &'static str {
    match s {
        PhaseStatus::Existing => "existing",
        PhaseStatus::New => "new",
        PhaseStatus::Demolished => "demolished",
        PhaseStatus::Temporary => "temporary",
        PhaseStatus::Future => "future",
        PhaseStatus::Gone => "gone",
    }
}

/// Created and demolished phase by name, and the status at the current phase; none for a kind
/// without phases.
fn phase_rows(m: &Model, table: &str, id: i64) -> Vec<ParamRow> {
    if !ddc_model::PHASED.contains(&table) {
        return vec![];
    }
    let (Ok(phases), Ok(e)) = (m.phases(), m.element_phase(table, id)) else { return vec![] };
    let name = |p: i64| phases.iter().find(|x| x.id == p).map_or_else(|| p.to_string(), |x| x.name.clone());
    let pos = |p: i64| phases.iter().position(|x| x.id == p);
    let cur = m.current_phase().ok();
    let status = match (cur.and_then(pos), pos(e.created)) {
        (Some(p), Some(c)) => status_word(ddc_model::status_of(c, e.demolished.and_then(pos), p)),
        _ => "existing",
    };
    let all: Vec<&str> = phases.iter().map(|x| x.name.as_str()).collect();
    let row = |n: &str, unit: String, editable: bool, value: String| ParamRow {
        name: n.into(),
        kind: "choice",
        unit,
        instance: true,
        editable,
        formula: false,
        origin: ParamOrigin::Native,
        value: Some(value),
    };
    vec![
        row(PHASE_CREATED, format!("phase name or id: {}", all.join(", ")), true, name(e.created)),
        row(
            PHASE_DEMOLISHED,
            format!("phase name or id, none if not demolished: {}", all.join(", ")),
            true,
            e.demolished.map_or_else(|| "none".into(), name),
        ),
        row(
            PHASE_STATUS,
            format!("at the current phase {}: existing, new, demolished, temporary, future or gone", cur.map_or_else(String::new, name)),
            false,
            status.into(),
        ),
    ]
}

/// A phase by its name (any case, a standard phase also by its key or English name) or id.
fn phase_of(m: &Model, text: &str) -> Result<i64, Error> {
    let phases = m.phases()?;
    let t = text.trim();
    let by_id = t.strip_prefix("phase:").unwrap_or(t).trim().parse::<i64>().ok();
    ddc_model::find_phase(&phases, t)
        .or_else(|| phases.iter().find(|p| Some(p.id) == by_id).map(|p| p.id))
        .ok_or_else(|| {
            let have: Vec<&str> = phases.iter().map(|p| p.name.as_str()).collect();
            Error::Invalid(format!("no phase '{t}'; the phases are: {}", have.join(", ")))
        })
}

/// Sets the created or demolished phase through the phase panel's call: one undo step, and a
/// demolition before the creation is refused.
fn set_phase(m: &mut Model, table: &str, id: i64, name: &str, value: &str) -> Result<(), Error> {
    let items = [(table, id)];
    match name {
        PHASE_CREATED => {
            let p = phase_of(m, value)?;
            m.set_element_phases(&items, Some(p), None)
        }
        PHASE_DEMOLISHED => {
            let d = match value.trim().to_lowercase().as_str() {
                "" | "none" | "no" | "not demolished" => None,
                _ => Some(phase_of(m, value)?),
            };
            m.set_element_phases(&items, None, Some(d))
        }
        _ => Err(Error::Invalid(format!("'{name}' cannot be set: {STATUS_WHY}"))),
    }
}

/// The listed, settable own property (not a type, family or project one) that `name` means.
pub fn own_name(m: &Model, table: &str, id: i64, name: &str) -> Option<ParamRow> {
    if let Some(r) = panel_type(table, name) {
        return Some(ParamRow {
            name: "type".into(),
            kind: "type",
            unit: String::new(),
            instance: true,
            editable: true,
            formula: false,
            origin: ParamOrigin::Native,
            value: (r.get)(m, id).ok().map(|v| (v as i64).to_string()),
        });
    }
    let n = listed_name(m, table, id, name)?;
    let list = describe(m, table, id).ok()?;
    list.into_iter().find(|r| r.name == n && r.editable && r.origin == ParamOrigin::Native)
}

/// Why `name` is listed but not set, and what to do instead.
pub fn read_only_why(table: &str, name: &str) -> String {
    if name == PHASE_STATUS {
        return STATUS_WHY.into();
    }
    match fields::derived(table, name) {
        Some(why) => why.to_string(),
        None => format!("it is edited by the {table} tools"),
    }
}

/// Why a name a model may try is not a parameter of this kind, and which tool sets what it means:
/// a run has no name, size name or type; a door or window has no name or mark column.
pub fn route_why(table: &str, name: &str) -> Option<&'static str> {
    let low = name.trim().to_lowercase();
    match (table, low.as_str()) {
        ("mep_run", "name" | "mark") => Some(
            "a run has no name or mark of its own: it is known by its system (field system) and its ref;              a label per run is a project parameter: add_param, then elem_set",
        ),
        ("mep_run", "type" | "size" | "us_size" | "nominal_size" | "diameter") => Some(
            "a run has no type or size name: set dn for a pipe, width and height for a duct, section_shape              for its form; its kind comes from its system (field system)",
        ),
        ("opening", "name" | "mark") => Some(
            "a door or window has no name or mark column: add a text parameter with add_param              and set it per element with elem_set",
        ),
        _ => None,
    }
}

/// Why `elem_set_type` has nothing to change on a kind without types, and what to set instead.
pub fn no_type_why(table: &str) -> Option<&'static str> {
    route_why(table, if table == "mep_run" { "type" } else { "" }).or(match table {
        "opening" => Some("a door or window has no types: set width, height or sill with elem_set, or a parameter"),
        _ => None,
    })
}

/// Why a value that is stored but not listed (a long shape) is not set; a misspelt name has none.
pub fn unlisted_why(m: &Model, table: &str, name: &str) -> Option<&'static str> {
    let why = fields::derived(table, name)?;
    m.elem_stores(table, name).ok()?.then_some(why)
}

/// Sets one parameter from text in SI units (angles in degrees): a panel value through the
/// panel's own edit, anything else through the model API. One undo step.
pub fn set(m: &mut Model, table: &str, id: i64, name: &str, value: &str, scope: &TypeScope) -> Result<(), Error> {
    if let Some(r) = panel_type(table, name) {
        let v = panel_type_id(m, &r, id, value)?;
        return (r.set)(m, id, v);
    }
    if let Some(r) = native_rows(table).into_iter().find(|r| native_name(r) == name) {
        let v = parse_native(&r, value)?;
        return (r.set)(m, id, v);
    }
    if let Some(f) = fields::find(m, table, id, name) {
        if let Some(r) = type_row(table, f) {
            let v = ddc_model::num_text::parse_stored(value.trim())
                .filter(|v| v.fract() == 0.0)
                .ok_or_else(|| Error::Invalid(format!("'{name}': a type is given by its whole-number id")))?;
            return (r.set)(m, id, v);
        }
        return (f.set)(m, id, value);
    }
    if matches!(name, PHASE_CREATED | PHASE_DEMOLISHED | PHASE_STATUS) && ddc_model::PHASED.contains(&table) {
        return set_phase(m, table, id, name, value);
    }
    // a family or project parameter may share the name of a stored value
    let stored = || -> Result<bool, Error> {
        let list = m.elem_params(table, id)?;
        match list.iter().find(|r| r.name == name) {
            Some(r) => Ok(r.origin == ParamOrigin::Column),
            None => m.elem_stores(table, name),
        }
    };
    if let Some(why) = fields::derived(table, name) {
        if stored()? {
            return Err(Error::Unsupported(format!("{table}: '{name}' is not set on its own: {why}")));
        }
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
