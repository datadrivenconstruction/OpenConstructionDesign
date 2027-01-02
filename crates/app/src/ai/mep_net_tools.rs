// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Networks in the universal element tools: `elem_describe` reads a system as the MEP browser
//! shows it (`mep_system:3`, `mep_system:all`), `elem_set` sizes a whole one, `create_elements`
//! makes one.

use super::fmt::{self, Out};
use super::mep_tools::kind_of;
use super::modify_cmds::add_op;
use super::modify_plan::ToolAct;
use super::plan::PlanOp;
use super::session::{Core, Done};
use ddc_ai::CallCx;
use ddc_model::{MepIssue, MepLimit, MepSystemCheck, Model, SystemKind};
use ddc_ui::Catalog;
use serde_json::{json, Value as J};

/// The word of a system in references and as a `create_elements` category.
pub(super) const WORD: &str = "mep_system";
const SIZE_SPEED: &str = "size_speed";
const SIZE_FRICTION: &str = "size_friction";
const MAX_SYSTEMS: usize = ddc_ai::limits::MEP_SYSTEMS.us();

/// Which system a reference names: one, or every one.
#[derive(Clone, Copy)]
pub(super) enum Which {
    All,
    One(i64),
}

/// The system of a `ref`; None: the reference is of another kind.
pub(super) fn system_of(a: &J) -> Option<Result<Which, String>> {
    let (word, n) = a["ref"].as_str()?.trim().split_once(':')?;
    (word.trim() == WORD).then(|| match n.trim() {
        "all" => Ok(Which::All),
        n => n.parse().map(Which::One).map_err(|_| format!("bad id: {}; give mep_system:3 or mep_system:all", fmt::text(n))),
    })
}

fn system_list(m: &Model) -> Result<String, String> {
    let all = m.mep_systems().map_err(|e| e.to_string())?;
    let names: Vec<String> = all.iter().map(|s| format!("{WORD}:{} {}", s.id, fmt::text(&s.name))).collect();
    Ok(if names.is_empty() {
        format!("the project has none; create_elements cat {WORD} makes one")
    } else {
        ddc_ai::contract::words(&names)
    })
}

fn check_of(m: &Model, id: i64) -> Result<MepSystemCheck, String> {
    let known = m.mep_systems().map_err(|e| e.to_string())?.iter().any(|s| s.id == id);
    if !known {
        return Err(format!("no system {id}; systems: {}", system_list(m)?));
    }
    m.mep_check(id).map_err(|e| e.to_string())
}

fn flow_unit(c: &MepSystemCheck) -> &'static str {
    match c.unit_key() {
        "mep.unit.air" => "m3/h",
        "mep.unit.power" => "W",
        _ => "l/s",
    }
}

fn issue_json(cat: &Catalog, i: &MepIssue) -> J {
    let args = i.args();
    let refs: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let mut v = json!({
        "code": i.key().trim_start_matches("mep.issue."),
        "severity": if i.is_error() { "error" } else { "remark" },
        "text": cat.tf(i.key(), &refs),
    });
    if let Some(r) = i.run() {
        v["run"] = json!(format!("mep:{r}"));
    }
    if let Some(c) = i.comp() {
        v["comp"] = json!(format!("comp:{c}"));
    }
    v
}

fn worst_speed(c: &MepSystemCheck) -> Option<f64> {
    c.runs.iter().filter_map(|r| r.speed).max_by(f64::total_cmp)
}

/// `elem_describe` of a system: findings (errors first), runs (fastest first), devices with no
/// run or no flow, and the parameters `elem_set` takes.
pub(super) fn describe(c: &mut Core, w: Which, cx: &CallCx<'_>) -> Result<Done, String> {
    let m = &c.ed.model;
    let mut o = Out::new(c.max_chars);
    let Which::One(id) = w else {
        let all = m.mep_check_all().map_err(|e| e.to_string())?;
        let list: Vec<J> = all
            .iter()
            .map(|s| {
                json!({
                    "ref": format!("{WORD}:{}", s.system),
                    "name": fmt::text(&s.name),
                    "kind": s.kind.name(),
                    "runs": s.runs.len(),
                    "parts": s.parts,
                    "total_flow": fmt::num(s.total),
                    "flow_unit": flow_unit(s),
                    "worst_speed_m_s": worst_speed(s).map(fmt::num),
                    "errors": s.errors(),
                    "remarks": s.issues.len() - s.errors(),
                })
            })
            .collect();
        o.list("systems", &list);
        return Ok(o.finish().into());
    };
    let s = check_of(m, id)?;
    let cat = Catalog::new(ddc_ui::Lang::from_code(cx.lang));
    o.put("ref", &json!(format!("{WORD}:{id}")));
    o.put("name", &json!(fmt::text(&s.name)));
    o.put("kind", &json!(s.kind.name()));
    o.put("total_flow", &fmt::num(s.total));
    o.put("flow_unit", &json!(flow_unit(&s)));
    o.put("length_m", &fmt::num(s.length));
    o.put("parts", &json!(s.parts));
    o.put("worst_speed_m_s", &json!(worst_speed(&s).map(fmt::num)));
    o.put("params", &json!(params(s.kind)));
    let mut issues: Vec<&MepIssue> = s.issues.iter().collect();
    issues.sort_by_key(|i| !i.is_error());
    let findings: Vec<J> = issues.into_iter().map(|i| issue_json(&cat, i)).collect();
    let third = o.left() / 3;
    o.list_capped("findings", &findings, third);
    let mut runs: Vec<_> = s.runs.iter().collect();
    runs.sort_by(|a, b| b.speed.unwrap_or(0.0).total_cmp(&a.speed.unwrap_or(0.0)).then(a.run.cmp(&b.run)));
    let runs: Vec<J> = runs
        .into_iter()
        .map(|r| {
            json!({
                "ref": format!("mep:{}", r.run),
                "size": r.size,
                "length_m": fmt::num(r.length),
                "flow": fmt::num(r.flow),
                "speed_m_s": r.speed.map(fmt::num),
            })
        })
        .collect();
    o.list_capped("runs", &runs, third);
    // a vessel drain with no design flow given is nothing to mend
    let quiet = s.issues.contains(&MepIssue::NoDesignFlow);
    let loose: Vec<J> = s
        .devices
        .iter()
        .filter(|d| !d.connected || (!quiet && !d.source && d.flow <= 0.0))
        .map(|d| {
            json!({
                "ref": format!("comp:{}", d.comp),
                "connector": fmt::text(&d.connector),
                "flow": fmt::num(d.flow),
                "connected": d.connected,
            })
        })
        .collect();
    o.list("devices_to_mend", &loose);
    Ok(o.finish().into())
}

/// What one run carries, for `elem_describe` of the run; None when its system cannot be read.
pub(super) fn run_facts(m: &Model, run: i64, lang: &str) -> Option<J> {
    let sys = m.mep_run(run).ok()?.system;
    let s = m.mep_check(sys).ok()?;
    let r = s.runs.iter().find(|r| r.run == run)?;
    let cat = Catalog::new(ddc_ui::Lang::from_code(lang));
    let findings: Vec<J> = s.issues.iter().filter(|i| i.run() == Some(run)).map(|i| issue_json(&cat, i)).collect();
    Some(json!({
        "system": format!("{WORD}:{sys}"),
        "flow": fmt::num(r.flow),
        "flow_unit": flow_unit(&s),
        "speed_m_s": r.speed.map(fmt::num),
        "findings": findings,
        "joints": joints(m, run),
    }))
}

/// What the run is joined to from its start to its end, points in metres.
fn joints(m: &Model, run: i64) -> Vec<J> {
    let at = |a: ddc_model::JointAt| match a {
        ddc_model::JointAt::Start => "start",
        ddc_model::JointAt::Branch => "branch",
        ddc_model::JointAt::End => "end",
    };
    let one = |j: ddc_model::RunJoint| {
        let mut to: Vec<String> = j.runs.iter().map(|r| format!("mep:{r}")).collect();
        to.extend(j.port.iter().map(|(comp, name)| format!("comp:{comp} {}", fmt::text(name))));
        let state = if j.open() { "open" } else if j.capped { "capped" } else { "joined" };
        json!({"at": at(j.at), "point_m": [fmt::num(j.point.0), fmt::num(j.point.1), fmt::num(j.point.2)], "state": state, "to": to})
    };
    m.mep_run_joints(run).unwrap_or_default().into_iter().map(one).collect()
}

/// Each run as stored, to tell which ones an edit of another run changed.
pub(super) type RunRows = std::collections::BTreeMap<i64, String>;

pub(super) fn run_rows(m: &Model) -> RunRows {
    let one = |id: i64| Some((id, format!("{:?}", m.mep_run(id).ok()?)));
    m.mep_runs(None).unwrap_or_default().into_iter().filter_map(one).collect()
}

/// The other runs that changed since `before`, all counted, the first 20 named.
pub(super) fn runs_changed_too(m: &Model, before: &RunRows, edited: i64) -> Option<String> {
    let now = run_rows(m);
    let ids: Vec<i64> = before.iter().filter(|(id, r)| **id != edited && now.get(*id) != Some(*r)).map(|x| *x.0).collect();
    let names: Vec<String> = ids.iter().take(20).map(|id| format!("mep:{id}")).collect();
    let more = ids.len().saturating_sub(names.len());
    let tail = if more > 0 { format!(", and {more} more") } else { String::new() };
    (!ids.is_empty()).then(|| format!("{} connected runs changed too: {}{tail}", ids.len(), names.join(", ")))
}

fn params(k: SystemKind) -> Vec<J> {
    let one = |name: &str, unit: &str, what: &str| json!({"name": name, "unit": unit, "editable": true, "what": what});
    let speed = one(SIZE_SPEED, "m/s", "sizes every run of the network to at most this speed");
    match k {
        SystemKind::SupplyAir | SystemKind::ReturnAir | SystemKind::ExhaustAir => {
            vec![speed, one(SIZE_FRICTION, "Pa/m", "sizes every duct of the network to at most this friction")]
        }
        SystemKind::ColdWater | SystemKind::HotWater | SystemKind::Heating | SystemKind::ChilledWater => vec![speed],
        _ => vec![],
    }
}

/// `elem_set` on a system: one parameter sizes the whole network as one plan item.
pub(super) fn set(c: &mut Core, a: &J, w: Which, cx: &CallCx<'_>) -> Result<Done, String> {
    let Which::One(system) = w else {
        return Err("give one system such as mep_system:3".into());
    };
    let s = check_of(&c.ed.model, system)?;
    let name = a["name"].as_str().ok_or("name must be text")?.trim();
    let text = a["value"].as_str().ok_or("value must be text")?.trim();
    let have: Vec<String> = params(s.kind).iter().filter_map(|p| p["name"].as_str().map(str::to_string)).collect();
    if !have.iter().any(|h| h == name) {
        let have = if have.is_empty() { "nothing".to_string() } else { ddc_ai::contract::words(&have) };
        return Err(format!("a {} system has no parameter {}; it takes {have}", s.kind.name(), fmt::text(name)));
    }
    let v: f64 = text.parse().map_err(|_| format!("value must be a number, not {}", fmt::text(text)))?;
    let limit = if name == SIZE_SPEED { MepLimit::Speed(v) } else { MepLimit::Friction(v) };
    c.ed.model.mep_plan_sizes(system, limit).map_err(|e| e.to_string())?;
    add_op(c, a, cx, PlanOp::Tool(ToolAct::SizeSystem { system, limit }))
}

/// `create_elements` with cat `mep_system`: items {name, kind}, one plan item.
pub(super) fn create(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let list = a["items"].as_array().filter(|l| !l.is_empty()).ok_or("items must be a list of {name, kind}")?;
    if list.len() > MAX_SYSTEMS {
        return Err(format!("at most {MAX_SYSTEMS} systems per call"));
    }
    let same = |a: &str, b: &str| ddc_ai::names::same(a, b);
    let there = c.ed.model.mep_systems().map_err(|e| e.to_string())?;
    let mut new: Vec<(String, SystemKind)> = vec![];
    for (i, o) in list.iter().enumerate() {
        let name = fmt::text(o["name"].as_str().unwrap_or_default().trim());
        if name.is_empty() {
            return Err(format!("items[{i}].name: a system needs a name"));
        }
        let kind = o["kind"].as_str().ok_or_else(|| format!("items[{i}].kind must be text such as supply_air"))?;
        let kind = kind_of(kind).map_err(|e| format!("items[{i}].kind: {e}"))?;
        if let Some(s) = there.iter().find(|s| same(&s.name, &name)) {
            return Err(format!("items[{i}].name: {name} is there already: {WORD}:{}", s.id));
        }
        if new.iter().any(|n| same(&n.0, &name)) {
            return Err(format!("items[{i}].name: {name} is twice in the list"));
        }
        new.push((name, kind));
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::AddSystems(new)))
}

/// Fields of the `mep_system` category, for `describe_category`.
pub(super) fn fields() -> J {
    json!({
        "create": ["name (not used yet)", "kind cold|hot|waste|heating|chilled_water|sprinkler|medical_gas|supply_air|return_air|exhaust_air|power"],
        "read": "elem_describe mep_system:ID (flow, speed, findings, runs) or mep_system:all",
        "edit": "elem_set mep_system:ID size_speed (m/s) or size_friction (Pa/m, air): sizes the whole network"
    })
}
