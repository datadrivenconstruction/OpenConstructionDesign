// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The undo log as universal editor tools: `history_recent`, `undo_step`, `redo_step`. One
//! reading of the journal serves the command line, an external agent and the chat; each surface
//! runs the accepted request its own way (file run: on the copy before it is saved; agent: in its
//! draft, taken back only on the person's Apply).

use super::access::{self, Access};
use super::fmt::{self, Out};
use super::run_end;
use super::session::{Core, Done};
use crate::editor::Editor;
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_model::Model;
use serde_json::{json, Value as J};

/// Longest text of one step in a reply or on a card.
const WHAT_CHARS: usize = 120;
/// Steps listed when the call names no limit.
const DEFAULT_LIMIT: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Assistant,
    Person,
}

impl Who {
    pub fn word(self) -> &'static str {
        match self {
            Who::Assistant => "assistant",
            Who::Person => "person",
        }
    }
}

/// One entry of the operation journal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub seq: i64,
    pub who: Who,
    pub what: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Undo,
    Redo,
}

/// An accepted `undo_step` or `redo_step`: checked on the model it was asked on, run only where
/// and when the surface allows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub kind: Kind,
    /// The journal step an undo takes back; 0 for a redo.
    pub seq: i64,
    pub who: Who,
    pub what: String,
    /// The caller said it knows the step is the person's own.
    pub person_step: bool,
}

impl Ask {
    /// One line for a card row and the audit.
    pub fn title(&self) -> String {
        match self.kind {
            Kind::Undo => {
                format!("Undo step {} ({}: {})", self.seq, self.who.word(), self.what)
            }
            Kind::Redo => format!("Redo: {}", self.what),
        }
    }
}

fn db<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// The first line of an audit text: the plan's title.
fn title_of(text: Option<&str>) -> String {
    let line = text.and_then(|t| t.lines().next()).unwrap_or("").trim();
    if line.is_empty() {
        "assistant change".to_string()
    } else {
        fmt::clip(&fmt::text(line), WHAT_CHARS)
    }
}

/// The newest journal steps up to `upto`, newest first. A step is the assistant's when its apply
/// is recorded and not undone; everything else in the journal is the person's own edit.
pub fn recent(m: &Model, upto: i64, limit: usize) -> Result<Vec<Step>, String> {
    let limit = limit.clamp(1, 1000);
    let seqs: Vec<i64> = {
        let mut st = m
            .sql()
            .prepare(&format!("SELECT seq FROM op WHERE seq<={upto} ORDER BY seq DESC LIMIT {limit}"))
            .map_err(db)?;
        let rows = st.query_map([], |r| r.get::<_, i64>(0)).map_err(db)?;
        rows.filter_map(Result::ok).collect()
    };
    if seqs.is_empty() {
        return Ok(vec![]);
    }
    let log = m.audit_list(0, usize::MAX).map_err(db)?;
    let mut out = Vec::with_capacity(seqs.len());
    for seq in seqs {
        let mut step = Step { seq, who: Who::Person, what: "manual edit".to_string() };
        for (n, _, e) in log.iter().rev() {
            let own = e.op_seq == Some(seq) && e.event == "apply" && e.status.starts_with("ok");
            if own && m.audit_op_live(*n).map_err(db)? {
                step.who = Who::Assistant;
                step.what = title_of(e.text.as_deref());
                break;
            }
        }
        out.push(step);
    }
    Ok(out)
}

fn refuse(code: ErrorCode, text: String) -> String {
    CmdError::wire(code, text)
}

/// Checks an undo of `step` against the journal up to `upto`: it must be the newest step, and a
/// step of the person is taken back only when the caller says so.
pub fn check_undo(m: &Model, upto: i64, step: i64, person_step: bool) -> Result<Ask, String> {
    let newest = recent(m, upto, 1).map_err(|e| refuse(ErrorCode::Failed, e))?;
    let Some(n) = newest.into_iter().next() else {
        return Err(refuse(ErrorCode::NoEffect, "there is nothing to undo".into()));
    };
    if n.seq != step {
        let why = format!(
            "step {step} is not the newest: the newest is step {} ({}: {}); only the newest step can be taken back",
            n.seq,
            n.who.word(),
            n.what
        );
        return Err(refuse(ErrorCode::Conflict, why));
    }
    if n.who == Who::Person && !person_step {
        let why = format!(
            "step {} is the person's own edit ({}), not a change of the assistant; nothing was undone. \
             Pass person_step: true to take it back knowingly",
            n.seq, n.what
        );
        return Err(refuse(ErrorCode::NotAllowed, why));
    }
    Ok(Ask { kind: Kind::Undo, seq: n.seq, who: n.who, what: n.what, person_step })
}

/// `history_recent`: the newest steps and what `undo_step` may do next.
pub fn history_recent(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let limit = a["limit"].as_u64().map_or(DEFAULT_LIMIT, |n| n.clamp(1, 50) as usize);
    let steps = recent(&c.ed.model, c.base_op_seq(), limit).map_err(|e| refuse(ErrorCode::Failed, e))?;
    let rows: Vec<J> = steps
        .iter()
        .enumerate()
        .map(|(i, s)| json!({"step": s.seq, "by": s.who.word(), "what": s.what, "newest": i == 0}))
        .collect();
    let next = steps.first().map_or(J::Null, |s| {
        json!({"step": s.seq, "by": s.who.word(), "needs_person_step": s.who == Who::Person})
    });
    let mut o = Out::new(c.max_chars);
    o.put("steps", &J::Array(rows));
    o.put("next_undo", &next);
    o.put(
        "note",
        &json!("only the newest step can be taken back; a step by the person needs person_step: true"),
    );
    Ok(o.finish().into())
}

/// `undo_step`: checks the request and hands it to the surface that runs it.
pub fn undo_step(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    if !c.hist_open {
        return Err(refuse(
            ErrorCode::NotAllowed,
            "undo is not available in this chat: the person presses Undo".into(),
        ));
    }
    let step = a["step"].as_i64().ok_or("step must be a number")?;
    let person = a["person_step"].as_bool().unwrap_or(false);
    let ask = check_undo(&c.ed.model, c.base_op_seq(), step, person)?;
    // the caller hears it now: a refused Apply is told to the person only
    may_take_back(&c.ed.model, ask.seq)?;
    let mut o = Out::new(c.max_chars);
    o.put("undo", &json!("accepted"));
    o.put("step", &json!(ask.seq));
    o.put("by", &json!(ask.who.word()));
    o.put_text("what", &ask.what);
    if ask.who == Who::Person {
        o.put("note", &json!("this step is the person's own edit; it is taken back because person_step is true"));
    }
    c.hist_ask = Some(ask);
    Ok(o.finish().into())
}

/// `redo_step`: only where an editor with a live history exists.
pub fn redo_step(c: &mut Core, _a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    if !c.hist_open {
        return Err(refuse(
            ErrorCode::NotAllowed,
            "redo is not available in this chat: the person presses Redo".into(),
        ));
    }
    if !c.hist_redo {
        return Err(refuse(
            ErrorCode::NoEffect,
            "a file run has no redo: the undo log keeps no taken-back step; call the tool again".into(),
        ));
    }
    let ask = Ask {
        kind: Kind::Redo,
        seq: 0,
        who: Who::Assistant,
        what: "the step the last undo_step took back".to_string(),
        person_step: false,
    };
    let mut o = Out::new(c.max_chars);
    o.put("redo", &json!("accepted"));
    c.hist_ask = Some(ask);
    Ok(o.finish().into())
}

/// Refuses to take `seq` back when that changes a kind the project keeps from agents. The model
/// has no redo of a rolled back journal, so a copy tries it.
fn may_take_back(m: &Model, seq: i64) -> Result<(), String> {
    let access = Access::of(m).map_err(db)?;
    if access.all() {
        return Ok(());
    }
    let mut copy = Model::from_bytes(&m.to_bytes().map_err(db)?).map_err(db)?;
    let was = access.before(&copy).map_err(db)?;
    copy.rollback_to(seq - 1).map_err(db)?;
    was.refusal(&copy).map_err(db)?.map_or(Ok(()), Err)
}

/// Runs an accepted undo on `ed` outside a live editor history (a file run, or a reopened
/// project whose editor holds no step): the journal is rolled back and the editor reloaded. The
/// lines say what the model has now.
pub fn undo_on_model(ed: &mut Editor, ask: &Ask) -> Result<Vec<String>, String> {
    check_undo(&ed.model, i64::MAX, ask.seq, ask.person_step)?;
    may_take_back(&ed.model, ask.seq)?;
    run_end::take_back(ed, ask.seq, format!("step {} ({})", ask.seq, ask.what))
}

/// Runs an accepted undo in the open editor, as its own Ctrl+Z when the editor holds the step.
/// Returns the lines and the editor's id of the step now waiting for a redo, if any.
pub fn undo_in_editor(ed: &mut Editor, ask: &Ask) -> Result<(Vec<String>, Option<u64>), String> {
    check_undo(&ed.model, i64::MAX, ask.seq, ask.person_step)?;
    if ed.undo_len() == 0 {
        return undo_on_model(ed, ask).map(|l| (l, None));
    }
    if !ed.top_owns_ops() {
        return Err(refuse(
            ErrorCode::Conflict,
            "the editor's newest undo step is not a model change; nothing was undone".into(),
        ));
    }
    let before = ed.model.op_top().map_err(db)?;
    let access = access::before(&ed.model).map_err(db)?;
    ed.undo();
    let kinds = access.refusal(&ed.model).unwrap_or_else(|e| Some(e.to_string()));
    access.end(&ed.model);
    let after = ed.model.op_top().map_err(db)?;
    if after >= before {
        return Err(refuse(ErrorCode::Failed, "the editor did not take the step back".into()));
    }
    if let Some(why) = kinds {
        ed.redo();
        return Err(why);
    }
    Ok((vec![format!("undone: step {} ({})", ask.seq, ask.what)], ed.redo_entry_top()))
}

/// Runs a redo in the open editor, only while `entry` (the redo step the assistant's undo left)
/// is still the next one: nothing was done since.
pub fn redo_in_editor(ed: &mut Editor, entry: Option<u64>) -> Result<Vec<String>, String> {
    match entry {
        Some(e) if ed.redo_entry_top() == Some(e) => {}
        _ => {
            let why = "nothing of the assistant's to redo: the editor's history changed since its undo";
            return Err(refuse(ErrorCode::NoEffect, why.into()));
        }
    }
    let access = access::before(&ed.model).map_err(db)?;
    ed.redo();
    let kinds = access.refusal(&ed.model).unwrap_or_else(|e| Some(e.to_string()));
    access.end(&ed.model);
    if let Some(why) = kinds {
        ed.undo();
        return Err(why);
    }
    Ok(vec!["redone: the step the assistant's undo took back".to_string()])
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
