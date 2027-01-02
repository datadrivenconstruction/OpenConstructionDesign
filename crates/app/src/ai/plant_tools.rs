// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `design_plant`: a process plant (boiler house, pumping station, water treatment, process
//! line) designed from a brief by rules and drafted as one plan item: units with their nozzle
//! connectors, the items on every nozzle, pipes with their fittings, supports, platforms,
//! ladders, stairs and flues. Apply writes it as one undo step; the same `plant_id` later
//! brings the stored plant to a new brief in place.

use super::fmt::{self, Out};
use super::plan::PlanOp;
use super::plant_plan::{self, PlantOp, SLOTS};
use super::session::{Core, Done, Handler};
use super::tools_write::why_of;
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_gen::plant;
use serde_json::{json, Value as J};

pub const HANDLERS: [(&str, Handler); 1] = [("design_plant", design_plant)];

/// What the answer carries beside the summary.
const SHOW: [&str; 5] = ["summary", "equipment", "lines", "why", "all"];

/// Plant ids of the drafted items.
fn drafted(c: &Core) -> Vec<String> {
    c.plan
        .items
        .iter()
        .filter_map(|i| match &i.op {
            PlanOp::Plant(p) => Some(p.pid.clone()),
            _ => None,
        })
        .collect()
}

fn design_plant(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let show = a["show"].as_str().unwrap_or("summary");
    if !SHOW.contains(&show) {
        return Err(format!("show is one of {}", SHOW.join(", ")));
    }
    let brief = match &a["brief"] {
        J::Object(_) => a["brief"].clone(),
        J::String(s) => json!({"text": s}),
        _ => return Err("brief: the plant to design, as text or {kind, duty_kw, flow_m3h, head_m, units, rules}".into()),
    };
    let p = plant::design(&brief)?;
    let stored = plant_plan::stored(&c.ed.model).map_err(|e| e.to_string())?;
    let (pid, level) = match a["plant_id"].as_str() {
        Some(id) => {
            let known = drafted(c).iter().any(|d| d == id);
            match stored.iter().find(|s| s.0 == id) {
                Some((_, head)) => (id.to_string(), head["level"].as_i64().unwrap_or(c.view.level)),
                None if known => (id.to_string(), c.view.level),
                None => return Err(format!("no plant {id} in this plan or the model")),
            }
        }
        None => (plant_plan::next_pid(&c.ed.model, &drafted(c)).map_err(|e| e.to_string())?, c.view.level),
    };
    if !c.ed.levels().iter().any(|l| l.0 == level) {
        return Err(format!("the level of {pid} was deleted: design the plant again without plant_id"));
    }
    let item = c.next_item_id();
    let slot0 = c.plan.reserve_slots(SLOTS, item);
    let title = match a["title"].as_str() {
        Some(s) if !s.trim().is_empty() => fmt::text(s),
        _ => format!("{} ({pid})", p.to_json()["kind"].as_str().unwrap_or("plant")),
    };
    let op = PlanOp::Plant(PlantOp { input: brief, level, slot0, pid: pid.clone() });
    let mut o = Out::new(c.max_chars);
    match c.add_item(title, why_of(a), op, cx.actor) {
        Ok(added) => {
            o.put("item", &json!(added.0));
            o.put("changes", &json!({"created": added.1 .0, "changed": added.1 .1, "deleted": added.1 .2}));
        }
        // the stored plant already is this brief: nothing to draft, which is the answer
        Err(e) if a["plant_id"].is_string() && CmdError::from_text(&e).code == ErrorCode::NoEffect => {
            o.put("unchanged", &json!(true));
            o.put("changes", &json!({"created": 0, "changed": 0, "deleted": 0}));
        }
        Err(e) => return Err(e),
    }
    o.put("plant_id", &json!(pid));
    o.put_own("elements", &plant_plan::summary(&p)["elements"]);
    let all = p.to_json();
    o.put_own("kind", &all["kind"]);
    o.put_own("hall", &all["hall"]);
    let r = &p.report;
    // the design checks its own geometry; what is drawn is asked of the model too
    let crossings = steel_crossings(&c.ed.model, &pid)?;
    let issues: Vec<J> = r.issues.iter().map(|i| json!(format!("{}: {}", i.check, i.what))).collect();
    o.put_own(
        "report",
        &json!({"ok": r.ok && crossings == 0, "pipes_through_columns_or_beams": crossings, "nozzles": r.nozzles, "connected": r.connected, "valves": r.valves,
                "valves_in_reach": r.valves_in_reach, "min_margin_m": r.min_margin}),
    );
    o.list_capped("issues", &issues, 1500);
    // the design counts nozzles given a line; whether the drawn pipes meet them is the model's check
    let (errors, systems) = network_errors(&c.ed.model, &pid)?;
    o.put("network_errors", &json!(errors));
    if errors > 0 {
        o.put_own("network", &json!(systems));
        o.put("network_note", &json!("the drawn network is not complete: do not report the nozzles as connected; see elem_describe of each system and repair or say what stays open"));
    }
    o.put_own("totals", &all["schedules"]["totals"]);
    let units: Vec<J> = all["equipment"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| json!({"tag": e["tag"], "kind": e["kind"], "role": e["role"], "standby": e["standby"], "duty": e["duty"]}))
        .collect();
    let why: Vec<J> = p.why.iter().map(|y| json!({"rule": y.rule, "source": y.source, "why": y.effect})).collect();
    let lines = all["schedules"]["lines"].as_array().cloned().unwrap_or_default();
    match show {
        "equipment" => {
            o.list("equipment", &units);
        }
        "lines" => {
            o.list("lines", &lines);
        }
        "why" => {
            o.list("why", &why);
        }
        "all" => {
            let third = o.left() / 3;
            o.list_capped("equipment", &units, third);
            o.list_capped("why", &why, third);
            o.list("lines", &lines);
        }
        _ => {
            o.list_capped("equipment", &units, 2500);
            // each line with its service and size, so the answer can quote them
            let short: Vec<J> = lines
                .iter()
                .map(|l| json!(format!("{} {} DN {} PN {} {} m", l["number"].as_str().unwrap_or(""), l["service"].as_str().unwrap_or(""), l["dn"], l["pn"], l["length_m"])))
                .collect();
            o.list_capped("lines", &short, 2500);
            let top: Vec<J> = why.iter().take(12).cloned().collect();
            o.list("why", &top);
        }
    }
    o.put_own("note", &all["note"]);
    o.put("revise", &json!("design_plant with this plant_id and a new brief changes the plant in place, also after Apply"));
    Ok(o.finish().into())
}

/// Places where a pipe of the plant passes through a column or a beam, as the clash check of the
/// model sees it.
fn steel_crossings(m: &ddc_model::Model, pid: &str) -> Result<usize, String> {
    let own = format!("{pid} ");
    let mut n = 0;
    for s in m.mep_check_all().map_err(|e| e.to_string())?.iter().filter(|s| s.name.starts_with(&own)) {
        let found = m.mep_clashes(Some(s.system), 1e-9).map_err(|e| e.to_string())?;
        n += found.iter().filter(|c| matches!(c.other, "column" | "beam")).count();
    }
    Ok(n)
}

/// Errors the network check finds in the model, and the systems that have them.
fn network_errors(m: &ddc_model::Model, pid: &str) -> Result<(usize, Vec<String>), String> {
    let mut all = m.mep_check_all().map_err(|e| e.to_string())?;
    // another network of the model says nothing of this plant
    let own = format!("{pid} ");
    all.retain(|s| s.name.starts_with(&own));
    let systems = all.iter().filter(|s| s.errors() > 0).take(12);
    let systems = systems.map(|s| format!("mep_system:{} {}: {} errors", s.system, fmt::text(&s.name), s.errors())).collect();
    Ok((all.iter().map(|s| s.errors()).sum(), systems))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_boiler_house_brief_designs_a_checked_plant() {
        let p = plant::design(&json!({"text": "boiler house 1 MW"})).unwrap();
        assert!(p.report.ok, "{:?}", p.report.issues);
        assert!(plant::design(&json!({"text": "a shed"})).is_err());
    }

    #[test]
    fn a_plant_says_ok_with_its_pipes_clear_of_its_steel() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "plant_steel");
        let out = run.call("design_plant", &json!({"brief": {"kind": "boiler_house", "duty_kw": 230, "units": 2}}));
        assert!(!out.is_error, "{}", out.text);
        let said: J = serde_json::from_str(&out.text).unwrap();
        let found = run.core_mut().ed.model.mep_clashes(None, 1e-9).unwrap();
        let through: Vec<_> = found.iter().filter(|c| matches!(c.other, "column" | "beam")).map(|c| (c.run, c.other, c.other_id)).collect();
        assert!(through.is_empty(), "{through:?}");
        assert_eq!(said["report"]["ok"], true, "{}", out.text);
    }

    #[test]
    fn every_line_of_the_reply_has_its_length() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "plant_lines");
        let out = run.call("design_plant", &json!({"brief": {"kind": "boiler_house", "duty_kw": 250, "units": 2}}));
        assert!(!out.is_error, "{}", out.text);
        assert!(!out.text.contains("null m"), "{}", out.text);
    }

    #[test]
    fn a_duty_line_without_flow_is_still_reported() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "plant_duty");
        let out = run.call("design_plant", &json!({"brief": {"kind": "boiler_house", "duty_kw": 250, "units": 2}}));
        assert!(!out.is_error, "{}", out.text);
        let m = &mut run.core_mut().ed.model;
        let sys: i64 = m.sql().query_row("SELECT id FROM mep_system WHERE name LIKE '% HWS %'", [], |r| r.get(0)).unwrap();
        let ports: Vec<(i64, String)> = {
            let mut st = m.sql().prepare("SELECT comp, connector FROM mep_port WHERE system=?1").unwrap();
            let rows = st.query_map([sys], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            rows.map(Result::unwrap).collect()
        };
        for (comp, connector) in ports {
            m.mep_set_port_flow(comp, &connector, Some(0.0)).unwrap();
        }
        let issues = m.mep_check(sys).unwrap().issues;
        let dry = |i: &ddc_model::MepIssue| matches!(i, ddc_model::MepIssue::ZeroFlow | ddc_model::MepIssue::NoFlow);
        assert!(issues.iter().any(dry), "{issues:?}");
    }

    #[test]
    fn a_vessel_drain_is_sized_by_flow_only_when_one_is_given() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "plant_drain");
        let out = run.call("design_plant", &json!({"brief": {"kind": "boiler_house", "duty_kw": 250, "units": 2}}));
        assert!(!out.is_error, "{}", out.text);
        let m = &mut run.core_mut().ed.model;
        let sys: i64 = m.sql().query_row("SELECT id FROM mep_system WHERE name LIKE '% DR %'", [], |r| r.get(0)).unwrap();
        let said = |i: &&ddc_model::MepIssue| matches!(i, ddc_model::MepIssue::NoDesignFlow);
        let dry = |i: &ddc_model::MepIssue| matches!(i, ddc_model::MepIssue::ZeroFlow | ddc_model::MepIssue::NoFlow);
        let check = m.mep_check(sys).unwrap();
        assert_eq!(check.issues.iter().filter(said).count(), 1, "{:?}", check.issues);
        assert!(!check.issues.iter().any(dry), "{:?}", check.issues);
        let drains: Vec<i64> = {
            let mut st = m.sql().prepare("SELECT comp FROM mep_port WHERE system=?1 AND connector='DRN'").unwrap();
            let rows = st.query_map([sys], |r| r.get(0)).unwrap();
            rows.map(Result::unwrap).collect()
        };
        for comp in drains {
            m.mep_set_port_flow(comp, "DRN", Some(0.5)).unwrap();
        }
        let check = m.mep_check(sys).unwrap();
        assert!(check.total > 0.0, "{}", check.total);
        assert_eq!(check.issues.iter().filter(said).count(), 0, "{:?}", check.issues);
    }

    #[test]
    fn every_plant_kind_and_size_joins_its_nozzles() {
        let briefs = [
            json!({"kind": "boiler_house", "duty_kw": 250, "units": 2}),
            json!({"kind": "boiler_house", "duty_kw": 2000, "units": 3}),
            json!({"kind": "pumping_station", "flow_m3h": 30}),
            json!({"kind": "pumping_station", "flow_m3h": 600, "units": 3}),
            json!({"kind": "water_treatment", "flow_m3h": 20}),
            json!({"kind": "water_treatment", "flow_m3h": 200}),
            json!({"kind": "process_line", "flow_m3h": 5}),
            json!({"kind": "process_line", "flow_m3h": 40}),
            json!({"kind": "storage_tank"}),
        ];
        let mut loose = vec![];
        for brief in briefs {
            let ed = crate::editor::Editor::new_in_memory().unwrap();
            let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "plant_joints");
            let out = run.call("design_plant", &json!({ "brief": brief }));
            assert!(!out.is_error, "{brief}: {}", out.text);
            for s in run.core_mut().ed.model.mep_check_all().unwrap() {
                let wrong = |i: &&ddc_model::MepIssue| matches!(i, ddc_model::MepIssue::PortSize { .. } | ddc_model::MepIssue::ZeroFlow);
                let n = s.issues.iter().filter(wrong).count();
                if n > 0 {
                    loose.push(format!("{brief}: {} {n} port size or zero flow", s.name));
                }
            }
            for s in run.core_mut().ed.model.mep_check_all().unwrap() {
                let n = s.issues.iter().filter(|i| matches!(i, ddc_model::MepIssue::NotConnected { .. })).count();
                if n > 0 {
                    loose.push(format!("{brief}: {} {n}", s.name));
                }
            }
        }
        assert!(loose.is_empty(), "{loose:#?}");
    }

    #[test]
    fn the_reply_of_a_plant_carries_what_the_network_check_finds() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "plant_net");
        let out = run.call("design_plant", &json!({"brief": {"kind": "boiler_house", "duty_kw": 250, "units": 2}}));
        assert!(!out.is_error, "{}", out.text);
        let said: J = serde_json::from_str(&out.text).unwrap();
        let pid = said["plant_id"].as_str().unwrap();
        let found = network_errors(&run.core_mut().ed.model, pid).unwrap().0;
        assert_eq!(said["network_errors"].as_u64(), Some(found as u64), "{}", out.text);
    }
}
