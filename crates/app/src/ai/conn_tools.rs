// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Read tools for connections of any material: typed proposals for members, a level or the
//! selection, and the rule findings of placed (or proposed) connections with fix hints.

use super::fmt::{self, Out};
use super::plan::{NewElem, PlanOp};
use super::session::{Core, Done, Handler};
use super::sets::norm_cat;
use super::tools_write::steel_params;
use ddc_ai::CallCx;
use ddc_geom::steel::check::Finding;
use ddc_geom::steel::{ConnKind, Params};
use ddc_model::{SteelConnReport, SteelConnSpec, STEEL_MEMBER_KINDS};
use serde_json::{json, Value as J};

pub const HANDLERS: &[(&str, Handler)] = &[
    ("suggest_connections", suggest_connections),
    ("check_connections", check_connections),
];

/// `column:3`, `beam:7`, `brace:2` as (kind, id).
fn member_ref(c: &Core, s: &str) -> Result<(String, i64), String> {
    let (cat, id) = s
        .split_once(':')
        .ok_or("members are references like column:3")?;
    let cat = cat.trim();
    let cat = norm_cat(cat)
        .or((cat == "brace").then_some("brace"))
        .unwrap_or("");
    if !STEEL_MEMBER_KINDS.contains(&cat) {
        return Err(format!(
            "{}: only columns, beams and braces connect",
            fmt::text(s)
        ));
    }
    if let Some(slot) = id
        .trim()
        .strip_prefix('n')
        .and_then(|n| n.parse::<u32>().ok())
    {
        // the copy already holds what the plan creates
        let id = c.plan.slots.get(&slot).copied().ok_or_else(|| {
            format!("{}: not in this plan; connect_members and this tool take the refs create_elements returned", fmt::text(s))
        })?;
        return Ok((cat.to_string(), id));
    }
    let id = id.trim().parse::<i64>().map_err(|_| {
        format!(
            "{} in {}",
            super::elem_tools::bad_id(id.trim()),
            fmt::text(s)
        )
    })?;
    Ok((cat.to_string(), id))
}

fn members_of(c: &Core, v: &J) -> Result<Option<Vec<(String, i64)>>, String> {
    match v {
        J::Null => Ok(None),
        J::Array(l) => l
            .iter()
            .map(|x| {
                member_ref(
                    c,
                    x.as_str()
                        .ok_or("members must be references like column:3")?,
                )
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        _ => Err("members must be a list".into()),
    }
}

fn refs_text(m: &[(String, i64)]) -> Vec<String> {
    m.iter().map(|(k, id)| format!("{k}:{id}")).collect()
}

/// The members named, else the selected columns, beams and braces when `selection` is true.
fn scope(c: &Core, a: &J) -> Result<Option<Vec<(String, i64)>>, String> {
    if let Some(m) = members_of(c, &a["members"])? {
        return Ok(Some(m));
    }
    if a["selection"].as_bool() == Some(true) {
        let sel: Vec<(String, i64)> = c
            .selection_keys()
            .into_iter()
            .filter(|k| STEEL_MEMBER_KINDS.contains(&k.cat))
            .map(|k| (k.cat.to_string(), k.id))
            .collect();
        if sel.is_empty() {
            return Err("no column, beam or brace is selected".into());
        }
        return Ok(Some(sel));
    }
    Ok(None)
}

fn level_arg(a: &J) -> Result<Option<i64>, String> {
    match &a["level"] {
        J::Null => Ok(None),
        v => v
            .as_i64()
            .map(Some)
            .ok_or_else(|| "level must be a level id".into()),
    }
}

/// Typed connections for members, the selection or a level: topology, family, params, why.
fn suggest_connections(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let only = scope(c, a)?;
    let level = level_arg(a)?;
    let list =
        c.ed.model
            .conn_suggest(only.as_deref(), level)
            .map_err(|e| e.to_string())?;
    let items: Vec<J> = list
        .iter()
        .map(|s| {
            let mut o = json!({
                "topology": s.topo.key(),
                "members": refs_text(&s.members),
                "reason": s.reason,
            });
            match &s.spec {
                Some(sp) => {
                    o["type"] = json!(sp.kind.key());
                    if let Some(why) = sp.kind.cut_not_made() {
                        o["blocked"] = json!(why);
                    }
                    o["params"] = json!(sp.params.text());
                    o["materials"] = json!(sp
                        .params
                        .mat
                        .as_ref()
                        .map(|m| m.iter().map(|x| x.key()).collect::<Vec<_>>()));
                }
                None => o["type"] = J::Null,
            }
            o
        })
        .collect();
    let mut o = Out::new(c.max_chars);
    o.put("total", &json!(items.len()));
    o.list("connections", &items);
    o.put(
        "next",
        &json!("place them with connect_members (members in the order given, type and params); one item is one undo step; check_connections after"),
    );
    Ok(o.finish().into())
}

fn finding_json(f: &Finding, rep: &SteelConnReport) -> J {
    let mark = rep
        .conn
        .as_ref()
        .and_then(|c| c.parts.get(f.part))
        .map(|p| p.mark.clone());
    json!({
        "rule": f.rule.key(),
        "severity": if f.rule.is_error() { "error" } else { "warning" },
        "part": f.part,
        "mark": mark,
        "text": f.text,
        "hint": f.rule.hint(),
    })
}

/// `4`, `steel_conn:4`, or `steel_conn:n3` of the plan (the copy already holds it).
fn conn_id(c: &Core, v: &J) -> Result<i64, String> {
    let form = || {
        "ids are steel_conn ids, steel_conn:ID or the steel_conn:n3 connect_members returned"
            .to_string()
    };
    if let Some(id) = v.as_i64() {
        return Ok(id);
    }
    let s = v.as_str().ok_or_else(form)?;
    let id = s.rsplit(':').next().unwrap_or_default().trim();
    if let Some(slot) = id.strip_prefix('n').and_then(|n| n.parse::<u32>().ok()) {
        // a slot of something else could hold the same row number
        let conn = c.plan.items.iter().any(|it| match &it.op {
            PlanOp::Create { slot0, items, .. } => slot
                .checked_sub(*slot0)
                .and_then(|i| items.get(i as usize))
                .is_some_and(|e| matches!(e, NewElem::SteelConn { .. })),
            _ => false,
        });
        return c
            .plan
            .slots
            .get(&slot)
            .copied()
            .filter(|_| conn)
            .ok_or_else(|| format!("{}: no such connection in this plan", fmt::text(s)));
    }
    id.parse().map_err(|_| form())
}

/// Rule findings of placed connections (ids, a level or all), or of one proposed connection
/// (type, members, params) before it is placed.
fn check_connections(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let mut reports: Vec<(Option<i64>, SteelConnReport)> = vec![];
    if let Some(t) = a["type"].as_str() {
        let kind = ConnKind::parse(t).ok_or_else(|| format!("unknown type {}", fmt::text(t)))?;
        let members = members_of(c, &a["members"])?.ok_or("a proposed connection needs members")?;
        let params = Params::parse(&steel_params(&a["params"])?)?;
        let level = match level_arg(a)? {
            Some(l) => l,
            None => c.ed.levels().first().map(|l| l.0).unwrap_or(0),
        };
        let spec = SteelConnSpec {
            level,
            kind,
            members,
            params,
        };
        reports.push((
            None,
            c.ed.model
                .steel_conn_preview(spec)
                .map_err(|e| e.to_string())?,
        ));
    } else {
        let ids: Option<Vec<i64>> = match &a["ids"] {
            J::Null => None,
            J::Array(l) => Some(l.iter().map(|v| conn_id(c, v)).collect::<Result<_, _>>()?),
            _ => return Err("ids must be a list".into()),
        };
        let level = level_arg(a)?;
        let only = scope(c, a)?;
        for (id, s) in c.ed.model.steel_conns().map_err(|e| e.to_string())? {
            if ids.as_ref().is_some_and(|l| !l.contains(&id))
                || level.is_some_and(|l| l != s.level)
                || only
                    .as_ref()
                    .is_some_and(|o| !s.members.iter().any(|m| o.contains(m)))
            {
                continue;
            }
            reports.push((
                Some(id),
                c.ed.model
                    .steel_conn_report(id)
                    .map_err(|e| e.to_string())?,
            ));
        }
    }
    let mut errors = 0;
    let mut warnings = 0;
    let mut items = vec![];
    for (id, r) in &reports {
        for f in &r.findings {
            if f.rule.is_error() {
                errors += 1;
            } else {
                warnings += 1;
            }
        }
        let mut o = json!({
            "conn": id.map(|i| format!("steel_conn:{i}")),
            "type": r.spec.kind.key(),
            "members": refs_text(&r.spec.members),
            "parts": r.conn.as_ref().map_or(0, |c| c.parts.len()),
            "findings": r.findings.iter().map(|f| finding_json(f, r)).collect::<Vec<_>>(),
        });
        if let Some(e) = &r.error {
            o["error"] = json!(e);
            errors += 1;
        }
        if let Some(cn) = &r.conn {
            if !cn.notes.is_empty() {
                o["notes"] = json!(cn.notes);
            }
        }
        items.push(o);
    }
    let mut o = Out::new(c.max_chars);
    o.put("checked", &json!(reports.len()));
    o.put("errors", &json!(errors));
    o.put("warnings", &json!(warnings));
    o.list("connections", &items);
    o.put(
        "basis",
        &json!("geometric rules only (bolt spacing of NTC 2018 4.2.8.1.1, timber fastener distances of CTE DB SE-M 8.3, preset concrete minimums, clashes); no force check"),
    );
    Ok(o.finish().into())
}
