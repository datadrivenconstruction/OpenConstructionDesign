// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Design notes after a scene is built: clashes and the project's norm pack (stairs, egress,
//! daylight, room sizes, doors) plus the house sanity of `house_check`, so the model hears
//! about a dark bedroom or a steep stair while
//! it still works on the draft. Broad programme advice (`generic.*`) stays out: it fires on
//! sound houses too; so does advice without a measured number (a route not found on a part of a
//! house built in steps).

use ddc_model::checks::norm_kinds::{run_pack, PackCtx, PlanFacts};
use ddc_model::checks::norm_pack::PackSet;
use ddc_model::checks::{run_with_build, CheckScope};
use ddc_model::Model;
use std::collections::HashSet;

type ElKey = (String, i64);
use ddc_ui::{Catalog, Lang};

/// Most design notes one reply lists.
pub const DESIGN_MOST: usize = 8;

/// The typology the project states, else read from its rooms: offices make an office, bedrooms
/// or living rooms on up to three storeys a house, on more an apartment block.
pub fn typology(m: &Model, set: &PackSet, pack_id: &str) -> Option<String> {
    let stored = m.norm_locale().ok()?.typology;
    if !stored.is_empty() {
        return Some(stored);
    }
    let pack = set.resolve(pack_id).ok()?;
    let f = PlanFacts::from_model(m, &pack).ok()?;
    let mut storeys: Vec<usize> = f.rooms.iter().map(|r| r.storey).collect();
    storeys.sort_unstable();
    storeys.dedup();
    let has = |k: &str| f.rooms.iter().any(|r| r.kind == k);
    if has("office") {
        Some("office".into())
    } else if has("bedroom") || has("living") {
        Some(
            if storeys.len() <= 3 {
                "house"
            } else {
                "apartment"
            }
            .into(),
        )
    } else {
        None
    }
}

/// Clashes and norm findings that name one of `made` (table, id), hard ones first, at most
/// [`DESIGN_MOST`]: what the call just built, not the rest of the project.
pub fn notes(m: &Model, made: &HashSet<ElKey>) -> Vec<String> {
    let mine = |els: &[ElKey]| els.iter().any(|e| made.contains(e));
    let _s = ddc_model::perf::span("ai.design_check");
    let cat = Catalog::new(Lang::En);
    let (clashes, unread) = match run_with_build(m, Some(&["clashes"][..]), &CheckScope::All, 50) {
        Ok(f) => (f, None),
        Err(e) => (vec![], Some(format!("design clashes and motion not checked: the model could not be read ({e})"))),
    };
    // the parts whose movement was not checked are one line, so they do not crowd out real clashes
    let clashes: Vec<_> = clashes
        .into_iter()
        .filter(|f| mine(&f.elements) && ![ddc_model::MOTION_SKIPPED, ddc_model::MOTION_UNBOUNDED].contains(&f.msg_key))
        .collect();
    let mut out: Vec<(bool, String)> = super::critic_hook::task_lines(&clashes, &cat)
    .into_iter()
    .map(|l| (true, format!("design {}", l.trim_start_matches("- "))))
    .collect();
    // read from the model: the findings' limit drops Info first
    match m.swing_unchecked() {
        Ok(list) => {
            let moving: Vec<String> = list
                .iter()
                .filter(|u| mine(&[("comp".to_string(), u.comp)]))
                .map(|u| format!("comp#{}", u.comp))
                .collect();
            if !moving.is_empty() {
                out.push((true, format!("design motion not checked: {} parts ({})", moving.len(), moving.join(", "))));
            }
        }
        Err(e) => out.push((true, format!("design motion not checked: the model could not be read ({e})"))),
    }
    out.extend(unread.map(|l| (true, l)));
    let set = PackSet::shipped();
    if let Some((pack, ctx)) = m.effective_norm_pack(&set, "en", None).ok().and_then(|id| {
        let pack = set.resolve(&id).ok()?;
        let country = m.project_country().unwrap_or_default();
        let pack = if country.is_empty() {
            pack
        } else {
            m.with_country_rules(pack.clone()).unwrap_or(pack)
        };
        let ctx = PackCtx {
            depth: 2,
            typology: typology(m, &set, &id),
            ..PackCtx::default()
        };
        Some((pack, ctx))
    }) {
        let found = run_pack(m, &pack, &CheckScope::All, &ctx)
            .map(|r| r.findings)
            .unwrap_or_default();
        for f in found.iter().filter(|f| {
            !f.rule_id.starts_with("generic.")
                && (f.hard || f.measured.is_some())
                && mine(&f.elements)
        }) {
            let text = pack
                .rule(&f.rule_id)
                .map(|r| r.text("en").to_string())
                .unwrap_or_default();
            let num = |v: Option<f64>| v.map_or("-".to_string(), |x| format!("{x:.2}"));
            let refs: Vec<String> = f.elements.iter().map(|(t, i)| format!("{t}#{i}")).collect();
            let tag = if f.hard { "" } else { ", advice" };
            out.push((
                f.hard,
                format!(
                    "design [{}{tag}] {text}: {} measured {} {}, required {} ({})",
                    f.rule_id,
                    f.what,
                    num(f.measured),
                    f.unit,
                    num(f.required),
                    refs.join(", ")
                ),
            ));
        }
        // pack-independent sanity of the house: odd room sizes, stair steps, unjoined storeys
        for n in super::house_check::facts(m, &pack)
            .map(|h| super::house_check::findings(&h))
            .unwrap_or_default()
        {
            if n.touches(&mine) {
                let tag = if n.hard { "" } else { ", advice" };
                out.push((n.hard, format!("design [house.{}{tag}] {}", n.rule, n.text)));
            }
        }
    }
    out.sort_by_key(|o| !o.0);
    let more = out.len().saturating_sub(DESIGN_MOST);
    let mut lines: Vec<String> = out.into_iter().take(DESIGN_MOST).map(|o| o.1).collect();
    if more > 0 {
        lines.push(format!("design: and {more} more (norms_check lists them)"));
    }
    lines
}
