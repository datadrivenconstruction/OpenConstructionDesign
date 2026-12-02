// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ask_user`: the assistant puts one question with options to the person and waits for the
//! answer. A skip, a project that switched questions off and a window that never answers all
//! give the same defined answer: `{skipped: true, answer: <default>}`.

use super::fmt::Out;
use super::session::{Core, Done, FromWorker, Handler};
use ddc_ai::CallCx;
use ddc_model::Model;
use serde_json::{json, Value as J};
use std::sync::mpsc;
use web_time::{Duration, Instant};

pub const HANDLERS: [(&str, Handler); 1] = [("ask_user", ask_user)];

/// Project policy: `0` switches the assistant's clarifying questions off (default: on).
pub const POLICY_ASK: &str = "ai.ask_questions";
/// Project policy: the standards the person named, free text (`Eurocode, DIN`).
pub const POLICY_STANDARDS: &str = "norms.standards";
/// `save_as` values: where the card stores the answer in the project.
pub const SAVE_PACK: &str = "norms.pack";
pub const SAVE_STANDARDS: &str = "norms.standards";

/// How long one question waits for the person before it counts as skipped.
const WAIT: Duration = Duration::from_secs(30 * 60);
const POLL: Duration = Duration::from_millis(100);
const MAX_OPTIONS: usize = ddc_ai::limits::ASK_OPTIONS.us();

pub fn ask_on(m: &Model) -> bool {
    super::ui::logic::policy_on(m.ai_policy(POLICY_ASK).ok().flatten().as_deref(), true)
}

pub fn standards(m: &Model) -> String {
    m.ai_policy(POLICY_STANDARDS).ok().flatten().unwrap_or_default()
}

/// The project's norm choice as the assistant reads it: the pack in force, whether the person
/// chose it (else it only follows the interface language), the standards and whether to ask.
pub fn norms_state(m: &Model, lang: &str) -> J {
    let set = ddc_model::checks::norm_pack::PackSet::embedded();
    let chosen = m.norm_locale().map(|l| l.pack).unwrap_or_default();
    let pack = m.effective_norm_pack(&set, lang, None).unwrap_or_default();
    json!({"pack": pack, "pack_set": !chosen.is_empty(), "standards": standards(m), "ask": ask_on(m)})
}

/// What the person did with a question card.
#[derive(Clone, Debug, PartialEq)]
pub enum AskAnswer {
    /// An option or a typed text.
    Text(String),
    Skip,
}

/// What the card draws of a question.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AskView {
    pub question: String,
    pub options: Vec<String>,
    pub allow_skip: bool,
    pub default: Option<String>,
}

impl AskReq {
    pub fn view(&self) -> AskView {
        AskView {
            question: self.question.clone(),
            options: self.options.clone(),
            allow_skip: self.allow_skip,
            default: self.default.clone(),
        }
    }
}

/// One question as the card shows it; `reply` goes back to the waiting tool call.
pub struct AskReq {
    pub question: String,
    pub options: Vec<String>,
    pub allow_skip: bool,
    pub default: Option<String>,
    /// `SAVE_PACK` or `SAVE_STANDARDS`: the answer is also written to the project.
    pub save_as: Option<String>,
    pub reply: mpsc::Sender<AskAnswer>,
}

fn result(c: &Core, answer: &J, skipped: bool, reason: &str) -> Result<Done, String> {
    let mut o = Out::new(c.max_chars);
    o.put("answer", answer);
    o.put("skipped", &json!(skipped));
    if skipped {
        o.put("reason", &json!(reason));
        o.put(
            "note",
            &json!("no answer from the person: use this default and list it among your assumptions"),
        );
    }
    Ok(o.finish().into())
}

fn ask_user(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let question = a["question"].as_str().map(str::trim).filter(|q| !q.is_empty());
    let question = question.ok_or("question is empty")?.to_string();
    let options: Vec<String> = a["options"]
        .as_array()
        .map(|v| v.iter().filter_map(|x| x.as_str()).map(str::to_string).collect())
        .unwrap_or_default();
    if options.len() > MAX_OPTIONS {
        return Err(format!("at most {MAX_OPTIONS} options"));
    }
    let default = a["default"].as_str().map(str::to_string).or_else(|| options.first().cloned());
    let def = json!(default);
    if !ask_on(&c.ed.model) {
        return result(c, &def, true, "questions_off");
    }
    let (tx, rx) = mpsc::channel();
    c.send(FromWorker::Ask(Box::new(AskReq {
        question,
        options,
        allow_skip: a["allow_skip"].as_bool().unwrap_or(true),
        default,
        save_as: a["save_as"].as_str().map(str::to_string),
        reply: tx,
    })));
    let until = Instant::now() + WAIT;
    loop {
        match rx.recv_timeout(POLL) {
            Ok(AskAnswer::Text(t)) => return result(c, &json!(t), false, ""),
            Ok(AskAnswer::Skip) => return result(c, &def, true, "skipped"),
            Err(mpsc::RecvTimeoutError::Disconnected) => return result(c, &def, true, "no_window"),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if cx.cancel.is_cancelled() {
                    return result(c, &def, true, "cancelled");
                }
                if Instant::now() > until {
                    return result(c, &def, true, "timeout");
                }
            }
        }
    }
}
