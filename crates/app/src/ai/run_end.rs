// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The end of a run without a window: what really happened, taken from the model and not from
//! the assistant's words, the undo of its own last change, and the family drafts it left.

use super::plan::PlanView;
use crate::editor::{Editor, OpFn};
use ddc_model::{AuditEntry, ElKey, Model};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Names written out in one list; the rest is counted.
const NAMED: usize = 40;

/// Words that mark a Latin-script request as English.
const ENGLISH: [&str; 14] = [
    "the", "and", "of", "to", "all", "with", "is", "what", "how", "make", "draw", "delete",
    "change", "add",
];

/// The language to answer in, read from the request alone: level and type names do not count.
pub fn answer_language(request: &str) -> &'static str {
    let count = |lo: char, hi: char| request.chars().filter(|c| (lo..=hi).contains(c)).count();
    if count('\u{3040}', '\u{30ff}') > 0 {
        return "Japanese";
    }
    if count('\u{ac00}', '\u{d7a3}') > 0 {
        return "Korean";
    }
    let letters = request.chars().filter(|c| c.is_alphabetic()).count();
    if count('\u{400}', '\u{4ff}') * 2 > letters {
        return "the language of the request (Cyrillic script)";
    }
    let low = request.to_lowercase();
    if request.is_ascii()
        && low
            .split(|c: char| !c.is_alphabetic())
            .any(|w| ENGLISH.contains(&w))
    {
        return "English";
    }
    "the language of the request, not of names in the model"
}

/// Fewer letters than this say too little about the language of a request.
const SHORT_LETTERS: usize = 12;

/// The language to answer in: that of the request; the interface language `ui` (a locale code)
/// when the request is short or mixes scripts and so says too little.
pub fn answer_language_for(request: &str, ui: &str) -> String {
    let letters: Vec<char> = request.chars().filter(|c| c.is_alphabetic()).collect();
    let share = |f: fn(char) -> bool| {
        letters.iter().filter(|c| f(**c)).count() * 100 / letters.len().max(1)
    };
    let cyrillic = share(|c| ('\u{400}'..='\u{4ff}').contains(&c));
    let cjk =
        share(|c| ('\u{3040}'..='\u{30ff}').contains(&c) || ('\u{ac00}'..='\u{d7a3}').contains(&c));
    let latin = share(|c| c.is_ascii_alphabetic() || ('\u{c0}'..='\u{24f}').contains(&c));
    let mixed = [cyrillic, cjk, latin].iter().filter(|s| **s >= 25).count() > 1;
    let low = request.to_lowercase();
    let english = request.is_ascii()
        && low
            .split(|c: char| !c.is_alphabetic())
            .any(|w| ENGLISH.contains(&w));
    let short = latin >= 75 && letters.len() < SHORT_LETTERS && !english;
    if mixed || short {
        return format!("the interface language ({ui})");
    }
    answer_language(request).to_string()
}

/// The journal step of the assistant's own last change and what it was; refused when the last
/// step is anyone else's.
pub fn own_last(m: &Model) -> Result<(i64, String), String> {
    let last = m
        .last_op_seq()
        .map_err(|e| e.to_string())?
        .ok_or("there is nothing to undo")?;
    let log = m.audit_list(0, usize::MAX).map_err(|e| e.to_string())?;
    for (seq, _, e) in log.into_iter().rev() {
        let own = e.op_seq == Some(last) && e.event == "apply" && e.status.starts_with("ok");
        if own && m.audit_op_live(seq).map_err(|e| e.to_string())? {
            return Ok((
                last,
                format!("step {last} ({})", e.plan.unwrap_or_default()),
            ));
        }
    }
    Err("the last change was not made by the assistant: only its own last change can be undone here".into())
}

/// Number of rows of one model table.
fn rows(m: &Model, table: &str) -> Option<i64> {
    let plain = !table.is_empty() && table.chars().all(|c| c.is_ascii_lowercase() || c == '_');
    if !plain {
        return None;
    }
    m.sql()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .ok()
}

fn exists(m: &Model, k: &ElKey) -> bool {
    rows(m, &k.0).is_some()
        && m.sql()
            .query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM {} WHERE id=?1)", k.0),
                [k.1],
                |r| r.get(0),
            )
            .unwrap_or(false)
}

/// Element tables an undo reports.
const TABLES: [&str; 20] = [
    "wall",
    "opening",
    "slab",
    "room",
    "col",
    "beam",
    "roof",
    "ceiling",
    "stair",
    "railing",
    "curtain_wall",
    "mep_run",
    "comp",
    "shaft",
    "grid",
    "level",
    "steel_conn",
    "solid",
    "mass",
    "mesh",
];

fn ids(m: &Model) -> BTreeMap<&'static str, BTreeSet<i64>> {
    let mut out = BTreeMap::new();
    for t in TABLES {
        let Ok(mut st) = m.sql().prepare(&format!("SELECT id FROM {t}")) else {
            continue;
        };
        if let Ok(found) = st.query_map([], |r| r.get::<_, i64>(0)) {
            out.insert(t, found.filter_map(Result::ok).collect());
        };
    }
    out
}

fn named(keys: &[String]) -> String {
    let more = keys.len().saturating_sub(NAMED);
    let mut t = keys
        .iter()
        .take(NAMED)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if more > 0 {
        t.push_str(&format!(" and {more} more"));
    }
    t
}

/// Takes back step `seq` when it still is the assistant's own last change; the lines say what
/// the model has now, read from the model itself.
pub fn undo(ed: &mut Editor, seq: i64) -> Result<Vec<String>, String> {
    let (own, what) = own_last(&ed.model)?;
    if own != seq {
        return Err("the last change is another one now: nothing was undone".into());
    }
    take_back(ed, seq, what)
}

/// Rolls the journal back to before step `seq` (the newest one) and reloads the editor; `what`
/// names the step in the first line. The caller decided that the step may go.
pub fn take_back(ed: &mut Editor, seq: i64, what: String) -> Result<Vec<String>, String> {
    let before = ids(&ed.model);
    let head = ed.model.change_head();
    ed.model.rollback_to(seq - 1).map_err(|e| e.to_string())?;
    ed.reload().map_err(|e| e.to_string())?;
    let after = ids(&ed.model);
    let touched = ed.model.changes_since(head);
    let mut out = vec![format!("undone: {what}")];
    for (t, was) in &before {
        let Some(now) = after.get(t) else {
            continue;
        };
        let same: BTreeSet<i64> = touched
            .rows
            .get(*t)
            .map(|s| {
                s.iter()
                    .copied()
                    .filter(|i| was.contains(i) && now.contains(i))
                    .collect()
            })
            .unwrap_or_default();
        let gone: BTreeSet<i64> = was.difference(now).copied().collect();
        let back: BTreeSet<i64> = now.difference(was).copied().collect();
        for (word, v) in [("removed", gone), ("back", back), ("as before", same)] {
            if !v.is_empty() {
                let keys: Vec<String> = v.iter().map(|i| format!("{t}:{i}")).collect();
                out.push(format!("{word}: {}", named(&keys)));
            }
        }
        if was.len() != now.len() {
            out.push(format!("{t}: {} before, {} now", was.len(), now.len()));
        }
    }
    Ok(out)
}

/// What the plan deletes, read before the Apply.
#[derive(Debug, Default)]
pub struct Deletes {
    keys: Vec<(ElKey, String)>,
    before: BTreeMap<String, i64>,
    more: bool,
}

pub fn deletes(m: &Model, p: &PlanView) -> Deletes {
    let keys: Vec<(ElKey, String)> = p
        .diff
        .iter()
        .filter(|e| e.kind == ddc_model::RowKind::Deleted)
        .map(|e| {
            (
                e.key.clone(),
                format!("{} ({}:{})", e.label, e.key.0, e.key.1),
            )
        })
        .collect();
    let before = keys
        .iter()
        .filter_map(|(k, _)| Some((k.0.clone(), rows(m, &k.0)?)))
        .collect();
    Deletes {
        keys,
        before,
        more: p.truncated,
    }
}

impl Deletes {
    /// The deleted elements by name and the counts before and after, checked in the model.
    pub fn lines(&self, m: &Model) -> Vec<String> {
        if self.keys.is_empty() {
            return vec![];
        }
        let (mut gone, mut kept) = (vec![], vec![]);
        for (k, label) in &self.keys {
            if exists(m, k) {
                kept.push(label.clone());
            } else {
                gone.push(label.clone());
            }
        }
        let mut out = vec![format!(
            "deleted, with everything attached, {}: {}",
            gone.len(),
            named(&gone)
        )];
        if self.more {
            out.push("the list is only the first page of the changes".into());
        }
        if !kept.is_empty() {
            out.push(format!(
                "still in the model, {}: {}",
                kept.len(),
                named(&kept)
            ));
        }
        for (t, b) in &self.before {
            if let Some(a) = rows(m, t) {
                out.push(format!("{t}: {b} before, {a} after"));
            }
        }
        out
    }
}

/// A family the assistant drafted: nothing of it is in the project until it is accepted.
#[derive(Clone, Debug, Default)]
pub struct Draft {
    pub name: String,
    pub text: String,
    /// Lines of the draft against the project's family, `+` new and `-` old.
    pub diff: Vec<String>,
    /// Changes to existing types, parameters and bodies the request does not name.
    pub unasked: Vec<String>,
    pub accepted: bool,
    pub refused: Option<String>,
}

/// What a definition line is about: `param Width`, `type 1600`, `extrude Board`.
fn subject(line: &str) -> Option<(&str, &str)> {
    let (word, rest) = line.trim().split_once(char::is_whitespace)?;
    let rest = rest.trim();
    let name = match rest.strip_prefix('"') {
        Some(q) => q.split('"').next()?,
        None => rest
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .next()?,
    };
    let name = if word == "family" {
        rest.trim_matches('"')
    } else {
        name
    };
    (!name.is_empty() && !word.starts_with('#')).then_some((word, name))
}

pub fn draft(m: &Model, name: String, text: String, request: &str) -> Draft {
    // the load goes by the family line, whatever the draft is called
    let family = text
        .lines()
        .filter_map(subject)
        .find(|s| s.0 == "family")
        .map(|s| s.1.to_string());
    let name = family.unwrap_or(name);
    let base = super::fam_tools::project_def(m, &name).unwrap_or_default();
    let lines = |t: &str| -> Vec<String> {
        t.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect()
    };
    let (old, new) = (lines(&base), lines(&text));
    let removed: Vec<&String> = old.iter().filter(|l| !new.contains(l)).collect();
    let added: Vec<&String> = new.iter().filter(|l| !old.contains(l)).collect();
    let asked = request.to_lowercase();
    let mut unasked = vec![];
    for l in &removed {
        let Some((w, n)) = subject(l) else {
            continue;
        };
        if asked.contains(&n.to_lowercase()) {
            continue;
        }
        unasked.push(match added.iter().find(|a| subject(a) == Some((w, n))) {
            Some(a) => format!("{w} {n}: {l} -> {a}"),
            None => format!("{w} {n}: removed ({l})"),
        });
    }
    let mut diff: Vec<String> = removed.iter().map(|l| format!("- {l}")).collect();
    diff.extend(added.iter().map(|l| format!("+ {l}")));
    Draft {
        name,
        text,
        diff,
        unasked,
        ..Draft::default()
    }
}

/// Loads an accepted draft as one undo step; with changes nobody asked for only when allowed.
pub fn accept(ed: &mut Editor, d: &mut Draft, allow_unasked: bool) -> Result<(), String> {
    if !d.unasked.is_empty() && !allow_unasked {
        let e = format!(
            "the draft also changes what the request does not name: {}",
            d.unasked.join("; ")
        );
        d.refused = Some(e.clone());
        return Err(e);
    }
    let text = d.text.clone();
    let op = OpFn(Arc::new(
        move |m: &mut Model| -> Result<(), ddc_model::Error> {
            m.load_family_def(&text, true).map(|_| ())
        },
    ));
    if let Err(e) = ed.run_op(op) {
        d.refused = Some(e.to_string());
        return Err(e.to_string());
    }
    d.accepted = true;
    let e = AuditEntry {
        session: format!("cli-{}", ddc_model::process_id()),
        actor: "user".into(),
        event: "apply".into(),
        plan: Some(format!("family={}", d.name)),
        op_seq: ed.model.last_op_seq().ok().flatten(),
        status: "ok".into(),
        ..AuditEntry::default()
    };
    super::session::audit_write(&ed.model, &e);
    Ok(())
}

#[cfg(test)]
#[path = "run_end_tests.rs"]
mod tests;
