// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One request against a project without a window: the panel's own session (`UiSession`) driven
//! until it is idle, its plan applied only when asked. `ddc ai` and the eval runner use it.

use super::unseen::{self, Before};
use crate::ai::run_end;
use crate::ai::session::{UiEvent, CONFIRM_TTL};
use crate::ai::{AiError, SessionCfg, UiSession, ViewCtx};
use crate::editor::Editor;
use ddc_ai::gateway::{cost_of, Balance};
use ddc_ai::{Limits, Mode, Profile, Provider};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use web_time::{Duration, Instant};

/// Why a turn did not end on its own.
#[derive(Debug)]
pub enum DriveErr {
    Send(AiError),
    Timeout,
}

impl std::fmt::Display for DriveErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DriveErr::Send(e) => write!(f, "send: {e}"),
            DriveErr::Timeout => f.write_str("the turn did not finish in time"),
        }
    }
}

/// Sends `say` and hands every event to `on` until the session is idle. `on` returning false
/// cancels the turn once (a budget reached); the events after it are still delivered.
pub fn drive_turn(
    s: &mut UiSession,
    ed: &mut Editor,
    say: String,
    view: ViewCtx,
    timeout: Duration,
    on: &mut dyn FnMut(UiEvent) -> bool,
) -> Result<(), DriveErr> {
    s.send_turn(ed, say, view, Mode::Propose)
        .map_err(DriveErr::Send)?;
    let deadline = Instant::now() + timeout;
    let mut cancelled = false;
    loop {
        let idle = s.wait_idle(ed, Duration::from_secs(1));
        for e in s.drain_events() {
            if !on(e) && !cancelled {
                cancelled = true;
                s.cancel();
            }
        }
        if idle {
            return Ok(());
        }
        if Instant::now() > deadline {
            s.cancel();
            return Err(DriveErr::Timeout);
        }
    }
}

/// Brings the card to where Apply is allowed: the review the person would confirm, and with
/// `allow_large` the large-change switch. Returns whether Apply may run now.
pub fn ready_to_apply(
    s: &mut UiSession,
    ed: &mut Editor,
    timeout: Duration,
    allow_large: bool,
) -> bool {
    let Some(p) = s.plan() else {
        return false;
    };
    if !p.unreviewed.is_empty() || s.redraft().is_some() {
        let rev = s.plan_rev();
        s.review(Some(rev));
        s.wait_idle(ed, timeout);
    }
    if !s.can_apply() && allow_large {
        s.allow_large(true);
        s.wait_idle(ed, timeout);
    }
    s.can_apply()
}

/// A plain view of the plan (the 2D plan, the current level, nothing picked).
pub fn plain_view(ed: &Editor) -> ViewCtx {
    ViewCtx {
        view: "plan".to_string(),
        level: ed.level,
        units: ed.tool.units,
        ..ViewCtx::default()
    }
}

pub struct Request {
    pub prompt: String,
    pub provider: Arc<dyn Provider>,
    pub profile: Profile,
    /// Stops the run when its cost at the profile prices reaches it.
    pub budget: Option<f64>,
    pub apply: bool,
    /// Lets a large change through, as the card's switch does.
    pub allow_large: bool,
    pub turn_timeout: Duration,
    /// Per-turn limits other than the cost; `None` keeps the stock one.
    pub max_tokens: Option<u64>,
    pub max_time_s: Option<u32>,
    /// Lifts steps, calls, tokens, time and plan size (`--ai-unlimited`, `DDC_AI_UNLIMITED=1`);
    /// the money budget and the mass-delete confirmation stay.
    pub unlimited: bool,
    /// Turns that go on by themselves after a stop at steps, calls, tokens or time.
    pub auto_continue: u32,
    /// Applies a plan a limit cut short; without it such a plan is printed and kept.
    pub apply_partial: bool,
}

/// The money side before the first step: what one step may cost at most (a full context in, the
/// output limit out) and what the server says is left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Estimate {
    pub step_max: Option<f64>,
    pub balance: Option<Balance>,
}

pub fn estimate(profile: &Profile, provider: &dyn Provider) -> Estimate {
    let (pi, po) = (profile.price_in_per_mtok, profile.price_out_per_mtok);
    Estimate {
        step_max: cost_of(
            u64::from(profile.context_tokens),
            u64::from(profile.max_output_tokens),
            pi,
            po,
        ),
        balance: provider.balance().ok().flatten(),
    }
}

#[derive(Debug, Default)]
pub struct Report {
    pub estimate: Estimate,
    pub answer: String,
    /// Titles of the plan items, in card order.
    pub items: Vec<String>,
    /// Blocking issues of the card; `issue_lines` words them.
    pub blocked: Vec<crate::ai::validate::PlanIssue>,
    /// The runs the plan leaves unconnected; `open_run_lines` words them.
    pub open_runs: Vec<crate::ai::validate::PlanIssue>,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub cost: Option<f64>,
    pub over_budget: bool,
    /// The limit that ended the turn (`TurnEnd::LimitHit`): tokens, wall, cost, steps, output...
    pub limit: Option<&'static str>,
    /// The plan was kept, not applied: a limit stopped the turn (`Request::apply_partial`).
    pub held_partial: bool,
    /// The project's money limit left no room for the turn: nothing was sent.
    pub cost_stop: Option<crate::ai::cost_guard::Stop>,
    /// The undo step of the applied plan.
    pub applied: Option<i64>,
    /// What really happened, read from the model after the run; it heads `answer`.
    pub result: Vec<String>,
    /// What `undo_last` took back; empty when nothing was undone.
    pub undone: Vec<String>,
    pub drafts: Vec<run_end::Draft>,
    pub failed: Option<String>,
    /// The ask level of the run, and whether its plan would wait for the person's Apply in the
    /// panel (`None`: no plan); `--apply` is that Apply here.
    pub ask_level: crate::ai::ask_level::AskLevel,
    pub waits: Option<bool>,
    /// Where the result went when not to `out`.
    pub saved_to: Option<std::path::PathBuf>,
}

/// What a person grants besides the Apply.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Extras {
    /// Loads the family drafts of the run into the project.
    pub accept_family: bool,
    /// Also the drafts that change types, parameters or bodies the request does not name.
    pub accept_unasked: bool,
    /// How much the assistant asks (`--ask-level`); `None`: the project's, else balanced.
    pub ask_level: Option<crate::ai::ask_level::AskLevel>,
    /// An `out` that appeared during the run is kept; the result goes to a file beside it.
    pub keep_existing: bool,
}

/// Opens a copy of `project` (never the file itself), runs `req` on it and, when the plan was
/// applied, saves the result to `out`. `None` project: an empty one.
pub fn run_project(project: Option<&Path>, out: Option<&Path>, req: &Request) -> Report {
    run_project_with(project, out, req, Extras::default())
}

pub fn run_project_with(project: Option<&Path>, out: Option<&Path>, req: &Request, extras: Extras) -> Report {
    run_project_cap(project, out, req, extras, None)
}

/// `run_project_with` with the project's money limit set for this run first (`--project-cap-usd`;
/// zero is "no limit"); it is saved with the project when the run saves one.
pub fn run_project_cap(
    project: Option<&Path>,
    out: Option<&Path>,
    req: &Request,
    extras: Extras,
    cap: Option<f64>,
) -> Report {
    let mut r = Report::default();
    let mut ed = match open(project) {
        Ok(e) => e,
        Err(e) => {
            r.failed = Some(e);
            return r;
        }
    };
    if let Some(c) = cap {
        crate::ai::cost_guard::set_cap(&ed.model, c);
    }
    let work = match ddc_model::tool_steps::ToolWork::begin(&ed.model) {
        Ok(w) => w,
        Err(e) => {
            r.failed = Some(format!("journal: {e}"));
            return r;
        }
    };
    let mut r = run_with(&mut ed, req, extras);
    if let (Some(out), true) = (out, r.changed()) {
        if let Err(e) = keep_list(work, &ed.model, req.allow_large) {
            (r.failed, r.applied) = (Some(e), None);
            r.undone.clear();
            r.drafts.iter_mut().for_each(|d| d.accepted = false);
            return r;
        }
        let to = if extras.keep_existing && out.exists() { free_beside(out) } else { out.to_path_buf() };
        match ed.save_project_as(&to) {
            Err(e) => r.failed = Some(format!("{}: {e:?}", to.display())),
            Ok(()) if to != out => {
                r.saved_to = Some(to.clone());
                r.failed = Some(format!(
                    "{} appeared during the run and is kept (--force replaces it); the result is saved in {}",
                    out.display(),
                    to.display()
                ))
            }
            Ok(()) => {}
        }
    }
    r
}

/// Writes the run into the project's list, or says why the project is not saved.
fn keep_list(work: ddc_model::tool_steps::ToolWork, m: &ddc_model::Model, allow_large: bool) -> Result<(), String> {
    let Some(steps) = work.list(m, true).map_err(|e| format!("journal: {e}"))? else {
        return Ok(());
    };
    if let Some(why) = unseen::refusal(&steps, m).filter(|_| !allow_large) {
        return Err(format!("{why}; --allow-large saves it as it is"));
    }
    unseen::store(steps, m)
}

/// `<stem>.new-<process>.ddc` beside `out`, the first such name nothing has.
fn free_beside(out: &Path) -> std::path::PathBuf {
    let stem = out.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "project".into());
    let pid = ddc_model::process_id();
    let mut names = std::iter::once(format!("{stem}.new-{pid}.ddc")).chain((2u32..).map(|n| format!("{stem}.new-{pid}-{n}.ddc")));
    let free = names.find(|n| !out.with_file_name(n).exists()).expect("the numbers do not run out");
    out.with_file_name(free)
}

impl Report {
    /// The project differs from the input: an Apply, an undo or an accepted family.
    pub fn changed(&self) -> bool {
        self.applied.is_some() || !self.undone.is_empty() || self.drafts.iter().any(|d| d.accepted)
    }
}

fn open(project: Option<&Path>) -> Result<Editor, String> {
    open_at(project, ddc_model::clock_nanos())
}

fn open_at(project: Option<&Path>, nanos: u128) -> Result<Editor, String> {
    let mut ed = Editor::new_in_memory().map_err(|e| format!("editor: {e}"))?;
    ed.reload().map_err(|e| format!("editor: {e}"))?;
    if let Some(src) = project {
        let copy = ddc_model::temp_path("ddc_ai", ".ddc", nanos);
        if !src.is_file() {
            return Err(format!("no project file {}: check the path (ddc new makes a project)", src.display()));
        }
        let opened = std::fs::copy(src, &copy).map_err(|e| format!("{}: {e}", src.display())).and_then(|_| {
            ed.open_project(&copy).map_err(|e| {
                format!("{}: {e}; open a backup or another .ddc project (ddc info checks a file)", src.display())
            })
        });
        // the editor works on a file of its own and never reads the copy again
        ddc_model::remove_db_files(&copy);
        opened?;
    }
    Ok(ed)
}

/// The blocking issues as the card words them, in the language of a locale code (`en`, `de_DE`).
pub fn issue_lines(r: &Report, lang: &str) -> Vec<String> {
    worded(&r.blocked, lang)
}

/// `open_runs` in the words of the card.
pub fn open_run_lines(r: &Report, lang: &str) -> Vec<String> {
    worded(&r.open_runs, lang)
}

fn worded(list: &[crate::ai::validate::PlanIssue], lang: &str) -> Vec<String> {
    let cat = ddc_ui::Catalog::new(ddc_ui::Lang::from_code(lang));
    list.iter()
        .map(|i| crate::ai::ui::logic::issue_text(&cat, i))
        .collect()
}

/// The request in a session on `ed`. A spent balance stops it before anything is sent.
pub fn run(ed: &mut Editor, req: &Request) -> Report {
    run_with(ed, req, Extras::default())
}

pub fn run_with(ed: &mut Editor, req: &Request, extras: Extras) -> Report {
    let mut r = Report::default();
    let local_only = crate::ai::ui::connect::policy_flag(&ed.model, "egress.local_only", false);
    if local_only && !ddc_ai::egress::is_local_url(&req.profile.base_url) {
        r.failed = Some("this project allows only a connection on this computer".into());
        return r;
    }
    // before anything is asked of the provider, the balance call included
    if let Some(stop) = crate::ai::cost_guard::check_turn(&ed.model, 0.0) {
        r.cost_stop = Some(stop);
        return r;
    }
    r.estimate = estimate(&req.profile, req.provider.as_ref());
    if r.estimate
        .balance
        .and_then(|b| b.spendable())
        .is_some_and(|left| left <= 0.0)
    {
        r.failed = Some(ddc_ai::ProviderError::NoCredit("balance 0".into()).to_string());
        return r;
    }
    let reach = if req.unlimited || ddc_ai::limits::env_unlimited() {
        ddc_ai::limits::Reach::Unlimited
    } else {
        ddc_ai::limits::set_profile_reach(req.profile.reach);
        crate::ai::ui::connect::reach_of(&ed.model)
    };
    let base = Limits::reach(reach);
    // what the project has left is a money cap of this run too
    let left = crate::ai::ui::connect::project_cap_of(&ed.model)
        .map(|cap| (cap - crate::ai::ui::connect::spent_of(&ed.model)).max(0.0));
    let limits = Limits {
        max_cost: match (req.budget, left) {
            (Some(b), Some(l)) => Some(b.min(l)),
            (b, l) => b.or(l),
        },
        max_turn_tokens: req.max_tokens.unwrap_or(base.max_turn_tokens),
        max_wall_s: req.max_time_s.unwrap_or(base.max_wall_s),
        ..base
    };
    let cfg = SessionCfg {
        provider: req.provider.clone(),
        // no snapshots are allowed here: the model is not offered a picture tool the gate refuses
        profile: Profile { images: false, ..req.profile.clone() },
        limits: limits.clone(),
        session: format!("cli-{}", ddc_model::process_id()),
        allow_snapshots: Arc::new(AtomicBool::new(false)),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: true,
    };
    let mut s = match UiSession::start(ed, cfg, plain_view(ed)) {
        Ok(s) => s,
        Err(e) => {
            r.failed = Some(format!("session: {e}"));
            return r;
        }
    };
    if !s.wait_idle(ed, req.turn_timeout) {
        r.failed = Some("the session did not open".into());
        return r;
    }
    s.set_limits(limits, reach);
    s.set_run(req.apply, run_end::own_last(&ed.model));
    let ask = extras.ask_level.unwrap_or_else(|| crate::ai::ask_level::resolve(Default::default(), &ed.model));
    s.set_ask_level(ask);
    r.ask_level = ask;
    let undo_at = std::cell::Cell::new(None::<i64>);
    let mut found: Vec<(String, String)> = vec![];
    let budget = req.budget;
    let (failed_at, mut over) = (std::cell::RefCell::new(None::<String>), false);
    let limit_hit = std::cell::Cell::new(None::<&'static str>);
    let (left, mut guessed, mut last_text) = (std::cell::Cell::new(req.auto_continue), false, 0);
    let goes_on = |w: &str| matches!(w, "steps" | "tool_calls" | "tokens" | "wall");
    let mut on = |e: UiEvent| {
        match e {
            UiEvent::Text(x) => {
                last_text = r.answer.len();
                r.answer.push_str(&x);
            }
            UiEvent::Usage(u) => {
                r.tokens_in = u.session.input_tokens;
                r.tokens_out = u.session.output_tokens;
                r.cost = u.cost;
                guessed = u.estimated || u.unpriced;
                if budget.zip(u.cost).is_some_and(|(b, c)| c >= b) {
                    over = true;
                    return false;
                }
            }
            UiEvent::Failed(e) => *failed_at.borrow_mut() = Some(e.to_string()),
            UiEvent::TurnDone(ddc_ai::TurnEnd::LimitHit(l)) => {
                limit_hit.set(Some(l));
                // the run goes on by itself: the closing "left out" line would be untrue
                if goes_on(l) && left.get() > 0 {
                    r.answer.truncate(last_text);
                }
            }
            UiEvent::UndoAsked(seq) => undo_at.set(Some(seq)),
            UiEvent::FamilyDraft { name, text, .. } => {
                found.retain(|f| f.0 != name);
                found.push((name, text));
            }
            _ => {}
        }
        true
    };
    let mut say = req.prompt.clone();
    loop {
        limit_hit.set(None);
        let view = plain_view(ed);
        if let Err(e) = drive_turn(&mut s, ed, say, view, req.turn_timeout, &mut on) {
            *failed_at.borrow_mut() = Some(e.to_string());
            break;
        }
        if !limit_hit.get().is_some_and(goes_on) || left.get() == 0 || failed_at.borrow().is_some() {
            break;
        }
        left.set(left.get() - 1);
        say = crate::ai::ui::connect::CONTINUE_TEXT.to_string();
    }
    let limit_end = limit_hit.get();
    let mut failed = failed_at.into_inner();
    let mut deletes = run_end::Deletes::default();
    r.over_budget = over;
    r.limit = limit_end;
    if let Some(c) = r.cost {
        crate::ai::ui::connect::add_spent(&ed.model, c);
    }
    // counted against the limits, never reported as a price
    r.cost = r.cost.filter(|_| !guessed);
    if let Some(p) = s.plan() {
        r.items = p.items.iter().map(|i| i.title.clone()).collect();
        r.blocked = p
            .issues
            .iter()
            .chain(&p.main_issues)
            .filter(|i| i.level == crate::ai::validate::IssueLevel::Block)
            .cloned()
            .collect();
        r.open_runs = p
            .issues
            .iter()
            .filter(|i| i.level == crate::ai::validate::IssueLevel::Warn && i.text_key.starts_with("ai.issue.torn_"))
            .cloned()
            .collect();
    }
    r.waits = crate::ai::ask_level::plan_waits(&s, ed, r.ask_level);
    // a plan a limit cut short is not applied unless asked for: it may lack parts
    if req.apply && failed.is_none() && !over && !r.items.is_empty() && r.limit.is_some() && !req.apply_partial {
        r.held_partial = true;
    } else if req.apply && failed.is_none() && !over && !r.items.is_empty() {
        if ready_to_apply(&mut s, ed, req.turn_timeout, req.allow_large) {
            if let Some(p) = s.plan() {
                deletes = run_end::deletes(&ed.model, p);
            }
            let drafted = s.plan().map(|p| p.compiled.steps.clone());
            match s.apply(ed) {
                Ok(op) => {
                    if let Some(Err(e)) = drafted.map(|steps| store_drafted(ed, &steps)) {
                        failed = Some(format!("apply: {e}"));
                    }
                    r.applied = Some(op);
                    s.wait_idle(ed, req.turn_timeout);
                }
                Err(e) => failed = Some(format!("apply: {e}")),
            }
        } else {
            failed = Some("the plan cannot be applied as it is".into());
        }
    }
    // an incomplete or failed run takes nothing back and loads no family
    let clean = failed.is_none() && !over && limit_end.is_none();
    if let Some(seq) = undo_at.get().filter(|_| clean && req.apply && r.items.is_empty()) {
        match run_end::undo(ed, seq) {
            Ok(l) => r.undone = l,
            Err(e) => failed = Some(format!("undo: {e}")),
        }
    }
    for (name, text) in found {
        let mut d = run_end::draft(&ed.model, name, text, &req.prompt);
        if extras.accept_family && clean && failed.is_none() {
            if let Err(e) = run_end::accept(ed, &mut d, extras.accept_unasked) {
                failed = Some(format!("family {}: {e}", d.name));
            }
        }
        r.drafts.push(d);
    }
    r.result = result_lines(&r, failed.as_deref(), undo_at.get().is_some(), &deletes.lines(&ed.model));
    let said = std::mem::take(&mut r.answer);
    let mut text = r.result.join("\n");
    if !said.trim().is_empty() {
        if r.applied.is_some() || !r.undone.is_empty() {
            text.push_str("\n\nThe assistant's words, written before that:");
        }
        text.push('\n');
        text.push_str(said.trim());
    }
    r.answer = text.trim().to_string();
    r.failed = failed;
    r
}

/// The result in plain words; empty for a plain answer that changed and planned nothing.
fn result_lines(r: &Report, failed: Option<&str>, undo: bool, deleted: &[String]) -> Vec<String> {
    let mut out = vec![];
    let titles = r.items.join("; ");
    if r.applied.is_some() {
        out.push(format!("Applied, {} item(s): {titles}", r.items.len()));
        out.extend(deleted.iter().cloned());
    } else if !r.items.is_empty() {
        let why = if failed.is_some() { "refused" } else { "only planned" };
        out.push(format!("Not applied ({why}), {} item(s): {titles}", r.items.len()));
    }
    out.extend(open_run_lines(r, "en"));
    out.extend(r.undone.iter().cloned());
    if undo && r.undone.is_empty() {
        out.push("Nothing was undone: an undo needs --apply --out, no other changes, and a run that ends on its own".into());
    }
    for d in &r.drafts {
        out.push(if d.accepted {
            format!("Family {} is loaded into the project", d.name)
        } else if let Some(e) = &d.refused {
            format!("Family {} is not loaded: {e}", d.name)
        } else {
            format!("Family {} is a draft, not in the project: add --accept-family --out <file> to load it", d.name)
        });
    }
    if let Some(l) = r.limit {
        if r.items.is_empty() {
            out.push("Nothing was changed".into());
        }
        out.push(format!("The run stopped at the limit '{l}' before it was finished. To go on, ask again or add --auto-continue N"));
    }
    out
}

/// What one catalog tool call did.
#[derive(Debug, Default)]
pub struct ToolReport {
    pub text: String,
    pub is_error: bool,
    /// Plan items the call queued.
    pub items: usize,
    /// The queued items were applied and the project saved to `out`.
    pub saved: bool,
    /// Elements the saved step deleted.
    pub deleted: usize,
}

/// One catalog tool, no model and no window: a read answers, a write queues plan items. With
/// `out` the items are applied to a copy of `project` as one undo step and saved there.
pub fn call_tool(project: Option<&Path>, out: Option<&Path>, name: &str, args: &serde_json::Value) -> ToolReport {
    tool_attached(project, out, &[], name, args)
}

/// A tool call with files attached as the chat would: ids 1..n in order, all shared.
pub fn tool_attached(project: Option<&Path>, out: Option<&Path>, attach: &[std::path::PathBuf], name: &str, args: &serde_json::Value) -> ToolReport {
    let fail = |e: String| ToolReport { text: e, is_error: true, ..ToolReport::default() };
    let (mut ed, mut run, base) = match tool_run(project, attach) {
        Ok(t) => t,
        Err(e) => return fail(e),
    };
    let o = run.call(name, args);
    let mut r = ToolReport { text: o.text, is_error: o.is_error, items: run.items(), ..ToolReport::default() };
    if run.take_offer() && !r.is_error {
        r.text = not_written(&r.text);
    }
    let ask = run.take_history_ask().filter(|_| !r.is_error);
    if let Some(ask) = ask {
        use crate::ai::history;
        let who = serde_json::json!({"step": ask.seq, "by": ask.who.word(), "what": ask.what});
        match out {
            None => {
                let mut v = who;
                v["undo"] = "not done".into();
                v["note"] = "pass --out <file> to take it back and save the project there".into();
                r.text = v.to_string();
            }
            Some(out) => {
                match undo_and_save(&mut ed, &ask, out) {
                    Ok((lines, deleted)) => {
                        r.deleted = deleted;
                        let mut v = who;
                        v["undo"] = "done".into();
                        v["result"] = lines.into();
                        if ask.who == history::Who::Person {
                            v["note"] = "the step was the person's own edit; it was taken back because person_step is true".into();
                        }
                        r.text = v.to_string();
                        r.saved = true;
                    }
                    Err(e) => {
                        r.text = e;
                        r.is_error = true;
                    }
                }
            }
        }
    } else if let (Some(out), false, true) = (out, r.is_error, r.items > 0) {
        match apply_and_save(&mut ed, &run, run.compiled(), out) {
            // the next call opens the saved file: give the refs it knows
            Ok(deleted) => (r.saved, r.deleted, r.text) = (true, deleted, run.real_refs(&r.text)),
            Err(e) => {
                r.text = e;
                r.is_error = true;
            }
        }
    } else if let (Some(out), false, false) = (out, r.is_error, run.placed().is_empty()) {
        // a placed picture is stored in the project like any placed drawing
        match placed_and_save(&mut ed, &run.placed(), out) {
            Ok(()) => r.saved = true,
            Err(e) => {
                r.text = e;
                r.is_error = true;
            }
        }
    }
    drop(run);
    let _ = std::fs::remove_file(&base);
    r
}

/// The project copy and the session a tool call runs in; the file `base` is the session's copy.
fn tool_run(project: Option<&Path>, attach: &[std::path::PathBuf]) -> Result<(Editor, crate::ai::session::pure_exec::PureRun, std::path::PathBuf), String> {
    let ed = open(project)?;
    let mut files = vec![];
    for (i, p) in attach.iter().enumerate() {
        let d = crate::ai::attach::load(p, i as u32 + 1).map_err(|e| format!("{}: {e}", p.display()))?;
        files.push(Arc::new(d));
    }
    let (run, base) = session_on(&ed, files)?;
    Ok((ed, run, base))
}

/// A tool session on a snapshot of `ed` with `files` attached; the file is the session's copy, removed by the caller.
fn session_on(ed: &Editor, files: Vec<Arc<crate::ai::attach::AttachData>>) -> Result<(crate::ai::session::pure_exec::PureRun, std::path::PathBuf), String> {
    use crate::ai::session::pure_exec::PureRun;
    // two sessions of one process must not share the copy
    let base = ddc_model::temp_dir().join(format!("ddc_tool_{}_{}.ddc", ddc_model::process_id(), ddc_model::clock_nanos()));
    let _ = std::fs::remove_file(&base);
    ed.model.snapshot_to(&base).map_err(|e| format!("snapshot: {e}"))?;
    let cfg = SessionCfg {
        provider: ddc_ai::fake::ScriptedProvider::new(vec![]),
        profile: ddc_ai::fake::profile(),
        limits: Limits::default(),
        session: format!("tool-{}", ddc_model::process_id()),
        allow_snapshots: Arc::new(AtomicBool::new(false)),
        extra_generators: vec![],
        extra_rules: vec![],
        keep_text: false,
        confirm_ttl: CONFIRM_TTL,
        target: ddc_ai::catalog::Target::Main,
        auto_replan: false,
    };
    let view = plain_view(ed);
    match PureRun::open(cfg, &base, ed.model.change_head(), view) {
        Ok(mut run) => {
            run.set_attachments(files);
            Ok((run, base))
        }
        Err(e) => {
            let _ = std::fs::remove_file(&base);
            Err(format!("session: {e}"))
        }
    }
}

/// The pictures `place_underlay` put under the plan, stored in the project beside the drawings it holds.
pub(super) fn store_placed(ed: &mut Editor, placed: &[Arc<crate::ai::place_underlay::Placed>]) -> Result<(), String> {
    if placed.is_empty() {
        return Ok(());
    }
    let (mut ds, _) = crate::drawing::Drawings::for_model(&ed.model, 1, Default::default());
    for p in placed {
        if let Some(k) = ds.list.iter().position(|d| d.name == p.name && d.level == p.level) {
            ds.remove(k);
        }
        ds.add_underlay(p.underlay.clone(), 1.0, &p.name, None, p.level, crate::drawing::Origin::AsIs, ddc_geom::v2(0.0, 0.0));
    }
    ds.persist(&mut ed.model).map(|_| ())
}

/// The pictures of an applied draft, laid beside what the project holds.
pub(super) fn store_drafted(ed: &mut Editor, steps: &[crate::ai::exec::ModelStep]) -> Result<(), String> {
    let (mut ds, _) = crate::drawing::Drawings::for_model(&ed.model, 1, Default::default());
    let mut new = false;
    for s in steps {
        let crate::ai::exec::ModelStep::Picture(p) = s else { continue };
        let held = ds.list.iter().map(|d| (d.name.as_str(), d.level, &d.u));
        if let Some(p) = crate::ai::place_underlay::beside(held, p) {
            ds.add_underlay(p.underlay.clone(), 1.0, &p.name, None, p.level, crate::drawing::Origin::AsIs, ddc_geom::v2(0.0, 0.0));
            new = true;
        }
    }
    if !new {
        return Ok(());
    }
    ds.persist(&mut ed.model).map(|_| ())
}

/// The queued items of `run` applied to `ed` as one undo step, recorded as the tool's apply, and
/// the project saved to `out`. Gives the number of deleted elements; a mass deletion, which the
/// editor's card holds for a click, is refused.
pub(super) fn apply_and_save(
    ed: &mut Editor,
    run: &crate::ai::session::pure_exec::PureRun,
    compiled: crate::ai::plan::CompiledPlan,
    out: &Path,
) -> Result<usize, String> {
    apply_guarded(ed, run, compiled, true, out)
}

/// `apply_and_save` that refuses a mass deletion only when `guard`ed.
fn apply_guarded(
    ed: &mut Editor,
    run: &crate::ai::session::pure_exec::PureRun,
    compiled: crate::ai::plan::CompiledPlan,
    guard: bool,
    out: &Path,
) -> Result<usize, String> {
    let titles = run.titles().join("; ");
    let mut steps = unseen::steps(&ed.model)?;
    let from = unseen::now(&ed.model)?;
    let was = Before::of(&ed.model)?;
    let head = ed.model.change_head();
    // pictures alone write no row, and a journal step without one is refused
    let pictures = crate::ai::exec::pictures_only(&compiled.steps);
    if !pictures {
        crate::ai::exec::apply(ed, &compiled).map_err(|e| format!("apply: {e:?}"))?;
    }
    let reused = compiled.steps.iter().flat_map(crate::ai::exec::created_keys).collect();
    let tally = match tally_since(&was, head, &ed.model, &reused) {
        Err(e) if guard => return Err(e),
        // refused work is kept as a copy beside the project
        t => t.unwrap_or_default(),
    };
    drop(was);
    let (gone, made) = unseen::gone_made(&tally);
    steps.add(from, true, gone, made);
    match unseen::refusal(&steps, &ed.model) {
        Some(why) if guard => return Err(why),
        Some(_) => steps.hold(),
        None => {}
    }
    store_placed(ed, &run.placed())?;
    store_drafted(ed, &compiled.steps)?;
    // the step is recorded as an assistant's apply, so a later undo_step knows it
    let e = ddc_model::AuditEntry {
        session: format!("tool-{}", ddc_model::process_id()),
        actor: "tool".to_string(),
        event: "apply".to_string(),
        plan: Some(format!("steps={}", compiled.steps.len())),
        text: crate::ai::plan::audit_text(&titles, ""),
        op_seq: ed.model.op_top().ok().filter(|_| !pictures),
        status: "ok".to_string(),
        ..ddc_model::AuditEntry::default()
    };
    crate::ai::session::audit_write(&ed.model, &e);
    unseen::store(steps, &ed.model)?;
    ed.save_project_as(out).map_err(|e| format!("{}: {e:?}", out.display()))?;
    Ok(tally.size.deleted)
}

/// Every element deleted and created since `was`, counted as the card counts it. `reused`
/// names the ids that were given to a new row.
fn tally_since(
    was: &Before,
    head: u64,
    after: &ddc_model::Model,
    reused: &std::collections::HashSet<ddc_model::ElKey>,
) -> Result<crate::ai::validate::Tally, String> {
    use crate::ai::plan::{group_diff, split_reused};
    let mut tally = crate::ai::validate::Tally::default();
    let touched = after.changes_since(head);
    after
        .diff_pages(was.path(), &touched, 1000, &mut |raw| tally.add(&split_reused(group_diff(&raw), reused)))
        .map_err(|e| format!("the deletions could not be counted, nothing is saved: {e}"))?;
    Ok(tally)
}

/// An accepted `undo_step` on the file, saved to `out`: the lines of the answer and the number of
/// deleted elements. Taking back the tools' own work is free; a step a person made or accepted
/// may hold more than a mass deletion takes.
fn undo_and_save(ed: &mut Editor, ask: &crate::ai::history::Ask, out: &Path) -> Result<(Vec<String>, usize), String> {
    let mut steps = unseen::steps(&ed.model)?;
    let from = unseen::now(&ed.model)?;
    let was = Before::of(&ed.model)?;
    let head = ed.model.change_head();
    let lines = crate::ai::history::undo_on_model(ed, ask)?;
    let tally = tally_since(&was, head, &ed.model, &Default::default())?;
    drop(was);
    // a whole run of the tools taken back leaves the list as it was before that run
    if !(steps.own_top() && steps.began_at(&unseen::now(&ed.model)?)) {
        steps.add(from, false, unseen::gone_made(&tally).0, Default::default());
        if let Some(why) = unseen::refusal(&steps, &ed.model) {
            return Err(why);
        }
        unseen::store(steps, &ed.model)?;
    }
    ed.save_project_as(out).map_err(|e| format!("{}: {e:?}", out.display()))?;
    Ok((lines, tally.size.deleted))
}

/// A picture put under the plan and nothing else, saved to `out`.
fn placed_and_save(ed: &mut Editor, placed: &[Arc<crate::ai::place_underlay::Placed>], out: &Path) -> Result<(), String> {
    let mut steps = unseen::steps(&ed.model)?;
    let from = unseen::now(&ed.model)?;
    store_placed(ed, placed)?;
    steps.add(from, true, Default::default(), Default::default());
    unseen::store(steps, &ed.model)?;
    ed.save_project_as(out).map_err(|e| format!("{}: {e:?}", out.display()))
}

/// An answer that offered a file, said as it is without a window.
fn not_written(text: &str) -> String {
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(text) else { return text.to_string() };
    let key = if v.get("export").is_some() { "export" } else { "status" };
    v[key] = "not written".into();
    v["note"] = "no file is written here: the person picks the file in the editor window; export from there".into();
    v.to_string()
}

/// An answer that names files the editor writes after Apply, said as it is without a window.
fn no_files(text: String) -> String {
    if !text.contains("\"after_apply\"") {
        return text;
    }
    match serde_json::from_str::<serde_json::Value>(&text) {
        Ok(mut v) if v.get("after_apply").is_some() => {
            v["after_apply"] = "no file is written without the editor window: write the outputs from the saved project with export_pdf and export_ifc".into();
            v.to_string()
        }
        _ => text,
    }
}

/// A project kept open between tool calls: what `ddc tool serve` answers MCP clients from.
/// Writes queue in one session, so later reads see them; `finish` applies the whole queue as
/// one undo step and saves it, the same path as `run_calls`.
pub struct LiveProject {
    ed: Editor,
    run: Option<crate::ai::session::pure_exec::PureRun>,
    base: std::path::PathBuf,
}

impl LiveProject {
    pub fn open(project: Option<&Path>) -> Result<LiveProject, String> {
        let (ed, run, base) = tool_run(project, &[])?;
        Ok(LiveProject { ed, run: Some(run), base })
    }

    /// Items queued so far.
    pub fn queued(&self) -> usize {
        self.run.as_ref().map_or(0, |r| r.items())
    }

    pub fn invoke(&mut self, name: &str, args: &serde_json::Value) -> ddc_ai::ToolOutcome {
        let Some(run) = self.run.as_mut() else {
            return ddc_ai::ToolOutcome::error("the project session is closed");
        };
        let o = run.call(name, args);
        if run.take_history_ask().is_some() && !o.is_error {
            return ddc_ai::ToolOutcome::error("history tools take a step back on a saved file: run them with ddc tool, not in ddc tool serve; a queued change is taken back with drop_item and its item number");
        }
        let mut o = o;
        if run.take_offer() && !o.is_error {
            o.text = not_written(&o.text);
        }
        o.text = no_files(o.text);
        o
    }

    /// The queue applied to a copy of the project, saved to `out` through a temporary file.
    /// The session goes on: it can be called again.
    pub fn save_copy(&self, out: &Path) -> Result<(), String> {
        self.save(out, false)
    }

    /// `save_copy` where no person can be asked: a mass deletion, which the editor's card holds
    /// for a click, is refused.
    pub fn save_unconfirmed(&self, out: &Path) -> Result<(), String> {
        self.save(out, true)
    }

    fn save(&self, out: &Path, guard: bool) -> Result<(), String> {
        static COPIES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let run = self.run.as_ref().ok_or("the project session is closed")?;
        if self.ed.model.plan_stale(run.compiled().base_head) {
            return Err("apply: the project changed under the queued work".to_string());
        }
        let n = COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let copy = ddc_model::temp_dir().join(format!("ddc_serve_{}_{n}.ddc", ddc_model::process_id()));
        let _ = std::fs::remove_file(&copy);
        let done = self
            .ed
            .model
            .snapshot_to(&copy)
            .map_err(|e| format!("snapshot: {e}"))
            .and_then(|()| {
                let mut ed = open(None)?;
                ed.open_project(&copy).map_err(|e| format!("{}: {e}", copy.display()))?;
                // the copy counts its changes afresh: the plan is of its content, by another count
                let mut compiled = run.compiled();
                compiled.base_head = ed.model.change_head();
                apply_guarded(&mut ed, run, compiled, guard, out).map(|_| ())
            });
        let _ = std::fs::remove_file(&copy);
        done
    }
}

impl Drop for LiveProject {
    fn drop(&mut self) {
        // the session holds its copy open: close it before the file goes
        self.run = None;
        let _ = std::fs::remove_file(&self.base);
    }
}

/// What a list of tool calls did in one session on one project.
#[derive(Debug, Default)]
pub struct BatchReport {
    /// One report per call, in order; `items` is what that call queued.
    pub calls: Vec<ToolReport>,
    /// Plan items all calls queued.
    pub items: usize,
    /// The items were applied as one undo step and the project saved to `out`.
    pub saved: bool,
    /// Elements the saved step deleted.
    pub deleted: usize,
    /// Why the batch as a whole did not apply or run.
    pub error: Option<String>,
}

/// Tool calls in order on one copy of `project`, one session: a later call sees what an earlier
/// one queued. With `out` and no failed call the queue is applied as one undo step and saved
/// there; a failed call leaves the project untouched.
pub fn run_calls(project: Option<&Path>, out: Option<&Path>, calls: &[(String, serde_json::Value)]) -> BatchReport {
    calls_attached(project, out, &[], calls)
}

/// A batch of calls with files attached as `tool_attached` does.
pub fn calls_attached(project: Option<&Path>, out: Option<&Path>, attach: &[std::path::PathBuf], calls: &[(String, serde_json::Value)]) -> BatchReport {
    let mut rep = BatchReport::default();
    let (mut ed, mut run, base) = match tool_run(project, attach) {
        Ok(t) => t,
        Err(e) => {
            rep.error = Some(e);
            return rep;
        }
    };
    for (name, args) in calls {
        let before = run.items();
        let o = run.call(name, args);
        let mut r = ToolReport { text: o.text, is_error: o.is_error, items: run.items().saturating_sub(before), ..ToolReport::default() };
        if run.take_offer() && !r.is_error {
            r.text = not_written(&r.text);
        }
        r.text = no_files(r.text);
        if run.take_history_ask().is_some() && !r.is_error {
            r.is_error = true;
            r.text = "history tools take a step back on a file: run them alone, not in a batch".to_string();
        }
        rep.calls.push(r);
    }
    rep.items = run.items();
    let failed = rep.calls.iter().position(|c| c.is_error);
    match (out, failed) {
        (_, Some(n)) => {
            if out.is_some() {
                rep.error = Some(format!("call {} failed: nothing was applied or saved", n + 1));
            }
        }
        (Some(out), None) if rep.items > 0 => match apply_and_save(&mut ed, &run, run.compiled(), out) {
            Ok(deleted) => {
                (rep.saved, rep.deleted) = (true, deleted);
                rep.calls.iter_mut().for_each(|c| c.text = run.real_refs(&c.text));
            }
            Err(e) => rep.error = Some(e),
        },
        (Some(out), None) if !run.placed().is_empty() => {
            match placed_and_save(&mut ed, &run.placed(), out) {
                Ok(()) => rep.saved = true,
                Err(e) => rep.error = Some(e),
            }
        }
        _ => {}
    }
    drop(run);
    let _ = std::fs::remove_file(&base);
    rep
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_ai::fake::{Script, ScriptedProvider};
    use ddc_ai::{ChatRequest, Flow, ProviderError, StreamEvent, Usage};
    use serde_json::json;

    #[test]
    fn a_damaged_or_missing_project_is_named_in_words() {
        let dir = std::env::temp_dir().join(format!("ddc_open_words_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("bad.ddc");
        std::fs::write(&bad, b"this is not a database at all, only some text").unwrap();
        let e = open(Some(&bad)).err().expect("a damaged file is refused");
        assert!(e.contains("damaged") && e.contains("backup") && !e.contains("Damaged("), "{e}");
        let e = open(Some(&dir.join("none.ddc"))).err().expect("a missing file is refused");
        assert!(e.contains("no project file") && !e.contains("os error"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn projects_opened_in_one_clock_tick_stay_apart_and_leave_no_copy() {
        let dir = std::env::temp_dir().join(format!("ddc_open_tick_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let names = ["first", "second"];
        for n in names {
            let mut ed = Editor::new_in_memory().unwrap();
            ed.model.add_level(n, 50.0).unwrap();
            ed.save_project_as(&dir.join(format!("{n}.ddc"))).unwrap();
        }
        let bad = dir.join("bad.ddc");
        std::fs::write(&bad, b"no project at all").unwrap();
        let now = ddc_model::clock_nanos();
        let gate = &std::sync::Barrier::new(2);
        let dir_of = &dir;
        // each thread keeps its project open until both have looked
        let found: Vec<Result<i64, String>> = std::thread::scope(|s| {
            let runs = names.map(|n| {
                s.spawn(move || {
                    gate.wait();
                    let ed = open_at(Some(&dir_of.join(format!("{n}.ddc"))), now);
                    gate.wait();
                    let q = "SELECT count(*) FROM level WHERE name=?1";
                    ed.map(|ed| {
                        let k: i64 = ed.model.sql().query_row(q, [n], |r| r.get(0)).unwrap();
                        k
                    })
                })
            });
            runs.into_iter().map(|r| r.join().unwrap()).collect()
        });
        assert_eq!(found, [Ok(1), Ok(1)], "each project opens with its own content");
        assert!(open_at(Some(&bad), now).is_err());
        let pre = format!("ddc_ai-{}-{now}", std::process::id());
        let all = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten();
        let left: Vec<_> = all.map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with(&pre)).collect();
        assert_eq!(left, Vec::<String>::new(), "copies stayed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A model that draws one wall and then answers.
    fn wall() -> Vec<Vec<Script>> {
        vec![
            vec![Script::Tool {
                name: "create_elements".into(),
                args: json!({"title": "Wall", "cat": "wall", "items": [{"a": [0, 0], "b": [5, 0]}]}),
            }],
            vec![Script::Text("done".into())],
        ]
    }

    /// The scripted model behind a server that reports `left` as the balance.
    struct WithBalance(Arc<ScriptedProvider>, f64);

    impl Provider for WithBalance {
        fn stream(
            &self,
            req: &ChatRequest<'_>,
            sink: &mut dyn FnMut(StreamEvent) -> Flow,
        ) -> Result<(), ProviderError> {
            self.0.stream(req, sink)
        }
        fn list_models(&self) -> Result<Vec<String>, ProviderError> {
            self.0.list_models()
        }
        fn balance(&self) -> Result<Option<Balance>, ProviderError> {
            Ok(Some(Balance {
                account: Some(self.1),
                key: None,
            }))
        }
    }

    fn req(provider: Arc<dyn Provider>, apply: bool) -> Request {
        let mut profile = ddc_ai::fake::profile();
        profile.price_in_per_mtok = Some(1.0);
        profile.price_out_per_mtok = Some(2.0);
        Request {
            prompt: "draw a wall".into(),
            provider,
            profile,
            budget: None,
            apply,
            allow_large: false,
            turn_timeout: Duration::from_secs(120),
            max_tokens: None,
            max_time_s: None,
            unlimited: false,
            auto_continue: 0,
            apply_partial: false,
        }
    }

    fn ops(ed: &Editor) -> i64 {
        ed.model
            .sql()
            .query_row("SELECT count(*) FROM op", [], |r| r.get(0))
            .unwrap_or(0)
    }

    fn editor() -> Editor {
        let mut ed = Editor::new_in_memory().unwrap();
        ed.reload().unwrap();
        ed
    }

    /// `n` steps that each draw a wall, then an answer: longer than the stock step limit.
    fn long_run(n: usize) -> Vec<Vec<Script>> {
        let mut v: Vec<Vec<Script>> = (0..n)
            .map(|i| {
                vec![Script::Tool {
                    name: "create_elements".into(),
                    args: json!({"title": format!("Wall {i}"), "cat": "wall",
                        "items": [{"a": [0, 10 * i as i64], "b": [5, 10 * i as i64]}]}),
                }]
            })
            .collect();
        v.push(vec![Script::Text("done".into())]);
        v
    }

    #[test]
    fn a_run_without_snapshots_is_not_offered_the_picture_tool() {
        let mut ed = editor();
        let p = ScriptedProvider::new(vec![vec![Script::Text("ok".into())]]);
        let mut q = req(p.clone(), false);
        q.profile.images = true;
        let _ = run(&mut ed, &q);
        let asked = p.requests();
        assert!(!asked.is_empty());
        assert!(asked.iter().all(|r| r.tools.iter().all(|t| t.name != "view_snapshot")));
    }

    #[test]
    fn a_plan_cut_by_a_limit_is_kept_not_applied_until_asked() {
        let mut ed = editor();
        let before = ops(&ed);
        let r = run(&mut ed, &req(ScriptedProvider::new(long_run(30)), true));
        assert_eq!(r.limit, Some("steps"), "{r:?}");
        assert!(r.held_partial && r.applied.is_none() && r.failed.is_none(), "{r:?}");
        assert!(r.items.len() >= 20, "every finished part stays in the plan: {}", r.items.len());
        assert_eq!(ops(&ed), before);
        let mut ed = editor();
        let mut q = req(ScriptedProvider::new(long_run(30)), true);
        q.apply_partial = true;
        let r = run(&mut ed, &q);
        assert!(!r.held_partial && r.applied.is_some(), "{r:?}");
    }

    /// The plan of a long run is not lost: a refused call among many leaves the rest, its reason
    /// goes back to the model, and the step limit still asks for the final report.
    #[test]
    fn a_refused_step_and_the_step_limit_lose_no_finished_part() {
        let mut script = long_run(30);
        script[1] = vec![Script::Tool {
            name: "create_elements".into(),
            args: json!({"title": "Bad", "cat": "wall", "zzz_extra_key": 1,
                "items": [{"a": [0, 10], "b": [5, 10]}]}),
        }];
        let p = ScriptedProvider::new(script);
        let mut ed = editor();
        let r = run(&mut ed, &req(p.clone(), false));
        assert_eq!((r.limit, r.failed.as_deref()), (Some("steps"), None), "{r:?}");
        assert!(r.blocked.is_empty(), "a refused call blocks nothing: {r:?}");
        assert!(r.items.len() >= 19 && !r.items.iter().any(|t| t == "Bad"), "{:?}", r.items);
        let asked = p.requests();
        let parts = |i: usize| asked[i].messages.iter().flat_map(|m| m.parts.iter()).collect::<Vec<_>>();
        let last = parts(asked.len() - 1);
        assert!(
            (0..asked.len()).any(|i| parts(i).iter().any(|x| matches!(x, ddc_ai::Part::ToolResult { content, is_error: true, .. } if content.contains("zzz_extra_key")))),
            "the reason of the refusal reaches the model"
        );
        assert!(
            last.iter().any(|x| matches!(x, ddc_ai::Part::Text(t) if t.starts_with("This is your last step"))),
            "the step limit asks for the final report"
        );
    }

    #[test]
    fn a_run_the_applied_plan_leaves_unconnected_is_named_in_the_report() {
        use ddc_geom::mep::{Domain, Section, Shape, SystemKind};
        use ddc_model::{CompSpec, DeviceSpec, RunSpec};
        let mut ed = editor();
        let l = ed.model.add_level("Duct level", 0.0).unwrap();
        let sa = ed.model.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
        let main = Section::new(Domain::Duct, Shape::Round { d: 0.4 });
        // runs far away keep the one left open under a quarter of all
        for y in [0.0, 20.0, 30.0, 40.0] {
            ed.model.add_mep_run(&RunSpec::new(sa, l, main, vec![(0.0, y, 2.9), (8.0, y, 2.9)])).unwrap();
        }
        let mut place = CompSpec::at(l, 0, 3.0, 2.0);
        place.at.2 = 2.7;
        let d = ed.model.mep_place(&DeviceSpec { family: "Supply Diffuser".into(), ty: "600x600".into(), place, system: Some(sa), flow: None }).unwrap();
        ed.reload().unwrap();
        // onto the main: the stub has no way to follow
        let step = Script::Tool {
            name: "move_elements".into(),
            args: json!({"title": "Onto the main", "target": {"refs": [format!("comp:{}", d.comp)]}, "by": [0, -2]}),
        };
        let p = ScriptedProvider::new(vec![vec![step], vec![Script::Text("done".into())]]);
        let r = run(&mut ed, &req(p, true));
        assert!(r.applied.is_some() && r.blocked.is_empty(), "{r:?}");
        let named = open_run_lines(&r, "en");
        assert_eq!(named.len(), 1, "{r:?}");
        assert!(named[0].contains(&d.runs[0].to_string()) && named[0].contains("Duct level"), "{named:?}");
        assert!(r.result.contains(&named[0]), "{:?}", r.result);
    }

    #[test]
    fn unlimited_and_auto_continue_finish_what_the_stock_limits_cut() {
        let mut ed = editor();
        let mut q = req(ScriptedProvider::new(long_run(30)), false);
        q.unlimited = true;
        let r = run(&mut ed, &q);
        assert_eq!((r.limit, r.items.len()), (None, 30), "{r:?}");
        let mut ed = editor();
        let mut q = req(ScriptedProvider::new(long_run(30)), false);
        q.auto_continue = 1;
        let r = run(&mut ed, &q);
        assert_eq!((r.limit, r.items.len()), (None, 30), "{r:?}");
    }

    #[test]
    fn a_request_shows_its_plan_and_applies_only_when_asked() {
        let mut ed = editor();
        let before = ops(&ed);
        let r = run(&mut ed, &req(ScriptedProvider::new(wall()), false));
        assert_eq!(r.failed, None);
        assert_eq!(r.items.len(), 1, "{r:?}");
        assert_eq!(
            (r.applied, ops(&ed)),
            (None, before),
            "nothing is written without apply"
        );
        assert!(r.tokens_in > 0 && r.cost.is_some(), "{r:?}");
        assert!(
            r.estimate.step_max.is_some(),
            "the profile prices give a step estimate"
        );

        let r = run(&mut ed, &req(ScriptedProvider::new(wall()), true));
        assert_eq!(r.failed, None, "{r:?}");
        assert!(r.applied.is_some());
        assert_eq!(ops(&ed), before + 1, "one undo step");
    }

    #[test]
    fn the_project_file_is_copied_and_the_result_goes_to_out() {
        let dir = std::env::temp_dir().join(format!("ddc_headless_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (src, out) = (dir.join("in.ddc"), dir.join("out.ddc"));
        editor().save_project_as(&src).unwrap();
        let size = std::fs::metadata(&src).unwrap().len();
        let r = run_project(
            Some(&src),
            Some(&out),
            &req(ScriptedProvider::new(wall()), true),
        );
        assert_eq!(r.failed, None, "{r:?}");
        assert!(out.is_file());
        assert_eq!(
            std::fs::metadata(&src).unwrap().len(),
            size,
            "the input is never written"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_balance_stops_before_anything_is_sent_and_a_budget_stops_the_run() {
        let mut ed = editor();
        let scripted = ScriptedProvider::new(wall());
        let r = run(
            &mut ed,
            &req(Arc::new(WithBalance(scripted.clone(), 0.0)), true),
        );
        assert!(
            r.failed
                .as_deref()
                .is_some_and(|f| f.starts_with("account balance used up")),
            "{r:?}"
        );
        assert!(scripted.requests().is_empty(), "no request left");

        let big = Usage {
            input_tokens: 2_000_000,
            output_tokens: 0,
            ..Usage::default()
        };
        let mut q = req(
            Arc::new(WithBalance(ScriptedProvider::with_usage(wall(), big), 5.0)),
            true,
        );
        q.budget = Some(1.0);
        let before = ops(&ed);
        let r = run(&mut ed, &q);
        assert_eq!(r.estimate.balance.and_then(|b| b.spendable()), Some(5.0));
        assert!(r.over_budget || r.failed.is_some(), "{r:?}");
        assert_eq!(ops(&ed), before, "a run over its budget applies nothing");
    }

    #[test]
    fn a_tool_runs_without_a_model_and_a_write_saves_to_out() {
        let args = json!({"title": "Wall", "cat": "wall", "items": [{"a": [0, 0], "b": [5, 0]}]});
        let r = call_tool(None, None, "create_elements", &args);
        assert!(!r.is_error, "{}", r.text);
        assert_eq!((r.items, r.saved), (1, false), "queued, nothing written without --out");
        let out = std::env::temp_dir().join(format!("ddc-tool-out-{}.ddc", std::process::id()));
        let _ = std::fs::remove_file(&out);
        let r = call_tool(None, Some(&out), "create_elements", &args);
        assert!(r.saved && out.is_file(), "{}", r.text);
        let _ = std::fs::remove_file(&out);
        let r = call_tool(None, None, "no_such_tool", &json!({}));
        assert!(r.is_error && r.text.contains("unknown tool"), "{}", r.text);
    }

    /// A journal step of `n` walls written as the card's Apply writes it, on top of those in the
    /// file.
    fn walls_accepted(p: &Path, first: usize, n: usize) {
        let items: Vec<_> = (first..first + n).map(|i| json!({"a": [0, i], "b": [4, i]})).collect();
        let (mut ed, mut run, base) = tool_run(p.is_file().then_some(p), &[]).unwrap();
        let o = run.call("create_elements", &json!({"title": "Walls", "cat": "wall", "items": items}));
        assert!(!o.is_error, "{}", o.text);
        crate::ai::exec::apply(&mut ed, &run.compiled()).unwrap();
        drop(run);
        let _ = std::fs::remove_file(&base);
        ed.save_project_as(p).unwrap();
    }

    /// Writes the stored list as a file from elsewhere may hold it; `None` takes it out.
    fn put_list(p: &Path, list: Option<&str>) {
        let mut ed = open(Some(p)).unwrap();
        ed.model.sql().execute("DELETE FROM ai_policy WHERE key='tool.unseen'", []).unwrap();
        if let Some(t) = list {
            ed.model.sql().execute("INSERT INTO ai_policy(key, value) VALUES ('tool.unseen', ?1)", [t]).unwrap();
        }
        ed.save_project_as(p).unwrap();
    }

    #[test]
    fn without_a_readable_list_a_deletion_waits_for_a_person() {
        let dir = mass_dir("unknown");
        let f = |n: &str| dir.join(format!("{n}.ddc"));
        let one = |y: i32| json!({"title": "One", "cat": "wall", "items": [{"a": [20, y], "b": [24, y]}]});
        let run = |from: &str, to: &str, name: &str, args: &serde_json::Value| call_tool(Some(&f(from)), Some(&f(to)), name, args);
        let refused = |from: &str, why: &str| {
            let r = run(from, "out", "delete_elements", &delete_walls(1..2));
            assert!(r.is_error && r.text.contains("is not known") && !f("out").exists(), "{why}: {}", r.text);
        };
        for list in [None, Some(""), Some("[]"), Some("{")] {
            let why = format!("{list:?}");
            walls_by_hand(&f("a"), 10);
            let r = run("a", "b", "create_elements", &one(0));
            assert!(r.saved, "{why}: {}", r.text);
            put_list(&f("b"), list);
            refused("b", &why);
            let del = Script::Tool { name: "delete_elements".into(), args: delete_walls(1..2) };
            let script = ScriptedProvider::new(vec![vec![del], vec![Script::Text("done".into())]]);
            let r = run_project(Some(&f("b")), Some(&f("out")), &req(script, true));
            assert!(r.failed.as_deref().is_some_and(|e| e.contains("is not known")) && !f("out").exists(), "{why}: {r:?}");
            let r = undo_top(&f("b"), &f("out"));
            assert!(r.is_error && !f("out").exists(), "{why}: {}", r.text);
            // nor does a kept copy of it get through with the next run
            let mut live = LiveProject::open(Some(&f("b"))).unwrap();
            assert!(!live.invoke("delete_elements", &delete_walls(1..2)).is_error);
            assert!(live.save_unconfirmed(&f("out")).is_err() && !f("out").exists(), "{why}");
            live.save_copy(&f("kept")).unwrap();
            drop(live);
            let r = run("kept", "out", "create_elements", &one(2));
            assert!(r.is_error && r.text.contains("kept copy") && !f("out").exists(), "{why}: {}", r.text);
            // work that deletes nothing goes on, and does not make the earlier runs known
            let r = run("b", "c", "create_elements", &one(1));
            assert!(r.saved, "{why}: {}", r.text);
            refused("c", &why);
            by_hand(&f("c"));
            let r = run("c", "d", "delete_elements", &delete_walls(1..2));
            assert!(r.saved && r.deleted == 1, "{why}: {}", r.text);
            for n in ["a", "b", "c", "d", "kept"] {
                std::fs::remove_file(f(n)).unwrap();
            }
        }
        // a project the tools never worked on has no list and nothing unknown
        walls_accepted(&f("a"), 0, 10);
        let r = run("a", "b", "delete_elements", &delete_walls(1..2));
        assert!(r.saved && r.deleted == 1, "{}", r.text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn undo_top(from: &Path, to: &Path) -> ToolReport {
        let step = open(Some(from)).unwrap().model.op_top().unwrap();
        call_tool(Some(from), Some(to), "undo_step", &json!({"step": step, "person_step": true}))
    }

    #[test]
    fn steps_taken_back_one_by_one_add_up() {
        let dir = mass_dir("undos");
        let f = |n: &str| dir.join(format!("{n}.ddc"));
        for k in 0..3 {
            walls_accepted(&f("a"), k * 40, 40);
        }
        let r = undo_top(&f("a"), &f("b"));
        assert!(r.saved && r.deleted >= 40, "{}", r.text);
        let r = undo_top(&f("b"), &f("c"));
        assert!(r.is_error && r.text.contains("counted since a person") && !f("c").exists(), "{}", r.text);
        // work of the tools between them, taken back again, leaves the count as it is
        let one = json!({"title": "One", "cat": "wall", "items": [{"a": [20, 0], "b": [24, 0]}]});
        assert!(call_tool(Some(&f("b")), Some(&f("d")), "create_elements", &one).saved);
        let r = undo_top(&f("d"), &f("e"));
        assert!(r.saved, "{}", r.text);
        for from in ["b", "e"] {
            let r = undo_top(&f(from), &f("c"));
            assert!(r.is_error && r.text.contains("counted since a person") && !f("c").exists(), "{from}: {}", r.text);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `n` walls in a file, the newest step a person's.
    fn walls_by_hand(p: &Path, n: usize) {
        let items: Vec<_> = (0..n).map(|i| json!({"a": [0, i], "b": [4, i]})).collect();
        let r = call_tool(None, Some(p), "create_elements", &json!({"title": "Walls", "cat": "wall", "items": items}));
        assert!(r.saved && r.deleted == 0, "{}", r.text);
        by_hand(p);
    }

    fn by_hand(p: &Path) {
        let mut ed = open(Some(p)).unwrap();
        let n = ed.model.level_list().unwrap().len();
        ed.model.add_level(&format!("By hand {n}"), 40.0 + n as f64).unwrap();
        ed.save_project_as(p).unwrap();
    }

    fn delete_walls(ids: std::ops::Range<usize>) -> serde_json::Value {
        let refs: Vec<_> = ids.map(|i| format!("wall:{i}")).collect();
        json!({"title": "Delete walls", "target": {"refs": refs}})
    }

    fn mass_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ddc-tool-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_mass_deletion_is_refused_in_one_call_and_in_a_batch() {
        let dir = mass_dir("mass");
        let (full, out) = (dir.join("full.ddc"), dir.join("out.ddc"));
        walls_by_hand(&full, 60);
        let del = delete_walls(1..61);
        let r = call_tool(Some(&full), Some(&out), "delete_elements", &del);
        assert!(r.is_error && !r.saved, "{}", r.text);
        let b = run_calls(Some(&full), Some(&out), &[("delete_elements".to_string(), del)]);
        assert!(!b.saved && !out.exists());
        for said in [r.text, b.error.expect("the batch is refused")] {
            assert!(said.contains("deletes 60 of 60") && said.contains("a person has to confirm in the editor"), "{said}");
        }
        let r = call_tool(Some(&full), Some(&out), "delete_elements", &delete_walls(1..4));
        assert!(r.saved && r.deleted == 3, "{} {}", r.deleted, r.text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deletions_add_up_over_runs_until_a_person_changes_the_project() {
        let dir = mass_dir("runs");
        let f = |n: &str| dir.join(format!("{n}.ddc"));
        let run = |from: &str, to: &str, name: &str, args: &serde_json::Value| call_tool(Some(&f(from)), Some(&f(to)), name, args);
        walls_by_hand(&f("a"), 100);
        let r = run("a", "b", "delete_elements", &delete_walls(1..41));
        assert!(r.saved && r.deleted == 40, "{}", r.text);
        // the tools' own walls come and go, and work that deletes nothing goes on
        let items: Vec<_> = (0..45).map(|i| json!({"a": [9, i], "b": [12, i]})).collect();
        let r = run("b", "c", "create_elements", &json!({"title": "More", "cat": "wall", "items": items}));
        assert!(r.saved, "{}", r.text);
        let r = run("c", "d", "delete_elements", &delete_walls(101..146));
        assert!(r.saved && r.deleted == 45, "{}", r.text);
        // 40 more of the person's: 80 of 100, in one call and in a server started on that file
        let r = run("d", "e", "delete_elements", &delete_walls(41..81));
        assert!(r.is_error && r.text.contains("deletes 80 of 100") && r.text.contains("since a person last changed"), "{}", r.text);
        let mut live = LiveProject::open(Some(&f("d"))).unwrap();
        assert!(!live.invoke("delete_elements", &delete_walls(41..81)).is_error);
        let said = live.save_unconfirmed(&f("e")).unwrap_err();
        assert!(said.contains("deletes 80 of 100") && !f("e").exists(), "{said}");
        // the kept copy of refused work is judged by the same count
        live.save_copy(&f("kept")).unwrap();
        drop(live);
        let r = run("kept", "e", "create_elements", &json!({"title": "One", "cat": "wall", "items": [{"a": [20, 0], "b": [24, 0]}]}));
        assert!(r.is_error && r.text.contains("80 of 100 elements are already deleted") && !f("e").exists(), "{}", r.text);
        // a person worked on the project: the count starts anew
        by_hand(&f("d"));
        let r = run("d", "e", "delete_elements", &delete_walls(41..81));
        assert!(r.saved && r.deleted == 40, "{}", r.text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_count_goes_on_over_runs_of_every_command_line() {
        let dir = mass_dir("routes");
        let f = |n: &str| dir.join(format!("{n}.ddc"));
        let refused = |from: &str| {
            let r = call_tool(Some(&f(from)), Some(&f("out")), "delete_elements", &delete_walls(41..81));
            assert!(r.is_error && r.text.contains("deletes 80 of 100") && !f("out").exists(), "{from}: {}", r.text);
        };
        walls_by_hand(&f("a"), 100);
        let r = call_tool(Some(&f("a")), Some(&f("b")), "delete_elements", &delete_walls(1..41));
        assert!(r.saved, "{}", r.text);
        let r = run_project(Some(&f("b")), Some(&f("c")), &req(ScriptedProvider::new(wall()), true));
        assert!(r.failed.is_none() && f("c").is_file(), "{r:?}");
        refused("c");
        // `--file x.ddc --save`, after a step such as an imported workbook makes
        let mut ed = open(Some(&f("c"))).unwrap();
        let work = ddc_model::tool_steps::ToolWork::begin(&ed.model).unwrap();
        ed.model.add_level("Book", 50.0).unwrap();
        let mut dr = crate::drawing::Drawings::new();
        crate::headless_file::save_and_reopen(&mut ed, &mut dr, &f("d"), Some(work)).unwrap();
        drop(ed);
        refused("d");
        by_hand(&f("d"));
        let r = call_tool(Some(&f("d")), Some(&f("out")), "delete_elements", &delete_walls(41..81));
        assert!(r.saved && r.deleted == 40, "{}", r.text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deletions_of_assistant_runs_add_up() {
        let dir = mass_dir("ai-runs");
        let f = |n: &str| dir.join(format!("{n}.ddc"));
        let run = |from: &str, to: &str, ids: std::ops::Range<usize>, allow_large: bool| {
            let del = Script::Tool { name: "delete_elements".into(), args: delete_walls(ids) };
            let script = ScriptedProvider::new(vec![vec![del], vec![Script::Text("done".into())]]);
            run_project(Some(&f(from)), Some(&f(to)), &Request { allow_large, ..req(script, true) })
        };
        walls_by_hand(&f("a"), 100);
        let r = run("a", "b", 1..41, false);
        assert!(r.failed.is_none() && r.changed() && f("b").is_file(), "{r:?}");
        let r = run("b", "c", 41..81, false);
        let said = r.failed.clone().unwrap_or_default();
        assert!(said.contains("deletes 80 of 100") && said.contains("--allow-large"), "{r:?}");
        assert!(!r.changed() && !f("c").exists(), "{r:?}");
        // the person who starts the run may let it through
        let r = run("b", "c", 41..81, true);
        assert!(r.failed.is_none() && r.changed() && f("c").is_file(), "{r:?}");
        // a person worked on the project: the count starts anew
        by_hand(&f("b"));
        let r = run("b", "d", 41..81, false);
        assert!(r.failed.is_none() && f("d").is_file(), "{r:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_step_taken_back_counts_as_a_deletion_unless_it_is_the_tools_own() {
        let dir = mass_dir("undo");
        let (made, kept, out) = (dir.join("made.ddc"), dir.join("kept.ddc"), dir.join("out.ddc"));
        let undo = |p: &Path| {
            let step = open(Some(p)).unwrap().model.op_top().unwrap();
            call_tool(Some(p), Some(&out), "undo_step", &json!({"step": step, "person_step": true}))
        };
        let items: Vec<_> = (0..60).map(|i| json!({"a": [0, i], "b": [4, i]})).collect();
        let r = call_tool(None, Some(&made), "create_elements", &json!({"title": "Walls", "cat": "wall", "items": items}));
        assert!(r.saved, "{}", r.text);
        // the same step, accepted by a person
        walls_accepted(&kept, 0, 60);
        let r = undo(&kept);
        assert!(r.is_error && r.text.contains("this deletes 6") && r.text.contains("confirm in the editor") && !out.exists(), "{}", r.text);
        let r = undo(&made);
        assert!(r.saved && r.deleted >= 60, "{}", r.text);
        // the same 60 walls deleted as elements by a later run
        std::fs::remove_file(&out).unwrap();
        let r = call_tool(Some(&made), Some(&out), "delete_elements", &delete_walls(1..61));
        assert!(r.saved && r.deleted == 60, "{}", r.text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_drawing_set_without_a_window_promises_no_files() {
        let mut live = LiveProject::open(None).unwrap();
        let wall = json!({"title": "Wall", "cat": "wall", "items": [{"a": [0, 0], "b": [5, 0]}]});
        let o = live.invoke("create_elements", &wall);
        assert!(!o.is_error, "{}", o.text);
        let o = live.invoke("create_drawing_set", &json!({"title": "Set", "outputs": ["pdf", "ifc"]}));
        assert!(!o.is_error, "{}", o.text);
        let v: serde_json::Value = serde_json::from_str(&o.text).unwrap();
        let said = v["after_apply"].as_str().unwrap();
        assert!(said.contains("no file is written") && said.contains("export_pdf"), "{said}");
        assert_eq!(no_files("{\"title\":\"after_apply\"}".into()), "{\"title\":\"after_apply\"}");
    }

    #[test]
    fn a_picture_placed_with_attach_is_stored_in_the_saved_project() {
        let dir = std::env::temp_dir().join(format!("ddc-tool-pic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pic = dir.join("scan.png");
        let mut file = vec![];
        let mut e = png::Encoder::new(&mut file, 8, 4);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut to = e.write_header().unwrap();
        to.write_image_data(&[200; 8 * 4 * 4]).unwrap();
        to.finish().unwrap();
        std::fs::write(&pic, &file).unwrap();
        let out = dir.join("out.ddc");
        let r = tool_attached(None, Some(&out), &[pic.clone()], "place_underlay", &json!({"id": 1, "width_m": 16.0}));
        assert!(!r.is_error && r.saved, "{}", r.text);
        let ed = open(Some(&out)).unwrap();
        let rows = ed.model.underlays().unwrap();
        assert_eq!(rows.len(), 1, "the picture is a stored underlay");
        assert_eq!(rows[0].name, "scan.png");
        let (ds, notes) = crate::drawing::Drawings::for_model(&ed.model, 1, Default::default());
        assert!(notes.is_empty(), "{notes:?}");
        let (lo, hi) = ds.list[0].bbox().unwrap();
        assert_eq!(((hi.x - lo.x).round(), (hi.y - lo.y).round()), (16.0, 8.0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
