// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Load cases, loads and combinations -> IFC. Each case is an IfcStructuralLoadCase whose
//! property set holds its rows exactly; each combination an IfcStructuralLoadGroup with its
//! factored cases. The actions are the standard view of the loads for other readers: forces in
//! newtons, lengths of the load derived units in metres whatever the project unit is.
//! IFC2X3 has no load case and other actions: it gets the groups and property sets only.

use std::collections::HashMap;

use ddc_model::{Load, Model};
use serde_json::{json, Value as J};

use super::{adv, list, r, real, reals, s, text, Ctx, NONE};
use crate::ifc::loads_common::{map_target, CASE_SET, COMBO_SET, KINDS, MAP_KEY, VIEW};

/// The force and temperature units the actions are written in; empty without load data.
pub(super) fn units(c: &mut Ctx, model: &Model, len: u32) -> Result<Vec<u32>, String> {
    if !has_loads(model)? && !crate::ifc::foreign::load(model.sql()).iter().any(|u| u.class.starts_with("IFCSTRUCTURAL")) {
        return Ok(vec![]);
    }
    let force = c.s.add("IFCSIUNIT", &[s("*"), s(".FORCEUNIT."), s(NONE), s(".NEWTON.")]);
    let kelvin = c.s.add("IFCSIUNIT", &[s("*"), s(".THERMODYNAMICTEMPERATUREUNIT."), s(NONE), s(".KELVIN.")]);
    let mut out = vec![force, kelvin];
    for (kind, f, l) in [
        (".LINEARFORCEUNIT.", 1, -1),
        (".PLANARFORCEUNIT.", 1, -2),
        (".TORQUEUNIT.", 1, 1),
        (".LINEARMOMENTUNIT.", 1, 0),
    ] {
        let mut els = vec![c.s.add("IFCDERIVEDUNITELEMENT", &[r(force), f.to_string()])];
        if l != 0 {
            els.push(c.s.add("IFCDERIVEDUNITELEMENT", &[r(len), l.to_string()]));
        }
        out.push(c.s.add("IFCDERIVEDUNIT", &[list(&els), s(kind), s(NONE)]));
    }
    Ok(out)
}

fn has_loads(model: &Model) -> Result<bool, String> {
    if !model.has_analysis_input().map_err(|e| format!("loads: {e}"))? {
        return Ok(false);
    }
    let e = |e: ddc_model::Error| format!("loads: {e}");
    Ok(!model.load_cases().map_err(e)?.is_empty() || !model.load_combos().map_err(e)?.is_empty())
}

/// GlobalIds the imported cases and combinations had, by (`case`|`combo`, row).
fn imported(model: &Model) -> HashMap<(String, i64), String> {
    let mut out = HashMap::new();
    let Ok(mut st) = model.sql().prepare("SELECT value FROM calc_settings WHERE key LIKE ?1||'%' ORDER BY key") else {
        return out;
    };
    let rows = st.query_map([MAP_KEY], |r| r.get::<_, String>(0));
    for v in rows.into_iter().flatten().flatten() {
        let Ok(J::Object(m)) = serde_json::from_str::<J>(&v) else { continue };
        for (key, row) in m {
            if let (Some((kind, guid)), Some(row)) = (key.split_once(':'), row.as_i64()) {
                if crate::ifc::step::is_global_id(guid) {
                    out.entry((kind.to_string(), row)).or_insert_with(|| guid.to_string());
                }
            }
        }
    }
    out
}

/// (ActionType, ActionSource) of a load category.
pub(crate) fn action_of(category: &str) -> (&'static str, &'static str) {
    match category {
        "permanent" => (".PERMANENT_G.", ".DEAD_LOAD_G."),
        "snow" => (".VARIABLE_Q.", ".SNOW_S."),
        "wind" => (".VARIABLE_Q.", ".WIND_W."),
        "temperature" => (".VARIABLE_Q.", ".TEMPERATURE_T."),
        "accidental" => (".EXTRAORDINARY_A.", ".NOTDEFINED."),
        "seismic" => (".EXTRAORDINARY_A.", ".EARTHQUAKE_E."),
        _ => (".VARIABLE_Q.", ".LIVE_LOAD_Q."),
    }
}

/// Unit vector of a load direction and whether it is in the member's own axes.
pub(crate) fn vector(dir: &str) -> ([f64; 3], bool) {
    let d = dir.trim();
    let (sign, d) = d.strip_prefix('-').map_or((1.0, d), |d| (-1.0, d));
    let (local, d) = d.strip_prefix('l').map_or((false, d), |d| (true, d));
    let (sign, d) = d.strip_prefix('-').map_or((sign, d), |d| (-sign, d));
    match d {
        "x" => ([sign, 0.0, 0.0], local),
        "y" => ([0.0, sign, 0.0], local),
        "z" => ([0.0, 0.0, sign], local),
        _ => match serde_json::from_str::<[f64; 3]>(dir) {
            Ok(v) => {
                let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                (if n > 0.0 { [v[0] / n, v[1] / n, v[2] / n] } else { [0.0; 3] }, false)
            }
            Err(_) => ([0.0; 3], false),
        },
    }
}

fn pset(c: &mut Ctx, on: u32, kind: &str, id: i64, set: &str, rows: &[(String, J)]) {
    let props: Vec<u32> = rows
        .iter()
        .map(|(n, v)| {
            let v = format!("IFCTEXT({})", text(&v.to_string()));
            c.s.add("IFCPROPERTYSINGLEVALUE", &[text(n), s(NONE), v, s(NONE)])
        })
        .collect();
    let ps = c.rooted("IFCPROPERTYSET", &format!("{kind}-set"), id, set, &[list(&props)]);
    c.rel("IFCRELDEFINESBYPROPERTIES", &format!("{kind}-rel"), id, &[list(&[on]), r(ps)]);
}

/// Cases, loads and combinations; `items` are the analytical entities by stable key.
pub(super) fn write(c: &mut Ctx, model: &Model, items: &HashMap<String, Vec<u32>>) -> Result<(), String> {
    if has_loads(model)? || !items.is_empty() {
        return Ok(());
    }
    let e = |e: ddc_model::Error| format!("loads: {e}");
    let cases = model.load_cases().map_err(e)?;
    let loads = model.loads(None).map_err(e)?;
    let combos = model.load_combos().map_err(e)?;
    let old = imported(model);
    let legacy = adv::legacy();
    let mut ent: HashMap<i64, u32> = HashMap::new();
    let mut unlinked = vec![];
    for case in &cases {
        let (ty, source) = action_of(&case.category);
        let mut rest = vec![s(NONE), s(".LOAD_CASE."), s(ty), s(source), s(NONE), s(NONE)];
        if !legacy {
            rest.push(if case.self_weight { reals(&[0.0, 0.0, -1.0]) } else { s(NONE) });
        }
        let class = if legacy { "IFCSTRUCTURALLOADGROUP" } else { "IFCSTRUCTURALLOADCASE" };
        let group = match old.get(&("case".to_string(), case.id)) {
            Some(g) => c.rooted_as(class, g, &case.name, &rest),
            None => c.rooted(class, "an-case", case.id, &case.name, &rest),
        };
        ent.insert(case.id, group);
        let mut rows = vec![(
            "Case".to_string(),
            json!({"name": case.name, "category": case.category, "self_weight": case.self_weight,
                   "note": case.note, "locked": case.locked, "src": case.src}),
        )];
        let mut actions = vec![];
        for l in loads.iter().filter(|l| l.lcase == case.id) {
            let target = map_target(&l.target, &mut |kind, id| {
                let prod = KINDS.iter().find(|k| k.0 == kind)?.1;
                let row: i64 = id.parse().ok()?;
                let guid = c.prod_guid.get(&(prod.to_string(), row));
                if guid.is_none() {
                    unlinked.push(format!("{kind} {row}"));
                }
                // without an element in the file a bare id would name another one on import
                Some(guid.map_or_else(|| format!("{{local {row}}}"), |g| format!("{{{g}}}")))
            });
            rows.push((
                format!("Load:{}", l.id),
                json!({"id": l.id, "kind": l.kind, "target": target, "frame": l.frame, "dir": l.dir,
                       "value": l.value, "grp": l.grp, "locked": l.locked, "src": l.src, "why": l.why}),
            ));
            if !legacy {
                action(c, l, items, &mut actions);
            }
        }
        pset(c, group, "an-case", case.id, CASE_SET, &rows);
        if !actions.is_empty() {
            c.rel("IFCRELASSIGNSTOGROUP", "an-case-group", case.id, &[list(&actions), s(NONE), r(group)]);
        }
    }
    for combo in &combos {
        let rest = [s(NONE), s(".LOAD_COMBINATION."), s(".NOTDEFINED."), s(".NOTDEFINED."), s(NONE), text(&combo.state)];
        let group = match old.get(&("combo".to_string(), combo.id)) {
            Some(g) => c.rooted_as("IFCSTRUCTURALLOADGROUP", g, &combo.name, &rest),
            None => c.rooted("IFCSTRUCTURALLOADGROUP", "an-combo", combo.id, &combo.name, &rest),
        };
        let mut terms = vec![];
        for (k, (lc, factor)) in combo.terms.iter().enumerate() {
            let (Some(case), Some(&of)) = (cases.iter().find(|x| x.id == *lc), ent.get(lc)) else { continue };
            terms.push(json!([case.name, factor]));
            if !legacy {
                c.rel(
                    "IFCRELASSIGNSTOGROUPBYFACTOR",
                    &format!("an-combo-{}", combo.id),
                    k as i64,
                    &[list(&[of]), s(NONE), r(group), real(*factor)],
                );
            }
        }
        let row = json!({"name": combo.name, "state": combo.state, "generated": combo.generated,
                         "rule": combo.rule, "locked": combo.locked, "src": combo.src, "terms": terms});
        pset(c, group, "an-combo", combo.id, COMBO_SET, &[("Combo".to_string(), row)]);
    }
    let lang = crate::words::model_lang(model, "en");
    if legacy && !loads.is_empty() {
        c.g.warnings.push(crate::words::text(&lang, "io.w.ifcLoadsLegacy"));
    }
    if !unlinked.is_empty() {
        unlinked.sort();
        unlinked.dedup();
        c.g.warnings.push(crate::words::text_with(&lang, "io.w.ifcLoadsUnlinked", &[("list", &unlinked.join(", "))]));
    }
    Ok(())
}

/// The standard action(s) of one load: one per analytical segment of a uniform load on a
/// member, else one; unconnected when its target has no analytical item (filter, empty model).
fn action(c: &mut Ctx, l: &Load, items: &HashMap<String, Vec<u32>>, out: &mut Vec<u32>) {
    let v = |k: &str| l.value.get(k).and_then(J::as_f64);
    let (d, local) = vector(&l.dir);
    let at = |f: f64| reals(&[d[0] * f, d[1] * f, d[2] * f]);
    let force = |c: &mut Ctx, class: &str, f: f64, moments: bool| {
        let xyz = at(f);
        let mut a = vec![s(NONE)];
        a.extend(xyz.trim_matches(|ch| ch == '(' || ch == ')').split(',').map(str::to_string));
        if moments {
            a.extend([s(NONE), s(NONE), s(NONE)]);
        }
        c.s.add(class, &a)
    };
    let keys: Vec<String> = match serde_json::from_str::<J>(&l.target) {
        Ok(J::Array(a)) => a.iter().filter_map(|k| k.as_str().map(str::to_string)).collect(),
        _ => vec![l.target.clone()],
    };
    let ours: Vec<(&String, &Vec<u32>)> = keys.iter().filter_map(|k| items.get(k).map(|v| (k, v))).collect();
    let partial = v("x1").is_some() || v("x2").is_some() || v("q2").is_some_and(|q| Some(q) != v("q1"));
    let surface = l.kind == "area" || (l.kind == "temp" && l.target.contains("p:"));
    let load = match l.kind.as_str() {
        "point" => force(c, "IFCSTRUCTURALLOADSINGLEFORCE", v("f").unwrap_or(0.0), true),
        "line" => {
            let q1 = v("q1").unwrap_or(0.0);
            let a = force(c, "IFCSTRUCTURALLOADLINEARFORCE", q1, true);
            if partial {
                let b = force(c, "IFCSTRUCTURALLOADLINEARFORCE", v("q2").unwrap_or(q1), true);
                let at = match (v("x1"), v("x2")) {
                    (Some(x1), Some(x2)) => format!("(({}),({}))", real(x1), real(x2)),
                    _ => s(NONE),
                };
                c.s.add("IFCSTRUCTURALLOADCONFIGURATION", &[s(NONE), list(&[a, b]), at])
            } else {
                a
            }
        }
        "area" => force(c, "IFCSTRUCTURALLOADPLANARFORCE", v("p").unwrap_or(0.0), false),
        _ => c.s.add("IFCSTRUCTURALLOADTEMPERATURE", &[s(NONE), real(v("dt").unwrap_or(0.0)), s(NONE), s(NONE)]),
    };
    let class = match (l.kind.as_str(), surface) {
        ("point", _) => "IFCSTRUCTURALPOINTACTION",
        (_, true) => "IFCSTRUCTURALSURFACEACTION",
        _ => "IFCSTRUCTURALCURVEACTION",
    };
    let frame = if local { ".LOCAL_COORDS." } else { ".GLOBAL_COORDS." };
    let mut rest = vec![text(VIEW), s(NONE), s(NONE), r(load), s(frame), s(NONE)];
    if class != "IFCSTRUCTURALPOINTACTION" {
        rest.push(s(if l.frame == "projected" { ".PROJECTED_LENGTH." } else { ".TRUE_LENGTH." }));
        rest.push(s(if partial && !surface { ".LINEAR." } else { ".CONST." }));
    }
    let mut targets: Vec<Option<u32>> = vec![];
    for (_, segs) in &ours {
        let n = if l.kind == "point" || partial { 1 } else { segs.len() };
        targets.extend(segs.iter().take(n).map(|&x| Some(x)));
    }
    if targets.is_empty() {
        targets.push(None);
    }
    for (k, on) in targets.into_iter().enumerate() {
        let kind = format!("an-load-{}", l.id);
        let a = c.rooted(class, &kind, k as i64, &format!("Load:{}", l.id), &rest);
        if let Some(on) = on {
            c.rel("IFCRELCONNECTSSTRUCTURALACTIVITY", &format!("an-on-{}", l.id), k as i64, &[r(on), r(a)]);
        }
        out.push(a);
    }
}
