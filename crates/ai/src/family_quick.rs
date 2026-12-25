// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The quick family: one model request with the text reference and no tools, a local check, and
//! at most one short repair whose answer is search/replace lines. Nothing here touches a model;
//! the caller offers the checked text through the same draft path as `family_draft`.

use crate::convo::{estimate_text_tokens, priced, stream_once, CancelToken, ConvoEvent, StepAcc, Stop};
use crate::family_draft::{Drafted, Refusal};
use crate::family_repair::{RepairPolicy, RepairState, Step, DSL_REFERENCE};
use crate::profile::{Profile, StepRole};
use crate::provider::{ChatRequest, FinishReason, Message, Provider, ProviderError, Role, Usage};
use serde_json::{json, Value as J};
use std::sync::Arc;
use web_time::{Duration, Instant};

/// Where the request goes: the current connection, or a cheaper one the person chose.
#[derive(Clone)]
pub struct Link {
    pub provider: Arc<dyn Provider>,
    pub profile: Profile,
}

/// What the one request says besides the reference.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    pub brief: String,
    /// Project materials that have a look.
    pub materials: Vec<String>,
    /// References of the elements the family is for.
    pub target: Vec<String>,
    /// The text of the project family to change.
    pub base: Option<String>,
}

/// One model request made outside the conversation, for its journal and totals.
#[derive(Clone, Debug, PartialEq)]
pub struct SideStep {
    pub model: String,
    pub usage: Usage,
    pub cost: Option<f64>,
    pub ms: u64,
}

/// Why no draft came out; the caller goes on with the normal way.
#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    Cancelled,
    /// The model could not be reached or refused the request.
    NoAnswer(String),
    /// The answer was cut off by the output limit or the time limit.
    Cut,
    /// The text is still wrong after the repair: the findings.
    Invalid(J),
    /// No threads to wait in (browser build).
    NotHere,
}

impl Why {
    /// The key of the sentence the person reads.
    pub fn key(&self) -> &'static str {
        match self {
            Why::Cancelled => "ai.quick.why.cancelled",
            Why::NoAnswer(_) => "ai.quick.why.no_answer",
            Why::Cut => "ai.quick.why.cut",
            Why::Invalid(_) => "ai.quick.why.invalid",
            Why::NotHere => "ai.quick.why.not_here",
        }
    }

    /// The same for the chat model, in English.
    pub fn words(&self) -> String {
        match self {
            Why::Cancelled => "the person stopped it".into(),
            Why::NoAnswer(e) => format!("the model gave no answer ({e})"),
            Why::Cut => "the answer was too long and got cut off".into(),
            Why::Invalid(f) => format!("the family text still has errors after one repair: {f}"),
            Why::NotHere => "not available in the browser".into(),
        }
    }
}

#[derive(Debug)]
pub struct Ran {
    /// Every request sent, at most two.
    pub steps: Vec<SideStep>,
    pub end: Result<Drafted, Why>,
}

/// Material and target names shown at most.
const NAMES: usize = 40;
const NAME_CHARS: usize = 60;
/// Lines shown when a finding names no line.
const WHOLE_LINES: usize = 120;
const WALL: Duration = Duration::from_secs(300);

const RULES: &str = "Write one building component family as plain text in the language below. \
Reply with the family text only, no code fence. Sizes carry units. Parameterise what should \
vary; give at least one type. Every visible body has mat(...) from the list, spelled the \
same. Bodies touch, nothing floats.\n\n";

/// The reference without the part about tools; features and rules shrink to one line, and the
/// recipe syntax is sent only when [`wants_recipes`]: the request has a token budget.
fn reference(recipes: bool) -> String {
    const SHORT: &str = "Also `hole H cuts(B) at(x,y,z) dir(-z) d(D) through`, `rule wall all >= 1mm`.\n\n";
    let all = DSL_REFERENCE.find("## Statements").map_or(DSL_REFERENCE, |i| &DSL_REFERENCE[i..]);
    let all = match all.find("## Recipes and rights") {
        Some(i) if !recipes => &all[..i],
        _ => all,
    };
    match (all.find("Features (keep"), all.find("## Reference planes")) {
        (Some(a), Some(b)) if a < b => format!("{}{SHORT}{}", &all[..a], &all[b..]),
        _ => all.to_string(),
    }
}

fn names(list: &[String]) -> String {
    let shown: Vec<String> = list
        .iter()
        .take(NAMES)
        .map(|n| {
            let clean: String = n.chars().filter(|c| !c.is_control() && *c != '"').take(NAME_CHARS).collect();
            format!("\"{clean}\"")
        })
        .collect();
    shown.join(", ")
}

/// The family has lines of the recipe format, or the brief asks for a recipe.
fn wants_recipes(family: &str, brief: &str) -> bool {
    const HEADS: [&str; 4] = ["recipe ", "license ", "author ", "provenance "];
    const ASKED: [&str; 10] = ["recipe", "rezept", "receta", "recette", "ricetta", "receita", "\u{0440}\u{0435}\u{0446}\u{0435}\u{043f}\u{0442}", "وصفة", "レシピ", "配方"];
    let brief = brief.to_lowercase();
    family.lines().any(|l| HEADS.iter().any(|h| l.trim_start().starts_with(h))) || ASKED.iter().any(|w| brief.contains(w))
}

fn system(recipes: bool) -> Message {
    Message::text(Role::System, format!("{RULES}{}", reference(recipes)))
}

/// The whole request: system rules with the reference, and the brief.
pub fn messages(ask: &Ask) -> Vec<Message> {
    let mut user = format!("Materials: {}\n", names(&ask.materials));
    if !ask.target.is_empty() {
        user.push_str(&format!("For elements: {}\n", names(&ask.target)));
    }
    if let Some(b) = &ask.base {
        user.push_str(&format!("Change this family, keep its name:\n{}\n", b.trim()));
    }
    user.push_str(&format!("Brief: {}", ask.brief.trim()));
    vec![system(wants_recipes(ask.base.as_deref().unwrap_or_default(), &ask.brief)), Message::text(Role::User, user)]
}

/// Estimated tokens of the messages of a request.
pub fn tokens(messages: &[Message]) -> u64 {
    messages.iter().map(|m| estimate_text_tokens(&crate::provider::join_text(&m.parts))).sum()
}

/// The repair request: the findings with numbered lines around them, not the text again.
pub fn repair_messages(text: &str, findings: &J) -> Vec<Message> {
    let mut user = String::from(
        "The family text you wrote has errors. Fix them. Reply only with edits, each in exactly this form, \
         the old lines copied without their numbers:\n<<<<\nold line\n====\nnew line\n>>>>\n\n",
    );
    let mut shown = false;
    for f in findings.as_array().into_iter().flatten() {
        let word = |k: &str| f[k].as_str().unwrap_or_default().to_string();
        user.push_str(&format!("Error {}: {} {}\n", word("code"), word("msg"), word("hint")));
        for r in f["excerpt"].as_array().into_iter().flatten() {
            shown = true;
            user.push_str(&format!("{}| {}\n", r["line"], r["text"].as_str().unwrap_or_default()));
        }
    }
    if !shown {
        for (i, l) in text.lines().take(WHOLE_LINES).enumerate() {
            user.push_str(&format!("{}| {l}\n", i + 1));
        }
    }
    vec![system(wants_recipes(text, "")), Message::text(Role::User, user)]
}

/// The family text of an answer: without a code fence and any words before the family line.
pub fn family_text(answer: &str) -> String {
    let lines: Vec<&str> = answer.lines().filter(|l| !l.trim_start().starts_with("```")).collect();
    let from = lines.iter().position(|l| l.trim_start().starts_with("family ")).unwrap_or(0);
    format!("{}\n", lines[from..].join("\n").trim())
}

/// `12| text` without its number.
fn unnumbered(l: &str) -> &str {
    match l.trim_start().split_once('|') {
        Some((n, rest)) if !n.trim().is_empty() && n.trim().bytes().all(|b| b.is_ascii_digit()) => rest,
        _ => l,
    }
}

/// Applies the edits of an answer. Every old block must stand in the text exactly once; spaces at
/// the ends of a line do not count. `None`: no edit, or one that fits nowhere or twice.
pub fn apply_edits(text: &str, answer: &str) -> Option<String> {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut edits = 0;
    let mut rest = answer.lines();
    while let Some(l) = rest.next() {
        if l.trim() != "<<<<" {
            continue;
        }
        let mut old: Vec<String> = vec![];
        let mut new: Vec<String> = vec![];
        let (mut second, mut closed) = (false, false);
        for l in rest.by_ref() {
            match l.trim() {
                "====" if !second => second = true,
                ">>>>" => {
                    closed = true;
                    break;
                }
                _ if second => new.push(unnumbered(l).trim().to_string()),
                _ => old.push(unnumbered(l).trim().to_string()),
            }
        }
        if !closed || !second || old.iter().all(String::is_empty) {
            return None;
        }
        let hits: Vec<usize> = (0..(lines.len() + 1).saturating_sub(old.len()))
            .filter(|&i| old.iter().zip(&lines[i..]).all(|(a, b)| a == b.trim()))
            .collect();
        let [at] = hits[..] else { return None };
        lines.splice(at..at + old.len(), new);
        edits += 1;
    }
    (edits > 0).then(|| lines.join("\n") + "\n")
}

/// A refusal as a report with findings, so every kind can be repaired the same way.
fn report(text: &str, r: &Refusal) -> J {
    if let Refusal::DraftInvalid(rep) = r {
        return rep.clone();
    }
    let word = match r {
        Refusal::UnknownFamily(n) | Refusal::NameTaken(n) => n.as_str(),
        _ => "",
    };
    let lines: Vec<usize> = text
        .lines()
        .enumerate()
        .filter(|(_, l)| !word.is_empty() && l.contains(word))
        .map(|(i, _)| i + 1)
        .collect();
    let msg = match r {
        Refusal::UnknownFamily(n) => format!("there is no family named {n} to nest"),
        Refusal::NameTaken(n) => format!("the family name {n} is taken, use another one"),
        _ => "the text is too large".to_string(),
    };
    json!({ "ok": false, "findings": [{ "code": "family", "severity": "error", "lines": lines, "msg": msg, "hint": "" }] })
}

/// One request; its step is added to `steps` whenever the server did any work.
fn request(
    link: &Link,
    messages: &[Message],
    cancel: &CancelToken,
    steps: &mut Vec<SideStep>,
    ev: &mut dyn FnMut(ConvoEvent),
) -> Result<String, Why> {
    let role = StepRole::Executor;
    let req = ChatRequest {
        model: link.profile.model_for(role),
        messages,
        tools: &[],
        max_output_tokens: link.profile.max_output_tokens,
        temperature: None,
        effort: link.profile.effort,
    };
    let t0 = Instant::now();
    let mut acc = StepAcc::default();
    // the family text is not an answer to read: only progress passes through
    let mut on_event = |e: ConvoEvent| {
        if !matches!(e, ConvoEvent::Text(_)) {
            ev(e);
        }
    };
    let res = stream_once(&*link.provider, &req, cancel, t0 + WALL, &mut acc, &mut on_event);
    if res.is_ok() || acc.any || (acc.sent && acc.stop.is_some()) {
        let usage = acc.usage.filter(|u| u.total() > 0).unwrap_or_else(|| Usage {
            input_tokens: tokens(messages),
            output_tokens: estimate_text_tokens(&acc.text),
            ..Usage::default()
        });
        steps.push(SideStep {
            model: req.model.to_string(),
            usage,
            cost: priced(link.profile.prices_for(role), usage),
            ms: t0.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        });
    }
    if cancel.is_cancelled() {
        return Err(Why::Cancelled);
    }
    match (acc.stop, res) {
        (Some(Stop::Cancelled), _) | (_, Err(ProviderError::Cancelled)) => Err(Why::Cancelled),
        (Some(_), _) => Err(Why::Cut),
        (None, Err(e)) => Err(Why::NoAnswer(e.to_string())),
        (None, Ok(())) if matches!(acc.finish, Some(FinishReason::Length)) => Err(Why::Cut),
        (None, Ok(())) if acc.text.trim().is_empty() => Err(Why::NoAnswer("empty reply".into())),
        (None, Ok(())) => Ok(acc.text),
    }
}

/// The quick family. `check` validates a text locally and says what it becomes as a draft.
pub fn run(
    link: &Link,
    ask: &Ask,
    check: &dyn Fn(&str) -> Result<Drafted, Refusal>,
    cancel: &CancelToken,
    ev: &mut dyn FnMut(ConvoEvent),
) -> Ran {
    let mut steps = vec![];
    let end = attempt(link, ask, check, cancel, &mut steps, ev);
    Ran { steps, end }
}

fn attempt(
    link: &Link,
    ask: &Ask,
    check: &dyn Fn(&str) -> Result<Drafted, Refusal>,
    cancel: &CancelToken,
    steps: &mut Vec<SideStep>,
    ev: &mut dyn FnMut(ConvoEvent),
) -> Result<Drafted, Why> {
    // a stepped worker is the browser's: nothing may check in place there
    if cfg!(target_arch = "wasm32") || crate::family_check::is_stepped() {
        return Err(Why::NotHere);
    }
    let mut repair = RepairState::new(RepairPolicy { max_rounds: 2, ..RepairPolicy::default() });
    let mut text = family_text(&request(link, &messages(ask), cancel, steps, ev)?);
    loop {
        let rep = match check(&text) {
            Ok(d) => return Ok(d),
            Err(r) => report(&text, &r),
        };
        match repair.refused(&text, &rep) {
            Step::Stop(m) => return Err(Why::Invalid(m["findings"].clone())),
            Step::Fix(m) => {
                let answer = request(link, &repair_messages(&text, &m["findings"]), cancel, steps, ev)?;
                // edits that fit nowhere leave the findings as they are
                text = apply_edits(&text, &answer).ok_or_else(|| Why::Invalid(m["findings"].clone()))?;
            }
        }
    }
}

#[cfg(test)]
#[path = "family_quick_tests.rs"]
mod tests;
