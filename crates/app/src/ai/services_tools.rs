// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `add_services`: systems of the generator on the open model, however it was built (by hand,
//! by the assistant, imported or generated). The model is read back as plan semantics, the
//! stages run on it and their components and networks are drafted as one plan item. Run
//! again, it brings the same item to the model as it is now and keeps the ids.

use super::fmt::{self, Out};
use super::plan::PlanOp;
use super::project_plan::services::{self, ServicesOp, SERVICES_ID};
use super::session::{Core, Done, Handler};
use super::tools_write::why_of;
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_gen::project::{slots, RoomKind};
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, BTreeSet};

pub const HANDLERS: [(&str, Handler); 1] = [("add_services", add_services)];

const HEAD: &str = "Sprinkler Head";

fn add_services(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let input = json!({"systems": a["systems"], "rules": a["rules"]});
    // what the item will place, read now so a model the stages cannot take is refused here
    let (p, _, had, _) = services::staged(&c.ed.model, &input, &own(c)?)?;
    let mut by_family: BTreeMap<&str, usize> = BTreeMap::new();
    for (s, h) in p.storeys.iter().chain(&p.basements).zip(&had) {
        for f in &s.layout.fixtures[*h..] {
            *by_family.entry(f.family).or_default() += 1;
        }
    }
    let spaces = p
        .storeys
        .iter()
        .flat_map(|s| &s.rooms)
        .filter(|r| !matches!(r.kind, RoomKind::Stair | RoomKind::Lift))
        .count();
    let item = c.next_item_id();
    let slot0 = c.plan.reserve_slots(slots::TOTAL, item);
    let title = match a["title"].as_str() {
        Some(s) if !s.trim().is_empty() => fmt::text(s),
        _ => "Services".to_string(),
    };
    let op = PlanOp::Services(ServicesOp { input, slot0, pid: SERVICES_ID.to_string() });
    let mut o = Out::new(c.max_chars);
    match c.add_item(title, why_of(a), op, cx.actor) {
        Ok(added) => {
            o.put("item", &json!(added.0));
            o.put("changes", &json!({"created": added.1 .0, "changed": added.1 .1, "deleted": added.1 .2}));
        }
        // the stored services already are what the stages give
        Err(e) if CmdError::from_text(&e).code == ErrorCode::NoEffect => {
            o.put("unchanged", &json!(true));
        }
        Err(e) => return Err(e),
    }
    o.put("floors", &json!(p.storeys.len()));
    o.put("spaces_to_protect", &json!(spaces));
    o.put("sprinkler_heads", &json!(by_family.get(HEAD).copied().unwrap_or(0)));
    o.put("fixtures", &json!(by_family));
    o.put("fire_runs", &json!(p.fire.runs.len()));
    o.put("covered", &json!((p.fire.covered * 1000.0).round() / 1000.0));
    let issues: Vec<J> = p.fire.issues.iter().map(|i| json!(i)).collect();
    o.list_capped("issues", &issues, 1500);
    o.put(
        "revise",
        &json!("add_services again brings the same item to the model as it is now: the stored components keep their ids"),
    );
    Ok(o.finish().into())
}

/// Components the stored services placed: not part of the building the stages read.
fn own(c: &Core) -> Result<BTreeSet<i64>, String> {
    services::placed(&c.ed.model).map_err(|e| e.to_string())
}
