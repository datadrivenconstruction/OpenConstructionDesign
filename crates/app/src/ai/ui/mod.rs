// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant's side panel. Frames draw from state and push `Action`s; the actions run after the
//! draw with the whole app in hand, so no widget ever holds the model across a change.

pub mod action_log;
pub mod after_check;
pub mod agent_draft_card;
pub mod ask_bar;
pub mod asks;
mod edit_words;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod edit_words_tests;
use crate::fault::Said as _;
pub use edit_words::{draw as edit_words_ui, open as edit_words_open};
pub mod attach_ui;
pub mod audit_ui;
pub mod budget;
pub mod card;
pub mod cost_view;
mod cost_stop;
pub mod chat;
pub mod point_marks;
pub mod checks;
pub mod compare;
pub mod compare_logic;
pub mod connect;
pub mod consent;
pub mod dock_fold;
pub mod ctx_chips;
pub mod demo;
pub mod depth_chip;
pub mod draft_badge;
pub mod family_link;
pub mod first_frame;
pub mod found;
pub mod glyph;
pub mod ids;
mod ids_edit;
pub mod keys;
pub mod kit;
pub mod logic;
pub mod md;
pub mod modes;
pub mod start_ai;
pub mod modes_view;
pub mod norms;
pub mod palette_rows;
pub mod plan_card;
pub mod plan_delta;
pub mod proposal_card;
pub mod proposal_draft;
pub mod provenance;
pub mod receipt;
pub mod recall;
pub mod requirements;
pub mod result_changed;
pub mod result_checks;
pub mod result_params;
pub mod result_tabs;
pub mod result_totals;
pub mod retry;
pub mod review;
pub mod sent;
pub mod settings;
pub mod simple;
pub mod status;
#[cfg(test)]
mod status_tests;
pub mod stream_status;
pub mod steps;
pub mod value_row;
#[cfg(test)]
mod card_tests;
#[cfg(test)]
pub(crate) mod tests_card_keys;
#[cfg(test)]
pub(crate) mod tests_states;
#[cfg(test)]
mod tests_draft_contract;
#[cfg(test)]
mod ux_e2e_a_tests;
#[cfg(test)]
mod ux_e2e_b_tests;
#[cfg(test)]
pub(crate) mod tests_modes;

use super::plan::PlanView;
use super::preview;
use super::session::{set_view_rect, with_session, UiEvent, ViewCtx};
use super::AiError;
use crate::editor::OpFn;
use crate::shell::EditorApp;
use crate::units::Units;
use connect::Gate;
use ddc_ai::{Mode, Profile, TurnEnd, UsageTotals};
use ddc_geom::v2;
use ddc_model::checks::RuleDef;
use ddc_model::{AuditEntry, ElKey, Model};
use ddc_render::Aabb;
use ddc_ui::i18n::Catalog;
use ddc_ui::notify::Level;
use ddc_ui::Theme;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub(crate) const PANEL_W: (f32, f32) = (280.0, 640.0);

/// The dock frame: cards and rows keep a clear gutter from the window edge on both sides.
fn panel_frame(th: &Theme) -> egui::Frame {
    egui::Frame::new()
        .fill(th.c("bg.panel"))
        .inner_margin(egui::Margin::symmetric(kit::space::MD as i8, kit::space::SM as i8))
}

const WORKER_STOPPED: &str = "assistant worker stop";

/// The provider's own words when it broke a turn off (HTTP 400 "usage limits", network): the
/// error bar goes with the next message, the talk keeps them.
fn stopped_reason(e: &AiError) -> Option<String> {
    match e {
        AiError::Provider(t) if !t.trim().is_empty() => Some(ddc_ai::secret::redact_error_text(t, STOPPED_CHARS)),
        _ => None,
    }
}
const STOPPED_CHARS: usize = 300;
/// Entries of the visible chat kept in memory and in the project file.
const LOG_KEPT: usize = ddc_model::CHAT_ROWS;
/// Notes that survive a reopen (the transient "applied" note does not); a stored key outside this list is dropped on load.
const NOTE_KEYS: [&str; 16] = [
    "ai.pictures.off",
    "ai.pictures.blind",
    "ai.kept.cut_applied.tool_calls",
    "ai.kept.cut_applied.tokens",
    "ai.kept.cut_applied.cost",
    "ai.kept.cut_applied.wall",
    "ai.kept.cut_applied.other",
    "ai.kept.merge_opened",
    "ai.kept.discarded",
    "ai.state.cancelled",
    "ai.redraft.emptied",
    "ai.proposal.applied",
    "ai.proposal.applied_resync",
    "ai.proposal.stale",
    "ai.plan.rejected",
    "ai.proposal.rejected",
];

/// Text, note, receipt and tool-step entries as (kind, text) rows; other cards are not kept.
/// A long run of steps keeps at most `steps::SAVED_PER_RUN`, so tool calls never crowd out
/// the conversation in the capped history.
fn chat_rows(log: &[Entry]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < log.len() {
        let run: Vec<&steps::Step> = log[i..]
            .iter()
            .map_while(|e| match e {
                Entry::Tool(s) => Some(s),
                _ => None,
            })
            .collect();
        if !run.is_empty() {
            let kept = steps::saved(&run);
            out.extend(kept.into_iter().map(|k| ("tool".to_string(), run[k].to_row())));
            i += run.len();
            continue;
        }
        let row = match &log[i] {
            Entry::User(t) => Some(("user".to_string(), t.clone())),
            Entry::Assistant(t) => Some(("assistant".to_string(), t.clone())),
            Entry::Note(k) => NOTE_KEYS.contains(k).then(|| ("note".to_string(), (*k).to_string())),
            Entry::Applied(r) => Some(("applied".to_string(), r.to_row())),
            Entry::Redraft(n) => Some(("redraft".to_string(), n.to_row())),
            Entry::Stopped(t) => Some(("stopped".to_string(), t.clone())),
            _ => None,
        };
        out.extend(row);
        i += 1;
    }
    out
}

/// Rows of an earlier talk carry its number before their kind; chat_entries skips them.
const PAST: &str = "past";
const PAST_KEPT: usize = 20;

/// The earlier talks before the current one: the store drops the oldest rows first.
fn all_rows(past: &[Vec<Entry>], log: &[Entry]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (i, talk) in past.iter().enumerate() {
        out.extend(chat_rows(talk).into_iter().map(|(k, t)| (format!("{PAST}:{i}:{k}"), t)));
    }
    out.extend(chat_rows(log));
    out
}

fn past_entries(rows: &[(String, String)]) -> Vec<Vec<Entry>> {
    let mut by: std::collections::BTreeMap<usize, Vec<(String, String)>> = Default::default();
    for (kind, text) in rows {
        let mut parts = kind.splitn(3, ':');
        if let (Some(PAST), Some(Ok(i)), Some(k)) = (parts.next(), parts.next().map(str::parse), parts.next()) {
            by.entry(i).or_default().push((k.to_string(), text.clone()));
        }
    }
    by.into_values().map(chat_entries).filter(|t| !t.is_empty()).collect()
}

fn chat_entries(rows: Vec<(String, String)>) -> Vec<Entry> {
    rows.into_iter()
        .filter_map(|(kind, text)| match kind.as_str() {
            "user" => Some(Entry::User(text)),
            "assistant" => Some(Entry::Assistant(text)),
            "note" => NOTE_KEYS.iter().find(|k| **k == text).map(|k| Entry::Note(*k)),
            "applied" => receipt::Receipt::from_row(&text).map(Entry::Applied),
            "tool" => steps::Step::from_row(&text).map(Entry::Tool),
            "redraft" => plan_delta::Note::from_row(&text).map(Entry::Redraft),
            "stopped" => Some(Entry::Stopped(text)),
            _ => None,
        })
        .collect()
}

/// One message or card in the dialog.
pub enum Entry {
    User(String),
    Assistant(String),
    /// One tool call: state, duration and, when it failed, the reason.
    Tool(steps::Step),
    /// An i18n key.
    Note(&'static str),
    /// What an Apply changed, with Show and Undo.
    Applied(receipt::Receipt),
    /// The person acknowledged a revised draft: its counts.
    Redraft(plan_delta::Note),
    /// A turn the provider broke off: its reason stays in the talk, also after a reopen.
    Stopped(String),
    Export {
        cat: String,
        filter: Option<String>,
        columns: Vec<String>,
        group: Option<String>,
        opts: Box<crate::ai::sched_tool::ExportOpts>,
        saved: bool,
    },
    /// Text documents offered as one file; the card saves as `data.export_documents` does.
    DocsExport(crate::doc_export::Card),
    /// A family offered as a 3D file; the card saves it as glb or STEP.
    FamilyExport {
        name: String,
        ty: Option<String>,
        ext: String,
        path: Option<String>,
        saved: bool,
    },
    /// An agent asks for the project to be saved: the file on disk takes the person's own unsaved
    /// edits too, so only the card's button runs File > Save.
    SaveProject {
        file: String,
        saved: bool,
    },
    /// Sheets offered for one DWG file; the card runs `data.export_dwg`.
    DwgExport {
        numbers: Vec<String>,
        n: usize,
        path: Option<String>,
        saved: bool,
    },
    /// A change to saved clashes the person has to confirm.
    Clashes {
        draft: Box<crate::ai::coord_tool::ReviewDraft>,
        /// How many clashes took it, once saved.
        saved: Option<usize>,
    },
    Rule {
        def: RuleDef,
        text: String,
        saved: bool,
    },
    /// Elements a read found or a view tool changed: "N of M" with Show, Isolate and Select.
    Found(crate::ai::view_tools::Found),
    /// A schedule the assistant made: opens as a live, editable schedule view.
    Schedule {
        made: crate::ai::sched_tool::Made,
        saved: bool,
    },
    /// A drafted issue waiting for the person; `saved` holds the new issue id.
    Issue {
        topic: Box<ddc_model::Topic>,
        saved: Option<i64>,
    },
    /// Requirements to save, or a report to export; `done` once the person did.
    Req {
        offer: super::session::ReqOffer,
        done: bool,
    },
}

/// Where the person goes from this talk.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Leave {
    New,
    Previous,
}

/// What the frame decided; run after the draw.
pub enum Action {
    /// A button of the floating card: fold, pin, move, reset.
    Card(card::Cmd),
    /// Leave this talk for a new or an earlier one; the unsent text stays.
    Leave(Leave),
    /// The answer to the question that stood before it.
    LeaveAnswer(bool),
    Send(String, Mode),
    /// The same text as a quick family: one request first, the normal chat if that fails.
    QuickFamily(String),
    /// The connection id of the quick family; empty: the chat's own.
    SetQuickProfile(String),
    Retry,
    /// Skip the automatic wait and resend now.
    RetryNow,
    /// Stop the automatic resends of this prompt.
    RetryCancel,
    /// Context error: take the prompt back into the composer, without the selection.
    Shorten,
    Apply,
    /// Apply of a plan a limit cut short, taken as it is: the finished parts, the rest left out.
    ApplyAsIs,
    /// The person looked at the agent's items on the card.
    Review,
    Reject,
    /// The draft kept from an earlier session: open it in the merge window, or archive it.
    KeptApply,
    KeptDiscard,
    Cancel,
    SetChecked(Vec<(u32, bool)>),
    SetVariant(u32),
    AllowLarge(bool),
    /// Go on after a limit stopped the turn; `raise` lifts that limit first.
    ContinueTurn { raise: bool },
    /// The money limit stopped a turn before it was sent: raise it and send that turn now.
    RaiseCostCap,
    /// The project's money limit typed in the panel (zero is "no limit").
    SetCostCap(f64),
    /// Continue by itself after a stop at steps, calls, tokens or time.
    AutoContinue(bool),
    /// Every size of an AI family must name its source.
    Precise(bool),
    /// Play the build of an applied plan, camera following.
    PlayBuild(Vec<ElKey>),
    /// The mode chip: how far one turn may go in this project.
    SetReach(ddc_ai::limits::Reach),
    /// The project may send to the active connection without asking, granted ahead of the card.
    GrantConsent,
    /// Pick a picture or a PDF to compare the draft with.
    AttachReference,
    /// Pick files to attach to the chat.
    AttachFiles,
    /// Files dropped on the chat or paths pasted into the composer.
    AttachPaths(Vec<std::path::PathBuf>),
    /// An image pasted into the composer.
    AttachClipboardImage,
    AttachRemove(u32),
    /// Share a file with the model, or keep it on this machine.
    AttachShare(u32),
    AttachPreview(Option<u32>),
    /// Place an attached drawing as an underlay on the current level.
    AttachUnderlay(u32),
    AttachImport(u32),
    /// Read the file as a floor plan.
    AttachReadPlan(u32),
    /// The person confirmed the project requirements card.
    ReqConfirm,
    /// A drafted value corrected on the card: the draft changes, the model does not.
    SetValue {
        item: u32,
        field: crate::ai::value_edit::Field,
        value: crate::ai::value_edit::Value,
    },
    /// Compute an out-of-date building services layout of the draft again.
    LayAgain(u32),
    Zoom(Vec<ElKey>),
    /// The selection chip was clicked: bring the selected elements into view.
    FrameSelection,
    ZoomAll,
    SelectEl(ElKey),
    /// The receipt's Show: select and frame what the apply touched.
    ShowApplied(Vec<ElKey>),
    /// The receipt's Undo (or the toast's) for the apply that wrote undo-log row `op_seq`.
    UndoApplied(i64),
    /// "Roll back to here": the model as it was before the apply with undo-log row `op_seq`.
    RollbackApplied(i64),
    /// "Make working": the draft families the apply with undo-log row `op_seq` wrote.
    PromoteFamilies(i64),
    /// "Keep in my library": the families the apply with undo-log row `op_seq` wrote.
    KeepFamilies(i64),
    /// "Edit in place" on a placed family item: its text opens in the family editor and the
    /// item leaves Apply, so the two paths never both land.
    EditFamily(u32),
    ConsentProject {
        snapshots: bool,
    },
    ConsentOnce {
        snapshots: bool,
    },
    ConsentNo,
    /// The person's answer on pictures for one address or agent, from the settings.
    Pictures {
        key: String,
        allow: bool,
    },
    SetProfile(usize),
    /// The header's ask level: the person's own, or the project's while it has its own.
    AskLevel(crate::ai::ask_level::AskLevel),
    /// Keep the shown level for this project only (true) or follow the person's again.
    AskProject(bool),
    OpenSettings,
    /// Not connected: answer an example by hand with this app command (schedule, checks…).
    Offline(&'static str),
    OpenSent,
    /// Show or hide the step feed of the last request.
    ToggleJournal,
    /// Save the last request's journal (steps, tokens, cost, time) as JSON.
    ExportJournal,
    /// Save every turn of the project (date, model, tokens, price) as CSV or JSON.
    ExportTurns,
    Export(usize),
    /// The card of a DWG offer: run `data.export_dwg` for its sheets.
    ExportDwg(usize),
    /// The card of a save offer: File > Save of the open project.
    SaveProject(usize),
    /// The card of a family offer: save it as glb or STEP.
    ExportFamily(usize),
    /// The card of the text documents: save them and say how it ended.
    ExportDocs(usize),
    OpenSchedule(usize),
    ExportSchedule(usize),
    SaveRule(usize),
    SaveClashes(usize),
    SaveIssue(usize),
    NewIssue(Box<crate::issues_ui::Draft>),
    /// The guard is fixed when a provider is built: policy changes need a new session.
    RestartSession,
    /// Whether the assistant and agents may change this kind; open drafts are checked again.
    Access(crate::ai::access::Kind, bool),
    ProfilesSaved(Vec<Profile>, usize),
    ClosePanel,
    /// Collapse the pinned panel to its strip.
    Fold,
    OpenPanel,
    AskFix(String),
    McpConfirm(bool),
    McpRevoke,
    UndoAudit(i64),
    /// Takes back an older journal entry alone, if no newer change touched its rows. Runs only
    /// as the yes to the question `AskRevert` put up for the same row.
    RevertAudit(i64),
    /// Puts up the revert question (or a warning when the step cannot go back alone).
    AskRevert(i64),
    CancelRevert,
    /// Selects and frames the elements a journal row's step touched.
    ShowAudit(i64),
    McpServer,
    /// The guide that builds a house by hand, for a project without a model.
    FirstHouse,
    /// The depth chip changed the project setting: one undo step.
    SetDepth(ddc_model::DepthSettings),
    /// The depth heat map on or off.
    DepthHeat(bool),
    SetPropose(bool),
    /// Centre the plan on a finding's point.
    Center([f64; 3]),
    /// An option from the comparison view: runs through the Apply path, never a direct write.
    ApplyOption(i64),
    /// Rejects a draft option; its row stays in the table.
    DiscardOption(i64),
    /// An agent's `ops_propose` card: Apply runs it as one undo step, Reject drops it.
    ApplyProposal(u32),
    RejectProposal(u32),
    /// A proposal row or chip: select and frame those live elements; nothing is written.
    ShowDraft(Vec<ElKey>),
    /// A result card's button: the view changes, the model does not; Reset view takes it back.
    FoundView(crate::ai::view_tools::ViewCmd),
    /// An external agent's draft, revision `rev` as the person saw it: one undo step.
    ApplyAgentDraft {
        actor: String,
        rev: u64,
        /// The files ticked on the card, written after the Apply.
        files: Option<(crate::deliver::Outputs, crate::deliver::Replace)>,
    },
    DiscardAgentDraft(String),
    /// The model moved since the draft was compiled: compile it again before Apply.
    RecheckAgentDraft(String),
    /// Ticks on the draft card; Apply takes only the ticked operations.
    SetAgentChecked {
        actor: String,
        list: Vec<(u32, bool)>,
    },
    /// Information requirements: load a book, save the template, export, save an offer.
    Req(requirements::Do),
    /// Norm checks: export the findings on show.
    Norms(norms::Do),
    /// buildingSMART IDS: load a file, check the model.
    Ids(ids::Do),
    /// An app command from an AI tab (the build tab's drawings and files).
    Command(&'static str),
    /// The AI tab's preview pane shows plan, 3D or the first sheet (its id).
    Preview(modes::Preview, Option<i64>),
    /// A finding explained in an answers-only turn; nothing is drafted.
    AskExplain(String),
    /// The last request back in the composer to change and send again; the draft stays.
    EditRequest,
    /// The review tab with the model checks and the norm checks run on the live model.
    CheckInReview,
    /// The tabs under an applied result.
    Result(result_tabs::Do),
}

/// What the frame needs of the session, read once per frame.
#[derive(Clone, Default)]
pub struct Facts {
    pub plan: Option<Arc<PlanView>>,
    /// The ghost of the running turn so far: drawn instead of the card's until the turn ends.
    pub partial: Option<Arc<crate::ai::PreviewSet>>,
    pub has_session: bool,
    pub busy: bool,
    pub stale: bool,
    pub can_apply: bool,
    /// What a follow-up changed on the card since the last look; None when nothing did.
    pub redraft: Option<plan_delta::PlanDelta>,
    /// Rows the recompile against the changed live model touched; None when it touched none.
    pub rebased: Option<plan_delta::PlanDelta>,
    /// Revision of the card drawn this frame: Apply and "Got it" name it.
    pub plan_rev: u64,
    pub proposals: Vec<crate::ai::session::ProposalCard>,
    pub proposal_applying: Option<u32>,
    /// External agents' drafts, one per connection; only the person's Apply takes one in.
    pub agents: Vec<Arc<crate::ai::session::AgentDraftView>>,
    /// Nothing in flight that a draft's Apply would wait for.
    pub agent_ready: bool,
}

impl Facts {
    fn read() -> Facts {
        // a session the agent bridge made without a model is not a chat
        let inert = super::mcp_bridge::session_is_inert();
        with_session(|s| {
            let mut f = match s.as_ref().filter(|_| !inert) {
                Some(u) => Facts {
                    plan: u.plan().cloned(),
                    partial: u.partial(),
                    has_session: true,
                    busy: u.is_busy(),
                    stale: u.is_stale(),
                    can_apply: u.can_apply(),
                    redraft: u.redraft().cloned(),
                    rebased: u.rebased().cloned(),
                    plan_rev: u.plan_rev(),
                    ..Facts::default()
                },
                None => Facts::default(),
            };
            // an agent's cards belong to the person even when no chat runs
            if let Some(u) = s.as_ref() {
                f.proposals = u.proposals().to_vec();
                f.proposal_applying = u.proposal_applying();
                f.agents = u.agent_drafts().to_vec();
                f.agent_ready = u.agent_ready();
            }
            f
        })
    }
}

/// The shared, read-only part of the frame.
pub struct Cx<'a> {
    pub th: &'a Theme,
    pub cat: &'a Catalog,
    pub ed: &'a crate::editor::Editor,
    pub view3d: bool,
    pub palette_open: bool,
}

/// Turns that go on by themselves after a limit stop, until the person writes again.
const MAX_AUTO_CONTINUES: u32 = ddc_ai::limits::AUTO_CONTINUES.u32v();

#[derive(Default)]
pub struct PanelUi {
    init: bool,
    /// The open "change with words" field.
    words: Option<edit_words::Words>,
    /// The elements the turns may change (`edit_scope`), until its change is done with.
    pub scope: Option<Vec<ddc_model::ElKey>>,
    scope_had_plan: bool,
    /// The open preference last seen: a layout switch or reset that rewrites it moves the panel.
    seen_open: bool,
    /// The floating card: place, mode and what it draws this frame.
    pub card: card::CardUi,
    /// Point-and-ask mode: a pick in a view fills its context, the next question carries it.
    pub point: crate::ai::point::PointMode,
    mark_msg: u64,
    mark_open: Option<u64>,
    /// The selection last looked at, so only a new pick fills the context.
    point_seen: Vec<crate::editor::Sel>,
    pub fold: dock_fold::Fold,
    pub open: bool,
    pub tab: usize,
    /// The checks tab was asked for: shown even while no model is connected.
    pub checks_alone: bool,
    pub propose: bool,
    pub profiles: Vec<Profile>,
    pub profile: usize,
    pub log: Vec<Entry>,
    /// What the check after each Apply found, by the Apply's undo row; shown under its receipt.
    pub after: Vec<after_check::Report>,
    /// The tabs under the newest applied result.
    pub result: result_tabs::State,
    pub input: String,
    pub recall: recall::Recall,
    pub focus_input: bool,
    pub composer_focused: bool,
    pub use_selection: bool,
    /// View and level chips taken out of the context.
    pub ctx_off: ctx_chips::Off,
    /// The project depth setting at an `Editor::cache_key`, for the depth chip.
    pub depth: Option<((u64, u64), ddc_model::DepthSettings)>,
    pub error: Option<AiError>,
    /// Proposal outcomes waiting for a toast; `drain` has no app access.
    toasts: Vec<Result<i64, AiError>>,
    /// The connections file could not be read at start: said once as a toast.
    unreadable: Option<connect::Unreadable>,
    pub limit: Option<&'static str>,
    /// The last turn was not sent: the project's money limit left no room for it.
    cost_stop: Option<crate::ai::cost_guard::Stop>,
    /// The turn ran a tool a resend would run again.
    ran_command: bool,
    /// A turn stopped by a limit left a plan that is not whole.
    pub plan_cut: bool,
    /// The limit that cut it; it stays when the turn that goes on is stopped or fails.
    pub cut_at: Option<&'static str>,
    /// The person accepted that incomplete plan as it is.
    pub plan_cut_ok: bool,
    /// The draft kept on disk for this project (`draft_keep`), offered back after a reopen.
    pub kept: Option<(std::path::PathBuf, crate::ai::draft_keep::Meta)>,
    /// The card revision last written to disk, the write running now, and how the card ended
    /// (`true` applied, `false` rejected) once that write is done.
    kept_rev: u64,
    kept_job: Option<std::sync::mpsc::Receiver<Result<std::path::PathBuf, String>>>,
    kept_end: Option<bool>,
    /// Drafts of a crashed session of this project being given back (`draft_keep::rescue`).
    rescue_job: Option<std::sync::mpsc::Receiver<Result<bool, String>>>,
    /// The person's own ask level (`Prefs::ai_ask_level`), and the card revision a sent turn
    /// started from: a new plan it leaves may apply by itself (`ask_level::auto_apply_ok`).
    pub ask_user: crate::ai::ask_level::AskLevel,
    auto_from: Option<u64>,
    /// Turns continued without a click since the person's last message.
    auto_runs: u32,
    /// The session cost seen last, and the money since the last write to the project's counter.
    cost_seen: Option<f64>,
    spent_pending: f64,
    pub usage: UsageTotals,
    /// Cost of one step at most and the money left (when the server reports it); once per session.
    pub estimate: crate::ai::headless::Estimate,
    /// The day the connection's prices were set, for the meter's tooltip.
    price_date: Option<String>,
    balance_rx: Option<std::sync::mpsc::Receiver<crate::ai::headless::Estimate>>,
    pub tool_running: bool,
    /// Timestamps of the running turn; `stream_status` makes the status row of them.
    pub stream: Vec<stream_status::Ev>,
    /// The session's copy is being made; turns wait for it.
    pub starting: bool,
    pub prepared: Option<(u64, u64)>,
    pub recomputed: bool,
    pub preview_on: bool,
    pub show_all: bool,
    pub expanded: HashSet<u32>,
    pub cursor: Option<u32>,
    /// The review keys act: the person is working in the plan card, not in the viewport.
    pub card_focus: bool,
    /// The cursor moved this frame: its row scrolls into view.
    pub cursor_moved: bool,
    pub pinned: Vec<ElKey>,
    /// Earlier talks of the project, oldest first.
    past: Vec<Vec<Entry>>,
    /// The question before leaving this talk is open.
    leaving: Option<Leave>,
    pending: Option<(String, Mode)>,
    /// The pending turn starts with the quick family.
    quick: bool,
    /// `Prefs::ai_quick_profile`.
    pub quick_profile: String,
    last: Option<(String, Mode)>,
    again: bool,
    first_frame: first_frame::FirstFrame,
    pub consent: Option<String>,
    pub consent_snapshots: bool,
    pub local_wait: bool,
    once_host: Option<String>,
    /// "Once" on the data card covers pictures for that address until the project changes.
    once_pictures: Option<(String, bool)>,
    /// The address whose pictures were allowed when the gate was last read.
    pictures_for: Option<String>,
    /// The talk was ended by a withdrawn permission; the next frame says so.
    pictures_cut: bool,
    /// The person's kept answers, as the settings window lists them.
    pictures_known: crate::ai::picture_consent::Answers,
    /// The address or agent the picture question is about: its key and the name shown.
    picture_ask: Option<(String, String)>,
    /// Notes about a missing picture already said in this run.
    pictures_told: BTreeSet<&'static str>,
    session_host: Option<String>,
    session_profile: String,
    project: Option<String>,
    chat_loaded: bool,
    /// The conversation came from the project file and nothing was said since: it waits for no one.
    restored: bool,
    chat_dirty: bool,
    /// The last chat save failed; its note is already in the log.
    chat_failed: bool,
    pub snapshots: Arc<AtomicBool>,
    /// The card revision last drawn; an Apply or "Got it" acts on that one only.
    shown_rev: u64,
    /// The revision whose card was drawn in this frame and in the one before; `None`: not drawn.
    card_rev: [Option<u64>; 2],
    pub sent: sent::SentLog,
    pub sent_view: sent::SentView,
    pub sent_open: bool,
    /// The steps of the last request (`ddc_ai::journal`) and whether its feed is open.
    pub journal: ddc_ai::TaskJournal,
    pub journal_open: bool,
    /// Answers being picked for the questions of the last reply.
    pub asks: asks::AskState,
    /// The docked panel: its context chips sit with the input.
    pub chips_at_input: bool,
    /// The chat mode draws the chips above its dialog: the input draws none.
    pub chips_above: bool,
    pub audit_open: bool,
    pub audit: Vec<(i64, i64, AuditEntry)>,
    pub audit_ui: audit_ui::AuditUi,
    pub settings_open: bool,
    pub settings: settings::Settings,
    pub checks: checks::Checks,
    pub cmp: compare::Compare,
    pub retry: retry::RetryState,
    /// Values corrected on the card: what each showed before the first edit, and a refusal.
    pub values: value_row::Edited,
    /// A canvas tool is active this frame (`EditorApp::active_command`): Esc is its first.
    pub canvas_tool: bool,
    /// View tool results waiting for the app: `drain` has none, `show` runs them.
    view_q: Vec<crate::ai::view_tools::ViewCmd>,
    /// Change head of the model when the display units were last read, and what they were.
    units_seen: (Option<u64>, Option<Units>),
    /// Units the editor showed before it followed the stored ones.
    units_own: Option<Units>,
    /// Family drafts the assistant offered, (name, text, base family): the family editor opens
    /// them as documents; the project is changed only by its load button.
    pub family_drafts: Vec<(String, String, Option<String>, (u32, u64))>,
    /// Drafts of external agents waiting for the person to open them in the family editor.
    pub family_offers: Vec<(String, String, Option<String>, (u32, u64))>,
    /// The AI tabs of the view bar: they draw this same conversation full size.
    pub modes: modes::Modes,
    /// The card and the op top of an Apply whose write runs on a worker.
    applying: Option<(Option<Arc<crate::ai::plan::PlanView>>, i64, ddc_model::Elevations)>,
    /// The Apply asked for last came from the ask level, not from the person's press.
    applies_alone: bool,
    /// Plans of this many changed rows and more are written on a worker (`None`: one part).
    apply_away_from: Option<usize>,
    /// The card's files as the person ticked them, and the card's own they started from.
    pub deliver: Option<crate::deliver::Outputs>,
    pub deliver_seen: Option<crate::deliver::Outputs>,
    /// The existing files the person ticked on the card to be replaced.
    pub replace: crate::deliver::Ticks,
    /// Files attached to the chat and the requirements card.
    pub attach: attach_ui::AttachState,
    /// Session id and attachment signature last pushed to the session.
    att_pushed: (String, String),
    /// The file the next submitted turn reads as a plan, then the one of the pending turn.
    plan_next: Option<u32>,
    plan_file: Option<u32>,
}

thread_local! {
    /// `None` while a frame holds the conversation ([`take_panel`]).
    static PANEL: RefCell<Option<PanelUi>> = const { RefCell::new(None) };
}

/// The conversation, taken out for one frame; [`put_panel`] brings it back. Nothing stands in for
/// it meanwhile: a fresh panel in every frame would cost more than drawing it.
fn take_panel() -> PanelUi {
    PANEL.with(|p| p.borrow_mut().take()).unwrap_or_default()
}

fn put_panel(st: PanelUi) {
    PANEL.with(|p| *p.borrow_mut() = Some(st));
}

/// The Apply asked for in the last frame ([`crate::ai::apply_job::request`]).
pub fn apply_asked(app: &mut EditorApp, rev: u64) {
    with(|p| p.apply_now(app, rev, true));
}

/// An Apply whose write ran on a worker is finished with the model back: the receipt, the toast.
pub fn applied(
    app: &mut EditorApp,
    job: crate::ai::session::ApplyJob,
    done: Option<crate::ai::apply_verify::Written>,
    parts: Vec<crate::ai::exec::Part>,
) {
    with(|p| p.finish_apply(app, job, done, parts));
}

/// Files dropped on the window: over the open chat they attach (true), elsewhere they open.
pub fn take_chat_drop(ctx: &egui::Context, files: &[std::path::PathBuf]) -> bool {
    let at = ctx.input(|i| i.pointer.latest_pos());
    with(|p| attach_ui::take_drop(p, at, files))
}

/// The pointer is over the open chat while files hover: the hint says they will attach.
pub fn chat_drop_hint(ctx: &egui::Context) -> bool {
    let at = ctx.input(|i| i.pointer.latest_pos());
    with(|p| p.open && at.zip(p.attach.rect).is_some_and(|(a, r)| r.contains(a)))
}

#[cfg(test)]
pub(crate) fn panel_open() -> bool {
    with(|st| st.open)
}

/// The panel-fold command of the assistant while it floats as a card: folds it to its button or
/// opens it. False when the assistant is not on screen as a card (the docked panel is then
/// folded through the prefs).
pub(crate) fn fold_card() -> bool {
    with(|st| {
        if !st.floating() {
            return false;
        }
        let folded = st.card.prefs.mode == card::Mode::Collapsed || st.card.folded_now;
        let n = st.log.len();
        st.card.apply(if folded { card::Cmd::Expand } else { card::Cmd::Collapse }, n);
        true
    })
}

/// Where the assistant stands: a panel at the left or right side, or not shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatDock {
    Left,
    Right,
    Closed,
}

/// Pins the assistant as a side panel (the card is left); `Closed` leaves the panel where it was.
pub(crate) fn set_chat_dock(d: ChatDock) {
    let dock = match d {
        ChatDock::Left => card::Dock::Left,
        ChatDock::Right => card::Dock::Right,
        ChatDock::Closed => return,
    };
    with(|st| st.card.pin_at(dock));
}

/// Where the assistant stands (floating or pinned, and at which side), as the card's prefs text.
pub(crate) fn chat_place() -> String {
    with(|st| st.card.prefs.text())
}

pub(crate) fn set_chat_place(at: &str) {
    let p = card::CardPrefs::parse(at);
    with(|st| st.card.place_as(p));
}

#[cfg(test)]
pub(crate) fn card_folded() -> Option<bool> {
    with(|st| st.floating().then(|| st.card.prefs.mode == card::Mode::Collapsed))
}

fn with<R>(f: impl FnOnce(&mut PanelUi) -> R) -> R {
    // called inside a frame (the panel is out): a bare one answers, and is gone with the frame
    PANEL.with(|p| f(p.borrow_mut().get_or_insert_with(PanelUi::default)))
}

/// Opens the checks tab on the findings of the last kept run.
pub(crate) fn show_checks(a: &mut EditorApp) {
    leave_for_panel(a);
    with(|st| {
        st.init(a);
        st.watch_project(a);
        st.set_open(a, true);
        st.tab = 1;
        st.checks_alone = true;
        st.checks.take_last();
    });
}

#[cfg(test)]
pub(crate) fn shows_checks_alone() -> bool {
    with(|st| st.open && st.tab == 1 && st.checks_alone && st.checks.ran)
}

/// Shows tab `i` of the panel on this thread (0 dialog, 1 checks, 2 options).
pub fn show_tab(i: usize) {
    with(|p| p.tab = i);
}

/// The plan card holds the bare review keys (A/R/J/K/Space): the shell's key sequences skip them.
pub fn review_keys_live() -> bool {
    with(|s| s.card_focus)
}

/// What the journal keeps of a service address: its origin, masked.
fn journal_endpoint(s: &str) -> String {
    ddc_ai::secret::scrub_known(&ddc_ai::profile::url_origin(s))
}

fn audit(app: &EditorApp, event: &str, status: &str) {
    let e = AuditEntry {
        actor: "person".to_string(),
        event: event.to_string(),
        status: status.to_string(),
        ..AuditEntry::default()
    };
    crate::ai::session::audit_write(&app.ed.model, &e);
}

impl PanelUi {
    fn init(&mut self, app: &EditorApp) {
        if self.init {
            return;
        }
        self.init = true;
        (self.profiles, self.unreadable) = connect::load_profiles();
        self.profile = self
            .profiles
            .iter()
            .position(|p| p.id == app.prefs.ai_profile)
            .unwrap_or(0);
        self.quick_profile = app.prefs.ai_quick_profile.clone();
        self.ask_user = app.prefs.ai_ask_level;
        self.open = app.prefs.ai_panel_open;
        self.seen_open = self.open;
        self.card.init(app.prefs.path.as_deref());
        self.propose = true;
        self.preview_on = true;
        self.use_selection = true;
        self.sync_pictures(app);
    }

    /// The session's picture gate: the project's switch, narrowed by the answer for the address
    /// in use; "once" on the data card is its own answer. Holds from the next call on.
    fn sync_pictures(&mut self, app: &EditorApp) {
        let (project, ticked) = connect::snapshots_per_frame(&app.ed.model, self.active());
        let key = self.active().and_then(connect::picture_key);
        let on = key.as_ref().is_some_and(|(k, local)| match self.once_pictures.as_ref().filter(|o| &o.0 == k) {
            Some(once) => once.1,
            None => project && crate::ai::picture_consent::allowed(&app.prefs.ai_pictures, k, *local),
        });
        self.snapshots.store(on, Ordering::Relaxed);
        let once = key.as_ref().is_some_and(|(k, _)| self.once_pictures.as_ref().is_some_and(|o| &o.0 == k && o.1));
        with_session(|s| {
            if let Some(u) = s.as_ref() {
                u.set_pictures_once(once);
            }
        });
        // a project that cannot be read now gives no picture away, but nobody took the yes back
        if on || connect::snapshots_readable(&app.ed.model) {
            self.end_withdrawn(on, key.as_ref().map(|k| k.0.clone()));
        }
        // the data card's box: a saved no stays unticked, as the card spells out what goes
        if self.consent.is_none() {
            let kept = key.and_then(|(k, _)| app.prefs.ai_pictures.get(&k).copied()).unwrap_or(true);
            self.consent_snapshots = ticked && kept;
        }
    }

    /// Earlier pictures go again with every request of a talk, so it ends with the permission for
    /// its address, as after the project's switch in the settings. What is not sent yet stays.
    fn end_withdrawn(&mut self, on: bool, address: Option<String>) {
        let was = std::mem::replace(&mut self.pictures_for, address.clone().filter(|_| on));
        let talk = || with_session(|s| s.is_some()) && !super::mcp_bridge::session_is_inert();
        if !on && was.is_some() && was == address && talk() {
            self.close_steps(None);
            self.end_session();
            self.pictures_cut = true;
        }
    }

    /// Once a frame: the gate, then what the worker did not get a picture for.
    fn picture_frame(&mut self, app: &mut EditorApp) {
        use crate::ai::picture_consent::{self, Skip};
        self.sync_pictures(app);
        if std::mem::take(&mut self.pictures_cut) {
            self.pictures_told.remove("ai.pictures.off");
            self.tell_picture(app, "ai.pictures.off");
        }
        self.pictures_known = app.prefs.ai_pictures.clone();
        let skips = with_session(|s| s.as_mut().map(|u| u.take_picture_skips())).unwrap_or_default();
        for skip in skips {
            // allowed by now, or a provider on this computer: nothing to ask or to say
            if skip == Skip::Chat && self.snapshots.load(Ordering::Relaxed) {
                continue;
            }
            // an answer can only narrow the project's switch: without it there is nothing to ask
            let project = match &skip {
                Skip::Agent(_) => connect::snapshots_on(&app.ed.model),
                _ => connect::snapshots_for(&app.ed.model, self.active()),
            };
            let asked = match skip {
                Skip::Blind => {
                    self.tell_picture(app, "ai.pictures.blind");
                    continue;
                }
                Skip::Chat => self.active().and_then(connect::picture_key).map(|(k, _)| (k.clone(), k)),
                Skip::Agent(name) => Some((picture_consent::agent_key(&name), name)),
            };
            let Some((key, name)) = asked else {
                continue;
            };
            let answered = app.prefs.ai_pictures.contains_key(&key) || self.once_pictures.as_ref().is_some_and(|o| o.0 == key);
            if answered || !project {
                self.tell_picture(app, "ai.pictures.off");
            } else {
                // the question is asked in the panel, so it opens
                self.picture_ask = Some((key, name));
                self.open = true;
            }
        }
        if self.picture_ask.as_ref().is_some_and(|a| app.prefs.ai_pictures.contains_key(&a.0)) {
            self.picture_ask = None;
        }
    }

    fn set_pictures(&mut self, app: &mut EditorApp, key: String, allow: bool) {
        audit(app, if allow { "pictures_allowed" } else { "pictures_refused" }, &key);
        // "once" stands beside an answer for someone else, and beside a yes the project does not carry
        let carried = connect::snapshots_for(&app.ed.model, self.active());
        if self.once_pictures.as_ref().is_some_and(|o| o.0 == key && (o.1 != allow || carried)) {
            self.once_pictures = None;
        }
        app.prefs.ai_pictures.insert(key, allow);
        app.prefs.save();
        self.picture_ask = None;
        self.pictures_known = app.prefs.ai_pictures.clone();
        self.sync_pictures(app);
    }

    fn tell_picture(&mut self, app: &mut EditorApp, key: &'static str) {
        if self.pictures_told.insert(key) {
            app.sh.toasts.push(Level::Info, crate::tr(key, &[]), None);
            self.log.push(Entry::Note(key));
            self.chat_dirty = true;
        }
    }

    fn active(&self) -> Option<&Profile> {
        self.profiles.get(self.profile)
    }

    /// The mode is kept with the connection too: a new project on it starts from this mode.
    fn remember_reach(&mut self, r: ddc_ai::limits::Reach) {
        let Some(p) = self.profiles.get_mut(self.profile) else {
            return;
        };
        p.reach = Some(r);
        ddc_ai::limits::set_profile_reach(Some(r));
        let _ = connect::save_profiles(&self.profiles);
    }

    /// A profile counts once it names an address and a model.
    pub fn active_ready(&self) -> bool {
        !connect::off_in_page()
            && (self.active().is_some_and(|p| !p.base_url.trim().is_empty() && !p.model.trim().is_empty())
                || connect::default_profile().is_some())
    }

    /// Apply of the plan waits while a limit-cut plan is not accepted.
    pub(super) fn cut_holds(&self) -> bool {
        self.plan_cut && !self.plan_cut_ok
    }

    fn end_session(&mut self) {
        with_session(|s| {
            if let Some(mut u) = s.take() {
                u.end();
            }
        });
        self.starting = false;
        self.prepared = None;
        self.tool_running = false;
        self.stream.clear();
        self.pinned.clear();
        self.cursor = None;
        preview::set_hot(HashSet::new());
    }

    /// The editor shows the units the project stores (`set_display_units`, or the file as it was
    /// saved): it follows when the stored value changes, so the person's own switch holds until
    /// then. A value taken back (undo, another project) gives the units before it back.
    fn follow_display_units(&mut self, app: &mut EditorApp) {
        let head = app.ed.model.change_head();
        if self.units_seen.0 == Some(head) {
            return;
        }
        let now = app.ed.model.display_units().ok().flatten().and_then(|u| Units::of_key(&u));
        self.units_seen.0 = Some(head);
        let was = std::mem::replace(&mut self.units_seen.1, now);
        if let Some(u) = followed_units(was, now, app.ed.tool.units, &mut self.units_own) {
            app.ed.set_units(u);
        }
    }

    /// Consents, the conversation and the plan all belong to the project.
    fn watch_project(&mut self, app: &EditorApp) {
        let now = connect::project_of(&app.ed.model);
        if now == self.project && self.chat_loaded {
            return;
        }
        self.project = now;
        self.end_session();
        self.view_q.clear();
        self.units_seen.0 = None;
        crate::ai::view_state::forget();
        point_marks::with(|k| *k = Default::default());
        self.mark_open = None;
        self.point.esc();
        // a log written by an older version may hold a service address with its key
        if let Err(e) = app.ed.model.audit_rewrite(journal_endpoint, ddc_ai::secret::scrub_known) {
            eprintln!("assistant audit: {}", ddc_ai::secret::scrub_known(&e.to_string()));
        }
        let rows = app.ed.model.chat_load().unwrap_or_default();
        self.past = past_entries(&rows);
        self.leaving = None;
        self.log = chat_entries(rows);
        self.after.clear();
        self.result = result_tabs::State::default();
        self.chat_loaded = true;
        self.restored = !self.log.is_empty();
        if self.restored {
            self.card.fold_restored(self.log.len());
        }
        self.chat_dirty = false;
        self.chat_failed = false;
        self.sent.clear();
        self.error = None;
        self.limit = None;
        self.pending = None;
        self.last = None;
        self.retry.reset();
        self.consent = None;
        self.local_wait = false;
        self.once_host = None;
        self.usage = UsageTotals::default();
        self.cost_seen = None;
        self.spent_pending = 0.0;
        self.plan_cut = false;
        self.kept = app.ed.model.db_path().and_then(|p| crate::ai::draft_keep::find(std::path::Path::new(&p)));
        self.kept_end = None;
        self.rescue_job = None;
        if let Some(p) = app.ed.model.db_path().filter(|_| !crate::web_files::in_browser()) {
            let (tx, rx) = std::sync::mpsc::channel();
            let failed = tx.clone();
            let started = crate::jobs::spawn_guarded(
                "ai-rescue-draft",
                move || {
                    let _ = tx.send(crate::ai::draft_keep::rescue(std::path::Path::new(&p)));
                },
                move |e| {
                    let _ = failed.send(Err(e));
                },
            );
            if started.is_ok() {
                self.rescue_job = Some(rx);
            }
        }
        self.once_pictures = None;
        self.sync_pictures(app);
        self.checks = checks::Checks::default();
    }

    /// A failed request or turn; true when the worker itself stopped.
    fn on_failed(&mut self, e: AiError) -> bool {
        if let Some(m) = self.mark_open.take() {
            let (code, text) = (point_marks::code_of(&e), e.to_string());
            point_marks::with(|k| k.failed(m, code, &text));
        }
        let stopped = matches!(&e, AiError::Internal(t) if t.starts_with(WORKER_STOPPED));
        self.auto_from = None;
        self.tool_running = false;
        self.again = false;
        self.pending = None;
        self.close_steps(Some(logic::err_detail(&e).unwrap_or_default().as_str()));
        self.journal.end = Some("failed".to_string());
        self.journal.error = logic::err_detail(&e);
        if let Some(why) = stopped_reason(&e) {
            self.log.push(Entry::Stopped(why));
        }
        self.error = Some(e);
        self.chat_dirty = true;
        stopped
    }

    /// Whether the plan lacks parts after a turn. A stop of the turn that went on leaves it as
    /// incomplete as it was.
    fn note_cut(&mut self, stopped: bool) {
        self.plan_cut = self.limit.is_some() || (self.plan_cut && stopped);
        self.cut_at = self.limit.or(self.cut_at);
        self.plan_cut_ok = false;
    }

    fn drain(&mut self) {
        if let Some(b) = self.balance_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.estimate = b;
            self.balance_rx = None;
        }
        let events = with_session(|s| s.as_mut().map_or_else(Vec::new, |u| u.drain_events()));
        let mut stopped = false;
        let now = web_time::Instant::now();
        for e in events {
            use stream_status::{push, Ev};
            if let UiEvent::Tool { name, ok: Some(true), .. } = &e {
                self.ran_command |= retry::changes_something(name);
            }
            match &e {
                UiEvent::Text(t) if t.is_empty() => push(&mut self.stream, Ev::Heartbeat(now)),
                UiEvent::Text(t) => {
                    push(&mut self.stream, Ev::Text(now));
                    // about four characters a token; the exact count comes with the step
                    let n = (t.chars().count() as u64).div_ceil(4);
                    push(&mut self.stream, Ev::Tokens { first: now, last: now, n });
                }
                UiEvent::Preparing { done, total } => {
                    push(&mut self.stream, Ev::Build(now, *done, *total))
                }
                UiEvent::Progress { tokens } => {
                    push(&mut self.stream, Ev::Tokens { first: now, last: now, n: *tokens })
                }
                UiEvent::Tool { name, ok: None, .. } => {
                    push(&mut self.stream, Ev::ToolStart(now, name.clone()))
                }
                UiEvent::Tool { made, .. } => {
                    push(&mut self.stream, Ev::ToolEnd(now));
                    if let Some(m) = made {
                        push(&mut self.stream, Ev::Made(now, m.clone()));
                    }
                }
                UiEvent::Failed(_) => push(&mut self.stream, Ev::Done(now)),
                UiEvent::TurnDone(TurnEnd::Cancelled) => {
                    if !matches!(self.stream.last(), Some(Ev::Cancel(_))) {
                        push(&mut self.stream, Ev::Cancel(now));
                    }
                }
                UiEvent::TurnDone(_) => push(&mut self.stream, Ev::Done(now)),
                _ => {}
            }
            match e {
                UiEvent::Text(t) => {
                    if t.is_empty() {
                        continue;
                    }
                    self.tool_running = false;
                    match self.log.last_mut() {
                        Some(Entry::Assistant(a)) => a.push_str(&t),
                        _ => self.log.push(Entry::Assistant(t)),
                    }
                }
                UiEvent::Tool {
                    name,
                    ok: None,
                    seq,
                    ..
                } => {
                    self.tool_running = true;
                    let mut s = steps::Step::start(&name, steps::now_ms());
                    s.seq = seq;
                    self.log.push(Entry::Tool(s));
                }
                UiEvent::Tool {
                    name, ok, err, seq, ..
                } => {
                    self.tool_running = false;
                    let at = steps::now_ms();
                    let open = self.log.iter_mut().rev().find_map(|e| match e {
                        Entry::Tool(s) if s.state() == steps::State::Running && s.name == name => {
                            Some(s)
                        }
                        _ => None,
                    });
                    match open {
                        Some(s) => s.finish(ok == Some(true), err.as_deref(), at),
                        None => {
                            let mut s = steps::Step::start(&name, at);
                            s.seq = seq;
                            s.finish(ok == Some(true), err.as_deref(), at);
                            self.log.push(Entry::Tool(s));
                        }
                    }
                    self.chat_dirty = true;
                }
                UiEvent::Usage(u) => {
                    if let Some(c) = u.cost {
                        let prev = self.cost_seen.filter(|p| *p <= c).unwrap_or(0.0);
                        self.spent_pending += c - prev;
                        self.cost_seen = Some(c);
                    }
                    self.usage = u;
                }
                UiEvent::Step(r) => self.journal.steps.push(r),
                UiEvent::Sent(e) => self.sent.push(e),
                UiEvent::Failed(e) => stopped |= self.on_failed(e),
                UiEvent::TurnDone(end) => {
                    self.chat_dirty = true;
                    if let Some(m) = self.mark_open.take() {
                        if matches!(end, TurnEnd::Cancelled) {
                            point_marks::with(|k| k.failed(m, ddc_model::RefusalCode::Cancelled, ""));
                        } else {
                            point_marks::with(|k| k.answered(m));
                        }
                    }
                    self.tool_running = false;
                    self.close_steps(None);
                    self.journal.end = Some(logic::journal_end(&end));
                    self.limit = logic::turn_end_limit(&end);
                    self.note_cut(matches!(end, TurnEnd::Cancelled));
                    if matches!(end, TurnEnd::Cancelled) {
                        self.auto_from = None;
                        self.log.push(Entry::Note("ai.state.cancelled"));
                    }
                }
                UiEvent::Replanned => self.recomputed = true,
                UiEvent::AgentExpired => self.log.push(Entry::Note("ai.plan.agent_expired")),
                UiEvent::AgentApplyAsked(_) => {
                    // the request only shows the card; Apply stays the person's own click
                    self.open = true;
                    self.log.push(Entry::Note("agent_draft.card.asked"));
                }
                UiEvent::DraftEmptied => self.log.push(Entry::Note("ai.redraft.emptied")),
                UiEvent::ValueRefused { item, why } => self.values.refused(item, why),
                // already in the status row above
                UiEvent::Progress { .. } => {}
                // the status line names the parts once Apply is written
                UiEvent::Applying(_) => {}
                UiEvent::Preparing { done, total } => {
                    self.prepared = (done < total).then_some((done, total))
                }
                UiEvent::RuleDraft { rule, text } => self.log.push(Entry::Rule {
                    def: rule,
                    text,
                    saved: false,
                }),
                UiEvent::ClashReview(draft) => self.log.push(Entry::Clashes { draft, saved: None }),
                UiEvent::IssueDraft(topic) => {
                    self.log.push(Entry::Issue { topic, saved: None })
                }
                // the panel has its own Undo on the receipt; the tool is not offered here
                UiEvent::UndoAsked(_) => {}
                UiEvent::Req(offer) => self.log.push(Entry::Req { offer, done: false }),
                UiEvent::ProposalApplied {
                    result,
                    reload_error,
                    ..
                } => {
                    self.chat_dirty = true;
                    // a written step whose view reload failed toasts as the plan draft's does
                    self.toasts.push(match (&result, &reload_error) {
                        (Ok(_), Some(e)) => Err(AiError::AppliedNotRefreshed(e.clone())),
                        _ => result.clone(),
                    });
                    match result {
                        Ok(_) => {
                            self.error = None;
                            self.log.push(Entry::Note(match reload_error {
                                Some(_) => "ai.proposal.applied_resync",
                                None => "ai.proposal.applied",
                            }));
                        }
                        Err(AiError::Stale) => self.log.push(Entry::Note("ai.proposal.stale")),
                        // the refusal is shown by the toast alone
                        Err(_) => {}
                    }
                }
                UiEvent::ProposalEnded { state, .. } => {
                    self.chat_dirty = true;
                    let note = match state {
                        crate::ai::session::ProposalState::Rejected => Some("ai.proposal.rejected"),
                        crate::ai::session::ProposalState::Approved => Some("ai.proposal.applied"),
                        crate::ai::session::ProposalState::Stale => Some("ai.proposal.stale"),
                        _ => None,
                    };
                    self.log.extend(note.map(Entry::Note));
                }
                UiEvent::ExportOffer {
                    cat,
                    filter,
                    columns,
                    group,
                    opts,
                } => self.log.push(Entry::Export {
                    cat,
                    filter,
                    columns,
                    group,
                    opts,
                    saved: false,
                }),
                UiEvent::FamilyExportOffer { name, ty, ext, path } => {
                    self.log.push(Entry::FamilyExport { name, ty, ext, path, saved: false })
                }
                UiEvent::SaveOffer { file } => {
                    // a repeated request keeps the one card that waits
                    if !self.log.iter().any(|e| matches!(e, Entry::SaveProject { saved: false, .. })) {
                        self.log.push(Entry::SaveProject { file, saved: false });
                    }
                }
                UiEvent::DwgOffer { numbers, n, path } => {
                    self.log.push(Entry::DwgExport { numbers, n, path, saved: false })
                }
                UiEvent::DocsOffer { keys, titles } => {
                    self.log.push(Entry::DocsExport(crate::doc_export::Card::new(keys, titles)))
                }
                UiEvent::View(cmd) => self.view_q.push(cmd),
                UiEvent::FamilyDraft {
                    name,
                    text,
                    base_family,
                    repair,
                    queued,
                } => {
                    self.chat_dirty = true;
                    let list = if queued {
                        &mut self.family_offers
                    } else {
                        &mut self.family_drafts
                    };
                    list.retain(|d| d.0 != name);
                    list.push((name, text, base_family, repair));
                }
                UiEvent::Found(f) => {
                    self.chat_dirty = true;
                    self.log.push(Entry::Found(f));
                }
                UiEvent::ScheduleMade(m) => self.log.push(Entry::Schedule {
                    made: *m,
                    saved: false,
                }),
            }
        }
        if stopped {
            self.end_session();
        }
        self.trim_log();
    }

    /// A turn that ended under a running step: failed with `reason`, or stopped.
    fn close_steps(&mut self, reason: Option<&str>) {
        let at = steps::now_ms();
        for e in &mut self.log {
            if let Entry::Tool(s) = e {
                s.stop(reason, at);
            }
        }
    }

    fn trim_log(&mut self) {
        if self.log.len() > LOG_KEPT {
            self.log.drain(..self.log.len() - LOG_KEPT);
        }
    }

    /// Writes the visible chat into the project file when it changed. Not a model edit:
    /// no journal record, no undo step.
    fn save_chat(&mut self, app: &EditorApp) {
        if !self.chat_dirty {
            return;
        }
        match app.ed.model.chat_save(&all_rows(&self.past, &self.log)) {
            Ok(()) => {
                self.chat_dirty = false;
                self.chat_failed = false;
            }
            // stays dirty, so the next frame tries again; the note is shown once per failure run
            Err(err) => {
                eprintln!("assistant chat: {}", ddc_ai::secret::scrub_known(&err.to_string()));
                if !self.chat_failed {
                    self.chat_failed = true;
                    self.log.push(Entry::Note("ai_safety.chat_not_saved"));
                }
            }
        }
    }

    /// Shows the queued proposal outcomes as toasts.
    fn flush_toasts(&mut self, app: &mut EditorApp) {
        for r in std::mem::take(&mut self.toasts) {
            let (level, text) = proposal_toast(&app.sh.cat, &r, app.ed.undo_len());
            app.sh.toasts.push(level, text, None);
        }
        if let Some(u) = self.unreadable.take() {
            let text = connect::unreadable_note(&app.sh.cat, &u);
            app.sh.toasts.push(Level::Warning, text, None);
        }
        let (applied, other) = crate::ai::session::take_audit_lost();
        if applied {
            let text = app.sh.cat.t("ai_safety.apply_unlogged");
            app.sh.toasts.push(Level::Warning, text, None);
        } else if other {
            let text = app.sh.cat.t("ai_safety.audit_unlogged");
            app.sh.toasts.push(Level::Warning, text, None);
        }
    }

    /// Sending starts with the gate: nothing leaves before it says so, and the text waits.
    fn dispatch(&mut self, app: &mut EditorApp) {
        let Some((text, mode)) = self.pending.clone() else {
            return;
        };
        self.again = false;
        let profile = self.active().cloned().or_else(connect::default_profile);
        let host = match connect::gate(&app.ed.model, profile.as_ref(), self.once_host.as_deref()) {
            // the question waits in the chat with the connect card under it
            Gate::NoProfile => return,
            Gate::LocalBlocked => {
                self.local_wait = true;
                return;
            }
            Gate::NeedConsent { host } => {
                self.consent = Some(host);
                return;
            }
            Gate::BadAddress(e) => {
                self.pending = None;
                self.error = Some(AiError::Provider(format!("request blocked: {e}", e = e.in_words())));
                return;
            }
            Gate::Ready { host } => host,
        };
        let Some(p) = profile else {
            return;
        };
        // before the session opens or anything is sent: the project's money limit
        if let Some(stop) = crate::ai::cost_guard::check_turn(&app.ed.model, self.spent_pending) {
            self.pending = None;
            self.cost_stop = Some(stop);
            self.chat_dirty = true;
            return;
        }
        self.cost_stop = None;
        self.consent = None;
        self.local_wait = false;
        let alive = !super::mcp_bridge::session_is_inert() && with_session(|s| s.is_some());
        if !alive || self.session_host != host || self.session_profile != p.id {
            self.end_session();
            let view = connect::view_ctx(app, false);
            match connect::open_session(app, &p, host.clone(), self.snapshots.clone(), view) {
                Ok(u) => {
                    with_session(|s| *s = Some(u));
                    self.sync_pictures(app);
                    self.estimate = Default::default();
                    self.price_date.clone_from(&p.price_date);
                    self.balance_rx = connect::balance_job(app, &p, host.clone());
                    self.session_host = host;
                    self.session_profile = p.id.clone();
                    self.starting = true;
                }
                Err(e) => {
                    self.pending = None;
                    self.error = Some(e);
                    return;
                }
            }
        }
        // before the point and the quick choice are taken: a turn that cannot go keeps them
        if let Some(Err(e)) = with_session(|s| s.as_mut().map(|u| u.ready_for_turn(&app.ed))) {
            self.pending = None;
            self.error = Some(e);
            self.chat_dirty = true;
            return;
        }
        let mut view: ViewCtx = connect::view_ctx(app, self.use_selection);
        ctx_chips::hide(&mut view, self.ctx_off);
        // the files go first on the same channel; the log keeps the person's words only
        let files = self.attach.files.clone();
        let facts = self.attach.req.confirmed_facts();
        if let crate::ai::point::PointMode::Pointing { ctx: Some(c), .. } = &self.point {
            if let Some(t) = c.targets.first() {
                self.mark_msg += 1;
                point_marks::with(|m| {
                    let id = m.add(t.hit, c.view.clone(), self.mark_msg);
                    m.set_pose(id, c.pose);
                });
                self.mark_open = Some(self.mark_msg);
            }
        }
        let point = self.point.take_block();
        let plan_file = self.plan_file;
        let text = text + &crate::ai::attach::context_block(&files, &self.attach.req);
        let quick = self.quick;
        let cheap = self.profiles.iter().find(|x| x.id == self.quick_profile && x.id != p.id);
        let link = cheap.and_then(|x| connect::quick_link(&app.ed.model, x, self.once_host.as_deref()));
        if quick && cheap.is_some() && link.is_none() {
            self.log.push(Entry::Note("ai.quick.note_current"));
        }
        let scope = self.scope.clone();
        let families = crate::family_editor::ai_draft::open_texts(&app.ed);
        self.checks.ids.follow(app.ed.project_id());
        let ids_kept = self.checks.ids.kept();
        let r = with_session(|s| {
            s.as_mut().map(|u| {
                u.set_open_families(families);
                u.set_scope(scope);
                u.set_attachments(files, facts);
                u.set_point(point);
                u.set_quick(link, quick);
                u.set_plan_file(plan_file);
                u.set_limits(connect::turn_limits(&app.ed.model), connect::reach_of(&app.ed.model));
                u.set_ask_level(crate::ai::ask_level::resolve(self.ask_user, &app.ed.model));
                u.set_ids_kept(ids_kept);
                u.send_turn(&app.ed, text, view, mode)
            })
        });
        match r {
            Some(Err(AiError::Busy)) => self.again = true,
            Some(Err(e)) => {
                self.pending = None;
                self.error = Some(e);
            }
            Some(Ok(())) => {
                self.auto_from = Some(self.shown_rev);
                self.pending = None;
                self.quick = false;
                self.plan_file = None;
                self.starting = false;
                stream_status::push(
                    &mut self.stream,
                    stream_status::Ev::Start(web_time::Instant::now()),
                );
                // "Once" covers the turn just sent
                self.once_host = None;
            }
            None => {}
        }
    }

    fn submit(&mut self, app: &mut EditorApp, text: String, mode: Mode, quick: bool) {
        let text = text.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.plan_file = self.plan_next.take();
        self.error = None;
        self.cost_stop = None;
        self.limit = None;
        self.ran_command = false;
        self.plan_cut = false;
        self.plan_cut_ok = false;
        self.auto_runs = 0;
        self.recomputed = false;
        self.values.next_request();
        self.restored = false;
        self.log.push(Entry::User(text.clone()));
        self.trim_log();
        self.chat_dirty = true;
        self.journal = ddc_ai::TaskJournal::new(&text);
        self.first_frame.turn_started(first_frame::pose_of(&app.view.camera));
        self.last = Some((text.clone(), mode));
        self.pending = Some((text, mode));
        self.quick = quick;
        self.retry.reset();
        self.dispatch(app);
    }

    /// Starts a turn that picks up where a limit stopped the last one; the draft and the chat stay.
    fn continue_turn(&mut self, app: &mut EditorApp) {
        let mode = self.last.as_ref().map_or(Mode::Propose, |l| l.1);
        self.error = None;
        self.limit = None;
        self.log.push(Entry::Note("ai.limit.continued"));
        self.chat_dirty = true;
        self.last = Some((connect::CONTINUE_TEXT.to_string(), mode));
        self.pending = self.last.clone();
        self.dispatch(app);
    }

    /// Sends the last prompt again in its own mode.
    fn resend(&mut self, app: &mut EditorApp) {
        if let Some((text, mode)) = self.last.clone() {
            self.error = None;
            self.limit = None;
            self.pending = Some((text, mode));
            self.dispatch(app);
        }
    }

    /// Per frame: counts down a retryable failure and resends when the time is up.
    /// A turn that left a draft or an agent card is never resent.
    fn retry_step(&mut self, app: &mut EditorApp, ctx: &egui::Context, has_draft: bool) {
        let idle = self.pending.is_none() && !self.again && !with_session(|s| s.as_ref().is_some_and(|u| u.is_busy()));
        if idle
            && self.error.is_none()
            && self.auto_runs < MAX_AUTO_CONTINUES
            && self.limit.is_some_and(|w| matches!(w, "steps" | "tool_calls" | "tokens" | "wall"))
            && connect::policy_flag(&app.ed.model, connect::AUTO_CONTINUE_KEY, false)
        {
            self.auto_runs += 1;
            self.continue_turn(app);
        }
        if self.spent_pending > 0.0 {
            connect::add_spent(&app.ed.model, std::mem::take(&mut self.spent_pending));
        }
        let kind = self.error.as_ref().map(retry::auto_kind);
        let after = self.error.as_ref().and_then(|e| logic::error_detail(e).retry_after_s);
        let now = ctx.input(|i| i.time);
        if self.retry.step(kind, after, has_draft || self.ran_command, now) == retry::Step::Fire {
            self.resend(app);
        }
        if self.retry.remaining(now).is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    /// A level picked in the header goes where the shown one lives: the project's own while it
    /// has one, else the person's settings. `project` pins or unpins the shown level.
    fn set_ask_level(&mut self, app: &mut EditorApp, level: Option<crate::ai::ask_level::AskLevel>, project: Option<bool>) {
        use crate::ai::ask_level as al;
        let m = &app.ed.model;
        let own = al::of_project(m);
        let r = match (level, project) {
            (Some(l), _) if own.is_some() => al::set_project(m, Some(l)),
            (Some(l), _) => {
                self.ask_user = l;
                app.prefs.ai_ask_level = l;
                app.prefs.save();
                Ok(())
            }
            (None, Some(on)) => al::set_project(m, on.then(|| own.unwrap_or(self.ask_user))),
            (None, None) => Ok(()),
        };
        if let Err(e) = r {
            self.error = Some(AiError::Internal(format!("ask level: {e}", e = e.in_words())));
        }
    }

    /// The card's draft goes to disk once a turn left it (`draft_keep`): an exit, a crash or a
    /// stopped turn keeps it. The copy is taken here, the draft is written on it off this thread.
    fn keep_draft(&mut self, app: &EditorApp, f: &Facts) {
        use crate::ai::draft_keep as dk;
        use std::sync::mpsc::TryRecvError;
        if let Some(rx) = &self.kept_job {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(Err(e)) => eprintln!("assistant draft not kept: {}", ddc_ai::secret::scrub_known(&e)),
                _ => {}
            }
            self.kept_job = None;
        }
        let Some(project) = app.ed.model.db_path().map(std::path::PathBuf::from) else {
            return;
        };
        if let Some(rx) = &self.rescue_job {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {}
                Ok(Ok(true)) => {
                    self.kept = dk::find(&project);
                    self.rescue_job = None;
                }
                Ok(Err(e)) => {
                    eprintln!("assistant draft of a crashed session not given back: {}", ddc_ai::secret::scrub_known(&e));
                    self.rescue_job = None;
                }
                _ => self.rescue_job = None,
            }
        }
        match self.kept_end.take() {
            Some(true) => dk::drop_applied(&project),
            Some(false) => {
                let _ = dk::discard(&project);
            }
            None => {}
        }
        let Some(p) = f.plan.as_ref() else {
            return;
        };
        if f.busy || f.plan_rev == self.kept_rev || p.items.is_empty() || p.compiled.steps.is_empty() || cfg!(target_arch = "wasm32") {
            return;
        }
        self.kept_rev = f.plan_rev;
        if app.ed.model.plan_stale(p.compiled.base_head) {
            return;
        }
        // a draft of an earlier session is archived, not overwritten
        if self.kept.take().is_some() {
            let _ = dk::discard(&project);
        }
        let meta = dk::Meta {
            items: p.items.iter().filter(|i| i.checked).count(),
            elements: p.diff.len(),
            stopped: self.limit.or(self.cut_at).filter(|_| self.plan_cut).map(str::to_string),
            request: self.log.iter().rev().find_map(|e| match e {
                Entry::User(t) => Some(t.lines().next().unwrap_or_default().chars().take(200).collect()),
                _ => None,
            }).unwrap_or_default(),
            saved_ms: dk::now_ms(),
        };
        let base = crate::ai::options_keep::options_dir(&project).join("ai-draft.base.ddc");
        if let Some(d) = base.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Err(e) = app.ed.model.snapshot_to(&base) {
            eprintln!("assistant draft not kept: {e}");
            return;
        }
        let compiled = p.compiled.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.kept_job = Some(rx);
        let failed = tx.clone();
        let started = crate::jobs::spawn_guarded(
            "ai-keep-draft",
            move || {
                let r = dk::write(&project, &base, &compiled, &meta);
                let _ = std::fs::remove_file(&base);
                let _ = tx.send(r);
            },
            move |e| {
                let _ = failed.send(Err(e));
            },
        );
        if started.is_err() {
            self.kept_job = None;
        }
    }

    /// A turn the person sent left a new plan: it applies by itself where the ask level lets it.
    /// Under "Just do it" a plan a limit cut short applies too: what finished is valid on its
    /// own, the note says what stopped it; a blocked or gated plan stays on the card.
    fn auto_apply(&mut self, app: &mut EditorApp, from: u64, rev: u64) {
        let level = crate::ai::ask_level::resolve(self.ask_user, &app.ed.model);
        if !logic::auto_apply_turn(rev != from, self.plan_cut, self.error.is_some(), level) {
            return;
        }
        let ok = with_session(|s| s.as_ref().is_some_and(|u| crate::ai::ask_level::auto_apply_ok(u, &app.ed, level)));
        if ok {
            if let Some(what) = self.limit.filter(|_| self.plan_cut) {
                self.plan_cut_ok = true;
                self.log.push(Entry::Note(logic::cut_applied_key(what)));
                self.chat_dirty = true;
            }
            // applied before the words field can see the plan: the limit is done with all the same
            self.scope_had_plan = self.scope.is_some();
            self.apply_as(app, true);
        }
    }

    /// The person's Apply.
    fn apply(&mut self, app: &mut EditorApp) {
        self.apply_as(app, false);
    }

    /// An Apply, `alone` without the person's press: the write runs on a worker while the window shows its progress
    /// (`apply_job`), the rest when the model is back ([`applied`]).
    fn apply_as(&mut self, app: &mut EditorApp, alone: bool) {
        if crate::ai::apply_job::busy() {
            return;
        }
        self.applies_alone = alone;
        // a key or a command reaches here past the disabled button: the card says why
        if self.cut_holds() {
            self.open = true;
            return;
        }
        let rev = self.shown_rev;
        let rows = with_session(|s| s.as_ref().and_then(|u| u.plan().map(|p| p.scan.total)));
        // less than one part has no progress to show: done in this frame
        let from = self.apply_away_from.unwrap_or(crate::ai::exec::APPLY_PART);
        if rows.unwrap_or(0) >= from && cfg!(not(target_arch = "wasm32")) {
            return crate::ai::apply_job::request(rev);
        }
        self.apply_now(app, rev, false);
    }

    /// The Apply of card revision `rev`, its write on a worker if `away`.
    fn apply_now(&mut self, app: &mut EditorApp, rev: u64, away: bool) {
        let plan = with_session(|s| s.as_ref().and_then(|u| u.plan().cloned()));
        if crate::deliver::ui::holds_apply(app, plan.as_ref().and_then(|p| p.deliver).and(self.deliver)) {
            return;
        }
        let before_seq = app.ed.model.op_top().unwrap_or(0);
        let begun = with_session(|s| s.as_mut().map(|u| u.apply_rev_begin(&mut app.ed, rev)));
        let begun = match begun {
            Some(Ok(job)) if self.applies_alone => Some(job.alone(&app.ed.model)),
            b => b,
        };
        let job = match begun {
            Some(Ok(job)) => job,
            Some(Err(e)) => return self.applied_with(app, plan, before_seq, Some(Err(e))),
            None => return,
        };
        let levels = app.ed.model.level_elevations().unwrap_or_default();
        self.applying = Some((plan, before_seq, levels));
        if let Some((job, done, parts)) = crate::ai::apply_job::start(&mut app.ed, job, away) {
            self.finish_apply(app, job, done, parts);
        }
    }

    fn finish_apply(
        &mut self,
        app: &mut EditorApp,
        job: crate::ai::session::ApplyJob,
        done: Option<crate::ai::apply_verify::Written>,
        parts: Vec<crate::ai::exec::Part>,
    ) {
        let (plan, before_seq, levels) = self.applying.take().unwrap_or((None, 0, Default::default()));
        let cancelled = done.as_ref().is_some_and(crate::ai::apply_verify::Written::cancelled);
        let r = with_session(|s| s.as_mut().map(|u| u.apply_end(&mut app.ed, job, done, parts)));
        // stopped from the progress card: the card stays as it was, nothing to report as a failure
        if cancelled && matches!(r, Some(Err(_))) {
            let text = crate::tr("job.cancelled", &[]);
            app.ed.status = Some(text.clone());
            app.sh.toasts.push(Level::Info, text, None);
            return;
        }
        let applied = matches!(r, Some(Ok(_)));
        self.applied_with(app, plan, before_seq, r);
        if let Some(said) = app.ed.left_behind(&levels).filter(|_| applied) {
            app.sh.toasts.push(Level::Warning, said, None);
        }
    }

    fn applied_with(
        &mut self,
        app: &mut EditorApp,
        plan: Option<Arc<crate::ai::plan::PlanView>>,
        before_seq: i64,
        r: Option<Result<i64, AiError>>,
    ) {
        match r {
            Some(Ok(op_seq)) => {
                self.kept_end = Some(true);
                crate::family_editor::ai_draft::mark_loaded(&app.ed);
                point_marks::with(|k| {
                    if let Some(m) = k.latest_open() {
                        let row = app.ed.model.ai_option_head().unwrap_or((op_seq, 0));
                        k.applied(&app.ed, m, before_seq, row);
                    }
                });
                // the files of a delivery card follow the Apply, as the person ticked them
                let files = plan.as_ref().and_then(|p| p.deliver).and(self.deliver.take());
                self.deliver_seen = None;
                let target = crate::deliver::Target::default_for(&app.ed);
                let replace = *std::mem::take(&mut self.replace).at(&target);
                if let Some(o) = files.filter(crate::deliver::Outputs::any) {
                    crate::deliver::ui::after_apply(app, o, replace);
                }
                self.error = None;
                self.pinned.clear();
                self.cursor = None;
                self.expanded.clear();
                self.values.clear();
                let head = app.ed.model.ai_option_head().unwrap_or((0, 0));
                let touched = plan.as_deref().map(after_check::touched).unwrap_or_default();
                let receipt = plan.and_then(|p| {
                    let checked: Vec<u32> =
                        p.items.iter().filter(|i| i.checked).map(|i| i.id).collect();
                    let drafts: Vec<String> = p
                        .items
                        .iter()
                        .filter(|i| i.checked)
                        .filter_map(|i| match &i.op {
                            crate::ai::plan::PlanOp::DefineFamily { def } => {
                                def["name"].as_str().map(str::to_string)
                            }
                            _ => None,
                        })
                        .collect();
                    let ops = p.items.iter().filter(|i| i.checked).map(|i| &i.op);
                    let keep = crate::ai::fam_find::to_keep(
                        ops.filter_map(made_family).collect(),
                        crate::complib::user_dir().as_deref(),
                    );
                    let made = receipt::Receipt::summarize(op_seq, &p.diff, &checked)
                        .or_else(|| receipt::Receipt::of_families(op_seq, keep.len()));
                    made.map(|mut r| {
                        r.drafts = drafts;
                        r.keep = keep;
                        r.of_head(head)
                    })
                });
                let has_receipt = receipt.is_some();
                if receipt.as_ref().is_some_and(|r| crate::view3d::focus::built_services(&r.cats, &r.ids)) {
                    crate::view3d::focus::enter(&mut app.view, crate::view3d::focus::services());
                }
                if let Some(r) = &receipt {
                    crate::ai::applied_glow::start(&r.ids);
                }
                if connect::policy_flag(&app.ed.model, connect::PLAY_BUILD_KEY, false) {
                    if let Some(r) = &receipt {
                        receipt::play_build(&r.ids);
                    }
                }
                // pictures alone write no row: op_seq is then the earlier step, whose report and name stay
                let wrote = op_seq != before_seq;
                // a reused undo row (after an Undo) belongs to the newer Apply
                self.after.retain(|a| !wrote || a.op_seq != op_seq);
                if has_receipt {
                    self.after.extend(after_check::run(&app.ed.model, op_seq, touched));
                }
                self.log.push(match receipt {
                    Some(r) => Entry::Applied(r),
                    None => Entry::Note("ai.plan.applied"),
                });
                self.chat_dirty = true;
                // the not-refreshed failure is queued by the apply: fold it in before the toast
                self.drain();
                let (level, key) = logic::applied_toast(self.error.as_ref());
                let n = app.ed.undo_len().to_string();
                let text = crate::tr(key, &[("n", &n)]);
                if has_receipt {
                    let action = crate::tr("ai.receipt.undo", &[]);
                    app.sh.toasts.push_cmd(level, text, action, "ai.receipt_undo");
                } else {
                    app.sh.toasts.push(level, text, None);
                }
                if wrote {
                    name_applied_step(app, op_seq);
                }
            }
            Some(Err(e)) => {
                self.error = Some(e);
                // Ctrl+Alt+Enter works with the panel closed: the refusal must still be seen
                self.open = true;
            }
            None => {}
        }
    }

    /// The chat's files reach whatever session holds the slot (the bridge's inert one too) when
    /// they change, not only on send: an agent over MCP or `ddc` reads what the person attached.
    fn push_attachments(&mut self) {
        let sig = (with_session(|s| s.as_ref().map(|u| u.session_id().to_string())).unwrap_or_default(), self.attach.signature());
        if sig.0.is_empty() || sig == self.att_pushed {
            return;
        }
        let files = self.attach.files.clone();
        let facts = self.attach.req.confirmed_facts();
        with_session(|s| {
            if let Some(u) = s.as_mut() {
                u.set_attachments(files, facts);
            }
        });
        self.att_pushed = sig;
    }

    /// Files are read here, on this machine; nothing leaves before a turn and a tool ask for it.
    fn attach_paths(&mut self, app: &mut EditorApp, paths: Vec<std::path::PathBuf>) {
        for p in paths {
            let name = p.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let r = self.attach.add_path(&p);
            self.attach_result(app, &name, r);
        }
        self.focus_input = true;
    }

    fn attach_result(&mut self, app: &mut EditorApp, name: &str, r: Result<(), String>) {
        match r {
            Ok(()) => {
                let text = app.sh.cat.tf_iso("ai.att.added", &[("name", name)]);
                app.sh.toasts.push(Level::Info, text, None);
            }
            Err(e) => {
                let text = app.sh.cat.tf_iso("ai.att.failed", &[("name", name), ("why", e.as_str())]);
                app.sh.toasts.push(Level::Warning, text, None);
            }
        }
    }

    /// The picked file is read here, on the UI thread, and only the small image goes on.
    fn attach_reference(&mut self, app: &mut EditorApp) {
        let Some(path) = crate::file_pick::Dlg::new()
            .set_title(app.sh.cat.t("ai.ref.attach"))
            .add_filter("Image / PDF", &["png", "jpg", "jpeg", "pdf"])
            .pick_file_for("ui:ai-reference")
        else {
            return;
        };
        match crate::ai::reference::load(&path) {
            Ok(img) => {
                with_session(|s| {
                    if let Some(u) = s.as_mut() {
                        u.set_reference(vec![img]);
                    }
                });
                let text = app.sh.cat.t("ai.ref.attached");
                app.sh.toasts.push(Level::Info, text, None);
            }
            Err(e) => {
                let text = app.sh.cat.tf("ai.ref.failed", &[("why", e.as_str())]);
                app.sh.toasts.push(Level::Warning, text, None);
            }
        }
    }

    fn run(&mut self, app: &mut EditorApp, a: Action) {
        match a {
            Action::Send(text, mode) => self.submit(app, text, mode, false),
            Action::QuickFamily(text) => self.submit(app, text, Mode::Propose, true),
            Action::SetQuickProfile(id) => {
                self.quick_profile = id.clone();
                app.prefs.ai_quick_profile = id;
                app.prefs.save();
            }
            Action::Retry => {
                self.retry.reset();
                self.resend(app);
            }
            Action::RetryNow => {
                self.retry.retry_now();
                self.resend(app);
            }
            Action::RetryCancel => self.retry.cancel(),
            Action::Shorten => {
                if let Some((text, _)) = self.last.take() {
                    self.input = text;
                    self.focus_input = true;
                }
                self.use_selection = false;
                self.error = None;
                self.limit = None;
                self.retry.reset();
            }
            Action::ContinueTurn { raise } => {
                if raise {
                    if let Some(w) = self.limit {
                        connect::raise_limit(&app.ed.model, w);
                    }
                }
                self.continue_turn(app);
            }
            Action::RaiseCostCap => {
                if let Some(stop) = self.cost_stop.take() {
                    crate::ai::cost_guard::raise(&app.ed.model, &stop);
                    self.resend(app);
                }
            }
            Action::SetCostCap(v) => {
                crate::ai::cost_guard::set_cap(&app.ed.model, v);
                let (l, r) = (connect::turn_limits(&app.ed.model), connect::reach_of(&app.ed.model));
                with_session(|s| {
                    if let Some(u) = s.as_mut() {
                        u.set_limits(l, r);
                    }
                });
                // a card waiting on this limit: the turn goes out if it fits now
                if self.cost_stop.is_some() && crate::ai::cost_guard::check_turn(&app.ed.model, self.spent_pending).is_none() {
                    self.cost_stop = None;
                    self.resend(app);
                }
            }
            Action::AutoContinue(on) => {
                let _ = app.ed.model.set_ai_policy(connect::AUTO_CONTINUE_KEY, if on { "1" } else { "0" });
            }
            Action::Precise(on) => crate::value_src_ui::set_precise(&mut app.ed, on),
            Action::SetReach(r) => {
                if app.ed.set_reach(r).is_ok() {
                    // the next project without a choice of its own starts from this one
                    ddc_ai::limits::set_default_reach(r);
                    app.prefs.ai_reach = r.key().to_string();
                    app.prefs.save();
                    self.remember_reach(r);
                    let (l, r) = (connect::turn_limits(&app.ed.model), connect::reach_of(&app.ed.model));
                    with_session(|s| {
                        if let Some(u) = s.as_mut() {
                            u.set_limits(l, r);
                        }
                    });
                }
            }
            Action::Apply => self.apply(app),
            Action::ApplyAsIs => {
                self.plan_cut_ok = true;
                self.apply(app);
            }
            Action::AttachReference => self.attach_reference(app),
            Action::AttachFiles => {
                let picked = crate::file_pick::Dlg::new()
                    .set_title(app.sh.cat.t("ai.att.attach"))
                    .add_filter("PDF, DWG, DXF, IFC, XLSX, CSV, DOCX, TXT, PNG, JPEG", ddc_io::attach::EXTENSIONS)
                    .pick_files_for("ui:ai-files");
                if let Some(paths) = picked {
                    self.attach_paths(app, paths);
                }
            }
            Action::AttachPaths(paths) => self.attach_paths(app, paths),
            Action::AttachClipboardImage => {
                if let Some((w, h, rgba)) = attach_ui::clipboard_image() {
                    let id = self.attach.next_id();
                    let name = format!("image-{id}.png");
                    let r = crate::ai::attach::from_rgba(&name, w, h, rgba, id).and_then(|d| self.attach.add(d));
                    self.attach_result(app, &name, r);
                }
            }
            Action::AttachRemove(id) => self.attach.remove(id),
            Action::AttachShare(id) => self.attach.toggle_share(id),
            Action::AttachPreview(id) => self.attach.preview = id,
            Action::AttachReadPlan(id) => {
                if let Some(name) = self.attach.get(id).map(|a| a.name.clone()) {
                    self.attach.preview = None;
                    self.tab = 0;
                    self.plan_next = Some(id);
                    let cat = ddc_ui::Catalog::new(ddc_ui::i18n::current());
                    self.submit(app, cat.tf("ai.att.plan_ask", &[("name", &name)]), Mode::Propose, false);
                }
            }
            Action::ReqConfirm => self.attach.req.confirmed = true,
            Action::AttachImport(id) => {
                if let Some(path) = self.attach.get(id).and_then(|a| attach_ui::to_import(a).map(std::path::Path::to_path_buf)) {
                    let _ = crate::open::request(app, vec![path], crate::open::decide::Door::Import);
                }
            }
            Action::AttachUnderlay(id) => {
                if let Some(path) = self.attach.get(id).and_then(|a| a.path.clone()) {
                    let level = crate::shell::drawing_win::LevelPick::Existing(app.ed.level);
                    let ratio = super::plan_read::button_ratio(self.attach.get(id).and_then(|a| a.ex.scale.as_ref()));
                    crate::open::build::start_underlay(app, vec![(path, level)], None, ratio, 0);
                }
            }
            Action::Review => {
                let rev = Some(self.shown_rev);
                if let Some(n) = with_session(|s| s.as_mut().and_then(|u| u.review(rev))) {
                    self.log.push(Entry::Redraft(n));
                }
            }
            Action::Reject => {
                with_session(|s| {
                    if let Some(u) = s.as_mut() {
                        u.reject();
                    }
                });
                self.pinned.clear();
                self.cursor = None;
                self.expanded.clear();
                self.values.clear();
                self.deliver = None;
                self.deliver_seen = None;
                self.replace = Default::default();
                self.error = None;
                self.log.push(Entry::Note("ai.plan.rejected"));
                self.chat_dirty = true;
                self.kept_end = Some(false);
            }
            Action::KeptApply => {
                if let Some((path, _)) = &self.kept {
                    crate::collab::offer(crate::collab::MergeOffer {
                        model: app.ed.model.db_path(),
                        path: path.clone(),
                        ..Default::default()
                    });
                    self.log.push(Entry::Note("ai.kept.merge_opened"));
                    self.chat_dirty = true;
                }
            }
            Action::KeptDiscard => {
                if let Some(p) = app.ed.model.db_path() {
                    match crate::ai::draft_keep::discard(std::path::Path::new(&p)) {
                        Ok(_) => {
                            self.kept = None;
                            self.log.push(Entry::Note("ai.kept.discarded"));
                        }
                        Err(e) => self.error = Some(AiError::Internal(e)),
                    }
                    self.chat_dirty = true;
                }
            }
            Action::Cancel => {
                with_session(|s| {
                    if let Some(u) = s.as_ref() {
                        u.cancel();
                    }
                });
                self.pending = None;
                // the row ends now; the worker's own end arrives later and changes nothing
                if stream_status::stream_status(&self.stream, web_time::Instant::now()).live() {
                    stream_status::push(
                        &mut self.stream,
                        stream_status::Ev::Cancel(web_time::Instant::now()),
                    );
                }
            }
            Action::SetChecked(list) => with_session(|s| {
                if let Some(u) = s.as_mut() {
                    u.set_checked(list);
                }
            }),
            Action::EditFamily(id) => {
                let text = with_session(|s| {
                    let p = s.as_ref()?.plan()?;
                    p.items.iter().find(|i| i.id == id).and_then(|i| match &i.op {
                        crate::ai::plan::PlanOp::PlaceFamily(f) => Some((f.name.clone(), f.def.clone())),
                        _ => None,
                    })
                });
                if let Some((name, def)) = text {
                    self.family_drafts.retain(|d| d.0 != name);
                    self.family_drafts.push((name, def, None, (0, 0)));
                    with_session(|s| {
                        if let Some(u) = s.as_mut() {
                            u.set_checked(vec![(id, false)]);
                        }
                    });
                }
            }
            Action::SetVariant(id) => with_session(|s| {
                if let Some(u) = s.as_mut() {
                    u.set_variant(id);
                }
            }),
            Action::AllowLarge(on) => with_session(|s| {
                if let Some(u) = s.as_mut() {
                    u.allow_large(on);
                }
            }),
            Action::SetValue { item, field, value } => with_session(|s| {
                if let Some(u) = s.as_mut() {
                    u.set_value(item, field, value);
                }
            }),
            Action::LayAgain(id) => with_session(|s| {
                if let Some(u) = s.as_mut() {
                    u.lay_again(id);
                }
            }),
            Action::Zoom(keys) => {
                let plan = with_session(|s| s.as_ref().and_then(|u| u.plan().cloned()));
                if let Some((b, level)) = plan.and_then(|p| preview::focus_of(&p.preview, &keys)) {
                    zoom(app, &b, level);
                }
                self.pinned = keys;
            }
            Action::FrameSelection => crate::open::summary::frame_selection(app),
            Action::ZoomAll => {
                let plan = with_session(|s| s.as_ref().and_then(|u| u.plan().cloned()));
                if let Some(b) = plan.and_then(|p| p.preview.bounds) {
                    zoom(app, &b, None);
                }
                self.show_all = !self.show_all;
            }
            Action::SelectEl(key) => {
                // a finding the answer names is selected and brought into view
                if let Some(sel) = md::pill_sel(&key) {
                    app.ed.selection = vec![sel];
                    crate::open::summary::frame_selection(app);
                }
            }
            Action::ShowApplied(ids) => {
                if receipt::show(app, &ids) {
                    self.pinned = ids;
                }
            }
            Action::PlayBuild(ids) => {
                if receipt::play_build(&ids) {
                    self.pinned = ids;
                }
            }
            Action::UndoApplied(seq) => {
                if receipt::undo(app, &mut self.log, seq) {
                    audit(app, "undo", "receipt");
                    self.chat_dirty = true;
                    let text = crate::tr("ai.receipt.toast_undone", &[]);
                    app.sh.toasts.push(Level::Info, text, None);
                }
            }
            Action::RollbackApplied(seq) => {
                let (level, text) = match receipt::rollback_or_pins(app, &mut self.log, seq) {
                    Ok(Some(n)) => {
                        audit(app, "rollback", "receipt");
                        self.chat_dirty = true;
                        (Level::Info, crate::tr("ai.receipt.toast_rolled", &[("n", &n.to_string())]))
                    }
                    Ok(None) => (Level::Warning, crate::tr("ai.receipt.rollback_failed", &[])),
                    Err(pins) => {
                        let name = |(t, id): &ElKey| {
                            format!("{} #{id}", ctx_chips::cat_name(&app.sh.cat, t))
                        };
                        let names: Vec<String> = pins.iter().map(name).collect();
                        (Level::Warning, format!("{} ({})", crate::tr("clip.pinned", &[]), names.join(", ")))
                    }
                };
                app.sh.toasts.push(level, text, None);
            }
            Action::PromoteFamilies(seq) => {
                let names = self.log.iter().rev().find_map(|e| match e {
                    Entry::Applied(r) if r.op_seq == seq && !r.undone => Some(r.drafts.clone()),
                    _ => None,
                });
                let (mut left, mut made) = (vec![], vec![]);
                for name in names.unwrap_or_default() {
                    if crate::ai::geo_tools::promote_family(&mut app.ed, &name).is_err() {
                        left.push(name);
                    } else {
                        made.push(name);
                    }
                }
                let made = crate::ai::fam_find::to_keep(made, crate::complib::user_dir().as_deref());
                let ok = left.is_empty();
                if let Some(r) = self.log.iter_mut().rev().find_map(|e| match e {
                    Entry::Applied(r) if r.op_seq == seq => Some(r),
                    _ => None,
                }) {
                    r.drafts = left;
                    r.keep.extend(made);
                }
                self.chat_dirty = true;
                let (level, key) = if ok {
                    (Level::Info, "ai.receipt.promoted")
                } else {
                    (Level::Warning, "ai.receipt.promote_failed")
                };
                app.sh.toasts.push(level, crate::tr(key, &[]), None);
            }
            Action::KeepFamilies(seq) => {
                let mut why = None;
                if let Some(r) = self.log.iter_mut().rev().find_map(|e| match e {
                    Entry::Applied(r) if r.op_seq == seq && !r.undone => Some(r),
                    _ => None,
                }) {
                    r.keep.retain(|name| match keep_family(&app.ed.model, name) {
                        Ok(()) => false,
                        Err(e) => {
                            why = Some(e);
                            true
                        }
                    });
                }
                self.chat_dirty = true;
                let (level, text) = match why {
                    None => (Level::Info, crate::tr("ai.receipt.kept", &[])),
                    Some(e) => (Level::Warning, crate::tr("ai.receipt.keep_failed", &[("why", e.as_str())])),
                };
                app.sh.toasts.push(level, text, None);
            }
            Action::ConsentProject { snapshots } => {
                if let Some(host) = self.consent.take() {
                    let m = &app.ed.model;
                    let saved = m
                        .set_ai_policy(&logic::consent_policy(&host), "1")
                        .and_then(|()| {
                            m.set_ai_policy("egress.snapshots", if snapshots { "1" } else { "0" })
                        });
                    match saved {
                        Ok(()) => {
                            audit(app, "consent", &host);
                            if let Some((key, _)) = self.active().and_then(connect::picture_key) {
                                self.set_pictures(app, key, snapshots);
                            }
                            self.dispatch(app);
                        }
                        Err(e) => self.error = Some(AiError::Internal(e.in_words())),
                    }
                }
            }
            Action::GrantConsent => {
                let host = self
                    .active()
                    .filter(|p| !connect::is_local(p))
                    .and_then(|p| ddc_ai::consent_key(&p.base_url).ok());
                if let Some(host) = host {
                    if app.ed.model.set_ai_policy(&logic::consent_policy(&host), "1").is_ok() {
                        audit(app, "consent", &host);
                        if self.consent.as_deref() == Some(host.as_str()) {
                            self.consent = None;
                            self.dispatch(app);
                        }
                    }
                }
            }
            Action::ConsentOnce { snapshots } => {
                if let Some(host) = self.consent.take() {
                    audit(app, "consent_once", &host);
                    self.once_host = Some(host);
                    self.once_pictures = self.active().and_then(connect::picture_key).map(|(k, _)| (k, snapshots));
                    self.sync_pictures(app);
                    self.dispatch(app);
                }
            }
            Action::Pictures { key, allow } => self.set_pictures(app, key, allow),
            Action::ConsentNo => {
                self.consent = None;
                self.local_wait = false;
                if let Some((text, _)) = self.pending.take() {
                    if matches!(self.log.last(), Some(Entry::User(t)) if *t == text) {
                        self.log.pop();
                    }
                    self.input = text;
                    self.focus_input = true;
                }
            }
            Action::SetProfile(i) => {
                if i != self.profile && i < self.profiles.len() {
                    self.profile = i;
                    self.end_session();
                    self.consent = None;
                    self.local_wait = false;
                    self.once_host = None;
                    // the answer for one provider is not the answer for the next
                    self.once_pictures = None;
                    self.sync_pictures(app);
                    app.prefs.ai_profile = self.profiles[i].id.clone();
                    app.prefs.save();
                }
            }
            Action::OpenSettings => self.settings_open = true,
            Action::AskLevel(l) => self.set_ask_level(app, Some(l), None),
            Action::AskProject(on) => self.set_ask_level(app, None, Some(on)),
            // handled by `act` before the panel state is borrowed
            Action::Offline(_) => {}
            Action::OpenSent => self.sent_open = true,
            Action::ToggleJournal => self.journal_open = !self.journal_open,
            Action::ExportJournal => {
                if let Err(e) = consent::export_journal(app, &self.journal, &action_log::collect(&self.log, &self.journal, &self.after)) {
                    self.error = Some(AiError::Internal(e));
                }
            }
            Action::ExportTurns => {
                if let Err(e) = cost_view::export_turns(app) {
                    self.error = Some(AiError::Internal(e));
                }
            }
            Action::Export(i) => {
                if let Some(Entry::Export {
                    cat,
                    filter,
                    columns,
                    group,
                    opts,
                    saved,
                }) = self.log.get_mut(i)
                {
                    match consent::export_offer(
                        app,
                        cat,
                        filter.as_deref(),
                        columns,
                        group.as_deref(),
                        opts,
                    ) {
                        Ok(true) => *saved = true,
                        Ok(false) => {}
                        Err(e) => self.error = Some(AiError::Internal(e)),
                    }
                }
            }
            Action::ExportFamily(i) => {
                if let Some(Entry::FamilyExport { name, ty, ext, path, saved }) = self.log.get_mut(i) {
                    match consent::family_export(app, name, ty.as_deref(), ext, path.as_deref()) {
                        Ok(true) => *saved = true,
                        Ok(false) => {}
                        Err(e) => self.error = Some(AiError::Internal(e)),
                    }
                }
            }
            Action::SaveProject(i) => {
                if let Some(Entry::SaveProject { saved, .. }) = self.log.get_mut(i) {
                    *saved = true;
                    app.run("file.save");
                }
            }
            Action::ExportDwg(i) => {
                if let Some(Entry::DwgExport { numbers, path, saved, .. }) = self.log.get_mut(i) {
                    match consent::dwg_offer(app, numbers, path.as_deref()) {
                        Ok(()) => *saved = true,
                        Err(e) => self.error = Some(AiError::Internal(e)),
                    }
                }
            }
            Action::ExportDocs(i) => {
                if let Some(Entry::DocsExport(card)) = self.log.get_mut(i) {
                    card.press(app, None);
                }
            }
            Action::OpenSchedule(i) => {
                // the same path as the table's "save as schedule": a view in the browser
                if let Some(Entry::Schedule { made, .. }) = self.log.get(i) {
                    let (p, title) = (made.preset.clone(), made.title.clone());
                    app.open_preset_view(&p, &title);
                }
            }
            Action::ExportSchedule(i) => {
                if let Some(Entry::Schedule { made, saved }) = self.log.get_mut(i) {
                    match consent::export_preset(app, &made.preset, &made.title, None, false) {
                        Ok(true) => *saved = true,
                        Ok(false) => {}
                        Err(e) => self.error = Some(AiError::Internal(e)),
                    }
                }
            }
            Action::SaveRule(i) => {
                if let Some(Entry::Rule { def, saved, .. }) = self.log.get_mut(i) {
                    let rule = def.clone();
                    let save = crate::editor::OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| {
                        m.save_rule(&rule)
                    }));
                    match app.ed.run_op(save) {
                        Ok(()) => *saved = true,
                        Err(e) => self.error = Some(AiError::Internal(e.in_words())),
                    }
                }
            }
            Action::SaveClashes(i) => {
                if let Some(Entry::Clashes { draft, saved }) = self.log.get_mut(i) {
                    let d = draft.clone();
                    let person = crate::issues_ui::author();
                    let n = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
                    let seen = n.clone();
                    let f = crate::editor::OpFn(std::sync::Arc::new(move |m: &mut ddc_model::Model| {
                        seen.store(d.save(m, &person)?, Ordering::Relaxed);
                        Ok(())
                    }));
                    match app.ed.run_op(f) {
                        Ok(()) => *saved = Some(n.load(Ordering::Relaxed)),
                        Err(e) => self.error = Some(AiError::Internal(e.in_words())),
                    }
                }
            }
            Action::NewIssue(d) => crate::issues_ui::start_draft(app, *d),
            Action::SaveIssue(i) => {
                if let Some(Entry::Issue { topic, saved }) = self.log.get_mut(i) {
                    match crate::issues_ui::save_draft(app, topic) {
                        Ok(id) => *saved = Some(id),
                        Err(e) => self.error = Some(AiError::Internal(e)),
                    }
                }
            }
            Action::RestartSession => {
                self.end_session();
                self.sync_pictures(app);
            }
            Action::Access(k, on) => {
                let m = &app.ed.model;
                // from the file, not from the drawn copy
                let saved = crate::ai::access::Access::of(m).and_then(|a| a.with(k, on).save(m));
                if let Err(e) = saved {
                    self.error = Some(AiError::Internal(e.in_words()));
                }
                with_session(|s| s.as_mut().map(|u| u.recheck_drafts()));
            }
            Action::ProfilesSaved(list, sel) => {
                self.profiles = list;
                self.profile = sel.min(self.profiles.len().saturating_sub(1));
                self.end_session();
                self.consent = None;
                self.local_wait = false;
                self.once_host = None;
                self.once_pictures = None;
                self.sync_pictures(app);
                app.prefs.ai_profile = self.active().map(|p| p.id.clone()).unwrap_or_default();
                app.prefs.save();
                if self.pending.is_some() {
                    self.dispatch(app);
                }
            }
            Action::ClosePanel if self.card.floating() => {
                let n = self.log.len();
                self.card.apply(card::Cmd::Collapse, n);
            }
            Action::ClosePanel => self.set_open(app, false),
            Action::Fold => {
                crate::shell::panel_fold::toggle(app, "ai_chat");
            }
            Action::Card(c) => {
                let n = self.log.len();
                self.card.apply(c, n);
            }
            Action::Leave(to) => {
                let f = Facts::read();
                let draft = f.plan.is_some_and(|p| !p.items.is_empty())
                    || !f.proposals.is_empty()
                    || !f.agents.is_empty();
                if f.busy || self.starting || draft || self.pending.is_some() {
                    self.leaving = Some(to);
                } else {
                    self.leave(to);
                }
            }
            Action::LeaveAnswer(yes) => {
                if let Some(to) = self.leaving.take().filter(|_| yes) {
                    self.leave(to);
                }
            }
            Action::OpenPanel => {
                self.tab = 0;
                self.set_open(app, true);
            }
            Action::AskFix(text) => {
                self.tab = 0;
                self.submit(app, text, Mode::Propose, false);
            }
            Action::AskExplain(text) => {
                self.tab = 0;
                self.submit(app, text, Mode::ReadOnly, false);
            }
            Action::Command(id) => {
                app.run(id);
            }
            Action::Preview(p, sheet) => {
                self.modes.to_preview(p, sheet);
                self.modes.rebase(modes::base_of(app));
            }
            Action::EditRequest => {
                if let Some((text, _)) = self.last.clone() {
                    self.input = text;
                    self.focus_input = true;
                }
            }
            Action::CheckInReview => {
                self.modes.enter(modes::AiMode::Review, modes::base_of(app));
                self.checks.run_on(&app.ed);
                self.checks.norms.run(&app.ed.model);
            }
            Action::McpConfirm(on) => set_mcp_policy(app, on),
            Action::McpRevoke => h_revoke(app),
            Action::UndoAudit(seq) => {
                if undo_audit(app, &mut self.audit, seq) {
                    self.audit_ui.confirm = audit_ui::ask(app, seq);
                }
            }
            Action::RevertAudit(seq) => {
                if self.audit_ui.take_confirmed(seq) {
                    revert_audit(app, &mut self.audit, seq);
                }
            }
            Action::AskRevert(seq) => self.audit_ui.confirm = audit_ui::ask(app, seq),
            Action::CancelRevert => self.audit_ui.confirm = None,
            Action::ShowAudit(seq) => {
                audit_ui::show(app, seq);
            }
            Action::McpServer => crate::ai::mcp_bridge::open_settings(),
            Action::FirstHouse => crate::help::first_house(),
            Action::SetDepth(s) => {
                if let Err(e) = crate::depth_ui::apply(&mut app.ed, s) {
                    app.ed.status = Some(crate::said(&e));
                }
                self.depth = None;
            }
            Action::DepthHeat(on) => crate::depth_ui::set_heat(app, on),
            Action::SetPropose(on) => self.propose = on,
            Action::Result(d) => result_tabs::act(&mut self.result, app, d),
            Action::Center(at) => app.plan.center = v2(at[0], at[1]),
            Action::ApplyOption(id) => match crate::ai::option_exec::apply(app, id) {
                Ok(a) => {
                    let level = if a.warn { Level::Warning } else { Level::Success };
                    app.sh.toasts.push(level, a.text, None);
                }
                Err(text) => app.sh.toasts.push(Level::Warning, text, None),
            },
            Action::ApplyProposal(id) => {
                let r = with_session(|s| s.as_mut().map(|u| u.apply_proposal(id)));
                if let Some(Err(e)) = r {
                    self.error = Some(e);
                }
            }
            Action::RejectProposal(id) => {
                // the note comes with the worker's answer
                with_session(|s| {
                    if let Some(u) = s.as_mut() {
                        u.reject_proposal(id);
                    }
                });
                self.chat_dirty = true;
            }
            Action::ShowDraft(keys) => {
                receipt::show(app, &keys);
            }
            Action::FoundView(cmd) => self.view(app, &cmd),
            Action::ApplyAgentDraft { actor, rev, files } => {
                if crate::deliver::ui::holds_apply(app, files.map(|f| f.0)) {
                    return;
                }
                let touched = with_session(|s| {
                    s.as_ref().and_then(|u| u.agent_draft(&actor)).map(|d| after_check::touched(&d.plan))
                })
                .unwrap_or_default();
                let ed = &mut app.ed;
                let before_seq = ed.model.op_top().unwrap_or(0);
                let r = with_session(|s| s.as_mut().map(|u| u.apply_agent_draft(ed, &actor, rev)));
                match r {
                    Some(Ok(op_seq)) => {
                        // no new row (pictures alone): the earlier step's report stays
                        if op_seq != before_seq {
                            self.after.retain(|a| a.op_seq != op_seq);
                            self.after.extend(after_check::run(&app.ed.model, op_seq, touched));
                        }
                        self.chat_dirty = true;
                        let text = app.sh.cat.t("agent_draft.applied");
                        app.sh.toasts.push(Level::Success, text, None);
                        if let Some((o, replace)) = files.filter(|f| f.0.any()) {
                            crate::deliver::ui::after_apply(app, o, replace);
                        }
                    }
                    Some(Err(e)) => self.error = Some(e),
                    None => {}
                }
            }
            Action::DiscardAgentDraft(actor) => {
                with_session(|s| {
                    if let Some(u) = s.as_mut() {
                        u.discard_agent_draft(&actor);
                    }
                });
                let text = app.sh.cat.t("agent_draft.discarded");
                app.sh.toasts.push(Level::Info, text, None);
            }
            Action::RecheckAgentDraft(actor) => {
                let ed = &app.ed;
                with_session(|s| {
                    if let Some(u) = s.as_mut() {
                        u.recheck_agent_draft(ed, &actor);
                    }
                });
            }
            Action::SetAgentChecked { actor, list } => {
                with_session(|s| {
                    if let Some(u) = s.as_mut() {
                        u.set_agent_checked(&actor, list);
                    }
                });
            }
            Action::Req(d) => requirements::act(self, app, d),
            Action::Norms(d) => norms::act(self, app, d),
            Action::Ids(d) => ids::act(self, app, d),
            Action::DiscardOption(id) => match self.cmp.cache.discard(&app.ed.model, id, option_dir(app).as_deref()) {
                Ok(()) => {
                    let text = app.sh.cat.t("ai.cmp.discarded");
                    app.sh.toasts.push(Level::Info, text, None);
                }
                Err(e) => app.sh.toasts.push(Level::Warning, e, None),
            },
        }
    }

    /// A view command from a tool or a result card; shown elements stay lit until the next.
    fn view(&mut self, app: &mut EditorApp, cmd: &crate::ai::view_tools::ViewCmd) {
        let lit = crate::ai::view_state::apply(app, cmd);
        let reset = matches!(cmd, crate::ai::view_tools::ViewCmd::Reset);
        if reset || !lit.is_empty() {
            self.pinned = lit;
        }
    }

    /// The quick panel is on screen: open, and no AI tab draws the same conversation.
    pub fn docked(&self) -> bool {
        self.open && self.modes.cur.is_none()
    }

    /// The quick panel is the pinned side panel (not the floating card).
    pub fn side_docked(&self) -> bool {
        self.docked() && self.card.pinned()
    }

    /// The assistant floats over the views, as a card or folded to its button.
    pub fn floating(&self) -> bool {
        self.docked() && self.card.floating()
    }

    /// The conversation is on screen, in the quick panel or an AI tab.
    pub fn visible(&self) -> bool {
        self.open || self.modes.cur.is_some()
    }

    /// Card revision `rev` is on screen: an AI tab draws it later in the frame than the panel.
    fn card_shown(&self, rev: u64) -> bool {
        self.card_rev.contains(&Some(rev))
    }

    /// Ends this talk and keeps it; `Previous` goes round through the kept ones.
    fn leave(&mut self, to: Leave) {
        let next = match to {
            Leave::New => vec![],
            Leave::Previous => match self.past.pop() {
                Some(t) => t,
                None => return,
            },
        };
        self.close_steps(None);
        self.end_session();
        let mut old = std::mem::replace(&mut self.log, next);
        for e in &mut old {
            // the next session numbers its steps from 1 again
            if let Entry::Tool(s) = e {
                s.seq = 0;
            }
        }
        if !old.is_empty() {
            match to {
                Leave::New => self.past.push(old),
                Leave::Previous => self.past.insert(0, old),
            }
            let over = self.past.len().saturating_sub(PAST_KEPT);
            self.past.drain(..over);
        }
        self.chat_dirty = true;
        self.sent.clear();
        self.error = None;
        self.limit = None;
        self.pending = None;
        self.last = None;
        self.retry.reset();
        self.consent = None;
        self.asks = Default::default();
    }

    fn set_open(&mut self, app: &mut EditorApp, on: bool) {
        self.open = on;
        // views too narrow for the card fold it by themselves: asked for, it opens
        let folded = self.card.prefs.mode == card::Mode::Collapsed || (self.card.floating() && self.card.folded_now);
        if on && folded {
            let n = self.log.len();
            self.card.apply(card::Cmd::Expand, n);
        }
        self.checks_alone &= on;
        if app.prefs.ai_panel_open != on {
            app.prefs.ai_panel_open = on;
            app.prefs.save();
        }
    }
}

/// Folder of the branch copies a Discard archives from: the session store's folder for an
/// unsaved project, `<project>.options` for a saved one.
fn option_dir(app: &EditorApp) -> Option<std::path::PathBuf> {
    let session = crate::ai::options_keep::live_session_dir();
    match crate::ai::options_keep::ui_store(&app.ed.model, session.as_deref()) {
        Some((dir, _)) => Some(dir),
        None => app
            .ed
            .model
            .db_path()
            .map(|p| crate::ai::options_keep::options_dir(std::path::Path::new(&p))),
    }
}

fn set_mcp_policy(app: &mut EditorApp, confirm: bool) {
    let policy = if confirm {
        ddc_ai::mcp::McpPolicy::Confirm
    } else {
        ddc_ai::mcp::McpPolicy::AutoApply
    };
    super::mcp_bridge::set_policy_now(app, policy);
}

/// Plan and 3D both go to the element; the person's selection is left alone.
fn zoom(app: &mut EditorApp, b: &Aabb, level: Option<i64>) {
    if let Some(l) = level {
        if l != app.ed.level {
            app.ed.set_level(l);
        }
    }
    let (w, h) = (f64::from(b.max.x - b.min.x), f64::from(b.max.y - b.min.y));
    let span = (w.max(h) * 1.2).max(1.0);
    app.plan.center = v2(f64::from(b.min.x) + w / 2.0, f64::from(b.min.y) + h / 2.0);
    app.plan.scale = (320.0 / span).clamp(20.0, 2000.0);
    let pane = crate::ai::session::view_rect();
    if let Some(p) = pane {
        app.plan.shift_into(p, card::free_part(p));
    }
    let rel = app.ed.scene_origin().box_to_scene(b);
    card::fit_camera(&mut app.view.camera, &rel, 1.6, pane);
}

/// One toast for an Apply: the status line that said the same is dropped, and the undo step
/// reads "AI: <title of the batch>" in Undo and in the toast.
fn name_applied_step(app: &mut EditorApp, op_seq: i64) {
    let said = crate::tr("undo.ai_applied", &[]);
    if app.ed.status.as_deref() == Some(said.as_str()) {
        app.ed.status = None;
        app.ed.status_sev = None;
        app.ed.undo_offer = None;
    }
    let Some(batch) = app.ed.model.ai_batches().unwrap_or_default().into_iter().find(|b| b.op_seq == op_seq) else {
        return;
    };
    let name = if batch.title.is_empty() {
        crate::tr("ai.hist.untitled", &[])
    } else {
        crate::tr("undo.ai_step", &[("title", &batch.title)])
    };
    app.ed.name_top_step(name);
}

/// Toast for the end of an agent proposal's Apply: success, stale hint, or the reason. No journal
/// seq: the person sees words, not an internal row number. `undo_n` only for the not-refreshed case.
fn proposal_toast(
    cat: &ddc_ui::i18n::Catalog,
    r: &Result<i64, AiError>,
    undo_n: usize,
) -> (Level, String) {
    match r {
        Ok(_) => (Level::Success, cat.t("ai.proposal.toast.applied")),
        Err(e @ AiError::AppliedNotRefreshed(_)) => {
            let (level, key) = logic::applied_toast(Some(e));
            (level, cat.tf(key, &[("n", &undo_n.to_string())]))
        }
        Err(AiError::Stale) => (Level::Warning, cat.t("ai.proposal.toast.stale")),
        Err(e) => {
            let reason = logic::err_detail(e).unwrap_or_else(|| e.to_string());
            (
                Level::Warning,
                cat.tf("ai.proposal.toast.refused", &[("reason", &reason)]),
            )
        }
    }
}

thread_local! {
    static SHOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The assistant panel was on screen in the last drawn frame (canvas cards step aside for it).
pub fn panel_shown() -> bool {
    SHOWN.with(|v| v.get())
}

/// The AI is at work.
pub(crate) fn agent_busy() -> bool {
    with_session(|s| s.as_ref().is_some_and(|u| u.is_busy()))
}

/// The question about pictures as this frame draws it; messages keep off it.
pub fn picture_question(ctx: &egui::Context) -> Option<egui::Rect> {
    consent::picture_window_rect(ctx)
}

/// The window of that question.
pub fn picture_window_id() -> egui::Id {
    consent::window_id()
}

/// Errors and warnings without room beside that question go before it.
pub fn errors_before_question(ctx: &egui::Context, q: &ddc_ui::notify::Toasts, no_room: bool) {
    consent::errors_first(ctx, q, no_room);
}

/// Before the central area: the panel takes its width from it.
pub fn show(app: &mut EditorApp, ctx: &egui::Context) {
    let mut st = take_panel();
    st.init(app);
    if app.prefs.ai_panel_open != st.seen_open {
        st.seen_open = app.prefs.ai_panel_open;
        st.open = st.seen_open;
    }
    let side = st.side_docked();
    dock_fold::sync(&mut st.fold, &mut app.prefs, ctx.screen_rect().width(), side);
    st.watch_project(app);
    st.checks.ids.follow(app.ed.project_id());
    st.follow_display_units(app);
    st.drain();
    st.picture_frame(app);
    result_tabs::sync(&mut st.result, &st.log, app, ctx);
    point_marks::with(|k| k.sync(&app.ed));
    if point_marks::take_focus() {
        st.open = true;
        st.chat_dirty = true;
    }
    if st.point.active() {
        if app.ed.selection != st.point_seen {
            st.point_seen = app.ed.selection.clone();
            if !st.point_seen.is_empty() {
                let c = crate::ai::point::collect(&app.ed, &connect::point_input(app));
                st.point.point(c);
            }
        }
    } else {
        st.point_seen = app.ed.selection.clone();
    }
    st.flush_toasts(app);
    for cmd in std::mem::take(&mut st.view_q) {
        st.view(app, &cmd);
    }
    if let Some(lit) = crate::ai::view_state::tick(app) {
        st.pinned = lit;
    }
    keys::clip_tick(ctx);
    if st.again && !with_session(|s| s.as_ref().is_some_and(|u| u.is_busy())) {
        st.dispatch(app);
    }
    st.push_attachments();
    let facts = Facts::read();
    let cur = st.active().map_or_else(|| connect::DEFAULT_CURRENCY.to_string(), |p| connect::currency_for(&connect::currencies(), &p.id));
    cost_view::set_currency(&cur);
    st.shown_rev = facts.plan_rev;
    st.card_rev = [None, st.card_rev[0]];
    if let Some(from) = st.auto_from.filter(|_| !facts.busy) {
        st.auto_from = None;
        st.auto_apply(app, from, facts.plan_rev);
    }
    st.retry_step(app, ctx, facts.plan.is_some() || !facts.proposals.is_empty());
    st.keep_draft(app, &facts);
    if !facts.busy {
        st.starting = false;
    }
    let dark = ctx.style().visuals.dark_mode;
    // with no chat card, the oldest external agent's draft is what plan and 3D preview
    let shown = facts
        .partial
        .clone()
        .or_else(|| {
            facts
                .plan
                .as_ref()
                .or_else(|| facts.agents.first().map(|a| &a.plan))
                .map(|p| p.preview.clone())
        })
        .filter(|_| st.visible() && st.preview_on);
    let first = shown.as_ref().and_then(|p| first_frame::whole(p));
    if st.first_frame.want(shown.is_some(), first_frame::pose_of(&app.view.camera)) {
        if let Some((b, level)) = first {
            zoom(app, &b, level);
        }
    }
    // a value tried out in a result tab shows where no draft does
    let shown = shown.or_else(|| st.result.preview().filter(|_| st.visible()));
    preview::publish(shown, dark);
    preview::set_before(crate::ai::ghost::read_before(ctx, preview::rev() != 0));

    let mut acts: Vec<Action> = Vec::new();
    let mut hot: Option<Vec<ElKey>> = None;
    let strip;
    let width = app.prefs.ai_panel_w.clamp(PANEL_W.0, PANEL_W.1);
    let palette_open = app.sh.palette.open;
    let view3d = app.view3d;
    // any canvas tool (plan builders, dimensions, sections, 3D edits) keeps its own Esc
    st.canvas_tool = app.active_command().is_some();
    let clean = app.chrome_clean();
    let limit;
    {
        let sh = &mut app.sh;
        let (th, cat, icons) = (&sh.theme, &sh.cat, &mut sh.icons);
        let cx = Cx {
            th,
            cat,
            ed: &app.ed,
            view3d,
            palette_open,
        };
        let folded = crate::shell::panel_fold::collapsed(&app.prefs, "ai_chat");
        strip = st.side_docked() && !clean && folded;
        if st.side_docked() && !clean && !folded {
            let frame = panel_frame(th);
            // by default a reading direction from the right puts the conversation on the left
            let side = card::dock_side(st.card.prefs.dock, ddc_ui::i18n::rtl());
            let r = egui::SidePanel::new(side, "ddc.panel.ai")
                .default_width(width)
                .width_range(PANEL_W.0..=PANEL_W.1)
                .resizable(true)
                .frame(frame)
                .show(ctx, |ui| {
                    crate::shell::pane_focus::anchor(ui, crate::shell::pane_focus::Pane::Chat);
                    ddc_ui::help_ctx::tag(ui.ctx(), ui.max_rect(), "ai.panel");
                    chat::panel(ui, &mut st, &cx, icons, &facts, &mut acts, &mut hot)
                });
            let w = r.response.rect.width();
            if !ctx.input(|i| i.pointer.any_down()) && (w - width).abs() > 0.5 {
                app.prefs.ai_panel_w = w;
                app.prefs.save();
            }
        }
        // no card on screen: the review keys go back to the viewport and its key sequences
        if !(st.visible() && facts.plan.as_ref().is_some_and(|p| !p.items.is_empty())) {
            st.card_focus = false;
        }
        settings::window(ctx, &mut st, &cx, &mut acts);
        sent::window(ctx, &mut st, &cx);
        audit_ui::window(ctx, &mut st, &cx, &mut acts);
        if st.visible() && !clean {
            consent::picture_window(ctx, &st, &cx, facts.busy || st.starting, &mut acts);
        }
        limit = status::limit_pct(&st, &cx);
    }
    if strip && crate::shell::panel_fold::strip(ctx, app, "ai_chat") {
        crate::shell::panel_fold::toggle(app, "ai_chat");
    }
    status::publish(status::read(&st, &facts, app, ctx.input(|i| i.time), limit));
    // the row under the pointer wins, then the last zoomed one, then the keyboard cursor
    // hot outlines draw without a plan too: nothing stays lit while the panel is closed
    // with neither, an open agent proposal keeps its affected elements lit until Apply or Reject
    let keys = hot.unwrap_or_else(|| {
        if st.pinned.is_empty() {
            let mut keys = proposal_draft::open_keys(&facts.proposals);
            keys.extend(facts.agents.iter().flat_map(|a| a.keys()));
            keys
        } else {
            st.pinned.clone()
        }
    });
    // the view panel's legend row lights its elements with the chat closed too
    let legend_hot = crate::ai::view_state::hover_keys().unwrap_or_default();
    let lit = keys.into_iter().filter(|_| st.visible()).chain(legend_hot);
    preview::set_hot(logic::hot_set(lit));
    let mut offline = vec![];
    for a in acts {
        match a {
            Action::Offline(id) => offline.push(id),
            a => st.run(app, a),
        }
    }
    st.save_chat(app);
    SHOWN.with(|v| v.set(st.visible()));
    put_panel(st);
    // after the panel state is back: the command may open views that read it
    for id in offline {
        app.run(id);
    }
}

/// After the views: the rectangle for snapshots, the 3D highlight and the legend.
pub fn overlay(app: &EditorApp, ctx: &egui::Context, area: egui::Rect) {
    set_view_rect(Some(area));
    preview::paint_selected_3d(app, ctx);
    preview::paint_3d(ctx, &app.view, &app.ed);
    if app.view3d {
        crate::ai::applied_glow::paint_3d(app, ctx);
        crate::loads_ui::paint_3d(app, ctx);
    }
    found::view_panel(ctx, &app.sh.theme, &app.sh.cat, area);
    // the comparison's ghosts carry the comparison window's legend, not the draft's
    if preview::rev() == 0 || preview::compare_shown() {
        return;
    }
    let facts = Facts::read();
    let Some(plan) = facts.plan.clone() else {
        return;
    };
    let sh = &app.sh;
    let pad = kit::space::SM;
    // beside the card, not under it
    let area = card::free_part(card::under_tabs(area));
    // above the row of scale chips
    let chips = crate::plan_hud::HUD_MARGIN + crate::plan_hud::CHIP_H + card::hud_lift(area);
    let corner = area.left_bottom() + egui::vec2(pad, -pad - chips);
    ddc_ui::z::on_view(ctx, egui::Id::new("ddc.ai.legend"), egui::Align2::LEFT_BOTTOM, corner, area, |ui| {
        plan_card::legend(ui, &sh.theme, &sh.cat, &plan);
    });
    let before = preview::before_mode();
    let apply_off = draft_badge::apply_off(&app.ed, &facts, &plan);
    egui::Area::new(egui::Id::new("ddc.ai.ghostchip"))
        .order(egui::Order::Middle)
        .pivot(egui::Align2::LEFT_TOP)
        .fixed_pos(area.left_top() + egui::vec2(pad, pad))
        .interactable(!before)
        .show(ctx, |ui| {
            crate::ai::ghost::chip(ui, &sh.theme, &sh.cat, before, |ui| {
                draft_badge::note(draft_badge::row(ui, &sh.theme, &sh.cat, apply_off));
            });
        });
}

pub use palette_rows::palette_ai;

/// Opens the panel and starts the turn at once; the mode follows the selection like the
/// starter prompts (`palette_rows::ask_mode`).
pub fn ask(app: &mut EditorApp, text: &str) {
    let sel = !app.ed.selection.is_empty();
    with(|st| {
        st.init(app);
        st.watch_project(app);
        st.set_open(app, true);
        st.tab = 0;
        // no question waits for a connection that cannot be made here
        if connect::off_in_page() {
            return;
        }
        st.use_selection |= sel;
        let mode = palette_rows::ask_mode(sel, st.propose);
        st.submit(app, text.to_string(), mode, false);
    });
}

fn h_ask(a: &mut EditorApp) {
    with(|st| {
        st.init(a);
        // an AI tab already shows the conversation: the key goes to its composer
        if let Some(m) = st.modes.cur {
            if m == modes::AiMode::Build {
                st.modes.focus_brief = true;
            } else {
                st.focus_input = true;
            }
            st.tab = 0;
        } else if st.card.floating() {
            // Ctrl+J: open the folded card, then the input, then fold it again
            let n = st.log.len();
            // with no connection there is no input to go to: the key only opens and folds
            let done = st.composer_focused || !st.active_ready();
            match card::ctrl_j(st.open, st.card.folded_now, done) {
                card::JKey::Open => st.set_open(a, true),
                card::JKey::Expand => st.card.apply(card::Cmd::Expand, n),
                card::JKey::Collapse => {
                    st.card.apply(card::Cmd::Collapse, n);
                    return;
                }
                card::JKey::FocusInput => {}
            }
            st.focus_input = true;
            st.tab = 0;
        } else if st.open && st.composer_focused {
            st.set_open(a, false);
        } else {
            st.set_open(a, true);
            st.focus_input = true;
            st.tab = 0;
        }
    });
}

/// From an AI tab to the quick panel, asked for by the person: the mode under the tab opens with
/// it, whatever its layout kept, and views too narrow for the card do not fold it. False when no
/// AI tab was open.
fn leave_for_panel(a: &mut EditorApp) -> bool {
    if modes::current().is_none() {
        return false;
    }
    modes::leave();
    crate::shell::mode_layout::open_assistant(a);
    with(|st| {
        st.init(a);
        if st.card.floating() {
            let n = st.log.len();
            st.card.apply(card::Cmd::Expand, n);
        }
        st.set_open(a, true);
    });
    true
}

fn h_panel(a: &mut EditorApp) {
    // from an AI tab: back to the model, the same conversation in the quick panel
    if leave_for_panel(a) {
        with(|st| st.focus_input = true);
        return;
    }
    with(|st| {
        st.init(a);
        let on = !st.open;
        st.set_open(a, on);
        st.focus_input = on;
    });
}

fn h_explain(a: &mut EditorApp) {
    if a.ed.selection.is_empty() {
        let t = a.sh.cat.t("ai.explain.no_selection");
        a.sh.toasts.push(Level::Info, t, None);
        return;
    }
    let text = a.sh.cat.t("ai.prompt.explain");
    with(|st| {
        st.init(a);
        st.watch_project(a);
        st.set_open(a, true);
        st.tab = 0;
        st.use_selection = true;
        st.submit(a, text, Mode::ReadOnly, false);
    });
}

fn h_fix(a: &mut EditorApp) {
    let text = a.sh.cat.t("ai.prompt.fix");
    with(|st| {
        st.init(a);
        st.watch_project(a);
        st.set_open(a, true);
        st.tab = 0;
        st.submit(a, text, Mode::Propose, false);
    });
}

/// The model rules need no assistant: the tab shows its results with none connected.
fn h_check(a: &mut EditorApp) {
    leave_for_panel(a);
    with(|st| {
        st.init(a);
        st.watch_project(a);
        st.set_open(a, true);
        st.tab = 1;
        st.checks_alone = true;
        st.checks.run_on(&a.ed);
    });
}

/// The turn that runs while neither the panel nor an AI tab shows it, as a background task.
pub fn unseen_turn() -> Option<crate::jobs::JobView> {
    if !with_session(|s| s.as_ref().is_some_and(|u| u.is_busy())) {
        return None;
    }
    with(|st| {
        let row = stream_status::stream_status(&st.stream, web_time::Instant::now());
        (!st.visible()).then(|| stream_status::as_job(&row))
    })
}

/// Stops the turn, as the panel's Stop does.
pub fn stop_turn(a: &mut EditorApp) {
    act(a, Action::Cancel);
}

/// The bar's "Review": opens the panel on the dialog, where the waiting card is.
pub fn open_panel(a: &mut EditorApp) {
    act(a, Action::OpenPanel);
}

fn act(a: &mut EditorApp, action: Action) {
    // an app command runs outside the panel state: it may open panels that read that state
    if let Action::Offline(id) = action {
        a.run(id);
        return;
    }
    with(|st| {
        st.init(a);
        st.run(a, action);
    });
}

/// Catalog key of why the assistant command `id` has nothing to do now.
pub(crate) fn idle_why(a: &EditorApp, id: &str) -> Option<&'static str> {
    let f = Facts::read();
    let empty = |yes: bool, key: &'static str| yes.then_some(key);
    match id {
        "ai.apply" => empty(f.plan.is_none_or(|p| p.items.is_empty()), "ai.err.empty"),
        "ai.next_change" | "ai.show_draft" | "ai.reject" => empty(f.plan.is_none(), "off_why.empty"),
        "ai.cancel" => with(|st| {
            let live = stream_status::stream_status(&st.stream, web_time::Instant::now()).live();
            empty(!f.busy && !live && st.pending.is_none(), "off_why.empty")
        }),
        "ai.receipt_undo" => with(|st| {
            st.init(a);
            empty(receipt::latest(&st.log).is_none(), "off_why.no_undo")
        }),
        "ai.mcp_confirm" => {
            let now = crate::ai::session::live_policy(&a.ed);
            empty(now == ddc_ai::mcp::McpPolicy::Confirm, "off_why.done")
        }
        "ai.consent.grant" => with(|st| {
            st.init(a);
            let Some(p) = st.active() else { return Some("ai.state.no_profile") };
            if connect::is_local(p) {
                return Some("off_why.done");
            }
            let Ok(host) = ddc_ai::consent_key(&p.base_url) else { return Some("ai.state.no_profile") };
            let given = connect::policy_flag(&a.ed.model, &logic::consent_policy(&host), false);
            empty(given && st.consent.as_deref() != Some(host.as_str()), "off_why.done")
        }),
        _ => None,
    }
}

/// The quick panel (docked or as a card) is on screen, not an AI tab.
pub(crate) fn quick_panel_shown() -> bool {
    with(|st| st.docked())
}

/// Brings the quick panel on screen, out of an AI tab too.
pub(crate) fn show_quick_panel(a: &mut EditorApp) {
    if !leave_for_panel(a) {
        open_panel(a);
    }
}

/// The waiting draft's card is drawn, at the revision an Apply would write.
pub fn card_on_screen() -> bool {
    let rev = Facts::read().plan_rev;
    with(|st| st.card_shown(rev))
}

/// Applies the plan a limit cut short, as the "Apply the plan as it is" button does (ui-shot).
pub fn apply_as_is(a: &mut EditorApp) {
    act(a, Action::ApplyAsIs);
}

/// Apply from a command, a key or the palette. A card that is not on screen is opened and nothing
/// is written: the person applies what they see, with the next call.
pub(super) fn apply_command(a: &mut EditorApp) {
    let waiting = Facts::read().plan.is_some_and(|p| !p.items.is_empty());
    if !waiting || card_on_screen() {
        act(a, Action::Apply);
        return;
    }
    a.wake();
    leave_for_panel(a);
    with(|st| {
        st.init(a);
        st.tab = 0;
        // a folded card is unfolded too, or this Apply would never see it
        st.set_open(a, true);
    });
}

/// Takes back the changeset of journal row `seq` if it is still the newest undo step. True when
/// Ctrl+Z would not reach it (a file opened again, a view step on top): only a revert can.
fn undo_audit(app: &mut EditorApp, shown: &mut Vec<(i64, i64, AuditEntry)>, seq: i64) -> bool {
    let m = &app.ed.model;
    let rows = m.audit_list(seq - 1, 1).unwrap_or_default();
    let Some((_, _, e)) = rows.into_iter().find(|r| r.0 == seq) else {
        return false;
    };
    let live = e.op_seq.is_some() && m.audit_op_live(seq).unwrap_or(false);
    if logic::undo_state(e.op_seq, live, m.last_op_seq().ok().flatten()) != logic::UndoState::Ready
    {
        return false;
    }
    if receipt::undo_head(&app.ed).map(|h| h.0) != e.op_seq {
        return true;
    }
    app.ed.undo();
    // refused or failed: the status line says why
    if app.ed.model.audit_op_live(seq).unwrap_or(true) {
        return false;
    }
    audit(app, "undo", &seq.to_string());
    *shown = audit_ui::load(&app.ed.model);
    let what = audit_ui::summary(&app.sh.cat, &e);
    let text = app.sh.cat.tf("ai.audit.toast.undone", &[("what", &what)]);
    let redo = app.sh.cat.t("ai.audit.redo");
    app.sh.toasts.push_cmd(Level::Info, text, redo, "edit.redo");
    false
}

/// Reason keys of a revert that cannot happen, in the catalog.
fn revert_why(c: &ddc_model::RevertCheck) -> &'static str {
    use ddc_model::RevertCheck as R;
    match c {
        R::Ready => "ai.audit.revert.done",
        R::Gone | R::Empty => "ai.audit.undo.gone",
        R::Conflict(_) => "ai.audit.revert.conflict",
        R::TooMany => "ai.audit.revert.many",
        R::Unsafe => "ai.audit.revert.unsafe",
    }
}

/// Takes back journal row `seq` alone while newer changes stay, as one undo step. Refused with a
/// reason when a newer change touched any row of it.
fn revert_audit(app: &mut EditorApp, shown: &mut Vec<(i64, i64, AuditEntry)>, seq: i64) {
    let rows = app.ed.model.audit_list(seq - 1, 1).unwrap_or_default();
    let Some((_, _, e)) = rows.into_iter().find(|r| r.0 == seq) else {
        return;
    };
    let live = e.op_seq.is_some() && app.ed.model.audit_op_live(seq).unwrap_or(false);
    let top = receipt::undo_head(&app.ed).map(|h| h.0);
    let (Some(op), logic::UndoState::Covered) = (e.op_seq, logic::undo_state(e.op_seq, live, top)) else {
        return;
    };
    let check = match app.ed.model.revert_check(op) {
        Ok(c) => c,
        Err(_) => ddc_model::RevertCheck::Unsafe,
    };
    let key = revert_why(&check);
    if check == ddc_model::RevertCheck::Ready {
        let pushes = app.ed.pushes;
        let done = app.ed.run_op(OpFn(Arc::new(move |m: &mut Model| m.revert_op(op))));
        if done.is_ok() {
            audit(app, "revert", &seq.to_string());
            *shown = audit_ui::load(&app.ed.model);
            app.ed.status = Some(app.sh.cat.t(key));
            let what = audit_ui::summary(&app.sh.cat, &e);
            let text = app.sh.cat.tf("ai.audit.toast.reverted", &[("what", &what)]);
            let undo = app.sh.cat.t("ai.audit.undo");
            let entry = app.ed.entry_since(pushes);
            app.sh.toasts.push_step(Level::Success, text, undo, "edit.undo", entry);
            return;
        }
        let text = app.sh.cat.t("ai.audit.revert.unsafe");
        app.sh.toasts.push(Level::Warning, text, None);
        return;
    }
    let table = match &check {
        ddc_model::RevertCheck::Conflict(t) => t.as_str(),
        _ => "",
    };
    let text = app.sh.cat.tf(key, &[("table", table)]);
    app.sh.toasts.push(Level::Warning, text, None);
}

fn h_revoke(a: &mut EditorApp) {
    super::mcp_bridge::revoke_now(a);
}

pub fn register(a: &mut EditorApp) {
    crate::ai::session::sweep_on_start();
    a.register_command("ai.ask", h_ask);
    a.register_command("ai.panel", h_panel);
    a.register_command("ai.explain", h_explain);
    a.register_command("ai.fix", h_fix);
    a.register_command("data.check", h_check);
    a.register_command("ai.settings", |a| act(a, Action::OpenSettings));
    a.register_command("ai.what_sent", |a| act(a, Action::OpenSent));
    a.register_command("ai.apply", apply_command);
    a.register_command("ai.reject", |a| {
        let f = Facts::read();
        if plan_card::reject_command(f.plan.as_deref(), f.plan_rev) {
            act(a, Action::Reject);
        } else {
            // the card shows the question; it must be on screen
            with(|st| st.open = true);
        }
    });
    a.register_command("ai.cancel", |a| act(a, Action::Cancel));
    a.register_command("ai.limits.unlimited", |a| act(a, Action::SetReach(ddc_ai::limits::Reach::Unlimited)));
    a.register_command("ai.limits.large", |a| act(a, Action::SetReach(ddc_ai::limits::Reach::Large)));
    a.register_command("ai.limits.normal", |a| act(a, Action::SetReach(ddc_ai::limits::Reach::Normal)));
    a.register_command("ai.consent.grant", |a| act(a, Action::GrantConsent));
    a.register_command("ai.next_change", |a| {
        palette_rows::run_draft(a, palette_rows::Draft::Next)
    });
    a.register_command("ai.show_draft", |a| {
        palette_rows::run_draft(a, palette_rows::Draft::Show)
    });
    a.register_command("ai.audit", |a| {
        with(|st| {
            st.init(a);
            st.audit = audit_ui::load(&a.ed.model);
            st.audit_ui.confirm = None;
            st.audit_open = true;
        });
    });
    a.register_command("ai.receipt_undo", |a| {
        let latest = with(|st| {
            st.init(a);
            receipt::latest(&st.log)
        });
        if let Some(seq) = latest {
            act(a, Action::UndoApplied(seq));
        }
    });
    a.register_command("ai.mcp_confirm", |a| act(a, Action::McpConfirm(true)));
    a.register_command("ai.mcp_revoke", h_revoke);
    a.register_command("ai.mode_chat", |a| modes::enter(a, modes::AiMode::Chat));
    a.register_command("ai.mode_build", |a| modes::enter(a, modes::AiMode::Build));
    a.register_command("ai.mode_review", |a| modes::enter(a, modes::AiMode::Review));
    modes::note_keys(&a.sh.reg);
}

#[cfg(test)]
mod tests_apply_job;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;
    use ddc_model::{OptionRec, OptionStatus};

    const ENV: &str = r#"{"v":1,"actor":{"kind":"user"},"title":"opt","why":null,
        "groups":[{"id":1,"title":"g","depends_on":[],"ops":[{"op":"level","action":"create",
        "slot":1,"name":"tab-L9","elevation":{"v":9.0,"unit":"m"}}]}]}"#;

    #[test]
    fn the_dock_keeps_a_side_gutter_wider_than_its_top() {
        for mode in [ddc_ui::Mode::Light, ddc_ui::Mode::Dark] {
            let th = Theme::new(mode, ddc_ui::Density::Compact);
            let m = panel_frame(&th).inner_margin;
            assert_eq!(m.left, m.right, "{mode:?}: the gutter is even");
            assert!(f32::from(m.right) >= kit::space::MD, "{mode:?}: cards touch the edge");
            assert!(m.left > m.top, "{mode:?}: the sides breathe more than the rows");
        }
    }

    #[test]
    fn proposal_ok_toasts_success() {
        let mut a = app();
        let mut st = PanelUi::default();
        st.toasts.push(Ok(48213));
        st.flush_toasts(&mut a);
        let want = a.sh.cat.t("ai.proposal.toast.applied");
        assert_ne!(want, "ai.proposal.toast.applied");
        assert_eq!(a.sh.toasts.history, vec![(Level::Success, want.clone())]);
        assert!(!want.chars().any(|c| c.is_ascii_digit()), "no journal seq: {want}");
        assert!(want.contains("Ctrl+Z"), "names the undo: {want}");
    }

    /// Inserts into `table` fail from now on, as in a file that cannot be written.
    fn refuse(a: &EditorApp, table: &str) {
        let sql = format!(
            "CREATE TRIGGER no_{table} BEFORE INSERT ON {table} \
             BEGIN SELECT RAISE(ABORT, 'read-only'); END;"
        );
        a.ed.model.sql().execute_batch(&sql).unwrap();
    }

    #[test]
    fn an_apply_whose_log_entry_fails_warns_and_stays() {
        let mut a = app();
        let mut st = PanelUi::default();
        st.watch_project(&a);
        let _ = crate::ai::session::take_audit_lost();
        refuse(&a, "ai_audit");
        let undo = a.ed.undo_len();
        let e = AuditEntry {
            event: "apply".into(),
            status: "ok".into(),
            ..AuditEntry::default()
        };
        assert!(!crate::ai::session::audit_write(&a.ed.model, &e));
        st.flush_toasts(&mut a);
        let want = a.sh.cat.t("ai_safety.apply_unlogged");
        assert_ne!(want, "ai_safety.apply_unlogged");
        assert_eq!(a.sh.toasts.history, vec![(Level::Warning, want)]);
        assert_eq!(a.ed.undo_len(), undo, "the Apply is not taken back");
        st.flush_toasts(&mut a);
        assert_eq!(a.sh.toasts.history.len(), 1, "one warning per failure");
        audit(&a, "panel", "ok");
        st.flush_toasts(&mut a);
        let other = a.sh.cat.t("ai_safety.audit_unlogged");
        assert_eq!(a.sh.toasts.history.last(), Some(&(Level::Warning, other)));
    }

    #[test]
    fn a_failed_chat_save_is_said_once_and_retried() {
        let a = app();
        let mut st = PanelUi::default();
        st.watch_project(&a);
        refuse(&a, "ai_chat");
        st.log.push(Entry::User("q".into()));
        st.chat_dirty = true;
        st.save_chat(&a);
        assert!(st.chat_dirty, "still to be saved");
        st.save_chat(&a);
        let notes = st
            .log
            .iter()
            .filter(|e| matches!(e, Entry::Note("ai_safety.chat_not_saved")))
            .count();
        assert_eq!(notes, 1);
        a.ed.model.sql().execute_batch("DROP TRIGGER no_ai_chat;").unwrap();
        st.save_chat(&a);
        assert!(!st.chat_dirty);
        assert!(!a.ed.model.chat_load().unwrap().is_empty());
    }

    #[test]
    fn an_old_journal_loses_address_keys_on_open() {
        let a = app();
        let fake = "fake-SECRETSECRET-ai15j";
        let e = AuditEntry {
            event: "apply".into(),
            status: "ok".into(),
            endpoint: Some(format!("https://h.test/v1?key={fake}")),
            text: Some(format!("to https://u:{fake}@h.test/v1")),
            ..AuditEntry::default()
        };
        a.ed.model.audit_append(&e).unwrap();
        let mut st = PanelUi::default();
        st.watch_project(&a);
        let rows = a.ed.model.audit_list(0, 10).unwrap();
        assert_eq!(rows[0].2.endpoint.as_deref(), Some("https://h.test"));
        assert!(!format!("{rows:?}").contains(fake));
        assert!(!format!("{rows:?}").contains("?key"));
    }

    #[test]
    fn proposal_toast_has_no_digits_in_either_language() {
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ru] {
            let cat = ddc_ui::Catalog::new(lang);
            let (lv, text) = proposal_toast(&cat, &Ok(48213), 3);
            assert_eq!(lv, Level::Success);
            assert!(!text.chars().any(|c| c.is_ascii_digit()), "{text}");
        }
    }

    #[test]
    fn proposal_not_refreshed_toasts_like_the_plan_draft() {
        let cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
        let e = AiError::AppliedNotRefreshed("gpu lost".into());
        let (lv, text) = proposal_toast(&cat, &Err(e.clone()), 4);
        let (plan_lv, key) = logic::applied_toast(Some(&e));
        assert_eq!((lv, text), (plan_lv, cat.tf(key, &[("n", "4")])));
        assert_eq!(lv, Level::Warning);
    }

    #[test]
    fn proposal_stale_toasts_hint() {
        let mut a = app();
        let mut st = PanelUi::default();
        st.toasts.push(Err(AiError::Stale));
        st.flush_toasts(&mut a);
        let want = a.sh.cat.t("ai.proposal.toast.stale");
        assert_ne!(want, "ai.proposal.toast.stale");
        assert_eq!(a.sh.toasts.history, vec![(Level::Warning, want)]);
    }

    #[test]
    fn proposal_refusal_toasts_reason() {
        let mut a = app();
        let mut st = PanelUi::default();
        st.toasts.push(Err(AiError::Model("wall 5 is locked".into())));
        st.flush_toasts(&mut a);
        let (lv, text) = a.sh.toasts.history[0].clone();
        assert_eq!(lv, Level::Warning);
        assert!(text.contains("wall 5 is locked"));
    }

    fn app() -> EditorApp {
        EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into())
    }

    /// The global Apply key with the panel closed: the refusal opens the panel, nothing moves.
    #[test]
    fn a_refused_apply_opens_the_panel_to_say_why() {
        let mut a = app();
        let cfg = crate::ai::SessionCfg {
            provider: ddc_ai::fake::ScriptedProvider::new(vec![]),
            profile: ddc_ai::fake::profile(),
            limits: ddc_ai::Limits::default(),
            session: "refused-apply".to_string(),
            allow_snapshots: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            extra_generators: vec![],
            extra_rules: vec![],
            keep_text: false,
            confirm_ttl: crate::ai::session::CONFIRM_TTL,
            target: ddc_ai::catalog::Target::Main,
            auto_replan: false,
        };
        let view = crate::ai::ViewCtx {
            view: "plan".to_string(),
            level: a.ed.level,
            units: a.ed.tool.units,
            ..Default::default()
        };
        let mut s = crate::ai::UiSession::start(&a.ed, cfg, view).unwrap();
        assert!(s.wait_idle(&mut a.ed, std::time::Duration::from_secs(60)));
        with_session(|x| *x = Some(s));
        let mut st = PanelUi::default();
        st.open = false;
        let head = (a.ed.model.change_head(), a.ed.model.op_top().unwrap());
        st.run(&mut a, Action::Apply);
        let ended = with_session(|x| x.take());
        drop(ended);
        assert_eq!(st.error, Some(AiError::EmptyPlan));
        assert!(st.open, "a refusal behind a closed panel is never seen");
        assert_eq!((a.ed.model.change_head(), a.ed.model.op_top().unwrap()), head);
        assert!(!a.ed.can_undo());
    }

    fn talk(st: &mut PanelUi, a: &EditorApp, n: usize) {
        for i in 0..n {
            st.log.push(Entry::User(format!("q{i}")));
            st.log.push(Entry::Assistant(format!("a{i}")));
        }
        st.log.push(Entry::Note("ai.plan.rejected"));
        let mut step = steps::Step::start("t", 10);
        step.finish(true, None, 20);
        st.log.push(Entry::Tool(step));
        st.chat_dirty = true;
        st.trim_log();
        st.save_chat(a);
    }

    #[test]
    fn chat_log_survives_project_reopen() {
        let a = app();
        let mut st = PanelUi::default();
        st.watch_project(&a);
        talk(&mut st, &a, 2);
        let mut again = PanelUi::default();
        again.watch_project(&a);
        let rows = chat_rows(&again.log);
        assert_eq!(rows, chat_rows(&st.log));
        assert_eq!(rows.len(), 6, "the tool step is kept with the chat");
        assert!(matches!(again.log.last(), Some(Entry::Tool(s)) if s.ms == Some(10)));
    }

    #[test]
    fn a_failed_step_keeps_its_reason_through_chat_save_and_load() {
        let a = app();
        let mut st = PanelUi::default();
        st.watch_project(&a);
        let mut s = steps::Step::start("query_elements", 100);
        s.finish(false, Some("element 7 not found"), 350);
        st.log.push(Entry::User("find it".into()));
        st.log.push(Entry::Tool(s.clone()));
        st.chat_dirty = true;
        st.save_chat(&a);
        let mut again = PanelUi::default();
        again.watch_project(&a);
        let Some(Entry::Tool(back)) = again.log.last() else {
            panic!("the step is gone");
        };
        assert_eq!(back.state(), steps::State::Failed);
        assert_eq!(back.err.as_deref(), Some("element 7 not found"));
        assert_eq!(back.ms, Some(250));
    }

    #[test]
    fn history_without_step_rows_loads() {
        let a = app();
        a.ed.model
            .chat_save(&[
                ("user".to_string(), "hi".to_string()),
                ("assistant".to_string(), "hello".to_string()),
                ("tool".to_string(), r#"{"n":"get_context","ok":true}"#.to_string()),
                ("tool".to_string(), "garbage".to_string()),
            ])
            .unwrap();
        let mut st = PanelUi::default();
        st.watch_project(&a);
        assert_eq!(st.log.len(), 3, "an unreadable step row is dropped");
        assert!(matches!(&st.log[2], Entry::Tool(s) if s.ms.is_none() && s.ok == Some(true)));
    }

    #[test]
    fn a_failed_or_stopped_turn_closes_the_running_step() {
        let mut st = PanelUi::default();
        st.log.push(Entry::Tool(steps::Step::start("clash", 0)));
        st.close_steps(Some("HTTP status 503"));
        assert!(matches!(&st.log[0], Entry::Tool(s)
            if s.state() == steps::State::Failed && s.err.as_deref() == Some("HTTP status 503")));
        st.log.push(Entry::Tool(steps::Step::start("page", 0)));
        st.close_steps(None);
        assert!(matches!(&st.log[1], Entry::Tool(s) if s.state() == steps::State::Cancelled));
        assert!(matches!(&st.log[0], Entry::Tool(s) if s.state() == steps::State::Failed));
    }

    #[test]
    fn a_long_run_saves_few_steps_and_keeps_the_failure() {
        let mut log = vec![Entry::User("go".into())];
        for i in 0..64u64 {
            let mut s = steps::Step::start("get_element", i);
            s.finish(i != 3, Some(&"x".repeat(5_000)), i + 1);
            log.push(Entry::Tool(s));
        }
        log.push(Entry::Assistant("done".into()));
        let rows = chat_rows(&log);
        let tools: Vec<&(String, String)> = rows.iter().filter(|r| r.0 == "tool").collect();
        assert_eq!(tools.len(), steps::SAVED_PER_RUN);
        assert_eq!(rows.len(), steps::SAVED_PER_RUN + 2, "text rows stay");
        assert!(tools.iter().any(|r| r.1.contains("\"ok\":false")), "failure kept");
        assert!(tools.iter().all(|r| r.1.len() < 1_000), "row size is bounded");
    }

    fn sample_receipt() -> receipt::Receipt {
        receipt::Receipt {
            op_seq: 12,
            stamp: 77,
            n: 5,
            cats: vec![("wall".to_string(), 4), ("opening".to_string(), 1)],
            ids: vec![("wall".to_string(), 1), ("opening".to_string(), 2)],
            undone: false,
            drafts: vec![],
            keep: vec![],
        }
    }

    #[test]
    fn redraft_note_survives_project_reopen() {
        let a = app();
        let mut st = PanelUi::default();
        st.watch_project(&a);
        let n = plan_delta::Note {
            added: 2,
            removed: 1,
            changed: 3,
        };
        st.log.push(Entry::User("also add a roof".into()));
        st.log.push(Entry::Redraft(n));
        st.chat_dirty = true;
        st.save_chat(&a);
        let mut again = PanelUi::default();
        again.watch_project(&a);
        assert_eq!(chat_rows(&again.log), chat_rows(&st.log));
        assert!(matches!(again.log.last(), Some(Entry::Redraft(b)) if *b == n));
    }

    /// #64: a provider error in the middle of a turn (HTTP 400 "usage limits") leaves its reason
    /// in the talk, in every language and after a reopen; a refusal of ours adds no line.
    #[test]
    fn a_provider_error_mid_turn_stays_in_the_talk_with_its_reason() {
        let a = app();
        let mut st = PanelUi::default();
        st.watch_project(&a);
        st.log.push(Entry::User("connect the beams".into()));
        let why = "http status 400: You have reached your specified API usage limits";
        assert!(!st.on_failed(AiError::Provider(why.into())));
        assert!(matches!(st.log.last(), Some(Entry::Stopped(t)) if t == why), "the reason is in the talk");
        assert_eq!(st.journal.end.as_deref(), Some("failed"));
        let n = st.log.len();
        st.on_failed(AiError::Busy);
        assert_eq!(st.log.len(), n, "not a provider stop: the error bar is enough");
        st.save_chat(&a);
        let mut again = PanelUi::default();
        again.watch_project(&a);
        assert!(matches!(again.log.last(), Some(Entry::Stopped(t)) if t == why), "kept after a reopen");
        for lang in ddc_ui::Lang::ALL {
            let t = ddc_ui::Catalog::new(*lang).tf("ai.status.stopped_error", &[("text", why)]);
            assert!(t.contains(why) && !t.contains("ai.status"), "{lang:?}: {t}");
        }
    }

    #[test]
    fn receipt_entry_survives_project_reopen() {
        let a = app();
        let mut st = PanelUi::default();
        st.watch_project(&a);
        st.log.push(Entry::User("make walls".into()));
        st.log.push(Entry::Applied(sample_receipt()));
        st.chat_dirty = true;
        st.save_chat(&a);
        let mut again = PanelUi::default();
        again.watch_project(&a);
        assert_eq!(chat_rows(&again.log), chat_rows(&st.log));
        assert!(matches!(again.log.last(), Some(Entry::Applied(r)) if *r == sample_receipt()));
    }

    #[test]
    fn old_history_without_receipts_still_loads() {
        let a = app();
        a.ed.model
            .chat_save(&[
                ("user".to_string(), "hi".to_string()),
                ("assistant".to_string(), "hello".to_string()),
                ("note".to_string(), "ai.plan.rejected".to_string()),
                ("applied".to_string(), "garbage".to_string()),
            ])
            .unwrap();
        let mut st = PanelUi::default();
        st.watch_project(&a);
        assert_eq!(st.log.len(), 3, "a broken receipt row is dropped, the rest loads");
        assert!(matches!(st.log.last(), Some(Entry::Note("ai.plan.rejected"))));
    }

    #[test]
    fn applied_note_is_not_saved() {
        let log = [Entry::Note("ai.plan.applied"), Entry::Note("ai.plan.rejected")];
        assert_eq!(chat_rows(&log), [("note".to_string(), "ai.plan.rejected".to_string())]);
    }

    #[test]
    fn receipt_undone_flag_is_stored() {
        let a = app();
        let mut st = PanelUi::default();
        st.watch_project(&a);
        let mut r = sample_receipt();
        r.undone = true;
        st.log.push(Entry::Applied(r));
        st.chat_dirty = true;
        st.save_chat(&a);
        let mut again = PanelUi::default();
        again.watch_project(&a);
        assert!(matches!(again.log.last(), Some(Entry::Applied(r)) if r.undone));
    }

    #[test]
    fn chat_log_not_leaked_to_other_project() {
        let a = app();
        let mut st = PanelUi::default();
        st.watch_project(&a);
        talk(&mut st, &a, 1);
        let b = app();
        let mut other = PanelUi::default();
        other.watch_project(&b);
        assert!(other.log.is_empty());
        // the same panel pointed at another project drops the old log
        st.project = Some("elsewhere".into());
        st.watch_project(&b);
        assert!(st.log.is_empty());
    }

    #[test]
    fn chat_log_capped_and_has_no_secret() {
        let a = app();
        ddc_model::set_audit_scrubber(ddc_ai::secret::scrub_known);
        let key = "sk-test-chat-secret-0123456789";
        let _s = ddc_ai::secret::Secret::new(key);
        let mut st = PanelUi::default();
        st.watch_project(&a);
        talk(&mut st, &a, LOG_KEPT);
        assert_eq!(st.log.len(), LOG_KEPT, "memory log is capped");
        assert_eq!(a.ed.model.chat_load().unwrap().len(), LOG_KEPT);
        st.log.push(Entry::User(format!("my key is {key}")));
        st.chat_dirty = true;
        st.save_chat(&a);
        let stored = a.ed.model.chat_load().unwrap();
        assert!(stored.len() <= ddc_model::CHAT_ROWS);
        let last = &stored.last().unwrap().1;
        assert!(last.contains("***") && !last.contains(key));
    }

    #[test]
    fn chat_save_is_not_an_undo_step() {
        let a = app();
        let (head, seq) = (a.ed.model.change_head(), a.ed.model.last_op_seq().unwrap());
        let mut st = PanelUi::default();
        st.watch_project(&a);
        talk(&mut st, &a, 3);
        assert_eq!(a.ed.model.change_head(), head);
        assert_eq!(a.ed.model.last_op_seq().unwrap(), seq);
        assert!(a.ed.model.changes_since(head).is_empty());
        assert!(!a.ed.model.chat_load().unwrap().is_empty());
    }

    fn option(app: &EditorApp) -> i64 {
        let (base_head, base_stamp) = app.ed.model.ai_option_head().unwrap();
        let rec = OptionRec {
            id: 0,
            set: "s".into(),
            name: "A".into(),
            base_head,
            base_stamp,
            envelope: ENV.into(),
            seed: 0,
            params: "{}".into(),
            generator: Some("test".into()),
            metrics: None,
            note: None,
            why: None,
            status: OptionStatus::Draft,
        };
        app.ed.model.ai_option_add(&rec).unwrap()
    }

    fn status(app: &EditorApp, id: i64) -> OptionStatus {
        app.ed.model.ai_option_get(id).unwrap().unwrap().status
    }

    #[test]
    fn options_tab_lists_drafts() {
        let a = app();
        let (x, y) = (option(&a), option(&a));
        let mut c = compare::OptCache::default();
        assert!(c.sync(&a.ed.model));
        let ids: Vec<i64> = c.rows.iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![x, y]);
        assert!(c.rejected.is_empty());
    }

    #[test]
    fn rows_not_reloaded_without_head_change() {
        let a = app();
        option(&a);
        let mut c = compare::OptCache::default();
        assert!(c.sync(&a.ed.model));
        assert!(!c.sync(&a.ed.model));
        assert_eq!(c.loads, 1);
        option(&a);
        assert!(c.sync(&a.ed.model), "a new option reloads");
        assert_eq!((c.loads, c.rows.len()), (2, 2));
    }

    #[test]
    fn options_sync_on_the_editor_key_sees_new_rows() {
        let a = app();
        option(&a);
        let mut c = compare::OptCache::default();
        assert!(c.sync_ed(&a.ed));
        assert!(!c.sync_ed(&a.ed));
        option(&a);
        assert!(c.sync_ed(&a.ed), "a new option moves the editor key");
        assert_eq!((c.loads, c.rows.len()), (2, 2));
    }

    #[test]
    fn a_rejected_card_leaves_no_replace_tick() {
        let mut a = app();
        let mut st = PanelUi::default();
        let target = crate::deliver::Target::default_for(&a.ed);
        st.replace.at(&target).pdf = true;
        st.run(&mut a, Action::Reject);
        assert!(!st.replace.at(&target).pdf);
    }

    #[test]
    fn discard_keeps_row_rejected() {
        let mut a = app();
        let id = option(&a);
        let mut st = PanelUi::default();
        st.cmp.cache.sync(&a.ed.model);
        st.run(&mut a, Action::DiscardOption(id));
        assert_eq!(status(&a, id), OptionStatus::Rejected);
        assert_eq!(st.cmp.cache.rows.len(), 1, "row kept");
        assert!(st.cmp.cache.rejected.contains(&id));
        assert!(!st.cmp.cache.sync(&a.ed.model), "no reload needed");
    }

    #[test]
    fn apply_action_routes_to_option_exec() {
        let mut a = app();
        let id = option(&a);
        let mut st = PanelUi::default();
        st.run(&mut a, Action::ApplyOption(id));
        assert_eq!(status(&a, id), OptionStatus::Accepted);
        let n: i64 = a
            .ed
            .model
            .sql()
            .query_row("SELECT count(*) FROM level WHERE name='tab-L9'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        st.run(&mut a, Action::DiscardOption(id));
        assert_eq!(status(&a, id), OptionStatus::Accepted, "an accepted option is not rejected");
    }
}

/// The family a plan item brings whose text the assistant wrote; a library family is none.
fn made_family(op: &crate::ai::plan::PlanOp) -> Option<String> {
    use crate::ai::plan::PlanOp;
    match op {
        PlanOp::PlaceFamily(f) => Some(f.name.clone()),
        PlanOp::LoadFamily { def } if !ddc_model::library_sources().iter().any(|s| s.trim() == def.trim()) => {
            ddc_geom::component::Family::parse(def).ok().map(|f| f.name)
        }
        _ => None,
    }
}

/// The project's text of the family, as it stands now, into the person's library folder.
fn keep_family(m: &ddc_model::Model, name: &str) -> Result<(), String> {
    let id = m.family_id(name).ok().flatten().ok_or_else(|| name.to_string())?;
    let def = m.family_def_with_types(id).map_err(|e| e.to_string())?;
    let dir = crate::complib::user_dir().ok_or("no data folder")?;
    crate::complib::keep_in_user_dir(&dir, &def).map(|_| ())
}

/// Family drafts the assistant offered since the last call; the family editor opens them.
/// The person's answer to an agent's family offer (open it, or dismiss it).
pub fn answer_family_offer(ctx: &egui::Context) {
    let id = egui::Id::new("ddc.fam_offer");
    let Some((name, open)) = ctx.data_mut(|d| d.remove_temp::<(String, bool)>(id)) else {
        return;
    };
    with(|p| {
        if let Some(i) = p.family_offers.iter().position(|d| d.0 == name) {
            let d = p.family_offers.remove(i);
            if open {
                p.family_drafts.push(d);
            }
        }
    });
}

pub fn take_family_drafts() -> Vec<(String, String, Option<String>, (u32, u64))> {
    with(|p| std::mem::take(&mut p.family_drafts))
}

/// Units to switch to when the project's stored ones go from `was` to `now` while the editor shows
/// `shown`; `own` keeps what the person had before the first stored value.
fn followed_units(was: Option<Units>, now: Option<Units>, shown: Units, own: &mut Option<Units>) -> Option<Units> {
    if now == was {
        return None;
    }
    let want = match now {
        Some(u) => {
            own.get_or_insert(shown);
            u
        }
        None => own.take().filter(|_| was == Some(shown))?,
    };
    (want != shown).then_some(want)
}

#[cfg(test)]
mod units_tests {
    use super::*;

    #[test]
    fn units_picked_in_the_dialog_are_stored_and_go_with_undo_and_redo() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let now = |ed: &crate::editor::Editor| (ed.model.display_units().unwrap(), ed.tool.units);
        let imperial = (Some("imperial".to_string()), Units::Imperial);
        assert!(ed.set_project_units(Units::Imperial));
        assert_eq!(now(&ed), imperial);
        ed.undo();
        assert_eq!(now(&ed), (None, Units::Metric));
        ed.redo();
        assert_eq!(now(&ed), imperial);
        assert!(!ed.set_project_units(Units::Imperial), "no second step");
    }

    #[test]
    fn the_editor_follows_stored_units_and_an_undo_gives_its_own_back() {
        let (metric, imperial) = (Units::Metric, Units::Imperial);
        let mut own = None;
        assert_eq!(followed_units(None, None, metric, &mut own), None);
        assert_eq!(followed_units(None, Some(imperial), metric, &mut own), Some(imperial));
        assert_eq!(followed_units(Some(imperial), Some(imperial), metric, &mut own), None, "the person's switch holds");
        assert_eq!(followed_units(Some(imperial), None, imperial, &mut own), Some(metric));
        assert_eq!(followed_units(None, Some(imperial), metric, &mut own), Some(imperial));
        assert_eq!(followed_units(Some(imperial), None, metric, &mut own), None, "already switched by hand");
        assert_eq!(own, None);
    }
}
