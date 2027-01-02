// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Load cases, loads and combinations -> IFC. Each case is an IfcStructuralLoadCase whose
//! property set holds its rows exactly; each combination an IfcStructuralLoadGroup with its
//! factored cases. The actions are the standard view of the loads for other readers: forces in
//! newtons, lengths of the load derived units in metres whatever the project unit is.
//! IFC2X3 has no load case and other actions: it gets the groups and property sets only.

use std::collections::HashMap;

use ddc_geom::V3;
use ddc_model::{Load, Model};
use serde_json::{json, Value as J};

use super::{adv, list, r, real, reals, s, text, Ctx, NONE};
use crate::ifc::foreign::Unit;
use crate::ifc::loads_common::{map_target, ACTIONS, CASE_SET, COMBO_SET, KINDS, MAP_KEY, VIEW};

/// The analytical entities the actions act on.
#[derive(Default)]
pub(super) struct View {
    /// By stable key; a member has one per segment.
    pub items: HashMap<String, Vec<u32>>,
    /// Ends of each segment of a member, in the order of `items`.
    pub spans: HashMap<String, Vec<(V3, V3)>>,
    /// (representation context, shared placement) of the analysis model.
    pub place: Option<(u32, u32)>,
}

/// What the file cannot say of the source entities kept from another program's loads.
pub(super) fn kept_loads(c: &mut Ctx, model: &Model) {
    let units = &crate::ifc::foreign::load(model.sql());
    let name = |u: &Unit| {
        let n = u.args.first().map_or("", |n| n.trim_matches('\''));
        if n.is_empty() || n == NONE { u.key.clone() } else { n.to_string() }
    };
    let attached = |u: &Unit| {
        let tok = format!("#G{}", u.key);
        // and the element it was on must still be in the file
        let here = |g: &str| c.prod_guid.values().any(|x| x == g) || units.iter().any(|e| e.entity && e.key == g);
        units.iter().any(|r| {
            r.class == "IFCRELCONNECTSSTRUCTURALACTIVITY"
                && r.args.get(3) == Some(&tok)
                && r.args.get(2).and_then(|a| a.strip_prefix("#G")).is_some_and(here)
        })
    };
    let actions = units.iter().filter(|u| u.entity && ACTIONS.contains(&u.class.as_str()));
    let (key, list): (&str, Vec<String>) = if adv::legacy() {
        ("io.w.ifcKeptNot2x3", actions.map(name).collect())
    } else {
        ("io.w.ifcKeptUnattached", actions.filter(|u| !attached(u)).map(name).collect())
    };
    if !list.is_empty() {
        let lang = crate::words::model_lang(model, "en");
        c.g.warnings.push(crate::words::text_with(&lang, key, &[("list", &list.join(", "))]));
    }
}

/// The force and temperature units the actions are written in; empty without load data.
pub(super) fn units(c: &mut Ctx, model: &Model, len: u32) -> Result<Vec<u32>, String> {
    let kept = crate::ifc::foreign::load(model.sql());
    let springs = has_springs(model)?;
    if !springs && !has_loads(model)? && !kept.iter().any(|u| crate::ifc::foreign::is_structural(&u.class)) {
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
        // the fourth is IFC4X3's Name, cut again for IFC4
        out.push(c.s.add("IFCDERIVEDUNIT", &[list(&els), s(kind), s(NONE), s(NONE)]));
    }
    if springs {
        // support stiffness: N/m and N m/rad
        let radian = c.s.add("IFCSIUNIT", &[s("*"), s(".PLANEANGLEUNIT."), s(NONE), s(".RADIAN.")]);
        for (kind, parts) in [
            (".LINEARSTIFFNESSUNIT.", vec![(force, 1), (len, -1)]),
            (".ROTATIONALSTIFFNESSUNIT.", vec![(force, 1), (len, 1), (radian, -1)]),
        ] {
            let els: Vec<u32> = parts.into_iter().map(|(u, n)| c.s.add("IFCDERIVEDUNITELEMENT", &[r(u), n.to_string()])).collect();
            out.push(c.s.add("IFCDERIVEDUNIT", &[list(&els), s(kind), s(NONE), s(NONE)]));
        }
    }
    Ok(out)
}

/// A support of the analytical model that will be exported stands on springs.
fn has_springs(model: &Model) -> Result<bool, String> {
    let e = |e: ddc_model::Error| format!("loads: {e}");
    if !model.has_analysis_input().map_err(e)? {
        return Ok(false);
    }
    Ok(model.analytical().map_err(e)?.supports.iter().any(|s| s.springs.iter().any(|k| *k > 0.0)))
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

/// Cases, loads and combinations; returns their load groups.
pub(super) fn write(c: &mut Ctx, model: &Model, view: &View) -> Result<Vec<u32>, String> {
    if !has_loads(model)? {
        return Ok(vec![]);
    }
    let e = |e: ddc_model::Error| format!("loads: {e}");
    let cases = model.load_cases().map_err(e)?;
    let loads = model.loads(None).map_err(e)?;
    let combos = model.load_combos().map_err(e)?;
    let old = imported(model);
    let origin = super::post::project_salt(model);
    let mut groups = vec![];
    let mut loose = vec![];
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
        groups.push(group);
        let mut rows = vec![(
            "Case".to_string(),
            json!({"id": case.id, "name": case.name, "category": case.category, "self_weight": case.self_weight,
                   "note": case.note, "locked": case.locked, "src": case.src}),
        ), ("Origin".to_string(), json!(origin))];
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
                       "value": l.value, "grp": l.grp, "locked": l.locked, "src": l.src, "why": l.why, "was": l.target}),
            ));
            if !legacy {
                action(c, l, view, &mut actions, &mut loose);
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
        groups.push(group);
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
        let row = json!({"id": combo.id, "name": combo.name, "state": combo.state, "generated": combo.generated,
                         "rule": combo.rule, "locked": combo.locked, "src": combo.src, "terms": terms});
        let rows = [("Combo".to_string(), row), ("Origin".to_string(), json!(origin))];
        pset(c, group, "an-combo", combo.id, COMBO_SET, &rows);
    }
    let lang = crate::words::model_lang(model, "en");
    if legacy && !loads.is_empty() {
        let all: Vec<String> = loads.iter().map(|l| format!("{} ({})", l.id, l.target)).collect();
        c.g.warnings.push(crate::words::text_with(&lang, "io.w.ifcLoadsLegacy", &[("list", &all.join(", "))]));
    }
    if !unlinked.is_empty() {
        unlinked.sort();
        unlinked.dedup();
        c.g.warnings.push(crate::words::text_with(&lang, "io.w.ifcLoadsUnlinked", &[("list", &unlinked.join(", "))]));
    }
    if !loose.is_empty() {
        c.g.warnings.push(crate::words::text_with(&lang, "io.w.ifcLoadsUnconnected", &[("list", &loose.join(", "))]));
    }
    Ok(groups)
}

/// The standard action(s) of one load: per analytical segment it covers, a point load placed at
/// its station. A target the view cannot carry goes to `loose`; the rows stay exact either way.
fn action(c: &mut Ctx, l: &Load, view: &View, out: &mut Vec<u32>, loose: &mut Vec<String>) {
    let v = |k: &str| l.value.get(k).and_then(J::as_f64);
    let (d, axes) = vector(&l.dir);
    let local = axes || l.frame == "local";
    let keys: Vec<String> = match serde_json::from_str::<J>(&l.target) {
        Ok(J::Array(a)) => a.iter().filter_map(|k| k.as_str().map(str::to_string)).collect(),
        _ => vec![l.target.clone()],
    };
    let mut n = 0i64;
    for key in &keys {
        // `m:<kind>:<id>@x`: the station of a point load
        let (base, station) = match key.split_once('@') {
            Some((m, x)) if key.starts_with("m:") => (m, ddc_model::parse_invariant(x)),
            _ => (key.as_str(), None),
        };
        let items = view.items.get(base);
        let spans = view.spans.get(base);
        let total: Option<f64> = spans.map(|s| s.iter().map(|(p, q)| (*q - *p).len()).sum());
        if items.is_none() {
            loose.push(format!("{} ({key})", l.id));
        }
        let surface = l.kind == "area" || (l.kind == "temp" && base.starts_with("p:"));
        match l.kind.as_str() {
            "point" => {
                let f = v("f").unwrap_or(0.0);
                let load = force(c, "IFCSTRUCTURALLOADSINGLEFORCE", d, f, true);
                let mut on = items.and_then(|i| i.first().copied());
                let mut shape = None;
                if let (Some(spans), Some(items), Some(place)) = (spans, items, view.place) {
                    let mut x = station.or(v("x")).unwrap_or(0.0).max(0.0);
                    for (k, (p, q)) in spans.iter().enumerate() {
                        let len = (*q - *p).len();
                        if x <= len || k + 1 == spans.len() {
                            on = items.get(k).copied();
                            shape = Some((place, *p + (*q - *p) * (x.min(len) / len)));
                            break;
                        }
                        x -= len;
                    }
                }
                emit(c, l, "IFCSTRUCTURALPOINTACTION", load, local, None, shape, on, &mut n, out);
            }
            "line" => {
                let q1 = v("q1").unwrap_or(0.0);
                let q2 = v("q2").unwrap_or(q1);
                let ranged = v("x1").is_some() || v("x2").is_some() || q1 != q2;
                // the range the calculation takes: held within the member
                let x1 = Some(v("x1").unwrap_or(0.0).max(0.0));
                let x2 = match (v("x2"), total) {
                    (Some(b), Some(t)) => Some(b.min(t)),
                    (b, t) => b.or(t),
                };
                let at = |x: f64| match (x1, x2) {
                    (Some(a), Some(b)) if b > a => q1 + (q2 - q1) * (x - a) / (b - a),
                    _ => q1,
                };
                // (segment, station of its start, its length)
                let segs: Vec<(usize, f64, f64)> = spans.map_or(vec![], |s| {
                    let mut s0 = 0.0;
                    s.iter()
                        .enumerate()
                        .map(|(k, (p, q))| {
                            let len = (*q - *p).len();
                            s0 += len;
                            (k, s0 - len, len)
                        })
                        .collect()
                });
                if let (Some(a), Some(b), false) = (x1, x2, segs.is_empty()) {
                    if b - a <= 1e-9 {
                        loose.push(format!("{} ({key})", l.id));
                    }
                    for (k, s0, len) in segs {
                        let (lo, hi) = (a.max(s0), b.min(s0 + len));
                        if hi - lo <= 1e-9 {
                            continue;
                        }
                        let whole = !ranged || (q1 == q2 && lo <= s0 + 1e-9 && hi >= s0 + len - 1e-9);
                        let load = linear(c, d, at(lo), at(hi), (!whole).then_some((lo - s0, hi - s0)));
                        let on = items.and_then(|i| i.get(k).copied());
                        let shape = if whole { ".CONST." } else { ".LINEAR." };
                        emit(c, l, "IFCSTRUCTURALCURVEACTION", load, local, Some(shape), None, on, &mut n, out);
                    }
                } else {
                    // a wall or no analytical item: the range is written only when both ends are given
                    let range = v("x1").zip(v("x2"));
                    if ranged && range.is_none() {
                        loose.push(format!("{} ({key})", l.id));
                    }
                    let load = linear(c, d, q1, q2, range);
                    let on = items.and_then(|i| i.first().copied());
                    let shape = if ranged { ".LINEAR." } else { ".CONST." };
                    emit(c, l, "IFCSTRUCTURALCURVEACTION", load, local, Some(shape), None, on, &mut n, out);
                }
            }
            _ => {
                let load = if l.kind == "area" {
                    force(c, "IFCSTRUCTURALLOADPLANARFORCE", d, v("p").unwrap_or(0.0), false)
                } else {
                    c.s.add("IFCSTRUCTURALLOADTEMPERATURE", &[s(NONE), real(v("dt").unwrap_or(0.0)), s(NONE), s(NONE)])
                };
                let class = if surface { "IFCSTRUCTURALSURFACEACTION" } else { "IFCSTRUCTURALCURVEACTION" };
                let on: Vec<Option<u32>> = items.map_or(vec![None], |i| i.iter().map(|&x| Some(x)).collect());
                for on in on {
                    emit(c, l, class, load, local, Some(".CONST."), None, on, &mut n, out);
                }
            }
        }
    }
}

fn force(c: &mut Ctx, class: &str, d: [f64; 3], f: f64, moments: bool) -> u32 {
    let mut a = vec![s(NONE), real(d[0] * f), real(d[1] * f), real(d[2] * f)];
    if moments {
        a.extend([s(NONE), s(NONE), s(NONE)]);
    }
    c.s.add(class, &a)
}

/// A line load; with `range` its two intensities at those stations of the member.
fn linear(c: &mut Ctx, d: [f64; 3], q1: f64, q2: f64, range: Option<(f64, f64)>) -> u32 {
    let a = force(c, "IFCSTRUCTURALLOADLINEARFORCE", d, q1, true);
    if range.is_none() && q1 == q2 {
        return a;
    }
    let b = force(c, "IFCSTRUCTURALLOADLINEARFORCE", d, q2, true);
    let at = range.map_or(s(NONE), |(x1, x2)| format!("(({}),({}))", real(x1), real(x2)));
    c.s.add("IFCSTRUCTURALLOADCONFIGURATION", &[s(NONE), list(&[a, b]), at])
}

#[allow(clippy::too_many_arguments)]
fn emit(
    c: &mut Ctx,
    l: &Load,
    class: &str,
    load: u32,
    local: bool,
    distribution: Option<&str>,
    point: Option<((u32, u32), V3)>,
    on: Option<u32>,
    n: &mut i64,
    out: &mut Vec<u32>,
) {
    let (mut place, mut shape) = (s(NONE), s(NONE));
    if let Some(((context, shared), p)) = point {
        let pt = c.point3(p.x, p.y, p.z);
        let vertex = c.s.add("IFCVERTEXPOINT", &[r(pt)]);
        let ax = c.axis3(c.origin, None);
        place = r(c.placement(Some(shared), ax));
        shape = r(super::rebar::topo(c, context, "Vertex", vertex));
    }
    let frame = if local { ".LOCAL_COORDS." } else { ".GLOBAL_COORDS." };
    let mut rest = vec![text(VIEW), place, shape, r(load), s(frame), s(NONE)];
    if let Some(d) = distribution {
        rest.push(s(if l.frame == "projected" { ".PROJECTED_LENGTH." } else { ".TRUE_LENGTH." }));
        rest.push(s(d));
    }
    let a = c.rooted(class, &format!("an-load-{}", l.id), *n, &format!("Load:{}", l.id), &rest);
    if let Some(on) = on {
        c.rel("IFCRELCONNECTSSTRUCTURALACTIVITY", &format!("an-on-{}", l.id), *n, &[r(on), r(a)]);
    }
    *n += 1;
    out.push(a);
}
