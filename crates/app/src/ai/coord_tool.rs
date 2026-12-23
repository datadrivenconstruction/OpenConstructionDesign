// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The `clash` tool across linked models: grouped findings, read-only.

use std::collections::BTreeSet;

use ddc_ai::CallCx;
use ddc_model::coord::{coord_find, coord_groups, CoordClash, CoordRef, CoordSet, CoordTest, GroupBy, HOST};
use serde_json::{json, Value as J};

use super::fmt;
use super::session::{Core, Done};
use super::tools_read::out;

const GROUPS: usize = ddc_ai::limits::FINDINGS.us();
/// Pairs named per group; `n` says how many there are.
const EXAMPLES: usize = 3;

/// The call asks for something only the check across models does.
pub(super) fn wanted(a: &J) -> bool {
    a["a"]["sources"].is_array()
        || a["b"]["sources"].is_array()
        || a["clearance"].is_number()
        || a["group_by"].is_string()
}

fn strings(a: &J) -> Vec<String> {
    a.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

/// The element kinds a word stands for (kinds are the names the answer lists).
fn kinds(word: &str) -> String {
    match word.trim().to_ascii_lowercase().as_str() {
        "column" | "columns" => "col",
        "floor" | "floors" | "slabs" => "slab",
        "walls" => "wall",
        "beams" => "beam",
        "duct" | "ducts" | "pipe" | "pipes" | "tray" | "conduit" | "mep" => "mep_run",
        "family" | "component" => "comp",
        _ => return word.trim().to_ascii_lowercase(),
    }
    .to_string()
}

fn side(a: &J) -> Result<CoordSet, String> {
    if a["refs"].is_array() || !a["level"].is_null() {
        return Err("across models a group is sources and cats; refs and level are for the project alone".into());
    }
    let mut k: Vec<String> = strings(&a["cats"]).iter().map(|w| kinds(w)).collect();
    k.dedup();
    let sources = strings(&a["sources"]).into_iter().map(|s| if s == "host" { HOST.into() } else { s }).collect();
    Ok(CoordSet { sources, kinds: k })
}

fn name(source: &str) -> &str {
    if source == HOST { "host" } else { source }
}

fn said(r: &CoordRef) -> String {
    format!("{}:{}:{}", name(&r.source), r.kind, r.id)
}

pub(super) fn clash(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let mut test = CoordTest { name: "ask".into(), a: side(&a["a"])?, b: side(&a["b"])?, ..CoordTest::default() };
    test.rules.tolerance = a["tolerance"].as_f64().unwrap_or(0.0);
    test.rules.clearance = a["clearance"].as_f64().unwrap_or(0.0);
    let by = match a["group_by"].as_str() {
        None => GroupBy::Element,
        Some(s) => GroupBy::parse(s).ok_or("group_by is element, level or system")?,
    };
    // an empty side takes every source
    let open = test.a.sources.is_empty() || test.b.sources.is_empty();
    let asked: BTreeSet<&String> = test.a.sources.iter().chain(&test.b.sources).collect();
    let levels: Vec<(String, f64)> = c.ed.levels().into_iter().map(|(_, n, z)| (n, z)).collect();
    let prog = super::tool_progress::current(&c.tools_now);
    let stop = || cx.cancel.is_cancelled() || ddc_geom::cancel::requested();
    let fed = crate::links_ui::coord::federation(
        &c.ed.model,
        &levels,
        &|s| open || asked.iter().any(|x| x.as_str() == s),
        &mut |_| {
            if let Some(p) = &prog {
                p.set_detail("clash|job.stage.meshes");
            }
            !stop()
        },
    )?;
    if let Some(bad) = asked.iter().find(|s| !fed.loaded.contains(s.as_str()) && !fed.failed.iter().any(|f| f.0 == ***s)) {
        return Err(format!("no linked model {}; get the names from the links, or use host", fmt::text(bad)));
    }
    let have: BTreeSet<&str> = fed.elems.iter().map(|e| e.kind.as_str()).collect();
    // a mistyped kind must not read as "no clashes"
    if let Some(bad) = test.a.kinds.iter().chain(&test.b.kinds).find(|k| !have.contains(k.as_str())) {
        return Err(format!("no element of kind {}; the models hold {}", fmt::text(bad), have.iter().copied().collect::<Vec<_>>().join(", ")));
    }
    if let Some(p) = &prog {
        p.set_detail("clash|clash.running");
    }
    let hits = coord_find(&test, &fed.elems, &|done, total| {
        if let Some(p) = &prog {
            p.set_total(total as u64);
            p.set(done as u64);
        }
        !stop()
    })
    .map_err(|e| e.to_string())?;
    let all: Vec<CoordClash> = hits
        .into_iter()
        .map(|h| CoordClash { a: h.a, b: h.b, lo: h.lo, hi: h.hi, gap: h.gap, ..CoordClash::default() })
        .collect();
    let groups = coord_groups(&all, by);
    let list: Vec<J> = groups
        .iter()
        .take(GROUPS)
        .map(|g| {
            let pairs: Vec<J> = g.items.iter().take(EXAMPLES).map(|&i| json!([said(&all[i].a), said(&all[i].b)])).collect();
            let at: Vec<J> = (0..3).map(|k| json!(fmt::num((g.lo[k] + g.hi[k]) / 2.0))).collect();
            let size: Vec<J> = (0..3).map(|k| json!(fmt::num(g.hi[k] - g.lo[k]))).collect();
            json!({"group": g.key, "n": g.items.len(), "at": at, "size": size, "pairs": pairs})
        })
        .collect();
    let mut o = out(c);
    o.put("total", &json!(all.len()));
    o.put("groups_total", &json!(groups.len()));
    o.put("units", &json!({"at": "m", "size": "m"}));
    o.put("checked", &json!(fed.loaded.iter().map(|s| name(s)).collect::<Vec<_>>()));
    if !fed.failed.is_empty() {
        o.put("not_checked", &json!(fed.failed.iter().map(|(n, why)| format!("{n}: {why}")).collect::<Vec<_>>()));
    }
    if groups.len() > list.len() {
        o.put("shown", &json!(format!("showing {} of {} groups", list.len(), groups.len())));
    }
    o.list("groups", &list);
    Ok(o.finish().into())
}
