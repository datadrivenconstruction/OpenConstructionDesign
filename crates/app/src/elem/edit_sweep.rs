// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One sweep over every property a person can edit, for every element kind: the AI must reach it
//! through `elem_describe` / `elem_set` / `elem_set_type`, and through the same setter as the panel
//! (`api::set` runs the panel row's or the field's own setter). Properties are the panel rows
//! (`geom_props::rows`), the stored values the panel edits elsewhere (`ELSEWHERE`), custom panel
//! code (`panel_extra`, declared in `PANEL_EDITS`), type pickers, and the kinds outside `FAMILIES` listed in `OTHER_KINDS`.
//! Offenders are listed all at once; the checked-in list may only shrink.

use super::matrix::{ctx, Ctx};
use super::{api, fields, Cap, Family, FAMILIES};
use crate::geom_props::{rows, Row, Unit, ELSEWHERE};
use ddc_model::{ParamRow, TypeScope};
use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};

const EXPECTED: &str = include_str!("../../tests/contracts/edit_sweep.txt");
const EXPECTED_PATH: &str = "tests/contracts/edit_sweep.txt";

/// Edited by hand elsewhere but not a value of the element: it follows another element, is
/// resolved by the model, or only exists while placing.
const NOT_A_VALUE: [&str; 6] =
    ["follows", "resolved automatically", "quantity only", "chosen when placed", "points are absolute", "category, not a size"];

/// Editable things outside `FAMILIES`: (kind, what the person edits, the catalog tool that does it).
const OTHER_KINDS: &[(&str, &str, Option<&str>)] = &[
    ("level", "name, elevation", Some("edit_level")),
    ("grid_lines", "spacing, names", Some("create_grids")),
    ("material", "colour, layers, physical values", None),
    ("sheet", "number, name, title block values", None),
    ("view", "scale, detail level, crop, visibility", None),
];

/// A route named by `fields::derived` that only a person can take: no AI route.
const UI_ONLY: [&str; 1] = ["panel of"];

/// What the kind's own panel code (`panel_extra`) edits, read from that code: a property the AI
/// sets with `elem_set`, or what it lacks. A kind with panel code that is not listed is an offender.
const PANEL_EDITS: &[(&str, &str, Result<(), &str>)] = &[
    ("roof", "slopes", Ok(())),
    ("roof", "mansard", Ok(())),
    ("roof", "depth", Ok(())),
    ("roof", "rise", Ok(())),
    ("toposolid", "points", Ok(())),
    ("rebar_set", "rule", Ok(())),
    ("rebar_set", "leg", Ok(())),
    ("rebar_set", "spacing2", Ok(())),
    ("rebar_set", "host", Ok(())),
    ("analytical_adj", "start", Ok(())),
    ("analytical_adj", "end", Ok(())),
    ("analytical_adj", "release_start", Ok(())),
    ("analytical_adj", "release_end", Ok(())),
    ("comp", "joints", Err("the panel adds, removes and drives joints, no AI tool does")),
    ("mass", "history", Err("the panel edits the parameters of the form history and converts it, no AI tool does")),
];

type Found = BTreeMap<String, String>;

fn err(e: ddc_model::Error) -> String {
    e.to_string()
}

fn list(c: &Ctx, f: &Family) -> Result<Vec<ParamRow>, String> {
    match f.params {
        Cap::Yes(get) => get(&c.ed.model, f.table, c.id).map_err(err),
        Cap::No(_) => Err("no elem_describe list for the kind".into()),
    }
}

fn row_name(r: &Row) -> &'static str {
    r.key.strip_prefix("geom.").unwrap_or(r.key)
}

/// The value one step away from `cur`, as the AI writes it.
fn next_text(r: &Row, cur: f64) -> (f64, String) {
    match r.unit {
        Unit::Choice(keys) => {
            let i = (cur as usize + 1) % keys.len().max(1);
            (i as f64, keys[i].rsplit('.').next().unwrap_or(keys[i]).to_string())
        }
        Unit::Deg => {
            let v = cur + if r.delta != 0.0 { r.delta } else { 0.1 };
            (v, ddc_model::PVal::Num(v.to_degrees()).text())
        }
        _ => {
            let v = cur + r.delta;
            (v, ddc_model::PVal::Num(v).text())
        }
    }
}

/// A panel row through the AI setter: one step away, read back by the panel's own getter, one undo.
fn panel_row(c: &mut Ctx, f: &Family, r: &Row) -> Result<(), String> {
    let Cap::Yes(set) = f.set_param else { return Err("no elem_set for the kind".into()) };
    let name = row_name(r);
    if !list(c, f)?.iter().any(|p| p.name == name && p.editable) {
        return Err("not listed as editable by elem_describe".into());
    }
    // the panel shows only the rows whose getter succeeds: an error is a row this element lacks
    let Ok(cur) = (r.get)(&c.ed.model, c.id) else { return Ok(()) };
    if r.delta == 0.0 && !matches!(r.unit, Unit::Choice(_)) {
        // the panel has no test step for it: the AI must at least write its value back
        let text = ddc_model::PVal::Num(if matches!(r.unit, Unit::Deg) { cur.to_degrees() } else { cur }).text();
        return set(&mut c.ed.model, f.table, c.id, name, &text, &TypeScope::All).map_err(|e| format!("elem_set refuses its own value: {e}"));
    }
    let (want, text) = next_text(r, cur);
    let head = c.ed.model.change_head();
    set(&mut c.ed.model, f.table, c.id, name, &text, &TypeScope::All).map_err(|e| format!("elem_set {text}: {e}"))?;
    let got = (r.get)(&c.ed.model, c.id).map_err(err)?;
    if (got - want).abs() > 1e-6 {
        return Err(format!("elem_set wrote {text}, the panel reads {got}"));
    }
    if c.ed.model.change_head() != head {
        c.ed.model.undo().map_err(err)?;
    }
    Ok(())
}

/// The route `fields::derived` names for a value not set on its own; none, or one only a person takes.
fn routed(table: &str, name: &str) -> Result<(), String> {
    match fields::derived(table, name) {
        Some(why) if UI_ONLY.iter().any(|w| why.contains(w)) => Err(format!("no AI route: {why}")),
        Some(_) => Ok(()),
        None => Err("not in elem_describe, no route named".into()),
    }
}

/// A stored value the panel edits by other means: listed and settable with its own value.
fn stored(c: &mut Ctx, f: &Family, field: &str) -> Result<(), String> {
    let Cap::Yes(set) = f.set_param else { return Err("no elem_set for the kind".into()) };
    let listed = list(c, f)?;
    let by_name = |n: &str| listed.iter().find(|p| p.name == n).cloned();
    let native = rows().into_iter().find(|r| r.kind == f.table && r.fields.contains(&field)).map(|r| row_name(&r));
    let own = fields::of(f.table).find(|x| x.name == field || x.cols.contains(&field)).map(|x| x.name);
    let hit = by_name(field).or_else(|| native.and_then(by_name)).or_else(|| own.and_then(by_name));
    let Some(p) = hit else {
        // a property of the kind this element does not have (a footprint roof has no rise)
        if fields::of(f.table).any(|x| x.name == field && (x.get)(&c.ed.model, c.id).is_err()) {
            return Ok(());
        }
        // the API names the route (a move tool, another value); the panel has the same one
        return routed(f.table, field);
    };
    if !p.editable {
        return routed(f.table, &p.name).map_err(|e| format!("{} listed read-only: {e}", p.name));
    }
    let Some(v) = p.value.clone() else { return Err(format!("{} listed without a value", p.name)) };
    let head = c.ed.model.change_head();
    set(&mut c.ed.model, f.table, c.id, &p.name, &v, &TypeScope::All).map_err(|e| format!("elem_set refuses its own value of {}: {e}", p.name))?;
    if c.ed.model.change_head() != head {
        c.ed.model.undo().map_err(err)?;
    }
    Ok(())
}

fn probe(found: &mut Found, c: &mut Option<Ctx>, f: &Family, key: String, run: impl FnOnce(&mut Ctx) -> Result<(), String>) {
    let cx = c.get_or_insert_with(|| ctx(f.table));
    let head = cx.ed.model.change_head();
    let r = catch_unwind(AssertUnwindSafe(|| run(cx))).unwrap_or_else(|_| Err("panicked".into()));
    // a failed probe may leave its writes: the next starts from a fresh fixture
    if r.is_err() || cx.ed.model.change_head() != head {
        *c = None;
    }
    if let Err(why) = r {
        found.insert(key, why);
    }
}

fn offenders() -> Found {
    let mut found = Found::new();
    for tool in [ddc_ai::catalog::ELEM_DESCRIBE, ddc_ai::catalog::ELEM_SET, ddc_ai::catalog::ELEM_SET_TYPE] {
        if ddc_ai::catalog::find(tool).is_none() {
            found.insert(format!("*.{tool}"), "the tool is not in the AI catalog".into());
        }
    }
    for f in FAMILIES {
        let mut c: Option<Ctx> = None;
        let own: Vec<Row> = rows().into_iter().filter(|r| r.kind == f.table).collect();
        for r in own.iter().filter(|r| !matches!(r.unit, Unit::Type(_))) {
            let r = *r;
            probe(&mut found, &mut c, f, format!("{}.{}", f.table, row_name(&r)), |cx| panel_row(cx, f, &r));
        }
        if let Cap::No(why) = f.set_type {
            for r in own.iter().filter(|r| matches!(r.unit, Unit::Type(_))) {
                // without elem_set_type the AI sets the type column by name, through the panel's pick
                let by_name = fields::of(f.table).find(|x| api::type_row(f.table, x).is_some_and(|t| t.key == r.key));
                let key = format!("{}.type", f.table);
                match by_name {
                    Some(x) => probe(&mut found, &mut c, f, key, |cx| stored(cx, f, x.name)),
                    None => {
                        found.insert(key, format!("the panel picks a type, elem_set_type refuses ({why}), no field goes through the pick"));
                    }
                }
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for (table, field, how) in ELSEWHERE.iter().filter(|e| e.0 == f.table) {
            if !seen.insert(*field) || NOT_A_VALUE.iter().any(|w| how.contains(w)) {
                continue;
            }
            let field = *field;
            probe(&mut found, &mut c, f, format!("{table}.{field}"), |cx| {
                stored(cx, f, field).map_err(|e| format!("{e} (the person edits it: {how})"))
            });
        }
        if f.panel_extra.is_some() {
            let edits: Vec<_> = PANEL_EDITS.iter().filter(|e| e.0 == f.table).collect();
            if edits.is_empty() {
                found.insert(format!("{}.panel_extra", f.table), "the kind's own panel code is not listed in PANEL_EDITS".into());
            }
            for (table, prop, route) in edits {
                let key = format!("{table}.{prop}");
                match route {
                    Ok(()) => probe(&mut found, &mut c, f, key, |cx| stored(cx, f, prop).map_err(|e| format!("{e} (the kind's own panel edits it)"))),
                    Err(why) => {
                        found.insert(key, (*why).into());
                    }
                }
            }
        }
    }
    for (kind, what, tool) in OTHER_KINDS {
        match tool {
            Some(t) if ddc_ai::catalog::find(t).is_some() => {}
            Some(t) => {
                found.insert(format!("{kind}.*"), format!("{t} is not in the AI catalog ({what})"));
            }
            None => {
                found.insert(format!("{kind}.*"), format!("no AI tool edits it ({what})"));
            }
        }
    }
    found
}

fn expected() -> Vec<&'static str> {
    EXPECTED
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.split(" -> ").next().unwrap_or(l).trim())
        .collect()
}

fn text(found: &Found) -> String {
    let mut s = String::from(
        "# Properties a person can edit that the AI cannot reach through the element API or the same setter.\n\
         # Written by crates/app/src/elem/edit_sweep.rs with DDC_BLESS_EDIT_SWEEP=1; may only shrink.\n",
    );
    for (k, v) in found {
        s += &format!("{k} -> {}\n", v.replace('\n', " "));
    }
    s
}

/// Every offender of today is listed, each listed one still fails, and the list only shrinks.
#[test]
fn every_editable_property_is_reachable_by_the_ai_tools() {
    let found = offenders();
    if std::env::var_os("DDC_BLESS_EDIT_SWEEP").is_some() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(EXPECTED_PATH);
        std::fs::write(p, text(&found)).unwrap();
        return;
    }
    let listed = expected();
    let new: Vec<String> =
        found.iter().filter(|(k, _)| !listed.contains(&k.as_str())).map(|(k, v)| format!("{k} -> {v}")).collect();
    let fixed: Vec<&str> = listed.iter().copied().filter(|k| !found.contains_key(*k)).collect();
    assert!(
        new.is_empty() && fixed.is_empty(),
        "{} new offenders (give each an AI route through elem_set):\n{}\n{} listed but reachable now (drop them from {EXPECTED_PATH}): {fixed:?}\nall offenders now:\n{}",
        new.len(),
        new.join("\n"),
        fixed.len(),
        text(&found)
    );
}

#[test]
fn the_expected_list_has_no_duplicates() {
    let l = expected();
    let set: std::collections::BTreeSet<_> = l.iter().collect();
    assert_eq!(set.len(), l.len(), "a line is listed twice in {EXPECTED_PATH}");
}
