// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The quick family in the session: the chat tool `family_quick` and the button. The request and
//! the repair live in `ddc_ai::family_quick`; here the project checks the text and takes the draft.

use super::fmt::{self, Out};
use super::fam_tools::{grey_parts, project_def};
use super::session::{Core, Done, FromWorker};
use ddc_ai::family_draft::{draft, Drafted, Refusal};
use ddc_ai::family_quick::{self as fq, Ask, Link, Ran, Why};
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::{CallCx, CancelToken, Conversation, ConvoEvent, Mode, Profile, Provider, ToolHost, TurnEnd};
use ddc_model::Model;
use serde_json::{json, Value as J};
use std::sync::Arc;

pub const AGENT_NOTE: &str = "family_quick spends the person's model key: write the text and call family_draft";

/// Checked drafts kept for `load_family` with `draft`.
const KEPT: usize = 32;

/// The connections the quick family may use.
pub struct Links {
    pub own: Link,
    pub cheap: Option<Link>,
}

impl Links {
    pub fn new(provider: Arc<dyn Provider>, profile: Profile) -> Self {
        Links { own: Link { provider, profile }, cheap: None }
    }

    fn used(&self) -> Link {
        self.cheap.as_ref().unwrap_or(&self.own).clone()
    }
}

/// The checked drafts of the conversation, oldest first, and the names of those let go.
#[derive(Debug, Default)]
pub struct Drafts {
    kept: Vec<(String, String)>,
    gone: std::collections::BTreeSet<String>,
}

/// How a draft that is no longer kept is read again.
const REREAD: &str = "these drafts are no longer kept: if one was loaded into the project, read it with family_read name; otherwise write its text again with family_draft";

impl Core {
    pub fn keep_draft(&mut self, id: &str, text: &str) {
        let d = &mut self.fam_drafts;
        d.gone.remove(id);
        d.kept.retain(|k| k.0 != id);
        d.kept.push((id.to_string(), text.to_string()));
        while d.kept.len() > KEPT {
            let old = d.kept.remove(0);
            d.gone.insert(old.0);
        }
    }

    pub fn kept_draft(&self, id: &str) -> Option<String> {
        self.fam_drafts.kept.iter().find(|k| k.0 == id).map(|k| k.1.clone())
    }

    /// For a reply to the agent: which drafts were let go; `None` while all are kept.
    pub(super) fn forgotten_drafts(&self) -> Option<J> {
        let gone = &self.fam_drafts.gone;
        (!gone.is_empty()).then(|| json!({ "names": gone, "note": REREAD }))
    }

    /// Why `id` cannot be read, when it was a draft that was let go.
    pub(super) fn forgotten(&self, id: &str) -> Option<String> {
        self.fam_drafts.gone.contains(id).then(|| format!("draft {}: {REREAD}", fmt::text(id)))
    }
}

/// The check of a draft, and every visible body must show a look.
fn check(m: &Model, text: &str, base: Option<&str>) -> Result<Drafted, Refusal> {
    let mut args = json!({ "text": text });
    if let Some(b) = base {
        args["base_family"] = json!(b);
    }
    let d = draft(&args, &|n| project_def(m, n))?;
    let grey = grey_parts(m, &d.text).unwrap_or_default();
    if grey.is_empty() {
        return Ok(d);
    }
    let findings: Vec<J> = grey
        .iter()
        .map(|(part, mat)| {
            let lines: Vec<usize> = text
                .lines()
                .enumerate()
                .filter(|(_, l)| l.split_whitespace().nth(1) == Some(part.as_str()))
                .map(|(i, _)| i + 1)
                .collect();
            json!({
                "code": "no_look", "severity": "error", "lines": lines,
                "msg": format!("body {part}: material \"{mat}\" has no look"),
                "hint": "use mat(...) with a listed material",
            })
        })
        .collect();
    Err(Refusal::DraftInvalid(json!({ "ok": false, "findings": findings })))
}

fn ask(c: &Core, brief: &str, base: Option<&str>, target: Vec<String>) -> Ask {
    let m = &c.ed.model;
    let materials = m
        .materials()
        .unwrap_or_default()
        .into_iter()
        .map(|x| x.spec.name)
        .filter(|n| matches!(m.material_look(n), Ok(Some(_))))
        .collect();
    Ask { brief: brief.to_string(), materials, target, base: base.and_then(|b| project_def(m, b)) }
}

fn run(c: &Core, a: &Ask, base: Option<&str>, cancel: &CancelToken, ev: &mut dyn FnMut(ConvoEvent)) -> Ran {
    let link = c.quick.used();
    fq::run(&link, a, &|t| check(&c.ed.model, t, base), cancel, ev)
}

/// The chat tool: the draft goes to the family editor as with `family_draft`.
pub fn family_quick(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    if cx.actor != ddc_ai::convo::ACTOR_CHAT {
        return Err(CmdError::wire(ErrorCode::NotAllowed, AGENT_NOTE));
    }
    let brief = a["brief"].as_str().ok_or("brief must be text")?;
    let base = a["base_family"].as_str();
    if let Some(b) = base.filter(|b| project_def(&c.ed.model, b).is_none()) {
        return Err(Refusal::UnknownFamily(b.to_string()).wire());
    }
    let target = a["target"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_string)).collect();
    let ask = ask(c, brief, base, target);
    let ran = run(c, &ask, base, cx.cancel, &mut |e| match e {
        ConvoEvent::Sent(s) => c.send(FromWorker::Sent(s)),
        ConvoEvent::Progress { tokens } => c.send(FromWorker::Progress { tokens }),
        _ => {}
    });
    let requests = ran.steps.len();
    c.side.extend(ran.steps);
    let d = ran.end.map_err(|w| {
        let code = if w == Why::Cancelled { ErrorCode::Cancelled } else { ErrorCode::Failed };
        CmdError::wire(
            code,
            format!("the quick family did not work: {}. Say so, then write it with family_reference and family_draft.", w.words()),
        )
    })?;
    c.keep_draft(&d.name, &d.text);
    c.send(FromWorker::FamilyDraft {
        name: d.name.clone(),
        text: d.text.clone(),
        base_family: d.base_family.clone(),
        repair: (requests.saturating_sub(1) as u32, 0),
        queued: false,
    });
    let mut o = Out::new(c.max_chars);
    if let Some(f) = c.forgotten_drafts() {
        o.put("forgotten_drafts", &f);
    }
    o.put("draft_id", &json!(d.name))
        .put("status", &json!("draft"))
        .put("in_project", &json!(false))
        .put("report", &d.report)
        .put("requests", &json!(requests));
    Ok(o.finish().into())
}

/// The button: one request, then the draft is planned as `load_family` plans it. `None`: it did
/// not work, the person was told why, and the normal turn follows with these requests counted.
pub fn turn(c: &mut Core, conv: &mut Conversation, text: &str, ev: &mut dyn FnMut(ConvoEvent)) -> Option<TurnEnd> {
    let cat = ddc_ui::Catalog::new(ddc_ui::i18n::current());
    let cancel = conv.cancel_token();
    let target = c.selection_keys().iter().map(|k| format!("{}:{}", k.table(), k.id)).collect();
    let ask = ask(c, text, None, target);
    let ran = run(c, &ask, None, &cancel, ev);
    let planned = ran.end.and_then(|d| {
        c.keep_draft(&d.name, &d.text);
        let cx = CallCx { mode: Mode::Propose, cancel: &cancel, actor: ddc_ai::convo::ACTOR_CHAT, lang: c.lang };
        let args = json!({ "title": d.name, "why": fmt::clip(text.trim(), 200), "draft": d.name });
        let out = ToolHost::call(c, "load_family", &args, &cx);
        if out.is_error {
            return Err(if cancel.is_cancelled() { Why::Cancelled } else { Why::Invalid(json!(out.text)) });
        }
        Ok(d.name)
    });
    match planned {
        Ok(name) => {
            let reply = cat.tf("ai.quick.done", &[("name", &name)]);
            Some(conv.answer_aside(text.to_string(), ran.steps, &reply, ev))
        }
        Err(why) => {
            if why != Why::Cancelled {
                ev(ConvoEvent::Text(cat.tf("ai.quick.fallback", &[("why", &cat.t(why.key()))]) + "\n\n"));
            }
            conv.queue_side(ran.steps);
            None
        }
    }
}
