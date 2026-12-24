// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The `clash` tool across linked models: grouped findings, read-only.

use std::collections::BTreeSet;

use ddc_ai::CallCx;
use ddc_model::coord::{coord_groups, CoordClash, CoordRef, CoordSet, CoordTest, GroupBy, HOST};
use ddc_model::ClashSide;
use serde_json::{json, Value as J};

use super::fmt;
use super::session::{Core, Done};
use super::tools_read::{clash_cats, clash_refs, clash_side, follow_motion, motion_answer, out};
use crate::links_ui::coord::{federation, find, installed_module, Reads};

const GROUPS: usize = ddc_ai::limits::FINDINGS.us();
/// Pairs named per group; `n` says how many there are.
const EXAMPLES: usize = 3;

/// The call asks for something only the check across models does.
pub(super) fn wanted(a: &J) -> bool {
    a["a"]["sources"].is_array()
        || a["b"]["sources"].is_array()
        || a["clearance"].as_f64().is_some_and(|v| v > 0.0)
        || a["group_by"].is_string()
}

fn strings(a: &J) -> Vec<String> {
    a.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

/// A side as asked: the names of its sources (empty: every one) and its kinds.
fn side(a: &J) -> (Vec<String>, Vec<String>) {
    (strings(&a["sources"]), clash_cats(strings(&a["cats"])))
}

/// `refs` or `level` of a side, which only the project's elements have.
fn narrowed(a: &J) -> bool {
    a["refs"].is_array() || !a["level"].is_null()
}

pub(super) fn clash(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let (sa, ka) = side(&a["a"]);
    let (sb, kb) = side(&a["b"]);
    let by = match a["group_by"].as_str() {
        None => GroupBy::Element,
        Some(s) => GroupBy::parse(s).ok_or("group_by is element, level or system")?,
    };
    let clearance = a["clearance"].as_f64().unwrap_or(0.0).max(0.0);
    let links = c.ed.model.links().map_err(|e| e.to_string())?;
    // levels and refs are the project's: the caller has limited the sets to it
    let mut narrow: Option<(ClashSide, ClashSide)> = None;
    let (mut sa, mut sb) = (sa, sb);
    if narrowed(&a["a"]) || narrowed(&a["b"]) {
        let other = sa.iter().chain(&sb).any(|s| s != "host");
        let open = sa.is_empty() || sb.is_empty();
        if other || (open && !links.is_empty()) {
            return Err("refs and level are for the project alone: give sources [\"host\"] on both sides".into());
        }
        if clearance > 0.0 {
            return Err("clearance takes whole categories, not refs or level".into());
        }
        narrow = Some((clash_refs(&c.ed.model, clash_side(&a["a"])?)?, clash_refs(&c.ed.model, clash_side(&a["b"])?)?));
        sa = vec!["host".into()];
        sb = vec!["host".into()];
    }
    let asked: BTreeSet<String> = sa.iter().chain(&sb).cloned().collect();
    // an empty side takes every source
    let open = sa.is_empty() || sb.is_empty();
    let levels: Vec<(String, f64)> = c.ed.levels().into_iter().map(|(_, n, z)| (n, z)).collect();
    let prog = super::tool_progress::current(&c.tools_now);
    let stop = || cx.cancel.is_cancelled() || ddc_geom::cancel::requested();
    let phase = |key: &str| {
        if let Some(p) = &prog {
            p.set_detail(&format!("clash|{key}"));
        }
    };
    let fed = federation(
        &c.ed.model,
        &levels,
        &mut Reads {
            wanted: &|key, label| {
                open || asked.iter().any(|x| x == label || x == key || (key != HOST && links_named(&links, key, x)))
            },
            module: &installed_module,
            cache: c.ed.project.path().map(crate::links_ui::cache::dir_for),
            step: &mut |_| phase("job.stage.meshes"),
            stop: &stop,
        },
    )?;
    // a source that could not be read is named whatever else the answer says
    let failed: Vec<String> = fed.failed.iter().map(|(n, why)| format!("{n}: {why}")).collect();
    let unread = if failed.is_empty() { String::new() } else { format!("not checked: {}; ", failed.join(", ")) };
    let keys = |names: &[String]| -> Result<Vec<String>, String> {
        let mut out = vec![];
        for n in names {
            if n == "host" {
                out.push(HOST.to_string());
                continue;
            }
            let found: Vec<&String> = fed
                .labels
                .iter()
                .filter(|(key, label)| *label == n || *key == n || links_named(&links, key, n))
                .map(|(key, _)| key)
                .collect();
            if found.is_empty() {
                return Err(format!("{unread}no linked model {}; get the names from the links, or use host", fmt::text(n)));
            }
            out.extend(found.into_iter().cloned());
        }
        Ok(out)
    };
    let mut test = CoordTest {
        name: "ask".into(),
        a: CoordSet { sources: keys(&sa)?, kinds: ka },
        b: CoordSet { sources: keys(&sb)?, kinds: kb },
        ..CoordTest::default()
    };
    test.rules.tolerance = a["tolerance"].as_f64().unwrap_or(0.0);
    test.rules.clearance = clearance;
    // nothing the caller did not limit is left out
    test.rules.within_source = true;
    let have: BTreeSet<&str> = fed.elems.iter().map(|e| e.kind.as_str()).collect();
    // a mistyped kind must not read as "no clashes"
    let known = |k: &&String| have.contains(k.as_str()) || ddc_model::CLASH_CATS.contains(&k.as_str());
    if let Some(bad) = test.a.kinds.iter().chain(&test.b.kinds).find(|k| !known(k)) {
        return Err(format!("{unread}no element of kind {}; the models hold {}", fmt::text(bad), have.iter().copied().collect::<Vec<_>>().join(", ")));
    }
    phase("clash.running");
    let hits = find(&c.ed.model, &fed, &test, narrow, &|done, total| {
        if let Some(p) = &prog {
            p.set_total(total as u64);
            p.set(done as u64);
        }
        !stop()
    })
    .map_err(|e| e.to_string())?;
    // door travel is the project's own check, whatever else was asked
    let project = fed.loaded.contains(HOST) && (open || asked.contains("host"));
    let motion = a["motion"].as_bool() == Some(true);
    if project && motion {
        follow_motion(c, cx)?;
    }
    let all: Vec<CoordClash> = hits
        .into_iter()
        .map(|h| CoordClash { a: h.a, b: h.b, lo: h.lo, hi: h.hi, gap: h.gap, ..CoordClash::default() })
        .collect();
    let groups = coord_groups(&all, by);
    let said = |r: &CoordRef| format!("{}:{}:{}", fed.label(&r.source), r.kind, r.id);
    // a group's key names its sources by their keys
    let named = |key: &str| fed.labels.iter().fold(key.to_string(), |s, (k, l)| s.replace(k.as_str(), l)).replace(":/", ":host/");
    let list: Vec<J> = groups
        .iter()
        .take(GROUPS)
        .map(|g| {
            let pairs: Vec<J> = g.items.iter().take(EXAMPLES).map(|&i| json!([said(&all[i].a), said(&all[i].b)])).collect();
            let at: Vec<J> = (0..3).map(|k| json!(fmt::num((g.lo[k] + g.hi[k]) / 2.0))).collect();
            let size: Vec<J> = (0..3).map(|k| json!(fmt::num(g.hi[k] - g.lo[k]))).collect();
            json!({"group": named(&g.key), "n": g.items.len(), "at": at, "size": size, "pairs": pairs})
        })
        .collect();
    let mut o = out(c);
    o.put("total", &json!(all.len()));
    o.put("groups_total", &json!(groups.len()));
    o.put("units", &json!({"at": "m", "size": "m"}));
    o.put("checked", &json!(fed.loaded.iter().map(|s| fed.label(s)).collect::<Vec<_>>()));
    if !failed.is_empty() {
        o.put("not_checked", &json!(failed));
    }
    if groups.len() > list.len() {
        o.put("shown", &json!(format!("showing {} of {} groups", list.len(), groups.len())));
    }
    if project {
        motion_answer(c, &mut o)?;
        if motion && fed.loaded.len() > 1 {
            o.put_own("motion_not_checked_links", &json!("door travel is followed for the project's moving parts only, not for those of linked models"));
        }
    } else if motion {
        o.put_own("motion_not_checked", &json!("door travel is followed for the project's moving parts only: the sources asked leave the project out"));
    }
    o.list("groups", &list);
    Ok(o.finish().into())
}

/// Whether the link of `key` carries the plain name `name` (a doubled name takes each of them).
fn links_named(links: &[ddc_model::links::Link], key: &str, name: &str) -> bool {
    links.iter().any(|l| l.name == name && ddc_model::coord::coord_link_key(l) == key)
}

#[cfg(test)]
mod tests;
