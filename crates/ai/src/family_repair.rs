// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The write, check, fix loop of `family_draft`: the model gets the report of the pipeline (codes,
//! lines, hints) and only an excerpt of the lines around each finding, never the whole text again.
//! The loop is bounded by `RepairPolicy`; what is not fixed is shown to the person with what to
//! clarify. Nothing here runs the text: it is data checked by `component::validate`.

use crate::convo::estimate_text_tokens;
use crate::family_draft::{draft, Drafted, Refusal};
use crate::refusal;
use ddc_model::refusal::RefusalCode;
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
/// Most characters of the findings one repair round sends. With the note and the progress the
/// refusal stays whole within the error reply budget (`limits::ERROR_REPLY`): a longer one was
/// cut in the middle of a finding, and the model lost the note that says how to patch.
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

/// The error findings with `around` lines of context, lines and texts cut to `width` characters.
fn excerpts(text: &str, report: &J, around: usize, width: usize) -> Vec<J> {
    let lines: Vec<&str> = text.lines().collect();
    let short = |v: &J| match v.as_str() {
        Some(s) if width < usize::MAX => J::String(crate::registry::cut(s.trim_end(), width)),
        _ => v.clone(),
    };
    errors(report)
        .take(MAX_FINDINGS_SHOWN)
        .map(|f| {
            let at: Vec<usize> = f["lines"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| l.as_u64().map(|l| l as usize))
                .collect();
            let mut shown: Vec<usize> = vec![];
            for l in at.iter().take(4) {
                for k in l.saturating_sub(around).max(1)..=(l + around).min(lines.len()) {
                    if !shown.contains(&k) {
                        shown.push(k);
                    }
                }
            }
            shown.sort_unstable();
            let rows: Vec<J> = shown
                .iter()
                .map(|&k| json!({ "line": k, "text": short(&J::String(lines[k - 1].to_string())) }))
                .collect();
            json!({ "code": f["code"], "lines": f["lines"], "msg": short(&f["msg"]), "hint": short(&f["hint"]), "excerpt": rows })
        })
        .collect()
}

/// The excerpts of a round within `MAX_REPAIR_DETAIL`: less context first, then shorter lines, then
/// the first findings only. The second value counts the error findings not shown.
fn fitted(text: &str, report: &J) -> (Vec<J>, usize) {
    let size = |b: &[J]| J::Array(b.to_vec()).to_string().len();
    let total = errors(report).count();
    let mut body = [(AROUND, usize::MAX), (1, MAX_LINE_CHARS)]
        .into_iter()
        .map(|(around, width)| excerpts(text, report, around, width))
        .find(|b| size(b) <= MAX_REPAIR_DETAIL)
        .unwrap_or_else(|| excerpts(text, report, 0, MAX_LINE_CHARS));
    while body.len() > 1 && size(&body) > MAX_REPAIR_DETAIL {
        body.pop();
    }
    let more = total - body.len();
    (body, more)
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
        let (body, more) = fitted(text, report);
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
                let mut asks: Vec<&str> = body
                    .iter()
                    .filter_map(|f| f["code"].as_str())
                    .map(clarify)
                    .collect();
                asks.dedup();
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
        use ddc_geom::component::{parts, repair, validate};
        let fixed = repair::repair(&parts::embed(text));
        if fixed.notes.is_empty() || !validate::validate(&fixed.text, &validate::Limits::default()).ok {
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

    pub fn drafted(&self, id: &str) -> Option<&str> {
        self.good.as_ref().filter(|g| g.0 == id).map(|g| g.1.as_str())
    }

    /// `family_draft` with the loop: the failure text is the wire text of the host.
    pub fn draft(
        &mut self,
        args: &J,
        project: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Drafted, String> {
        let patched;
        let args = match args.get("patch") {
            Some(p) => {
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
                let mut a = args.clone();
                a["text"] = J::String(apply_patch(&base, p)?);
                patched = a;
                &patched
            }
            None => args,
        };
        if args["text"].as_str().is_none() {
            return Err("family_draft needs text, or patch".into());
        }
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
                let mut step = self.refused(text, &report);
                if let (Step::Fix(m) | Step::Stop(m), Some(o)) = (&mut step, offer) {
                    m["auto_repair"] = o;
                }
                Err(match step {
                    Step::Fix(m) => refusal::wire(&refusal::of(RefusalCode::DraftInvalid).detail(m.to_string())),
                    Step::Stop(m) => refusal::wire(&refusal::of(RefusalCode::RepairStopped).detail(m.to_string())),
                })
            }
            Err(other) => Err(other.wire()),
        }
    }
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
