// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One sweep over every property a person can edit, for every element kind: the AI must reach it
//! through `elem_describe` / `elem_set` / `elem_set_type`, and through the same setter as the panel
//! (`api::set` runs the panel row's or the field's own setter). Properties are the panel rows
//! (`geom_props::rows`), the stored values the panel edits elsewhere (`ELSEWHERE`), custom panel
//! code (`panel_extra`, declared in `PANEL_EDITS`), type pickers, and the kinds outside `FAMILIES` listed in `OTHER_KINDS`.
//! Offenders are listed all at once; there are none, and a new one fails.

use super::matrix::{ctx, Ctx};
use super::{api, fields, Cap, Family, FAMILIES};
use crate::geom_props::{rows, Row, Unit, ELSEWHERE};
use ddc_model::{ParamRow, TypeScope};
use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Edited by hand elsewhere but not a value of the element: it follows another element, is
/// resolved by the model, or only exists while placing.
const NOT_A_VALUE: [&str; 6] =
    ["follows", "resolved automatically", "quantity only", "chosen when placed", "points are absolute", "category, not a size"];

/// Editable things outside `FAMILIES`: (kind, what the person edits, the catalog tool that does it).
const OTHER_KINDS: &[(&str, &str, Option<&str>)] = &[
    ("level", "name, elevation", Some("edit_level")),
    ("grid_lines", "spacing, names", Some("create_grids")),
];

/// What the windows of materials, sheets and views edit, read from their code: each is set with
/// `elem_set` on `material:ID`, `sheet:ID`, `viewport:ID`, `plan_view:LEVEL`, `section_view:ID`
/// or `view_3d:0`, through the same model call as the window.
const DOC_EDITS: &[(&str, &[&str])] = &[
    ("material", &["name", "color", "hatch", "density", "conductivity", "specific_heat", "calc_values", "note", "roughness", "metallic", "opacity", "ior", "texture", "texture_size", "normal_map", "rough_map", "tone_map", "tone_size"]),
    ("sheet", &["number", "name", "paper", "landscape", "standard", "title_block"]),
    ("viewport", &["scale", "center", "crop", "title", "detail"]),
    ("plan_view", &["detail", "graphics", "phase", "range"]),
    ("section_view", &["detail", "graphics", "phase"]),
    ("view_3d", &["detail", "graphics", "phase", "render"]),
];

/// One of each: a material, a sheet with a viewport of the plan, a section; ids by table.
fn doc_fixture() -> (ddc_model::Model, Vec<(&'static str, i64)>) {
    let mut m = ddc_model::Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    let material = m.add_material(&ddc_model::material_defaults("Sweep concrete")).unwrap();
    let sheet = m.add_sheet(&ddc_model::SheetDef::new("A-1", "Plan")).unwrap();
    let viewport = m
        .add_viewport(&ddc_model::ViewportDef {
            sheet,
            view: ddc_model::ViewRef::Plan { level, cut: 1.2 },
            scale: 100.0,
            center: (200.0, 150.0),
            crop: None,
            title: "Plan".into(),
        })
        .unwrap();
    let section = m
        .add_view_def(&ddc_model::SectionSpec {
            kind: ddc_model::ViewKind::Section,
            name: "S".into(),
            a: (0.0, -1.0),
            b: (10.0, -1.0),
            depth: 5.0,
            far_clip: false,
            steps: vec![],
        })
        .unwrap();
    let ids = [("material", material), ("sheet", sheet), ("viewport", viewport), ("plan_view", level), ("section_view", section), ("view_3d", 0)];
    (m, ids.to_vec())
}

/// A window value through the element tools: listed, editable, set with its own value; a value
/// this one lacks (a texture size without a texture) is skipped.
fn doc_prop(m: &mut ddc_model::Model, table: &str, id: i64, prop: &str) -> Result<(), String> {
    let f = super::doc_family(table).ok_or("elem_describe does not take the kind")?;
    let Cap::Yes(get) = f.params else { return Err("no elem_describe list for the kind".into()) };
    let Cap::Yes(set) = f.set_param else { return Err("no elem_set for the kind".into()) };
    let listed = get(m, table, id).map_err(err)?;
    let Some(p) = listed.iter().find(|p| p.name == prop) else {
        if fields::of(table).any(|x| x.name == prop && (x.get)(m, id).is_err()) {
            return Ok(());
        }
        return Err("not in elem_describe".into());
    };
    let v = p.value.clone().filter(|_| p.editable).ok_or("listed read-only or without a value")?;
    let head = m.change_head();
    set(m, table, id, prop, &v, &TypeScope::All).map_err(|e| format!("elem_set refuses its own value: {e}"))?;
    if m.change_head() != head {
        m.undo().map_err(err)?;
    }
    Ok(())
}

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
    ("comp", "joints", Ok(())),
    ("mass", "history", Ok(())),
    ("mass", "params", Ok(())),
    ("mass", "features", Ok(())),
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
        Unit::Flag => {
            let v = 1.0 - cur;
            (v, (v >= 0.5).to_string())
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
    // the panel shows only the rows whose getter succeeds: an error is a row this element lacks
    let Ok(cur) = (r.get)(&c.ed.model, c.id) else {
        // the skip is only for a row the element truly lacks: describe must not list it either
        if list(c, f)?.iter().any(|p| p.name == name) {
            return Err("listed by elem_describe, but the panel getter has no value".into());
        }
        return Ok(());
    };
    CHECKED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if !list(c, f)?.iter().any(|p| p.name == name && p.editable) {
        return Err("not listed as editable by elem_describe".into());
    }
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

/// Probes started and panel rows really checked (not skipped), printed by the sweep.
static PROBES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static CHECKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn probe(found: &mut Found, c: &mut Option<Ctx>, f: &Family, key: String, run: impl FnOnce(&mut Ctx) -> Result<(), String>) {
    PROBES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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

/// The fixture with a mesh on the slab as the probed set (its layout has a spacing).
fn spaced_rebar_ctx() -> Ctx {
    use ddc_model::{RebarFaces, RebarLayout, RebarSetSpec};
    let mut c = ctx("rebar_set");
    let m = &mut c.ed.model;
    let slab: i64 = m.sql().query_row("SELECT min(id) FROM slab", [], |r| r.get(0)).unwrap();
    let rtype = m.rebar_types().unwrap()[0].id;
    let layout = RebarLayout::Area { faces: RebarFaces::Both, angle: 0.0, spacing: 0.2, minor_type: rtype, minor_spacing: 0.2 };
    let set = RebarSetSpec { host_kind: "slab".into(), host: slab, rtype, layout, mark: None };
    c.id = m.add_rebar_sets(&[set]).unwrap()[0];
    c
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
        if f.table == "rebar_set" {
            // counted bars have no spacing: its rows are probed on a spacing-driven mesh as well
            let mut spaced = Some(spaced_rebar_ctx());
            for r in own.iter().filter(|r| row_name(r).contains("spacing")) {
                probe(&mut found, &mut spaced, f, format!("{}.{} (mesh)", f.table, row_name(r)), |cx| panel_row(cx, f, r));
            }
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
    let (mut m, ids) = doc_fixture();
    for (table, props) in DOC_EDITS {
        let id = ids.iter().find(|x| x.0 == *table).map_or(0, |x| x.1);
        for prop in *props {
            let r = catch_unwind(AssertUnwindSafe(|| doc_prop(&mut m, table, id, prop))).unwrap_or_else(|_| Err("panicked".into()));
            if let Err(why) = r {
                found.insert(format!("{table}.{prop}"), why);
                m = doc_fixture().0;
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

/// Every property a person can edit has an AI route; a new one without fails here, all at once.
#[test]
fn every_editable_property_is_reachable_by_the_ai_tools() {
    let found = offenders();
    eprintln!(
        "SWEEP_COUNT probes={} checked={}",
        PROBES.load(std::sync::atomic::Ordering::Relaxed),
        CHECKED.load(std::sync::atomic::Ordering::Relaxed)
    );
    let list: Vec<String> = found.iter().map(|(k, v)| format!("{k} -> {}", v.replace('\n', " "))).collect();
    assert!(
        list.is_empty(),
        "{} properties a person can edit have no AI route (give each one through elem_set, by the panel's own setter):\n{}",
        list.len(),
        list.join("\n")
    );
}
