// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The write, check, fix loop of `family_draft`: the model gets the report of the pipeline (codes,
//! lines, hints) and only an excerpt of the lines around each finding, never the whole text again.
//! The loop is bounded by `RepairPolicy`; what is not fixed is shown to the person with what to
//! clarify. Nothing here runs the text: it is data checked by `component::validate`.

use crate::convo::estimate_text_tokens;
use crate::family_draft::{draft, Drafted, Refusal};
use crate::refusal;
use crate::registry::{cut, CmdError};
use ddc_model::refusal::{Refusal as Refused, RefusalCode};
use std::collections::HashMap;
use web_time::{Duration, Instant};
use serde_json::{json, Value as J};

/// The family DSL reference for the model: the docstrings of the parser, verbatim.
pub const DSL_REFERENCE: &str = include_str!("../data/family_dsl.md");

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RepairPolicy {
    pub max_rounds: u32,
    /// Estimated tokens of the texts and replies of the loop.
    pub max_tokens: u64,
    pub stop_on_same_findings: bool,
}

impl Default for RepairPolicy {
    fn default() -> Self {
        RepairPolicy {
            max_rounds: 3,
            max_tokens: 40_000,
            stop_on_same_findings: true,
        }
    }
}

/// Lines of context around a finding.
const AROUND: usize = 3;
/// Characters of one excerpt line or text field once a round must be made smaller.
const MAX_LINE_CHARS: usize = crate::limits::REPAIR_LINE.us();
/// The same when even one finding is too long.
const TIGHT: usize = 24;
/// Most bytes of the findings in the reply of one round; `fitted` bounds the reply itself.
pub const MAX_REPAIR_DETAIL: usize = crate::limits::REPAIR_DETAIL.us();
const MAX_FINDINGS_SHOWN: usize = crate::limits::REPAIR_SHOWN.us();

#[derive(Clone, Debug, Default)]
pub struct RepairState {
    pub policy: RepairPolicy,
    pub rounds: u32,
    pub tokens: u64,
    last: Option<Vec<String>>,
    /// The last text drafted (accepted or refused): the base a `patch` edits.
    pub text: Option<String>,
    /// Last text that passed, by draft id: `load_family` takes it without the text.
    pub good: Option<(String, String)>,
}

/// What the host tells the model after a refused draft.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Fix and try again: the report with excerpts.
    Fix(J),
    /// Stop and ask the person: why, the report and what to clarify.
    Stop(J),
}

fn clarify(code: &str) -> &'static str {
    match code {
        "sketch_conflict" => "Which of the marked dimensions is the one that must hold?",
        "unknown_ref" => "Which parameter or plane did you mean by the unknown name?",
        "parse_error" => "Which statement was meant on the marked line?",
        "formula_cycle" => "Which of the looping parameters is the independent one?",
        "type_fails" | "flex_fails" => "Which values must the catalog types take?",
        "zero_volume" | "nonmanifold" => "What are the real sizes of the marked body?",
        "too_large" => "What is the real size, and in which units?",
        "budget" => "Which parts can be left out or made a separate family?",
        _ => "What should the family do that the definition does not yet?",
    }
}

/// The error findings of a report as stable signatures (code and lines).
fn signature(report: &J) -> Vec<String> {
    let mut v: Vec<String> = report["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| f["severity"] == "error")
        .map(|f| format!("{}@{}", f["code"].as_str().unwrap_or(""), f["lines"]))
        .collect();
    v.sort();
    v
}

fn errors(report: &J) -> impl Iterator<Item = &J> {
    report["findings"].as_array().into_iter().flatten().filter(|f| f["severity"] == "error")
}

/// The 1-based lines a finding names.
fn named(f: &J) -> Vec<usize> {
    f["lines"].as_array().into_iter().flatten().filter_map(|l| l.as_u64().map(|l| l as usize)).collect()
}

/// The error findings with `around` lines of context, context and texts cut to `width` characters.
/// A statement a shown finding names is never cut: the model patches it from what it reads.
fn excerpts(text: &str, report: &J, around: usize, width: usize) -> Vec<J> {
    let lines: Vec<&str> = text.lines().collect();
    let short = |v: &J| match v.as_str() {
        Some(s) if width < usize::MAX => J::String(cut(s.trim_end(), width)),
        _ => v.clone(),
    };
    let stmts = ddc_geom::component::doc::stmts(text);
    // a line of a multi-line statement stands for the whole statement; a begin block is not one
    let whole = |l: usize| match stmts.iter().find(|s| s.head != "begin" && (s.first + 1..=s.last + 1).contains(&l)) {
        Some(s) => s.first + 1..=s.last + 1,
        None => l..=l,
    };
    let faulty: Vec<usize> = errors(report).take(MAX_FINDINGS_SHOWN).flat_map(named).flat_map(whole).collect();
    errors(report)
        .take(MAX_FINDINGS_SHOWN)
        .map(|f| {
            let at = named(f);
            let mut shown: Vec<usize> = vec![];
            for l in at.iter().take(4) {
                for k in (l.saturating_sub(around).max(1)..=(l + around).min(lines.len())).chain(whole(*l)) {
                    if k >= 1 && k <= lines.len() && !shown.contains(&k) {
                        shown.push(k);
                    }
                }
            }
            shown.sort_unstable();
            let rows: Vec<J> = shown
                .iter()
                .map(|&k| {
                    let row = J::String(lines[k - 1].to_string());
                    json!({ "line": k, "text": if faulty.contains(&k) { row } else { short(&row) } })
                })
                .collect();
            json!({ "code": f["code"], "lines": f["lines"], "msg": short(&f["msg"]), "hint": short(&f["hint"]), "excerpt": rows })
        })
        .collect()
}

/// A line shown for one finding is not repeated for the next: `lines` still names it.
fn once(mut findings: Vec<J>) -> J {
    let mut seen: Vec<Option<u64>> = vec![];
    for f in &mut findings {
        let Some(o) = f.as_object_mut() else { continue };
        let mut empty = false;
        if let Some(rows) = o.get_mut("excerpt").and_then(J::as_array_mut) {
            rows.retain(|r| {
                let line = r["line"].as_u64();
                let new = !seen.contains(&line);
                if new {
                    seen.push(line);
                }
                new
            });
            empty = rows.is_empty();
        }
        if empty {
            o.remove("excerpt");
        }
    }
    J::Array(findings)
}

/// Drops the last entry of a list that has more than one and counts it beside the list.
fn drop_last(o: &mut J, list: &str, more: &str) -> bool {
    let Some(a) = o.get_mut(list).and_then(J::as_array_mut).filter(|a| a.len() > 1) else {
        return false;
    };
    a.pop();
    let n = o[more].as_u64().unwrap_or(0) + 1;
    o[more] = json!(n);
    true
}

/// The refusal of a round whose whole reply, local repair included, is within the error reply
/// budget. The note, the progress and the questions are never cut: less context goes first, then
/// long context lines, then the last entries of the longer list, counted. A faulty statement is
/// sent whole or not at all.
fn fitted(code: RefusalCode, mut m: J, text: &str, report: &J) -> Refused {
    let made = |m: &J| refusal::of(code).detail(m.to_string());
    let size = |v: Option<&J>| v.map_or(0, |v| v.to_string().len());
    let fits = |m: &J| {
        size(m.get("findings")) <= MAX_REPAIR_DETAIL
            && CmdError::refused(made(m)).whole_text().len() <= crate::limits::ERROR_REPLY.us()
    };
    for (around, width) in [(AROUND, usize::MAX), (1, MAX_LINE_CHARS), (0, MAX_LINE_CHARS)] {
        m["findings"] = once(excerpts(text, report, around, width));
        if fits(&m) {
            return made(&m);
        }
    }
    if let Some(changes) = m.get_mut("auto_repair").and_then(|a| a["changes"].as_array_mut()) {
        for c in changes {
            *c = json!(cut(c.as_str().unwrap_or_default(), MAX_LINE_CHARS));
        }
    }
    let fewer_changes = |m: &mut J| m.get_mut("auto_repair").is_some_and(|a| drop_last(a, "changes", "changes_more"));
    while !fits(&m) {
        let changes_longer = size(m["auto_repair"].get("changes")) > size(m.get("findings"));
        if !((changes_longer && fewer_changes(&mut m))
            || drop_last(&mut m, "findings", "findings_more")
            || fewer_changes(&mut m))
        {
            break;
        }
    }
    if !fits(&m) {
        m["findings"] = J::Array(excerpts(text, report, 0, TIGHT).into_iter().take(1).collect());
    }
    if !fits(&m) {
        if let Some(f) = m["findings"][0].as_object_mut() {
            if f.remove("excerpt").is_some() {
                f.insert("too_long_to_show".into(), json!("patch the whole statement on the named line, from your last text"));
            }
        }
    }
    if !fits(&m) {
        // a family name too long to send whole: the model patches the lines itself
        if let Some(o) = m.as_object_mut() {
            o.remove("auto_repair");
        }
    }
    made(&m)
}

impl RepairState {
    pub fn new(policy: RepairPolicy) -> Self {
        RepairState {
            policy,
            ..Self::default()
        }
    }

    /// A new request of the person, or a draft that passed.
    pub fn reset(&mut self) {
        self.rounds = 0;
        self.tokens = 0;
        self.last = None;
    }

    /// A draft was refused with `report`: fix it, or stop.
    pub fn refused(&mut self, text: &str, report: &J) -> Step {
        self.rounds += 1;
        let sig = signature(report);
        let same = self.last.as_ref() == Some(&sig);
        self.last = Some(sig);
        let body = excerpts(text, report, AROUND, usize::MAX);
        let more = errors(report).count() - body.len();
        self.tokens += estimate_text_tokens(text) + estimate_text_tokens(&J::Array(body.clone()).to_string());
        let progress = json!({ "round": self.rounds, "of": self.policy.max_rounds, "tokens": self.tokens });
        let why = if self.policy.stop_on_same_findings && same {
            Some("same_findings")
        } else if self.rounds >= self.policy.max_rounds {
            Some("rounds")
        } else if self.tokens > self.policy.max_tokens {
            Some("token_budget")
        } else {
            None
        };
        let mut step = match why {
            None => Step::Fix(json!({
                "repair": progress,
                "findings": body,
                "note": "Fix these findings: call family_draft with patch: [only the corrected statement lines]; the rest of the text is kept.",
            })),
            Some(why) => {
                let mut asks: Vec<&str> = vec![];
                for ask in errors(report).filter_map(|f| f["code"].as_str()).map(clarify) {
                    if !asks.contains(&ask) {
                        asks.push(ask);
                    }
                }
                Step::Stop(json!({
                    "repair_stopped": why,
                    "repair": progress,
                    "findings": body,
                    "ask_the_person": asks,
                    "note": "Stop. Tell the person what could not be fixed and ask these questions; do not retry.",
                }))
            }
        };
        if more > 0 {
            if let Step::Fix(m) | Step::Stop(m) = &mut step {
                m["findings_more"] = json!(more);
            }
        }
        step
    }

    /// A text `family_validate` passed, kept for `load_family`; its id is the family name.
    pub fn passed(&mut self, text: &str) -> String {
        let id = family_name(text);
        self.text = Some(text.to_string());
        self.good = Some((id.clone(), text.to_string()));
        id
    }

    /// A local repair of a refused text, when one passes: kept for `load_family` by draft id, with
    /// every change named. Nothing is applied until that call.
    pub fn offer(&mut self, text: &str) -> Option<J> {
        let fixed = repaired(text)?;
        if !crate::family_check::report(&fixed.text).ok {
            return None;
        }
        let id = family_name(&fixed.text);
        self.good = Some((id.clone(), fixed.text.clone()));
        let changes: Vec<String> = fixed.notes.iter().map(|n| n.to_string()).collect();
        Some(json!({
            "draft_id": id,
            "changes": changes,
            "note": "A repaired copy is kept. To take it: load_family with draft, and tell the person every change. Or patch the lines yourself.",
        }))
    }

    /// The text `draft` would check for these arguments: a patch applied to its base.
    pub fn text_of(&self, args: &J, project: &dyn Fn(&str) -> Option<String>) -> Result<String, String> {
        let Some(p) = args.get("patch") else {
            return args["text"].as_str().map(str::to_string).ok_or_else(|| "family_draft needs text, or patch".into());
        };
        let base = match args["text"].as_str() {
            Some(t) => t.to_string(),
            None => {
                let fam = args["base_family"].as_str();
                // a text of another family is never the base
                self.text
                    .clone()
                    .filter(|t| fam.is_none_or(|n| family_name(t) == n))
                    .or_else(|| fam.and_then(project))
            }
                .ok_or("patch edits the last family_draft text or base_family; send text first")?,
        };
        apply_patch(&base, p)
    }

    /// This request has a text of `family` (of any, when none is named): the base of a `patch`.
    pub fn has_text(&self, family: Option<&str>) -> bool {
        self.text.as_ref().is_some_and(|t| family.is_none_or(|n| family_name(t) == n))
    }

    pub fn drafted(&self, id: &str) -> Option<&str> {
        self.good.as_ref().filter(|g| g.0 == id).map(|g| g.1.as_str())
    }

    /// `family_draft` with the loop: the failure text is the wire text of the host.
    pub fn draft(
        &mut self,
        args: &J,
        project: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Drafted, String> {
        let mut with_text = args.clone();
        with_text["text"] = J::String(self.text_of(args, project)?);
        let args = &with_text;
        self.text = args["text"].as_str().map(str::to_string);
        match draft(args, project) {
            Ok(d) => {
                self.reset();
                self.text = Some(d.text.clone());
                self.good = Some((d.name.clone(), d.text.clone()));
                Ok(d)
            }
            Err(Refusal::DraftInvalid(report)) => {
                let text = args["text"].as_str().unwrap_or_default();
                let offer = self.offer(text);
                let (code, mut m) = match self.refused(text, &report) {
                    Step::Fix(m) => (RefusalCode::DraftInvalid, m),
                    Step::Stop(m) => (RefusalCode::RepairStopped, m),
                };
                if let Some(o) = offer {
                    m["auto_repair"] = o;
                }
                Err(refusal::wire(&fitted(code, m, text, &report)))
            }
            Err(other) => Err(other.wire()),
        }
    }
}

/// The local repair of a refused text, when it changes anything.
pub fn repaired(text: &str) -> Option<ddc_geom::component::repair::Repaired> {
    use ddc_geom::component::{parts, repair};
    // it builds the family: once for a text
    if let Some(done) = crate::family_check::kept_repair(text) {
        return done;
    }
    let fixed = repair::repair(&parts::embed(text));
    let fixed = (!fixed.notes.is_empty()).then_some(fixed);
    if !ddc_geom::cancel::requested() {
        crate::family_check::keep_repair(text, fixed.clone());
    }
    fixed
}

fn family_name(text: &str) -> String {
    ddc_geom::component::doc::stmts(text)
        .into_iter()
        .find(|s| s.head == "family")
        .map(|s| s.text[6..].trim().trim_matches('"').to_string())
        .unwrap_or_default()
}

/// Statements whose head alone names them.
const SINGLE: [&str; 8] = ["family", "category", "host", "ifc", "origin", "license", "author", "provenance"];

/// Applies `patch` (statement lines) to a definition text: a line replaces the statement with
/// the same head and name, `-head name` removes one, any other line is added before `begin`.
pub fn apply_patch(base: &str, patch: &J) -> Result<String, String> {
    use ddc_geom::component::doc::stmts;
    let items = patch.as_array().ok_or("patch must be a list of statement lines")?;
    let mut lines: Vec<String> = base.lines().map(str::to_string).collect();
    for it in items {
        let line = it.as_str().ok_or("patch items are statement lines (text)")?.trim();
        if line.contains('\n') {
            return Err("a patch item is one statement on one line".into());
        }
        let text = lines.join("\n");
        let all = stmts(&text);
        let (remove, body) = match line.strip_prefix('-') {
            Some(r) => (true, r.trim()),
            None => (false, line),
        };
        let Some(key) = stmts(body).into_iter().next() else { continue };
        let hit = all.iter().find(|s| {
            s.head == key.head && (SINGLE.contains(&key.head.as_str()) || s.name == key.name)
        });
        match (hit, remove) {
            (Some(s), true) => drop(lines.drain(s.first..=s.last)),
            (Some(s), false) => drop(lines.splice(s.first..=s.last, [body.to_string()])),
            (None, true) => return Err(format!("patch: no statement '{body}' to remove")),
            (None, false) => {
                let at = all.iter().find(|s| s.head == "begin").map_or(lines.len(), |s| s.first);
                lines.insert(at, body.to_string());
            }
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    Ok(out)
}

/// Repair state per actor: an agent over MCP and the in-app assistant do not share rounds, and a
/// state idle for `IDLE` starts over, so an old refusal streak never blocks a new request.
#[derive(Debug, Default)]
pub struct RepairBook {
    by: HashMap<String, (RepairState, Instant)>,
}

pub const IDLE: Duration = Duration::from_secs(600);

impl RepairBook {
    pub fn state(&mut self, actor: &str, now: Instant) -> &mut RepairState {
        let e = self
            .by
            .entry(actor.to_string())
            .or_insert_with(|| (RepairState::default(), now));
        if now.saturating_duration_since(e.1) > IDLE {
            e.0.reset();
            e.0.text = None;
            e.0.good = None;
        }
        e.1 = now;
        &mut e.0
    }

    pub fn reset_all(&mut self) {
        self.by.clear();
    }
}

#[cfg(test)]
mod book_tests {
    use super::*;

    #[test]
    fn patch_replaces_adds_and_removes_statements() {
        let base = "family Desk\ncategory furniture\nparam W length type 1200mm\nextrude Top rect(0, 0, W, 600mm) z(700mm, 740mm)\nextrude Leg rect(0, 0, 40mm, 40mm) z(0, 700mm)\n";
        let p = json!(["param W length type 1600mm", "category generic", "-extrude Leg", "extrude Bolt circle(0, 0, 5mm) z(0, 9mm) grid(2, 2, 1m, 0.5m)"]);
        let t = apply_patch(base, &p).unwrap();
        assert_eq!(t, "family Desk\ncategory generic\nparam W length type 1600mm\nextrude Top rect(0, 0, W, 600mm) z(700mm, 740mm)\nextrude Bolt circle(0, 0, 5mm) z(0, 9mm) grid(2, 2, 1m, 0.5m)\n");
        assert!(apply_patch(base, &json!(["-extrude Ghost"])).is_err());
        assert!(apply_patch(base, &json!("x")).is_err());
    }

    #[test]
    fn patch_edits_licence_and_recipe_lines() {
        let base = "ddcf 3\nfamily A\nlicense CC0-1.0\nprovenance \"own\"\nrecipe \"R\" draft pcs 1\nwork \"R\" s:a pcs 1\nwork \"R\" s:b pcs 2\n";
        let p = json!(["license CC-BY-4.0", "-work \"R\" s:a", "work \"R\" s:b pcs 3", "resource \"R\" s:x material kg 4"]);
        let t = apply_patch(base, &p).unwrap();
        assert_eq!(
            t,
            "ddcf 3\nfamily A\nlicense CC-BY-4.0\nprovenance \"own\"\nrecipe \"R\" draft pcs 1\nwork \"R\" s:b pcs 3\nresource \"R\" s:x material kg 4\n"
        );
        assert!(ddc_geom::component::Family::parse(&t).is_ok());
    }

    #[test]
    fn draft_patch_edits_the_last_text() {
        let mut st = RepairState::default();
        let none = |_: &str| None;
        let bad = json!({ "text": "family Desk\ncategory furniture\nparam W length type 1200mm\nextrude Top rect(0, 0, Wx, 600mm) z(700mm, 740mm) mat(\"Oak\")\n" });
        assert!(st.draft(&bad, &none).is_err());
        let fix = json!({ "patch": ["extrude Top rect(0, 0, W, 600mm) z(700mm, 740mm) mat(\"Oak\")"] });
        let d = st.draft(&fix, &none).unwrap();
        assert!(d.text.contains("rect(0, 0, W, 600mm)") && !d.text.contains("Wx"), "{}", d.text);
        assert!(RepairState::default().draft(&fix, &none).is_err(), "no base");
        assert_eq!(st.drafted("Desk"), Some(d.text.as_str()));
        assert!(st.drafted("Ghost").is_none());
        assert!(st.draft(&json!({}), &none).is_err());
        let table = |n: &str| (n == "Table").then(|| d.text.replace("Desk", "Table"));
        let t = st.draft(&json!({ "base_family": "Table", "patch": ["param W length type 900mm"] }), &table).unwrap();
        assert!(t.text.contains("family Table") && t.text.contains("900mm"), "{}", t.text);
    }

    /// The host sends the text a patch edits together with the family it belongs to.
    #[test]
    fn a_patch_edits_the_text_sent_with_it_not_the_project_family() {
        let mut st = RepairState::default();
        let project = "family Desk\ncategory furniture\nparam W length type 1200mm\nextrude Top rect(0, 0, W, 600mm) z(700mm, 740mm) mat(\"Oak\")\n";
        let known = |n: &str| (n == "Desk").then(|| project.to_string());
        let call = json!({ "text": project.replace("600mm", "650mm"), "patch": ["param W length type 1400mm"], "base_family": "Desk" });
        assert!(!st.has_text(None));
        let d = st.draft(&call, &known).unwrap();
        assert!(d.text.contains("1400mm") && d.text.contains("650mm"), "{}", d.text);
        assert_eq!(d.base_family.as_deref(), Some("Desk"));
        assert!(st.has_text(None) && st.has_text(Some("Desk")) && !st.has_text(Some("Table")));
    }

    #[test]
    fn actors_do_not_share_and_idle_resets() {
        let t0 = Instant::now();
        let mut b = RepairBook::default();
        let rep = json!({ "findings": [{ "code": "unknown_ref", "severity": "error", "lines": [2] }] });
        b.state("agent_a", t0).refused("x
y
", &rep);
        assert_eq!(b.state("agent_a", t0).rounds, 1);
        assert_eq!(b.state("agent_b", t0).rounds, 0, "another actor starts fresh");
        let later = t0 + IDLE + Duration::from_secs(1);
        assert_eq!(b.state("agent_a", later).rounds, 0, "an idle streak does not block a new request");
        b.state("agent_a", later).refused("x
y
", &rep);
        b.reset_all();
        assert_eq!(b.state("agent_a", later).rounds, 0);
    }

    /// Long statement lines next to several errors: the round still fits its budget whole,
    /// with the least context needed, and counts the errors it left out.
    #[test]
    fn a_repair_round_fits_its_budget_and_counts_what_it_left_out() {
        let mat = "mat(\"Oak, natural oiled finish, brushed matt, grade A\")";
        let mut t = String::from("family Desk\ncategory furniture\nparam Height length type 740mm\n");
        for i in 0..8 {
            t.push_str(&format!(
                "extrude Leg{i} rect(LegInsetFromLeftEdge{i}, LegInsetFromFrontEdge{i}, LegInsetFromLeftEdge{i} + 50mm, LegInsetFromFrontEdge{i} + 50mm) z(0, Height - 40mm) {mat}\n"
            ));
        }
        let mut s = RepairState::new(RepairPolicy::default());
        let e = s.draft(&json!({ "text": t }), &|_| None).unwrap_err();
        let r = refusal::from_wire(&e, &|_| None).expect("a typed refusal");
        let detail = r.detail.expect("the round's findings");
        let v: J = serde_json::from_str(&detail).expect("the detail is whole JSON");
        let shown = v["findings"].as_array().expect("findings");
        assert!(!shown.is_empty(), "{detail}");
        let size = J::Array(shown.clone()).to_string().len();
        assert!(size <= MAX_REPAIR_DETAIL, "{size} chars of findings: {detail}");
        assert!(v["note"].is_string(), "{detail}");
        let errors = s.last.as_ref().map_or(0, Vec::len);
        assert_eq!(shown.len() + v["findings_more"].as_u64().unwrap_or(0) as usize, errors, "{detail}");
    }

    const CODES: [&str; 9] = [
        "sketch_conflict", "unknown_ref", "unknown_ref", "parse_error", "formula_cycle", "type_fails", "zero_volume", "too_large", "budget",
    ];

    /// Nine long statements, each with an error of its own.
    fn long_round(fill: &str) -> (String, J) {
        let text: String = (0..9).map(|i| format!("extrude Part{i} rect(0, 0, W{i}, D{i}) mat(\"{}\")\n", fill.repeat(150))).collect();
        let findings: Vec<J> = CODES
            .iter()
            .enumerate()
            .map(|(i, c)| json!({ "code": c, "severity": "error", "lines": [i + 1], "msg": format!("finding<{i}> {}", fill.repeat(200)), "hint": fill.repeat(200) }))
            .collect();
        (text, json!({ "ok": false, "findings": findings }))
    }

    /// The reply as the model reads it, and its detail.
    fn read(r: &Refused) -> (String, J) {
        let t = CmdError::from_text(&refusal::wire(r)).to_text();
        let v: J = serde_json::from_str(&t).expect("JSON");
        let d = serde_json::from_str(v["refused"]["detail"].as_str().expect("detail")).expect("the detail is whole JSON");
        (t, d)
    }

    #[test]
    fn the_whole_reply_fits_with_its_note_questions_and_local_repair() {
        for fill in ["x", "\"", "\u{5b57}"] {
            let (text, report) = long_round(fill);
            for max_rounds in [3, 1] {
                let mut s = RepairState::new(RepairPolicy { max_rounds, ..RepairPolicy::default() });
                let (code, mut m) = match s.refused(&text, &report) {
                    Step::Fix(m) => (RefusalCode::DraftInvalid, m),
                    Step::Stop(m) => (RefusalCode::RepairStopped, m),
                };
                let changes: Vec<String> = (0..30).map(|i| format!("line {i}, Part: {}", fill.repeat(150))).collect();
                m["auto_repair"] = json!({ "draft_id": "Desk", "changes": changes, "note": "take it with load_family" });
                let (t, d) = read(&fitted(code, m.clone(), &text, &report));
                assert!(t.len() <= crate::limits::ERROR_REPLY.us(), "{fill:?}: {} bytes", t.len());
                for k in ["note", "repair", "ask_the_person"] {
                    assert_eq!(d[k], m[k], "{k}: {t}");
                }
                assert_eq!(d["auto_repair"]["draft_id"], "Desk", "{t}");
                let count = |o: &J, list: &str, more: &str| o[list].as_array().map_or(0, Vec::len) as u64 + o[more].as_u64().unwrap_or(0);
                assert_eq!(count(&d, "findings", "findings_more"), 9, "{t}");
                assert_eq!(count(&d["auto_repair"], "changes", "changes_more"), 30, "{t}");
                assert_eq!(t.matches("finding<0>").count(), 1, "a finding is said once: {t}");
            }
        }
    }

    #[test]
    fn the_questions_cover_errors_the_round_does_not_show() {
        let (text, report) = long_round("x");
        let mut s = RepairState::new(RepairPolicy { max_rounds: 1, ..RepairPolicy::default() });
        let Step::Stop(m) = s.refused(&text, &report) else { panic!("the last round stops") };
        let (_, d) = read(&fitted(RefusalCode::RepairStopped, m, &text, &report));
        assert!(d["findings"].as_array().unwrap().len() < CODES.len(), "{d}");
        let asks: Vec<&str> = d["ask_the_person"].as_array().unwrap().iter().filter_map(J::as_str).collect();
        for c in CODES {
            assert_eq!(asks.iter().filter(|a| **a == clarify(c)).count(), 1, "{c}: {asks:?}");
        }
    }

    /// Findings on neighbouring lines share their context: each line is sent once.
    #[test]
    fn a_context_line_is_sent_once() {
        let text = "a1\nb2\nc3\nd4\n";
        let f = |l: u32| json!({ "code": "unknown_ref", "severity": "error", "lines": [l], "msg": "m", "hint": "h" });
        let report = json!({ "findings": [f(2), f(3)] });
        let Step::Fix(m) = RepairState::default().refused(text, &report) else { panic!("the first round fixes") };
        assert_eq!(m["findings"][1]["excerpt"].as_array().map(Vec::len), Some(4), "the side request keeps every excerpt");
        let (_, d) = read(&fitted(RefusalCode::DraftInvalid, m, text, &report));
        for l in ["a1", "b2", "c3", "d4"] {
            assert_eq!(d.to_string().matches(l).count(), 1, "{l}: {d}");
        }
        assert_eq!(d["findings"][1]["lines"], json!([3]));
    }

    #[test]
    fn a_faulty_statement_is_never_cut() {
        let long = format!("extrude Top rect(0, 0, Wx, 600mm) z(700mm, 740mm) mat(\"{}\")", "o".repeat(300));
        let text = format!("family Desk\n# {}\n{long}\n", "c".repeat(300));
        let report = json!({ "findings": [{ "code": "unknown_ref", "severity": "error", "lines": [3], "msg": "m".repeat(2000), "hint": "h" }] });
        for width in [MAX_LINE_CHARS, TIGHT] {
            let f = &excerpts(&text, &report, 1, width)[0];
            assert_eq!(f["excerpt"][1]["text"], json!(long), "{f}");
            assert!(f["excerpt"][0]["text"].as_str().unwrap().contains("chars cut"), "{f}");
        }
        let Step::Fix(m) = RepairState::default().refused(&text, &report) else { panic!("the first round fixes") };
        let (_, d) = read(&fitted(RefusalCode::DraftInvalid, m, &text, &report));
        assert!(d["findings"][0]["excerpt"].to_string().contains(&"o".repeat(300)), "{d}");
        // over two lines: both arrive whole, though only the first is named
        let tail = format!("  600mm) z(0, 1m) mat(\"{}\")", "p".repeat(300));
        let two = format!("family Desk\nextrude Top rect(0, 0, Wx,\n{tail}\n");
        let report = json!({ "findings": [{ "code": "unknown_ref", "severity": "error", "lines": [2] }] });
        let f = &excerpts(&two, &report, 0, TIGHT)[0];
        assert_eq!(f["excerpt"][1]["text"], json!(tail), "{f}");
        // longer than the reply itself: left out and said, never cut
        let huge = format!("extrude Top rect(0, 0, Wx, 1m) z(0, 1m) mat(\"{}\")\n", "q".repeat(8000));
        let report = json!({ "findings": [{ "code": "unknown_ref", "severity": "error", "lines": [1] }] });
        let Step::Fix(m) = RepairState::default().refused(&huge, &report) else { panic!("the first round fixes") };
        let (t, d) = read(&fitted(RefusalCode::DraftInvalid, m, &huge, &report));
        assert!(t.len() <= crate::limits::ERROR_REPLY.us() && !t.contains("qqqq"), "{t}");
        assert!(d["findings"][0]["too_long_to_show"].is_string(), "{d}");
    }

    #[test]
    fn a_refused_text_comes_with_a_local_repair() {
        let t = "family Desk\nextrude A rect(0, 0, 1m, 1m) z(0, 1m)\nextrude B rect(0, 0, 1m, 1m) z(2m, 2m)\n";
        let mut s = RepairState::new(RepairPolicy::default());
        let e = s.draft(&json!({ "text": t }), &|_| None).unwrap_err();
        assert!(e.contains("auto_repair") && e.contains("line 3, B"), "{e}");
        assert!(s.drafted("Desk").unwrap().contains("2m + 10mm"));
        assert_eq!(s.text.as_deref(), Some(t), "the text itself stays as it was sent");
    }
}
