// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The draft of one external agent connection. Its writes are plan items like the chat's, kept
//! apart from the chat's card: the worker swaps them onto the scratch copy for each call, then
//! puts the chat's plan back. Nothing here reaches the live model; only the person's Apply does,
//! on the UI thread, as one undo step (`UiSession::apply_agent_draft`).

use super::mcp_core::{busy_because, reply};
use super::odd_sizes::odd_sizes;
use super::*;
use crate::ai::plan::{ElemDiff, PlanItem, VariantInfo};
use ddc_ai::mcp::tools as mcp_tools;
use ddc_model::{ElKey, RowKind};

/// Ended drafts remembered per connection, for `draft_status`.
const ENDED_KEPT: usize = 64;

/// While an agent keeps writing, a card is drawn again once this much time has passed. The last
/// write of a series is drawn by `draw_due_views`, and at once before any other message (user
/// input, a turn), before `draft_status`, `request_apply` and `changeset_commit`. Until a card is
/// drawn the UI knows it is behind (`FromWorker::AgentDrafts::late`) and refuses its Apply.
pub(super) const VIEW_GAP: Duration = Duration::from_millis(100);

/// What the agent reads with every queued write.
pub fn queued_note(number: u32) -> String {
    format!("queued in draft #{number}, pending user Apply")
}

/// One operation of a draft as the person reads it: the item and the elements it touches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentOp {
    pub item: u32,
    pub title: String,
    pub checked: bool,
    pub conflict: Option<String>,
    pub created: usize,
    pub changed: usize,
    pub deleted: usize,
}

impl AgentOp {
    pub fn elements(&self) -> usize {
        self.created + self.changed + self.deleted
    }
}

/// Per-item counts from the card's diff; elements no item claims stay out of every row.
pub fn ops_of(items: &[PlanItem], diff: &[ElemDiff]) -> Vec<AgentOp> {
    items
        .iter()
        .map(|i| {
            let n = |k: RowKind| {
                diff.iter()
                    .filter(|d| d.item == Some(i.id) && d.kind == k)
                    .count()
            };
            AgentOp {
                item: i.id,
                title: fmt::visible(&i.title),
                checked: i.checked,
                conflict: i.conflict.clone(),
                created: n(RowKind::Created),
                changed: n(RowKind::Changed),
                deleted: n(RowKind::Deleted),
            }
        })
        .collect()
}

/// What the UI shows and applies for one connection.
#[derive(Clone)]
pub struct AgentDraftView {
    /// `mcp:<client>`: the audit actor and the key of the draft.
    pub actor: String,
    /// The connection's own name, cleaned for display.
    pub name: String,
    pub number: u32,
    /// Bumped by every new picture of this draft: Apply names the one the person saw.
    pub rev: u64,
    pub ops: Vec<AgentOp>,
    pub plan: Arc<PlanView>,
    /// An undo or redo the agent asked for; the draft holds no plan items then.
    pub history: Option<crate::ai::history::Ask>,
}

impl AgentDraftView {
    pub fn base_head(&self) -> u64 {
        self.plan.compiled.base_head
    }

    pub fn blocked(&self) -> bool {
        self.plan.blocked() || self.plan.main_gate_blocks()
    }

    /// The checks that keep Apply off, so the person and the agent can name them.
    pub fn blockers(&self) -> Vec<&crate::ai::validate::PlanIssue> {
        self.plan
            .issues
            .iter()
            .chain(self.plan.main_issues.iter())
            .filter(|i| i.level == crate::ai::validate::IssueLevel::Block)
            .collect()
    }

    /// The card could not be drawn (`Core::undrawn`): only Re-check or Discard goes on from it.
    pub fn needs_recheck(&self) -> bool {
        let key = crate::ai::validate::replan_issue().text_key;
        self.plan.issues.iter().any(|i| i.text_key == key)
    }

    pub fn checked(&self) -> usize {
        self.ops.iter().filter(|o| o.checked).count()
    }

    /// Something to write and nothing that forbids it; staleness is the UI's to judge.
    pub fn appliable(&self) -> bool {
        !self.blocked() && (!self.plan.compiled.steps.is_empty() || self.history.is_some())
    }

    /// Every element the draft touches, for the outline in plan and 3D.
    pub fn keys(&self) -> Vec<ElKey> {
        self.plan.diff.iter().map(|d| d.key.clone()).collect()
    }
}

/// An open `changeset_begin` group inside one draft.
pub(super) struct Group {
    id: String,
    first_item: u32,
    title: Option<String>,
    variants: (Vec<VariantInfo>, u32),
    /// Asked with `atomic: true`: one failed write takes the whole group out.
    atomic: bool,
}

#[derive(Default)]
pub(super) struct AgentDraft {
    number: u32,
    plan: PlanState,
    group: Option<Group>,
    view: Option<Arc<AgentDraftView>>,
    history: Option<crate::ai::history::Ask>,
}

/// Item count, sum and largest id of a plan: tells that nobody changed the draft but the call.
type PlanKey = (usize, u64, u32);

fn plan_key(items: &[PlanItem]) -> PlanKey {
    let sum = items.iter().fold(0u64, |a, i| a.wrapping_add(u64::from(i.id)));
    (items.len(), sum, items.iter().map(|i| i.id).max().unwrap_or(0))
}

/// The copy still holds one connection's draft as its last call left it: the next call of that
/// connection goes on from it instead of rolling back and replaying every item, so what one
/// call costs no longer grows with the draft. Every other message of the worker puts the copy
/// back first (`Core::finish_burst`), and `Core::hot_ok` refuses a copy touched since.
#[derive(Debug)]
pub(super) struct Hot {
    actor: String,
    key: PlanKey,
    head: u64,
    copy_head: u64,
    base_seq: i64,
    live_head: u64,
}

#[derive(Default)]
pub(super) struct AgentDrafts {
    hot: Option<Hot>,
    /// Connections whose card does not show their last write yet (drawn less than `VIEW_GAP` ago).
    view_late: Vec<String>,
    last_view: Option<Instant>,
    /// True while the worker runs an agent's call (see `Core::on_mcp`).
    pub(super) in_mcp: bool,
    /// A flush draws every card, however recent the last picture is.
    flushing: bool,
    open: BTreeMap<String, AgentDraft>,
    ended: BTreeMap<String, (u32, &'static str)>,
    next_number: u32,
    next_group: u32,
    rev: u64,
    /// The person's draft messages handled so far: the UI's Apply waits until it catches up.
    pub(super) ack: u64,
}

impl AgentDrafts {
    fn end(&mut self, actor: &str, number: u32, how: &'static str) {
        if number > 0 {
            self.ended.insert(actor.to_string(), (number, how));
        }
        while self.ended.len() > ENDED_KEPT {
            self.ended.pop_first();
        }
    }
}

fn no_group() -> ToolOutcome {
    ToolOutcome::error(reply(&[
        ("status", json!("no_changeset")),
        ("error", json!("no open changeset with this handle: begin a new one")),
        ("code", json!(ErrorCode::NotFound.as_str())),
    ]))
}

/// Size warnings one reply carries.
const ODD_SHOWN: usize = 5;

/// An export while something waits for Apply: what the file lacks and the way to put it in.
fn not_in_file(out: ToolOutcome, own: Option<u32>, others: &[u32], chat: bool) -> ToolOutcome {
    let mut why = Vec::new();
    if let Some(number) = own {
        why.push(format!(
            "your draft #{number} is not applied and an export reads the applied model only: do not make its elements or sheets again; \
             call request_apply, wait until draft_status says last.state applied, then export under a new file name"
        ));
    }
    let mut theirs: Vec<String> = others.iter().map(|n| format!("draft #{n} of another connection")).collect();
    if chat {
        theirs.push("the card waiting in the editor's chat".to_string());
    }
    if !theirs.is_empty() {
        why.push(format!("not in the file either: {}; only the person applies them", theirs.join(", ")));
    }
    if why.is_empty() {
        return out;
    }
    let why = why.join("; ");
    let text = match out.text.strip_suffix('}') {
        _ if out.is_error => format!("{}; {why}", out.text),
        Some(body) => {
            let draft = own.map_or_else(String::new, |n| format!(",\"draft\":{n}"));
            format!("{body}{draft},\"not_in_file\":{}}}", J::String(why))
        }
        None => out.text.clone(),
    };
    ToolOutcome { text, ..out }
}

fn op_json(o: &AgentOp) -> J {
    json!({
        "item": o.item,
        "title": fmt::text(&o.title),
        "checked": o.checked,
        "conflict": o.conflict.as_deref().map(fmt::text),
        "created": o.created,
        "changed": o.changed,
        "deleted": o.deleted,
    })
}

/// The explicit flag on every read over MCP: whether it saw this connection's draft on top.
fn mark_view(out: ToolOutcome, draft: Option<u32>) -> ToolOutcome {
    if out.is_error {
        return out;
    }
    let seen = draft.is_some();
    let flag = format!(",\"draft_view\":{seen},\"draft\":{}", json!(draft));
    let text = match out.text.strip_prefix(mcp_tools::FENCE) {
        Some(rest) => format!("{}{flag}{rest}", mcp_tools::FENCE),
        None => reply(&[
            ("draft_view", json!(seen)),
            ("draft", json!(draft)),
            ("text", J::String(out.text.clone())),
        ]),
    };
    ToolOutcome { text, ..out }
}

impl Core {
    pub fn group_open(&self, actor: &str) -> bool {
        self.drafts.open.get(actor).is_some_and(|d| d.group.is_some())
    }

    /// The pictures the UI holds; sent after every change of any draft.
    fn send_drafts(&self) {
        let list: Vec<Arc<AgentDraftView>> = self
            .drafts
            .open
            .values()
            .filter_map(|d| d.view.clone())
            .collect();
        self.send(FromWorker::AgentDrafts {
            list,
            ack: self.drafts.ack,
            late: !self.drafts.view_late.is_empty(),
        });
    }

    pub(super) fn number_of(&self, actor: &str) -> Option<u32> {
        self.drafts
            .open
            .get(actor)
            .map(|d| d.number)
            .filter(|n| *n > 0)
    }

    pub(super) fn hot_of(&self, actor: &str) -> bool {
        self.drafts.hot.as_ref().is_some_and(|h| h.actor == actor)
    }

    fn hot_ok(&self, h: &Hot, actor: &str) -> bool {
        h.actor == actor
            && h.key == plan_key(&self.plan.items)
            && !self.broken
            && self.baseline.is_some()
            && self.rebase.is_none()
            && h.head == self.ed.model.change_head()
            && h.copy_head == self.copy_head
            && h.base_seq == self.base_seq
            && h.live_head == self.live_head
    }

    /// The copy goes back to the chat's plan, as after every call outside a series.
    pub(super) fn cool(&mut self) {
        if self.drafts.hot.take().is_some() {
            let keep = std::mem::take(&mut self.plan);
            self.plan.next_item = keep.next_item;
            self.plan.next_slot = keep.next_slot;
            self.restore_chat_plan(keep);
        }
    }

    /// Time until a card that was left out must be drawn.
    pub(super) fn views_due(&self) -> Option<Duration> {
        if self.drafts.view_late.is_empty() {
            return None;
        }
        let since = self.drafts.last_view.map_or(VIEW_GAP, |t| t.elapsed());
        Some(VIEW_GAP.saturating_sub(since))
    }

    /// Between two messages: a card whose time has come is drawn, however many calls are queued.
    pub(super) fn draw_due_views(&mut self) {
        if self.views_due() == Some(Duration::ZERO) {
            self.flush_views(true);
        }
    }

    /// Draws the cards that were left out. `keep`: the copy stays on the draft for the next call.
    /// A connection leaves `view_late` only after its card is drawn, so the UI is never told that
    /// all cards are current while one is not.
    pub(super) fn flush_views(&mut self, keep: bool) {
        let (was_mcp, was_flush) = (self.drafts.in_mcp, self.drafts.flushing);
        self.drafts.in_mcp = keep;
        self.drafts.flushing = true;
        while let Some(actor) = self.drafts.view_late.first().cloned() {
            if self.drafts.open.contains_key(&actor) {
                if let Err(e) = self.on_draft(&actor, true, |_| ()) {
                    self.send(FromWorker::Failed(e));
                    // the old card lacks the last writes: an Apply of it would lose them
                    self.replace_undrawn(&actor);
                }
            }
            if self.drafts.view_late.contains(&actor) {
                self.drafts.view_late.retain(|a| *a != actor);
                self.send_drafts();
            }
        }
        self.drafts.in_mcp = was_mcp;
        self.drafts.flushing = was_flush;
        if !keep {
            self.cool();
        }
    }

    fn card(&mut self, actor: &str, number: u32, v: PlanView) -> Arc<AgentDraftView> {
        self.drafts.rev += 1;
        self.drafts.last_view = Some(Instant::now());
        let name = actor.strip_prefix(ACTOR_PREFIX).unwrap_or(actor);
        Arc::new(AgentDraftView {
            actor: actor.to_string(),
            name: fmt::visible(name),
            number,
            rev: self.drafts.rev,
            ops: ops_of(&v.items, &v.diff),
            plan: Arc::new(v),
            history: None,
        })
    }

    /// A plan that cannot be drawn: its records stay named and a check blocks Apply, so the
    /// person always has a card to re-check or discard.
    fn undrawn(&self, plan: &PlanState) -> PlanView {
        let mut v = self.empty_view();
        v.items = plan.items.clone();
        v.issues = vec![crate::ai::validate::replan_issue()];
        v.variants = plan.variants.clone();
        v.variant = plan.variant;
        v
    }

    fn replace_undrawn(&mut self, actor: &str) {
        let Some(d) = self.drafts.open.get(actor) else { return };
        if d.plan.items.is_empty() || d.history.is_some() {
            return;
        }
        let (number, v) = (d.number, self.undrawn(&d.plan));
        let view = self.card(actor, number, v);
        if let Some(d) = self.drafts.open.get_mut(actor) {
            d.view = Some(view);
        }
    }

    /// Anything but an agent's call is about to run: cards drawn, copy back on the chat's plan.
    pub(super) fn finish_burst(&mut self) {
        self.flush_views(false);
    }

    /// Runs `f` with this connection's draft on the copy, then the chat's plan comes back.
    /// `picture`: the card is drawn again afterwards and the UI hears of it.
    /// During an agent's call the copy may stay on the draft for the next call, and the card is
    /// drawn at most once per `VIEW_GAP` (and once after the last of a series).
    fn on_draft<R>(
        &mut self,
        actor: &str,
        picture: bool,
        f: impl FnOnce(&mut Core) -> R,
    ) -> Result<R, AiError> {
        let chat = self.stash_chat();
        let chat_empty = chat.items.is_empty();
        let mut d = self.drafts.open.remove(actor).unwrap_or_default();
        let mut plan = std::mem::take(&mut d.plan);
        // one numbering for every plan of the session: item 7 is one item, whoever made it
        plan.next_item = plan.next_item.max(self.plan.next_item);
        plan.next_slot = plan.next_slot.max(self.plan.next_slot);
        self.plan = plan;
        let kept = match self.drafts.hot.take() {
            Some(h) => self.hot_ok(&h, actor),
            None => false,
        };
        let ready = if kept {
            Ok(())
        } else {
            self.rollback()
                .and_then(|()| self.ensure_baseline())
                .and_then(|()| {
                    if self.plan.items.is_empty() {
                        return Ok(());
                    }
                    match self.rebase.take() {
                        Some(ch) if !ch.all => {
                            let conn = self.ed.model.sql();
                            let hit = crate::ai::conflict::conflicts_named(
                                &self.plan.items,
                                &ch,
                                &|t, id| crate::ai::conflict::row_gone(conn, t, id),
                                &|id| crate::ai::conflict::level_name(conn, id),
                            );
                            crate::ai::conflict::hold(&mut self.plan, hit, &self.sets);
                            plan::replay_checked(
                                &mut self.plan,
                                &mut self.ed,
                                &self.sets,
                                &self.gens,
                                &self.rules,
                                self.live_head,
                            )
                        }
                        _ => plan::replay(
                            &mut self.plan,
                            &mut self.ed,
                            &self.sets,
                            &self.gens,
                            &self.rules,
                        ),
                    }
                    .map_err(AiError::from)
                })
        };
        if ready.is_ok() {
            // replayed from the base: the steps describe the copy again, as after `replan`
            self.broken = false;
        }
        let out = ready.map(|()| f(self));
        if !self.plan.items.is_empty() && d.number == 0 {
            self.drafts.next_number += 1;
            d.number = self.drafts.next_number;
        }
        let hold = self.drafts.in_mcp && out.is_ok() && chat_empty && !self.broken;
        let recent = self.drafts.last_view.is_some_and(|t| t.elapsed() < VIEW_GAP);
        let defer = hold && !self.drafts.flushing && recent;
        if picture && out.is_ok() && d.history.is_none() {
            if defer && !self.plan.items.is_empty() {
                if !self.drafts.view_late.iter().any(|a| a == actor) {
                    self.drafts.view_late.push(actor.to_string());
                }
            } else {
                self.drafts.view_late.retain(|a| a != actor);
                d.view = None;
                if !self.plan.items.is_empty() {
                    let v = match self.build_view(true) {
                        Ok(v) => v,
                        Err(e) => {
                            self.send(FromWorker::Failed(e));
                            self.undrawn(&self.plan)
                        }
                    };
                    d.view = Some(self.card(actor, d.number, v));
                }
            }
        }
        let counters = (self.plan.next_item, self.plan.next_slot);
        let key = plan_key(&self.plan.items);
        d.plan = std::mem::take(&mut self.plan);
        (self.plan.next_item, self.plan.next_slot) = counters;
        if !d.plan.items.is_empty() || d.group.is_some() || d.history.is_some() {
            self.drafts.open.insert(actor.to_string(), d);
        }
        self.quiet = false;
        if hold && key.0 > 0 {
            // the chat's plan is empty: only its numbering comes back; the copy stays as it is
            self.plan = chat;
            (self.plan.next_item, self.plan.next_slot) = counters;
            self.drafts.hot = Some(Hot {
                actor: actor.to_string(),
                key,
                head: self.ed.model.change_head(),
                copy_head: self.copy_head,
                base_seq: self.base_seq,
                live_head: self.live_head,
            });
        } else {
            self.restore_chat_plan(chat);
        }
        if picture {
            self.send_drafts();
        }
        out
    }

    /// A catalog write of an agent: an item of its own draft, never a step on the live model.
    pub(super) fn draft_write(
        &mut self,
        spec: &catalog::ToolSpec,
        args: &J,
        actor: &str,
    ) -> ToolOutcome {
        let res = self.on_draft(actor, true, |c| {
            let before = c.plan.next_item;
            let cancel = c.stop.clone();
            let cx = CallCx {
                mode: Mode::Propose,
                cancel: &cancel,
                actor,
                lang: c.lang,
            };
            let odd_before = odd_sizes(&c.ed.model);
            let out = c.call_tool(spec.name, args, &cx, true);
            let mut odd = odd_sizes(&c.ed.model);
            odd.retain(|w| !odd_before.contains(w));
            let ids: Vec<u32> = c
                .plan
                .items
                .iter()
                .filter(|i| i.id > before)
                .map(|i| i.id)
                .collect();
            (out, ids, odd)
        });
        match res {
            Err(e) => crate::ai::refusals::outcome(e),
            Ok((out, ids, _)) if out.is_error || ids.is_empty() => out,
            Ok((out, ids, mut odd)) => {
                let mut done = self.queued(actor, &ids, out, None);
                if !odd.is_empty() {
                    odd.truncate(ODD_SHOWN);
                    if let Some(body) = done.text.strip_suffix('}') {
                        done.text = format!("{body},\"size_warnings\":{}}}", json!(odd));
                    }
                }
                done
            }
        }
    }

    fn queued(&self, actor: &str, ids: &[u32], out: ToolOutcome, receipt: Option<J>) -> ToolOutcome {
        let number = self.number_of(actor).unwrap_or(0);
        let ops = self.drafts.open.get(actor).map_or(0, |d| d.plan.items.len());
        let text = reply(&[
            ("status", json!("pending_user")),
            ("queued", json!(true)),
            ("draft", json!(number)),
            ("note", json!(queued_note(number))),
            ("items", json!(ids)),
            ("ops", json!(ops)),
            ("result", J::String(out.text.clone())),
            ("receipt", receipt.unwrap_or(J::Null)),
        ]);
        ToolOutcome { text, ..out }
    }

    /// Reads see the live model with this connection's draft on top, so steps can chain.
    pub(super) fn draft_read(&mut self, name: &str, args: &J, actor: &str) -> ToolOutcome {
        self.draft_seen(actor, |c| {
            let cancel = c.stop.clone();
            let cx = CallCx {
                mode: Mode::ReadOnly,
                cancel: &cancel,
                actor,
                lang: c.lang,
            };
            c.call_tool(name, args, &cx, true)
        })
    }

    /// `read` on the live model with this connection's draft on top; the answer says so.
    pub(super) fn draft_seen(&mut self, actor: &str, read: impl FnOnce(&mut Core) -> ToolOutcome) -> ToolOutcome {
        let draft = self.number_of(actor);
        // the chat's card is no agent's business: with one on the copy, the copy is swapped
        let out = if draft.is_some() || !self.plan.items.is_empty() {
            match self.on_draft(actor, false, read) {
                Ok(o) => o,
                Err(e) => crate::ai::refusals::outcome(e),
            }
        } else {
            read(self)
        };
        mark_view(out, draft)
    }

    /// A file holds the applied model: neither the chat's card nor this draft goes into it, and
    /// the answer says so when the draft waits.
    pub(super) fn export_applied(&mut self, actor: &str, write: impl FnOnce(&mut Core) -> ToolOutcome) -> ToolOutcome {
        let own = self.number_of(actor);
        let others: Vec<u32> = self
            .drafts
            .open
            .iter()
            .filter(|(a, d)| a.as_str() != actor && !d.plan.items.is_empty())
            .map(|(_, d)| d.number)
            .collect();
        let chat = !self.plan.items.is_empty();
        let out = if self.plan.items.is_empty() {
            write(self)
        } else {
            // no connection is named "": its empty draft puts the copy on the applied model
            match self.on_draft("", false, write) {
                Ok(o) => o,
                Err(e) => return crate::ai::refusals::outcome(e),
            }
        };
        not_in_file(out, own, &others, chat)
    }

    pub(super) fn draft_status(&self, actor: &str) -> ToolOutcome {
        let d = self.drafts.open.get(actor);
        let view = d.and_then(|d| d.view.as_ref());
        let ops: Vec<J> = view.map_or(vec![], |v| v.ops.iter().map(op_json).collect());
        let stale = view.is_some_and(|v| v.base_head() < self.live_head);
        let last = self
            .drafts
            .ended
            .get(actor)
            .map_or(J::Null, |(n, how)| json!({"draft": n, "state": how}));
        let state = if ops.is_empty() { "none" } else { "pending_user" };
        ToolOutcome::ok(reply(&[
            ("draft", json!(self.number_of(actor))),
            ("state", json!(state)),
            ("ops", J::Array(ops)),
            ("stale", json!(stale)),
            (
                mcp_tools::HANDLE_ARG,
                json!(d.and_then(|d| d.group.as_ref()).map(|g| g.id.clone())),
            ),
            ("last", last),
            ("note", json!("only the person applies a draft")),
        ]))
    }

    /// The agent's `request_apply`: the card goes before the person, who alone applies it.
    /// The answer names every check that keeps Apply off, so the agent can fix its writes.
    pub(super) fn request_apply(&mut self, actor: &str) -> ToolOutcome {
        if self.group_open(actor) {
            return busy_because("changeset_open");
        }
        let Some(v) = self.drafts.open.get(actor).and_then(|d| d.view.clone()) else {
            return ToolOutcome::error(reply(&[
                ("status", json!("none")),
                ("error", json!("your draft is empty: nothing to apply")),
                ("code", json!(ErrorCode::NotFound.as_str())),
            ]));
        };
        let blocked: Vec<J> = v
            .blockers()
            .iter()
            .map(|i| json!({"check": i.text_key, "item": i.item, "args": i.args}))
            .collect();
        let stale = v.base_head() < self.live_head;
        let entry = self.entry(actor, "plan", Some(format!("draft={}", v.number)), None, "apply_asked");
        self.send(FromWorker::Audit(entry));
        self.send(FromWorker::AgentApplyAsked {
            actor: actor.to_string(),
        });
        let note = if !blocked.is_empty() {
            "a check blocks Apply: fix or drop the named operations, then ask again"
        } else if stale {
            "the model changed since: the person re-checks the draft before Apply"
        } else {
            "the card is before the person; only their Apply writes the model"
        };
        let out = ToolOutcome::ok(reply(&[
            ("status", json!("awaiting_user")),
            ("draft", json!(v.number)),
            ("ops", json!(v.ops.len())),
            ("blocked", J::Array(blocked)),
            ("stale", json!(stale)),
            ("note", json!(note)),
        ]));
        self.late_critic(actor, out)
    }

    /// The reply that ends a series of writes carries the review of those not yet reviewed.
    fn late_critic(&mut self, actor: &str, mut out: ToolOutcome) -> ToolOutcome {
        let late = self.on_draft(actor, false, |c| {
            crate::ai::critic_hook::critic_behind(c).then(|| crate::ai::critic_hook::critic_note(c)).flatten()
        });
        if let Ok(Some(note)) = late {
            out.text = crate::ai::critic_hook::with_note(&out.text, &note, self.max_chars);
        }
        out
    }

    /// The agent's own `discard_draft` or the person's Discard: the copy never held it.
    pub(super) fn discard_draft(&mut self, actor: &str, by: &str) -> ToolOutcome {
        let Some(d) = self.drafts.open.remove(actor) else {
            // the person's Discard waits for this ack, even when the agent was faster
            self.send_drafts();
            return ToolOutcome::ok(reply(&[("status", json!("none"))]));
        };
        self.drafts.end(actor, d.number, "discarded");
        self.drafts.view_late.retain(|a| a != actor);
        self.cool();
        let plan = Some(format!("draft={}", d.number));
        let entry = self.entry(actor, "reject", plan, None, by);
        self.send(FromWorker::Audit(entry));
        self.send_drafts();
        ToolOutcome::ok(reply(&[
            ("status", json!("discarded")),
            ("draft", json!(d.number)),
        ]))
    }

    /// The person's Apply of draft `number` went in: the live model holds it now.
    pub(super) fn draft_applied(&mut self, actor: &str, number: u32) {
        if self.drafts.open.get(actor).is_some_and(|d| d.number == number) {
            self.drafts.open.remove(actor);
            self.drafts.end(actor, number, "applied");
        }
        self.send_drafts();
    }

    /// Compiled again on the copy as the live model is now; conflicts land on their items.
    pub(super) fn draft_recheck(&mut self, actor: &str) {
        self.drafts.ack += 1;
        if !self.drafts.open.contains_key(actor) {
            self.send_drafts();
            return;
        }
        if self.history_pending(actor) {
            self.history_recheck(actor);
            return;
        }
        if let Err(e) = self.on_draft(actor, true, |_| ()) {
            self.send(FromWorker::Failed(e));
            self.send_drafts();
        }
    }

    /// An agent holds an undo or redo in its draft.
    pub(super) fn history_pending(&self, actor: &str) -> bool {
        self.drafts.open.get(actor).is_some_and(|d| d.history.is_some())
    }

    fn history_view(&mut self, actor: &str, number: u32, ask: &crate::ai::history::Ask) -> Arc<AgentDraftView> {
        self.drafts.rev += 1;
        let name = actor.strip_prefix(ACTOR_PREFIX).unwrap_or(actor);
        let op = AgentOp {
            item: 0,
            title: fmt::visible(&ask.title()),
            checked: true,
            conflict: None,
            created: 0,
            changed: 0,
            deleted: 0,
        };
        Arc::new(AgentDraftView {
            actor: actor.to_string(),
            name: fmt::visible(name),
            number,
            rev: self.drafts.rev,
            ops: vec![op],
            plan: Arc::new(self.empty_view()),
            history: Some(ask.clone()),
        })
    }

    /// The journal moved since the request: it stands only while it still names the newest step.
    fn history_recheck(&mut self, actor: &str) {
        let Some((number, ask)) = self
            .drafts
            .open
            .get(actor)
            .and_then(|d| d.history.clone().map(|a| (d.number, a)))
        else {
            self.send_drafts();
            return;
        };
        let still = self.on_draft(actor, false, |c| match ask.kind {
            crate::ai::history::Kind::Undo => {
                crate::ai::history::check_undo(&c.ed.model, c.base_op_seq(), ask.seq, ask.person_step).map(|_| ())
            }
            crate::ai::history::Kind::Redo => Ok(()),
        });
        match still {
            Ok(Ok(())) => {
                let view = self.history_view(actor, number, &ask);
                if let Some(d) = self.drafts.open.get_mut(actor) {
                    d.view = Some(view);
                }
            }
            _ => {
                self.drafts.open.remove(actor);
                self.drafts.end(actor, number, "stale");
                let entry = self.entry(actor, "reject", Some(format!("draft={number}")), None, "stale");
                self.send(FromWorker::Audit(entry));
            }
        }
        self.send_drafts();
    }

    /// An agent's `undo_step` or `redo_step`: checked on the journal as it is, then held in its
    /// draft until the person's Apply. Nothing reaches the model here.
    pub(super) fn history_request(&mut self, spec: &catalog::ToolSpec, args: &J, actor: &str) -> ToolOutcome {
        if self.group_open(actor) {
            return busy_because("changeset_open");
        }
        if self.drafts.open.get(actor).is_some_and(|d| !d.plan.items.is_empty()) {
            return CmdError::new(
                ErrorCode::Conflict,
                "your draft holds writes: ask the person to apply it, or discard_draft, then ask for the undo",
            )
            .outcome();
        }
        self.hist_open = true;
        self.hist_redo = true;
        let res = self.on_draft(actor, false, |c| {
            let cancel = c.stop.clone();
            let cx = CallCx { mode: Mode::Propose, cancel: &cancel, actor, lang: c.lang };
            c.call_tool(spec.name, args, &cx, true)
        });
        self.hist_open = false;
        self.hist_redo = false;
        let ask = self.hist_ask.take();
        let out = match res {
            Ok(o) => o,
            Err(e) => return crate::ai::refusals::outcome(e),
        };
        let Some(ask) = ask.filter(|_| !out.is_error) else {
            return out;
        };
        // a new request takes the place of the one before it
        let number = match self.drafts.open.get(actor) {
            Some(d) if d.number > 0 => d.number,
            _ => {
                self.drafts.next_number += 1;
                self.drafts.next_number
            }
        };
        let view = self.history_view(actor, number, &ask);
        let d = AgentDraft { number, plan: PlanState::default(), group: None, view: Some(view), history: Some(ask.clone()) };
        self.drafts.open.insert(actor.to_string(), d);
        let entry = self.entry(actor, "plan", Some(format!("draft={number}")), Some(ask.title()), "queued");
        self.send(FromWorker::Audit(entry));
        self.send_drafts();
        let text = reply(&[
            ("status", json!("pending_user")),
            ("queued", json!(true)),
            ("draft", json!(number)),
            ("note", json!(queued_note(number))),
            ("ops", json!(1)),
            ("result", J::String(out.text.clone())),
        ]);
        ToolOutcome { text, ..out }
    }

    /// The person's ticks: Apply takes only the ticked operations.
    pub(super) fn draft_checked(&mut self, actor: &str, list: &[(u32, bool)]) {
        self.drafts.ack += 1;
        if !self.drafts.open.contains_key(actor) {
            self.send_drafts();
            return;
        }
        let res = self.on_draft(actor, true, |c| {
            for (id, on) in list {
                if let Some(i) = c.plan.items.iter_mut().find(|i| i.id == *id) {
                    i.checked = *on;
                }
            }
            c.replan()
        });
        if let Err(e) = res.and_then(|r| r) {
            self.send(FromWorker::Failed(e));
            self.send_drafts();
        }
    }

    pub(super) fn group_begin(&mut self, actor: &str, args: &J) -> ToolOutcome {
        if self.group_open(actor) {
            return busy_because("changeset_open");
        }
        self.drafts.next_group += 1;
        let id = format!("cs{}", self.drafts.next_group);
        let title = args["title"].as_str().map(fmt::text);
        let chat_next = self.plan.next_item;
        let d = self.drafts.open.entry(actor.to_string()).or_default();
        d.group = Some(Group {
            id: id.clone(),
            first_item: d.plan.next_item.max(chat_next),
            title: title.clone(),
            variants: (d.plan.variants.clone(), d.plan.variant),
            atomic: args["atomic"].as_bool().unwrap_or(false),
        });
        let entry = self.entry(actor, "plan", Some(id.clone()), title, "open");
        self.send(FromWorker::Audit(entry));
        let atomic = args["atomic"].as_bool().unwrap_or(false);
        ToolOutcome::ok(reply(&[
            ("status", json!("open")),
            (mcp_tools::HANDLE_ARG, json!(id)),
            ("atomic", json!(atomic)),
        ]))
    }

    fn own_group(&self, actor: &str, handle: &str) -> bool {
        self.drafts
            .open
            .get(actor)
            .and_then(|d| d.group.as_ref())
            .is_some_and(|g| g.id == handle)
    }

    /// Items a failed call may have left behind (ids above `before`) leave the draft.
    fn drop_items_after(&mut self, actor: &str, before: u32) {
        let left = self
            .drafts
            .open
            .get(actor)
            .is_some_and(|d| d.plan.items.iter().any(|i| i.id > before));
        if !left {
            return;
        }
        let res = self.on_draft(actor, true, move |c| {
            c.plan.items.retain(|i| i.id <= before);
            c.plan.slot_owner.retain(|_, owner| *owner <= before);
            if c.plan.items.is_empty() {
                return Ok(());
            }
            c.replan()
        });
        if let Err(e) = res.and_then(|r| r) {
            self.send(FromWorker::Failed(e));
        }
    }

    /// The group's items leave the draft again; the rest of the draft stays.
    fn cut_group(&mut self, actor: &str) -> Option<Group> {
        let g = self.drafts.open.get_mut(actor)?.group.take()?;
        let first = g.first_item;
        let variants = g.variants.clone();
        let res = self.on_draft(actor, true, move |c| {
            c.plan.items.retain(|i| i.id <= first);
            c.plan.slot_owner.retain(|_, owner| *owner <= first);
            (c.plan.variants, c.plan.variant) = variants;
            if c.plan.items.is_empty() {
                return Ok(());
            }
            c.replan()
        });
        if let Err(e) = res.and_then(|r| r) {
            self.send(FromWorker::Failed(e));
        }
        Some(g)
    }

    fn group_rolled_back(&mut self, actor: &str, e: CmdError) -> ToolOutcome {
        if let Some(g) = self.cut_group(actor) {
            let entry = self.entry(actor, "reject", Some(g.id), g.title, "rolled_back");
            self.send(FromWorker::Audit(entry));
        }
        // the group's own failure keeps its code: the agent learns why, not only that
        ToolOutcome::error(reply(&[
            ("status", json!("rolled_back")),
            ("error", json!(fmt::clip(&e.message, 1000))),
            ("code", json!(e.code.as_str())),
        ]))
    }

    fn group_atomic(&self, actor: &str) -> bool {
        self.drafts
            .open
            .get(actor)
            .and_then(|d| d.group.as_ref())
            .is_some_and(|g| g.atomic)
    }

    /// A failed write in a group: an atomic group goes back whole; otherwise only this call
    /// failed, it left nothing, and the earlier writes and the open group stay.
    fn group_op_failed(&mut self, actor: &str, tool: &str, e: CmdError) -> ToolOutcome {
        if self.group_atomic(actor) {
            return self.group_rolled_back(actor, e);
        }
        let ops = self.drafts.open.get(actor).map_or(0, |d| d.plan.items.len());
        ToolOutcome::error(reply(&[
            ("status", json!("op_failed")),
            ("tool", json!(tool)),
            ("error", json!(fmt::clip(&e.message, 1000))),
            ("code", json!(e.code.as_str())),
            ("kept_ops", json!(ops)),
            ("note", json!("this call wrote nothing; earlier writes stay and the changeset stays open")),
        ]))
    }

    /// A catalog call that names a group: it must be this agent's open one.
    pub(super) fn group_call(
        &mut self,
        spec: &catalog::ToolSpec,
        args: &J,
        actor: &str,
        handle: &str,
    ) -> ToolOutcome {
        if !self.own_group(actor, handle) {
            return no_group();
        }
        let is_read = matches!(spec.access, Access::Read);
        if let Err(e) = catalog::validate(spec, args) {
            return if is_read {
                ToolOutcome::error(e)
            } else {
                self.group_op_failed(actor, spec.name, CmdError::from_text(&e))
            };
        }
        if is_read {
            return self.draft_read(spec.name, args, actor);
        }
        let before = self
            .drafts
            .open
            .get(actor)
            .and_then(|d| d.plan.items.iter().map(|i| i.id).max())
            .unwrap_or(0);
        let out = self.draft_write(spec, args, actor);
        if out.is_error {
            let e = ddc_ai::registry::error_of(&out)
                .unwrap_or_else(|| CmdError::from_text(&out.text));
            self.drop_items_after(actor, before);
            return self.group_op_failed(actor, spec.name, e);
        }
        out
    }

    pub(super) fn group_commit(&mut self, actor: &str, args: &J) -> ToolOutcome {
        let handle = args[mcp_tools::HANDLE_ARG].as_str().unwrap_or_default();
        if !self.own_group(actor, handle) {
            return no_group();
        }
        if let Some(v) = args["variant"].as_u64() {
            let v = u32::try_from(v).unwrap_or(u32::MAX);
            let res = self.on_draft(actor, true, |c| {
                if !c.plan.variants.iter().any(|x| x.id == v) {
                    return Err(AiError::Internal("unknown variant".to_string()));
                }
                c.set_variant(v);
                c.replan()
            });
            if let Err(e) = res.and_then(|r| r) {
                return self.group_rolled_back(actor, CmdError::from_text(&e.to_string()));
            }
        }
        let Some(g) = self
            .drafts
            .open
            .get_mut(actor)
            .and_then(|d| d.group.take())
        else {
            return no_group();
        };
        let entry = self.entry(actor, "plan", Some(g.id.clone()), g.title, "commit");
        self.send(FromWorker::Audit(entry));
        // the variant's card may be left for later, and the receipt is read from the card
        self.flush_views(true);
        let receipt = self.group_receipt(actor, g.first_item);
        let ids: Vec<u32> = self.drafts.open.get(actor).map_or(vec![], |d| {
            d.plan
                .items
                .iter()
                .filter(|i| i.id > g.first_item)
                .map(|i| i.id)
                .collect()
        });
        if self.drafts.open.get(actor).is_some_and(|d| d.plan.items.is_empty()) {
            self.drafts.open.remove(actor);
        }
        if ids.is_empty() {
            return ToolOutcome::ok(reply(&[("status", json!("no_change"))]));
        }
        self.queued(actor, &ids, ToolOutcome::ok(String::new()), receipt)
    }

    /// What the group will do once the person applies it, from the card's own diff.
    fn group_receipt(&self, actor: &str, first_item: u32) -> Option<J> {
        let v = self.drafts.open.get(actor)?.view.clone()?;
        let diff: Vec<ElemDiff> = v
            .plan
            .diff
            .iter()
            .filter(|e| e.item.is_some_and(|i| i > first_item))
            .cloned()
            .collect();
        let issues: Vec<_> = v.plan.issues.iter().chain(&v.plan.main_issues).cloned().collect();
        let label = format!("AI draft #{}", v.number);
        let r = crate::ai::receipt::WriteReceipt::build(&diff, &v.plan.qty, &issues, v.base_head(), false, &label);
        Some(r.to_json())
    }

    pub(super) fn group_abort(&mut self, actor: &str, args: &J) -> ToolOutcome {
        let handle = args[mcp_tools::HANDLE_ARG].as_str().unwrap_or_default();
        if !self.own_group(actor, handle) {
            return no_group();
        }
        if let Some(g) = self.cut_group(actor) {
            let entry = self.entry(actor, "reject", Some(g.id), g.title, "aborted");
            self.send(FromWorker::Audit(entry));
        }
        ToolOutcome::ok(reply(&[("status", json!("aborted"))]))
    }

    /// Access was revoked: open groups go, the drafts stay for the person to decide.
    pub(super) fn drop_groups(&mut self, reason: &str) {
        let open: Vec<String> = self
            .drafts
            .open
            .iter()
            .filter(|(_, d)| d.group.is_some())
            .map(|(a, _)| a.clone())
            .collect();
        for actor in open {
            if let Some(g) = self.cut_group(&actor) {
                let entry = self.entry(&actor, "reject", Some(g.id), g.title, reason);
                self.send(FromWorker::Audit(entry));
            }
        }
    }
}

#[cfg(test)]
#[path = "agent_draft_tests.rs"]
mod tests;
