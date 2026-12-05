// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Design check of a draft for the study variants: the build rules, clashes and MEP networks,
//! and the project's norm pack (stairs, egress, daylight, room sizes), grouped by design
//! question. `i1` sends the findings back as tasks, `i2` adds a scorecard, `i6` checks
//! clashes and networks after the MEP tools.

use ddc_model::checks::norm_kinds::{run_pack, PackCtx, PlanFacts};
use ddc_model::checks::norm_pack::PackSet;
use ddc_model::checks::{run_with_build, CheckScope, Finding};
use ddc_model::Model;
use ddc_ui::{Catalog, Lang};

/// Tools that build storeys, rooms and parts: the check runs after them under `i1`/`i2`.
pub const BUILD_TOOLS: [&str; 8] = [
    "author_scene",
    "create_elements",
    "create_room",
    "place_rooms",
    "copy_elements",
    "array_elements",
    "run_script",
    "create_level",
];
/// Tools that lay out services: clashes and networks run after them under `i6`.
pub const MEP_TOOLS: [&str; 4] = ["route_mep", "place_fixtures", "supply_fixtures", "size_mm"];

/// Build rules and clashes of the editor's after-Apply check, plus MEP networks.
const MODEL_RULES: [&str; 7] =
    ["clashes", "wall_free_end", "room_no_door", "no_host", "opening_outside", "comp_off_host", "mep_networks"];
const MEP_RULES: [&str; 2] = ["clashes", "mep_networks"];

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Design question: `doors`, `stairs`, `egress`, `daylight`, `rooms`, `clashes`, `mep`, `build`.
    pub group: &'static str,
    pub rule: String,
    pub line: String,
    /// From a number not verified against its source: advice.
    pub advice: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub items: Vec<Item>,
    /// Every rule that ran, with its group.
    pub ran: Vec<(&'static str, String)>,
    pub pack: String,
    pub typology: Option<String>,
}

pub fn group_of(rule: &str) -> &'static str {
    let r = rule.to_lowercase();
    let has = |k: &str| r.contains(k);
    if r == "room_no_door" {
        "doors"
    } else if r == "clashes" {
        "clashes"
    } else if r == "mep_networks" {
        "mep"
    } else if MODEL_RULES.contains(&r.as_str()) {
        "build"
    } else if has("egr") || has("egress") || has("travel") {
        "egress"
    } else if has("stair") || has("riser") || has("tread") || has(".sw") || has("step") || has("headroom") {
        "stairs"
    } else if has("day") || has("window") {
        "daylight"
    } else if has("door") {
        "doors"
    } else {
        "rooms"
    }
}

/// The typology the project states, else read from its rooms: offices make an office, bedrooms
/// or living rooms on up to three storeys a house, on more an apartment block.
pub fn typology(m: &Model, set: &PackSet, pack_id: &str) -> Option<String> {
    let stored = m.norm_locale().ok()?.typology;
    if !stored.is_empty() {
        return Some(stored);
    }
    let pack = set.resolve(pack_id).ok()?;
    let f = PlanFacts::from_model(m, &pack).ok()?;
    let kinds: Vec<&str> = f.rooms.iter().map(|r| r.kind.as_str()).collect();
    let mut storeys: Vec<usize> = f.rooms.iter().map(|r| r.storey).collect();
    storeys.sort_unstable();
    storeys.dedup();
    if kinds.contains(&"office") {
        Some("office".into())
    } else if kinds.iter().any(|k| matches!(*k, "bedroom" | "living")) {
        Some(if storeys.len() <= 3 { "house" } else { "apartment" }.into())
    } else {
        None
    }
}

fn model_items(found: &[Finding], cat: &Catalog) -> Vec<Item> {
    found
        .iter()
        .zip(super::critic_hook::task_lines_all(found, cat))
        .map(|(f, line)| Item { group: group_of(f.rule), rule: f.rule.to_string(), line, advice: false })
        .collect()
}

/// Runs the check on the whole model. `mep_only`: clashes and networks only.
pub fn run(m: &Model, mep_only: bool) -> Report {
    let cat = Catalog::new(Lang::En);
    let ids: &[&str] = if mep_only { &MEP_RULES } else { &MODEL_RULES };
    let found = run_with_build(m, Some(ids), &CheckScope::All, 500).unwrap_or_default();
    let mut rep = Report { items: model_items(&found, &cat), ..Report::default() };
    rep.ran = ids.iter().map(|r| (group_of(r), r.to_string())).collect();
    if mep_only {
        return rep;
    }
    let set = PackSet::embedded();
    let Ok(id) = m.effective_norm_pack(&set, "en", None) else { return rep };
    let Ok(pack) = set.resolve(&id) else { return rep };
    let country = m.project_country().unwrap_or_default();
    let pack = if country.is_empty() { pack } else { m.with_country_rules(pack.clone()).unwrap_or(pack) };
    rep.typology = typology(m, &set, &id);
    rep.pack = id;
    let ctx = PackCtx { depth: 2, typology: rep.typology.clone(), ..PackCtx::default() };
    let Ok(pr) = run_pack(m, &pack, &CheckScope::All, &ctx) else { return rep };
    rep.ran.extend(pr.ran.iter().map(|r| (group_of(r), r.clone())));
    for f in &pr.findings {
        let text = pack.rule(&f.rule_id).map(|r| r.text("en").to_string()).unwrap_or_default();
        let num = |v: Option<f64>| v.map_or("-".to_string(), |x| format!("{:.2}", x));
        let refs: Vec<String> = f.elements.iter().map(|(t, i)| format!("{t}#{i}")).collect();
        let tag = if f.hard { "" } else { ", advice" };
        let line = format!(
            "- [{}{tag}] {text}: {} measured {} {}, required {} ({})",
            f.rule_id,
            f.what,
            num(f.measured),
            f.unit,
            num(f.required),
            refs.join(", ")
        );
        rep.items.push(Item { group: group_of(&f.rule_id), rule: f.rule_id.clone(), line, advice: !f.hard });
    }
    rep
}

fn is_build(name: &str) -> bool {
    BUILD_TOOLS.contains(&name)
}

fn is_mep(name: &str) -> bool {
    MEP_TOOLS.contains(&name)
}

/// The check a study variant wants after tool `name`; `None` in the product (`base`).
pub fn for_tool(m: &Model, name: &str) -> Option<Report> {
    use ddc_ai::exp_variant::on;
    let full = is_build(name) && (on("i1") || on("i2"));
    let mep = is_mep(name) && on("i6");
    (full || mep).then(|| run(m, !full))
}

/// Whether the findings go back to the model as tasks after tool `name`.
pub fn feeds_back(name: &str) -> bool {
    use ddc_ai::exp_variant::on;
    is_build(name) && on("i1") || is_mep(name) && on("i6")
}

/// The scorecard field after a build tool under `i2`.
pub fn card_for(name: &str, rep: &Report) -> Option<String> {
    (is_build(name) && ddc_ai::exp_variant::on("i2")).then(|| scorecard(rep))
}

/// Task lines for the critic, hard findings first.
pub fn lines(rep: &Report) -> Vec<String> {
    let mut v: Vec<&Item> = rep.items.iter().collect();
    v.sort_by_key(|i| i.advice);
    v.into_iter().map(|i| i.line.clone()).collect()
}

const GROUPS: [&str; 8] = ["doors", "stairs", "egress", "daylight", "rooms", "build", "clashes", "mep"];

/// One line per design question: rules that ran and passed, and the open findings.
pub fn scorecard(rep: &Report) -> String {
    let mut parts = vec![];
    let (mut pass, mut all) = (0, 0);
    for g in GROUPS {
        let rules: Vec<&String> = rep.ran.iter().filter(|r| r.0 == g).map(|r| &r.1).collect();
        if rules.is_empty() {
            continue;
        }
        let bad: Vec<&String> = rules.iter().copied().filter(|r| rep.items.iter().any(|i| &i.rule == *r)).collect();
        let open = rep.items.iter().filter(|i| i.group == g).count();
        pass += rules.len() - bad.len();
        all += rules.len();
        parts.push(if open == 0 {
            format!("{g} ok")
        } else {
            format!("{g} {}/{} rules pass, {open} open", rules.len() - bad.len(), rules.len())
        });
    }
    format!(
        "design scorecard ({} pack, typology {}): {pass}/{all} rules pass | {}. Tell the person this scorecard and what is open.",
        if rep.pack.is_empty() { "no" } else { rep.pack.as_str() },
        rep.typology.as_deref().unwrap_or("not known"),
        parts.join("; ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_ids_fall_into_design_questions() {
        assert_eq!(group_of("room_no_door"), "doors");
        assert_eq!(group_of("us.egr.res"), "egress");
        assert_eq!(group_of("us.res.sw"), "stairs");
        assert_eq!(group_of("us.stair.headroom"), "stairs");
        assert_eq!(group_of("us.day"), "daylight");
        assert_eq!(group_of("us.bed.a"), "rooms");
        assert_eq!(group_of("clashes"), "clashes");
        assert_eq!(group_of("wall_free_end"), "build");
    }

    #[test]
    fn the_scorecard_counts_rules_and_open_findings() {
        let rep = Report {
            items: vec![Item { group: "stairs", rule: "us.res.sw".into(), line: String::new(), advice: true }],
            ran: vec![("stairs", "us.res.sw".into()), ("stairs", "us.res.riser".into()), ("doors", "room_no_door".into())],
            pack: "us".into(),
            typology: Some("house".into()),
        };
        let s = scorecard(&rep);
        assert!(s.contains("2/3 rules pass"), "{s}");
        assert!(s.contains("doors ok") && s.contains("stairs 1/2 rules pass, 1 open"), "{s}");
    }
}
