// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The `clash` tool across linked models: grouped findings, read-only.

use std::collections::BTreeSet;

use ddc_ai::CallCx;
use ddc_model::coord::{coord_groups, coord_status_name, CoordClash, CoordGroup, CoordRef, CoordSet, CoordStatus, CoordTest, GroupBy, HOST};
use ddc_model::ClashSide;
use serde_json::{json, Value as J};

use super::fmt;
use super::session::{Core, Done, FromWorker};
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

/// A change to one group of saved clashes, waiting for the person's Save.
#[derive(Clone, Debug, PartialEq)]
pub struct ReviewDraft {
    pub test: String,
    pub pairs: Vec<(String, String)>,
    /// `Some(true)` accepts, `Some(false)` reopens.
    pub accept: Option<bool>,
    pub why: String,
    pub assignee: Option<String>,
    pub comment: Option<String>,
    /// Who wrote the draft; the person who saves it is recorded as having decided.
    pub drafted_by: String,
}

impl ReviewDraft {
    /// Writes the draft as `person`; how many clashes of it were still there to take it.
    pub fn save(&self, m: &ddc_model::Model, person: &str) -> Result<usize, ddc_model::Error> {
        let person = if person.trim().is_empty() { "user" } else { person.trim() };
        let by = format!("{person} ({})", self.drafted_by);
        let mut taken = None;
        if let Some(accept) = self.accept {
            let n = m.coord_accept(&self.test, &self.pairs, accept, &by, &self.why)?;
            if n == 0 {
                return Ok(0);
            }
            taken = Some(n);
        }
        if self.assignee.is_some() || self.comment.is_some() {
            let n = m.coord_review(&self.test, &self.pairs, self.assignee.as_deref(), self.comment.as_deref(), &by)?;
            taken = taken.or(Some(n));
        }
        Ok(taken.unwrap_or(0))
    }
}

fn grouping(a: &J) -> Result<GroupBy, String> {
    match a["group_by"].as_str() {
        None => Ok(GroupBy::Element),
        Some(s) => GroupBy::parse(s).ok_or_else(|| "group_by is element, level or system".to_string()),
    }
}

/// The saved clashes of a test and their groups; settled ones are grouped too.
fn saved(c: &Core, a: &J) -> Result<(Vec<CoordClash>, Vec<CoordGroup>), String> {
    let name = a["test"].as_str().unwrap_or_default();
    let tests = c.ed.model.coord_tests().map_err(|e| e.to_string())?;
    if !tests.iter().any(|t| t.name == name) {
        let have: Vec<String> = tests.iter().map(|t| fmt::text(&t.name)).collect();
        return Err(format!("no clash test {}; the saved ones: {}", fmt::text(name), have.join(", ")));
    }
    let all = c.ed.model.coord_clashes(name).map_err(|e| e.to_string())?;
    let open: Vec<CoordClash> = all.iter().map(|x| CoordClash { status: CoordStatus::New, ..x.clone() }).collect();
    let groups = coord_groups(&open, grouping(a)?);
    Ok((all, groups))
}

pub(super) fn list(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let mut o = out(c);
    if a["test"].as_str().is_none() {
        let mut rows = vec![];
        for t in c.ed.model.coord_tests().map_err(|e| e.to_string())? {
            let all = c.ed.model.coord_clashes(&t.name).map_err(|e| e.to_string())?;
            let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
            for x in &all {
                *counts.entry(coord_status_name(x.status)).or_default() += 1;
            }
            rows.push(json!({"test": t.name, "clashes": counts}));
        }
        o.list("tests", &rows);
        return Ok(o.finish().into());
    }
    let (all, groups) = saved(c, a)?;
    let want = a["status"].as_str();
    let rows: Vec<J> = groups
        .iter()
        .filter(|g| want.is_none_or(|w| g.items.iter().any(|&i| coord_status_name(all[i].status) == w)))
        .map(|g| {
            let of = |f: &dyn Fn(&CoordClash) -> String| {
                g.items.iter().map(|&i| f(&all[i])).filter(|s| !s.is_empty()).collect::<BTreeSet<String>>()
            };
            let mut notes: Vec<_> = g.items.iter().flat_map(|&i| &all[i].history).filter(|h| !h.text.is_empty()).collect();
            notes.sort_by_key(|h| std::cmp::Reverse(h.at));
            let mut seen = BTreeSet::new();
            notes.retain(|h| seen.insert((&h.who, &h.text)));
            let comments: Vec<J> = notes.iter().take(EXAMPLES).map(|h| json!({"by": h.who, "text": h.text})).collect();
            let pairs: Vec<J> = g
                .items
                .iter()
                .take(EXAMPLES)
                .map(|&i| json!([format!("{}:{}", all[i].a.kind, all[i].a.id), format!("{}:{}", all[i].b.kind, all[i].b.id)]))
                .collect();
            json!({"group": g.key, "n": g.items.len(), "status": of(&|x| coord_status_name(x.status).to_string()), "assignee": of(&|x| x.assignee.clone()), "comments": comments, "pairs": pairs})
        })
        .collect();
    o.put("total", &json!(rows.len()));
    let shown = &rows[..rows.len().min(GROUPS)];
    if shown.len() < rows.len() {
        o.put("shown", &json!(format!("showing {} of {} groups", shown.len(), rows.len())));
    }
    o.list("groups", shown);
    Ok(o.finish().into())
}

pub(super) fn review(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let (all, groups) = saved(c, a)?;
    let key = a["group"].as_str().unwrap_or_default();
    let group = groups.iter().find(|g| g.key == key).ok_or("no such group; take the key from list_clashes with the same group_by")?;
    let word = |k: &str| a[k].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let accept = match a["status"].as_str() {
        None => None,
        Some("accepted") => Some(true),
        Some("open") => Some(false),
        Some(_) => return Err("status is open or accepted; a run of the test sets the others".to_string()),
    };
    let why = word("why").unwrap_or_default();
    if accept == Some(true) && why.is_empty() {
        return Err("accepting needs why".to_string());
    }
    let draft = ReviewDraft {
        test: a["test"].as_str().unwrap_or_default().to_string(),
        pairs: group.items.iter().map(|&i| (all[i].a.key(), all[i].b.key())).collect(),
        accept,
        why,
        // an empty name takes the person off
        assignee: a["assignee"].as_str().map(|s| s.trim().to_string()),
        comment: word("comment"),
        drafted_by: cx.actor.to_string(),
    };
    if draft.accept.is_none() && draft.assignee.is_none() && draft.comment.is_none() {
        return Err("give a status, an assignee or a comment".to_string());
    }
    let n = draft.pairs.len();
    c.audit_as(cx.actor, "tool_write", Some(format!("clashes {}", fmt::clip(&draft.test, 60))), None, "ok");
    c.send(FromWorker::ClashReview(Box::new(draft)));
    let mut o = out(c);
    o.put("clashes", &json!(n));
    o.put("status", &json!("awaiting_confirmation"));
    o.put("note", &json!(crate::ai::session::AWAITING_CARD_SAVE));
    Ok(o.finish().into())
}

#[cfg(test)]
mod tests;
