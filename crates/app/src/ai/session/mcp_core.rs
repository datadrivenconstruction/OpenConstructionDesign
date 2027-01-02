// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The worker's side of an external agent: every call runs through the same handlers and the
//! same validation as the chat, and every write lands in the connection's own draft
//! (`agent_draft.rs`). Only the person's Apply takes a draft into the live model.

use super::*;
use ddc_ai::mcp::tools as mcp_tools;
use ddc_ai::registry::{self, Caller, Surface};

pub const ACTOR_PREFIX: &str = "mcp:";
/// Older projects stored "auto" here; it is read as a draft and never rewritten on open.
pub const POLICY_KEY: &str = "mcp.policy";
/// Said to the agent beside every `pending_user`: nothing reached the model yet.
pub const AWAITING_APPLY: &str = "draft created, awaiting user Apply";

/// Said beside a rule, issue or requirements draft: it is a chat card with its own Save, and no
/// plan exists, so an Apply would refuse with an empty plan.
pub const AWAITING_CARD_SAVE: &str =
    "draft card shown in the chat, nothing saved yet; the user saves it with the card's Save button (no plan Apply exists for it)";

const ITEM_WAITING: &str = "waiting";
const ITEM_APPLIED: &str = "applied";
const ITEM_REJECTED: &str = "rejected";
const ITEM_STALE: &str = "stale";

/// The fence stays the first field; `json!` would sort it away.
pub(super) fn reply(fields: &[(&str, J)]) -> String {
    let mut s = String::from(mcp_tools::FENCE);
    for (k, v) in fields {
        s.push(',');
        s.push_str(&J::String((*k).to_string()).to_string());
        s.push(':');
        s.push_str(&v.to_string());
    }
    s.push('}');
    s
}

/// A call that did not run: the status the agent knows, a message and the registry code.
pub(super) fn not_run(status: &str, reason: &str, code: ErrorCode, message: &str) -> ToolOutcome {
    ToolOutcome::error(reply(&[
        ("status", json!(status)),
        ("reason", json!(reason)),
        ("error", json!(message)),
        ("code", json!(code.as_str())),
    ]))
}

/// The agent's own open group holds its other writes back until it is committed or aborted.
pub(super) fn busy_because(reason: &str) -> ToolOutcome {
    not_run(
        "busy",
        reason,
        ErrorCode::Busy,
        "a changeset is open: pass its handle, or commit or abort it first",
    )
}

impl Core {
    pub(super) fn on_mcp(&mut self, call: McpCall, pictures: bool, need: u64) {
        // these say nothing of the model, or only take a draft back
        let any_copy = matches!(
            call.name.as_str(),
            mcp_tools::DRAFT_STATUS | mcp_tools::PLAN_STATUS | mcp_tools::DISCARD_DRAFT | mcp_tools::CHANGESET_ABORT
        );
        let out = if !call.gate.start() {
            not_run(
                "refused",
                "gave_up_or_revoked",
                ErrorCode::NotAllowed,
                "the call was not run: the client stopped waiting or its access was revoked",
            )
        } else if self.live_head < need && !any_copy {
            // the refresh sent ahead of this call failed
            let out = not_run(
                "busy",
                "model_changed",
                ErrorCode::Busy,
                "the call was not run: the model changed and could not be read again yet; call again in a few seconds",
            );
            registry::ensure_coded_in(out, call.lang)
        } else {
            let mut actor = self.draft_actor(&call.client, call.conn.as_ref());
            let resume = call.args[mcp_tools::RESUME_ARG].as_u64().filter(|_| call.name == mcp_tools::DRAFT_STATUS);
            let mut refused = None;
            if let Some(n) = resume {
                match self.draft_resume(&actor, u32::try_from(n).unwrap_or(u32::MAX)) {
                    Ok(a) => actor = a,
                    Err(e) => refused = Some(e.outcome()),
                }
            }
            let began = Instant::now();
            // The copy may hold the last draft between calls. A catalog call of the same connection
            // and the status commands go on from it; the rest starts from the chat's plan.
            let agent_only = registry::find(&call.name).is_some_and(|c| c.surface == Surface::AgentOnly);
            let status = matches!(
                call.name.as_str(),
                mcp_tools::DRAFT_STATUS
                    | mcp_tools::PLAN_STATUS
                    | mcp_tools::REQUEST_APPLY
                    | mcp_tools::DISCARD_DRAFT
                    | mcp_tools::CHANGESET_COMMIT
            );
            if status {
                self.flush_views(true);
            } else if agent_only || !self.hot_of(&actor) {
                self.finish_burst();
            }
            // never the chat's switch: the project's saved yes, and where the window keeps an
            // answer for this agent, that answer too
            let pictures = pictures
                && self.agent_pictures.as_ref().map_or(true, |a| {
                    let key = super::super::picture_consent::agent_key(&call.client);
                    super::super::picture_consent::allowed(a, &key, false)
                });
            self.agent = Some(fmt::text(&call.client));
            self.batch_left = 0;
            self.drafts.in_mcp = true;
            let chat = std::mem::replace(&mut self.allow_snapshots, Arc::new(AtomicBool::new(pictures)));
            // what was handed to the person cannot be taken back: those calls finish
            let undoable = !matches!(call.name.as_str(), mcp_tools::REQUEST_APPLY | mcp_tools::CHANGESET_COMMIT);
            let was = undoable.then(|| self.draft_save(&actor));
            self.client_cancel = Some(call.gate.cancel.clone());
            let mut out = match refused {
                Some(o) => o,
                None => self.agent_outcome(&call.name, &call.args, &actor, Caller::Agent),
            };
            self.client_cancel = None;
            if let Some(was) = was.filter(|_| call.gate.cancel.is_cancelled()) {
                // whatever the call did to the draft is taken back, finished or not
                self.draft_restore(&actor, was);
                out = not_run("cancelled", "client_cancelled", ErrorCode::Cancelled, "the call was cancelled: your draft is as it was before it");
                self.cancelled_calls.insert(actor.clone(), call.name.clone());
            } else if call.name == mcp_tools::DRAFT_STATUS {
                if let Some(name) = self.cancelled_calls.remove(&actor) {
                    let said = format!("{name} was cancelled: nothing of it is in your draft");
                    out.text = super::super::modify_cmds::with_field(&out.text, "cancelled_call", &said);
                }
            }
            self.allow_snapshots = chat;
            self.drafts.in_mcp = false;
            self.agent = None;
            // renders are not behind the switch: an agent without the yes still gets none, and the
            // yes may have gone while the call waited or ran
            if !out.images.is_empty() && !(pictures && self.pictures.agent(&call.client)) {
                out.images.clear();
                out.text = super::super::modify_cmds::with_field(&out.text, "picture", "not sent: the person has not allowed pictures of the model");
            }
            let out = registry::ensure_coded_in(out, call.lang);
            call.gate.note_work(began.elapsed());
            out
        };
        let _ = call.reply.send(out);
        self.send(FromWorker::McpDone);
    }

    /// An agent's or the command line's call. Each caller works its own draft; no answer here
    /// ever means "written to the model". Every call passes the registry gate first.
    pub(crate) fn agent_outcome(
        &mut self,
        name: &str,
        raw: &J,
        actor: &str,
        caller: Caller,
    ) -> ToolOutcome {
        // an agent proposes into its own draft; only the person applies
        let ceiling = catalog::ceiling(
            catalog::Client::Mcp,
            Mode::Propose,
            catalog::TierPolicy::default(),
            self.target,
        );
        let agent_only = registry::find(name).is_some_and(|c| c.surface == Surface::AgentOnly);
        // the group commands take the handle as their own argument
        let (handle, args) = if agent_only {
            (None, raw.clone())
        } else {
            mcp_tools::split_handle(raw)
        };
        let args = registry::spread_shared(name, &args).unwrap_or(args);
        // judged by the names read, run with the words said: the session tells what it read
        let named = registry::find(name).and_then(|c| catalog::aliased(c.spec, &args));
        // agents may ask for images whatever the chat profile says
        let cmd = match registry::gate_as(name, named.as_ref().unwrap_or(&args), caller, ceiling, true) {
            Ok(c) => c,
            // a bad write inside a group takes the whole group back: group_call does that
            Err(e) if e.code == ErrorCode::InvalidArgs && handle.is_some() => {
                match registry::find(name) {
                    Some(c) => c,
                    None => return e.outcome(),
                }
            }
            Err(e) => return e.outcome(),
        };
        if agent_only {
            return match name {
                mcp_tools::CHANGESET_BEGIN => self.group_begin(actor, &args),
                mcp_tools::CHANGESET_COMMIT => self.group_commit(actor, &args),
                mcp_tools::CHANGESET_ABORT => self.group_abort(actor, &args),
                mcp_tools::DRAFT_STATUS => self.draft_status(actor),
                mcp_tools::DISCARD_DRAFT => self.discard_draft(actor, "agent"),
                mcp_tools::REQUEST_APPLY => self.request_apply(actor),
                mcp_tools::OPS_DRY_RUN => self.ops_dry_run(actor, &args),
                mcp_tools::OPS_PROPOSE => self.ops_propose(actor, &args),
                mcp_tools::PROJECT_INFO => self.draft_seen(actor, |c| c.project_info()),
                mcp_tools::JOURNAL_READ => self.journal_read(&args),
                mcp_tools::EXPORT_IFC => self.export_applied(actor, |c| c.export_ifc_tool(&args)),
                mcp_tools::EXPORT_ENERGY => self.export_applied(actor, |c| c.export_energy_tool(&args)),
                mcp_tools::EXPORT_PDF => self.export_applied(actor, |c| c.export_pdf_tool(&args)),
                mcp_tools::EXPORT_XLSX => self.export_applied(actor, |c| c.export_xlsx_tool(&args)),
                mcp_tools::SAVE_PROJECT => self.save_project_tool(),
                mcp_tools::PLAN_STATUS => self.plan_status(actor),
                other => CmdError::from_text(&format!("unknown tool: {other}")).outcome(),
            };
        }
        let spec = cmd.spec;
        // an undo or redo is held in the draft for the person's Apply, never joined to a group
        if matches!(spec.name, "undo_step" | "redo_step") {
            if handle.is_some() {
                let why = "undo_step and redo_step stand alone: call them without a changeset handle";
                return CmdError::new(ErrorCode::InvalidArgs, why).outcome();
            }
            return self.history_request(spec, &args, actor);
        }
        if handle.is_none() && !matches!(spec.access, Access::Read) && self.history_pending(actor) {
            let why = "your draft holds an undo or redo: wait for the person's Apply, or discard_draft first";
            return CmdError::new(ErrorCode::Conflict, why).outcome();
        }
        // a stale handle must never turn a call of a dead group into a plain write
        if let Some(h) = handle {
            return self.group_call(spec, &args, actor, &h);
        }
        if self.group_open(actor) {
            // a write told busy leaves a trace: the person sees the agent was held back
            if !matches!(spec.access, Access::Read) {
                self.audit_as(actor, "apply", None, None, "busy");
            }
            return busy_because("changeset_open");
        }
        // it would spend the person's model key
        if spec.name == "family_quick" {
            return CmdError::new(ErrorCode::NotAllowed, super::super::quick_family::AGENT_NOTE).outcome();
        }
        if spec.name == "family_draft" {
            return self.family_draft_agent(&args, actor);
        }
        if matches!(spec.access, Access::Read) {
            return self.draft_read(spec.name, &args, actor);
        }
        self.draft_write(spec, &args, actor)
    }

    /// An agent's family text is checked and queued for the person; it adds no plan item
    /// and nothing opens by itself.
    fn family_draft_agent(&mut self, args: &J, actor: &str) -> ToolOutcome {
        // names are checked against the project, not against families this draft only queued
        self.finish_burst();
        let cancel = self.stop.clone();
        let cx = ddc_ai::CallCx {
            mode: ddc_ai::Mode::Propose,
            cancel: &cancel,
            actor,
            lang: self.lang,
        };
        self.fam_from_agent = true;
        let res = crate::ai::fam_tools::family_draft(self, args, &cx);
        self.fam_from_agent = false;
        match res {
            Ok(done) => ToolOutcome::ok(done.reply.text),
            Err(e) => ddc_ai::registry::CmdError::from_text(&e).outcome(),
        }
    }

    /// The chat's plan leaves the copy; its numbering stays, so ids never repeat.
    pub(super) fn stash_chat(&mut self) -> PlanState {
        let chat = std::mem::take(&mut self.plan);
        self.plan.next_item = chat.next_item;
        self.plan.next_slot = chat.next_slot;
        self.quiet = true;
        chat
    }

    /// The person's Apply or Reject decides what became of the agent's waiting items.
    pub(super) fn settle_items(&mut self, applied: bool) {
        for (id, state) in self.mcp_items.iter_mut().filter(|e| *e.1 == ITEM_WAITING) {
            let taken = applied && self.plan.items.iter().any(|i| i.id == *id && i.checked);
            *state = if taken { ITEM_APPLIED } else { ITEM_REJECTED };
        }
        self.waiting = None;
    }

    /// Time until the oldest waiting agent change on the chat card counts as rejected.
    pub(super) fn confirm_time_left(&self) -> Option<Duration> {
        let (since, _) = self.waiting.as_ref()?;
        Some(self.confirm_ttl.saturating_sub(since.elapsed()))
    }

    /// Nobody pressed Apply in time: the agent's waiting items leave the card, as on Reject.
    pub(super) fn expire_waiting(&mut self) {
        let Some((_, actor)) = self.waiting.take() else {
            return;
        };
        let gone: Vec<u32> = self
            .mcp_items
            .iter()
            .filter(|e| *e.1 == ITEM_WAITING)
            .map(|e| *e.0)
            .collect();
        for id in &gone {
            self.mcp_items.insert(*id, ITEM_REJECTED);
        }
        self.plan.items.retain(|i| !gone.contains(&i.id));
        self.plan.slot_owner.retain(|_, owner| !gone.contains(owner));
        let entry = self.entry(&actor, "reject", None, None, "timeout");
        self.send(FromWorker::Audit(entry));
        self.refresh();
    }

    fn plan_status(&self, actor: &str) -> ToolOutcome {
        let find = |id: u32| self.plan.items.iter().find(|i| i.id == id);
        let items: Vec<J> = self
            .mcp_items
            .iter()
            .map(|(id, state)| {
                let state = match find(*id) {
                    _ if *state != ITEM_WAITING => *state,
                    None => ITEM_REJECTED,
                    Some(i) if i.conflict.is_some() => ITEM_STALE,
                    Some(_) => ITEM_WAITING,
                };
                json!({"item": id, "state": state})
            })
            .collect();
        ToolOutcome::ok(reply(&[
            ("items", J::Array(items)),
            ("proposals", self.proposals.status_json()),
            ("draft", json!(self.number_of(actor))),
            ("note", json!("draft_status tells what waits in your draft")),
        ]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_starts_with_the_fence_whatever_the_fields_hold() {
        let text = reply(&[("status", json!("x")), ("result", json!("\"}"))]);
        assert!(text.starts_with(mcp_tools::FENCE));
        let v: J = serde_json::from_str(&text).unwrap();
        assert_eq!(v["result"], "\"}");
    }
}
