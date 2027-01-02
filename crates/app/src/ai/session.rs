// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One assistant session: `Core` on the worker thread owns the scratch `Editor`; `UiSession` on the
//! UI thread is the only place that ever changes the live model, and only through `exec::apply`.

use crate::fault::Said as _;
use super::critic_hook;
use super::fmt::{self, Reply};
use super::plan::{
    self, CompileCx, CompiledPlan, FindingRef, PlanOp, PlanState, PlanView, Targets,
};
use super::materials;
use super::preview;
use super::rows;
use super::sets::{Key, Sets};
use super::tools_read;
use super::tools_write;
use super::validate::{self, Baseline, IssueLevel, PlanIssue};
use super::AiError;
use crate::ai::ui::sent::SentEntry;
use crate::editor::{Editor, Sel};
use crate::units::Units;
use ddc_ai::catalog::{self, Access};
use ddc_ai::mcp::{McpCall, McpPolicy};
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::teardown::{Detach, ThreadOwned};
use ddc_ai::{
    CallCx, CancelToken, Conversation, ConvoEvent, ImageData, Limits, Mode, Profile, Provider,
    ToolHost, ToolOutcome, TurnEnd, UsageTotals,
};
use ddc_gen::Generator;
use ddc_model::checks::{CheckRule, Finding, RuleDef};
use ddc_model::{AuditEntry, CopyStore, MemCopies, Model, PlanCopies};
use ddc_render::Aabb;
use ddc_ui::i18n_fonts::Faces;
use serde_json::{json, Value as J};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, OnceLock};
use std::thread;
use web_time::{Duration, Instant};

const DIFF_LIMIT: usize = ddc_ai::limits::DIFF_CHARS.us();
const SYNC_GAP: Duration = Duration::from_millis(500);
const SYNC_RETRY: Duration = Duration::from_secs(5);
pub const CONFIRM_TTL: Duration = Duration::from_secs(600);
const TEXT_KEPT: usize = 2000;
/// The counts a read question gets: so many categories over so many levels.
const COUNT_CATS: usize = 12;
const COUNT_LEVELS: usize = 30;
const FINDINGS_KEPT: u32 = 5000;
/// How long closing a session may hold the UI for its worker; past it the worker is left to end alone.
const JOIN_WAIT: Duration = Duration::from_secs(2);

mod agent_draft;
mod lifecycle;
mod mcp_core;
mod mcp_info;
mod mcp_ops;
mod odd_sizes;
#[doc(hidden)]
pub mod pure_exec;
mod merge_card;
mod partial;
pub use partial::{set_gap_ms as set_partial_gap_ms, PartialMsg};
pub use lifecycle::{sweep_on_start, sweep_stale_snapshots, SNAP_STALE_AGE};

thread_local! {
    static SESSION: ThreadOwned<Option<UiSession>> = const { ThreadOwned::new(None) };
    static VIEW_RECT: Cell<Option<egui::Rect>> = const { Cell::new(None) };
    static SHOTS: RefCell<Vec<PendingShot>> = const { RefCell::new(Vec::new()) };
    /// The picture waits for the letters on screen to have their fonts (browser build).
    static SHOT_HELD: Cell<bool> = const { Cell::new(false) };
}

/// `Display` of a provider failure, with the wait the server asked for when it named one.
pub fn provider_text(e: &ddc_ai::ProviderError) -> String {
    match e {
        ddc_ai::ProviderError::RateLimited {
            retry_after_s: Some(n),
        } => format!("rate limited (retry after {n} s)"),
        other => ddc_ai::secret::redact_error_text(&other.to_string(), usize::MAX),
    }
}

/// The journal text of a person's Apply that carries an agent's items: who proposed.
pub fn apply_note(proposers: &[String]) -> Option<String> {
    if proposers.is_empty() {
        None
    } else {
        Some(format!("proposer=agent:{}; approver=user", proposers.join(",")))
    }
}

pub use agent_draft::{ops_of, queued_note, AgentDraftView, AgentOp};
pub use mcp_core::{ACTOR_PREFIX, AWAITING_APPLY, AWAITING_CARD_SAVE, POLICY_KEY};
pub(crate) use odd_sizes::odd_sizes;
pub use mcp_ops::{
    join_runner, DryRun, EnvelopeRunner, Proposal, ProposalCard, ProposalState, Proposals, Rejection,
};

#[derive(Clone, Debug, Default)]
pub struct ViewCtx {
    pub view: String,
    pub level: i64,
    pub units: Units,
    pub selection: Vec<Sel>,
    pub bounds: Option<Aabb>,
    /// What the 3D view cuts away, when it does: pictures for the model are cut the same.
    pub cut: Option<ddc_render::Clip>,
    /// Chips the person took out of the context: the note of the turn leaves them out.
    pub hide_view: bool,
    pub hide_level: bool,
    /// The placed underlays, for `underlay_on_sheets`; never part of the prompt.
    pub underlays: Vec<super::view_tools::UnderlayInfo>,
    /// The saved project file, for the version history tools; never part of the prompt.
    pub project: Option<PathBuf>,
    /// The dependent view the plan on screen is shown through: its crop region is the one cut.
    pub part: Option<i64>,
}

/// `Done`: the project lives in memory, so the UI already made the copy with `snapshot_to`.
/// `Bytes`: the same without a file (browser build), the model's own bytes.
#[derive(Clone)]
pub enum SourceCopy {
    File(PathBuf),
    Done(PathBuf),
    Bytes(Arc<[u8]>),
}

impl std::fmt::Debug for SourceCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SourceCopy::File(p) => f.debug_tuple("File").field(p).finish(),
            SourceCopy::Done(p) => f.debug_tuple("Done").field(p).finish(),
            SourceCopy::Bytes(b) => write!(f, "Bytes({} bytes)", b.len()),
        }
    }
}

/// Copies in memory have no folder for more scratch copies.
const NO_FOLDER: &str = "not available here: the session's copies are held in memory";

pub struct SessionCfg {
    pub provider: Arc<dyn Provider>,
    pub profile: Profile,
    pub limits: Limits,
    pub session: String,
    pub allow_snapshots: Arc<AtomicBool>,
    pub extra_generators: Vec<&'static dyn Generator>,
    pub extra_rules: Vec<&'static dyn CheckRule>,
    pub keep_text: bool,
    /// How long an agent's change may wait for Apply before it counts as rejected.
    pub confirm_ttl: Duration,
    /// `Draft` only for a session on an option's own copy; the live project is `Main`.
    pub target: catalog::Target,
    /// A live edit that conflicts with plan items starts one turn of the chat to draft them
    /// again (`replan::auto_text`); off where a script plays the provider.
    pub auto_replan: bool,
}

pub enum ToWorker {
    Turn {
        text: String,
        view: ViewCtx,
        mode: Mode,
        /// The live head the copy must hold, or the turn does not run.
        need: u64,
    },
    SetChecked(Vec<(u32, bool)>),
    /// The re-import this item belongs to did not land: it leaves the card.
    DropItem(u32),
    SetVariant(u32),
    AllowLarge(bool),
    /// A run without a window: offers `undo_last`, says whether the plan is applied at the end,
    /// and which last change is the assistant's own (read from the live project).
    SetRun { apply: bool, own: Result<(i64, String), String> },
    /// The limits of the next turn and the mode the plan caps follow; sent before each turn.
    SetLimits(Limits, ddc_ai::limits::Reach),
    /// The elements the Checks tab keeps of its last IDS check; sent before each turn.
    SetIdsKept(ddc_io::ids::Kept),
    /// How much the next turns ask (`ask_level`); sent before each turn.
    SetAskLevel(super::ask_level::AskLevel),
    /// Images the person attached for comparison (a picture, or the first page of a PDF).
    SetReference(Vec<ddc_ai::ImageData>),
    /// The `point_ctx` block of the next turn (from `point::message` without the text); `None` clears it.
    SetPoint(Option<String>),
    /// The elements the next turns may change (`edit_scope`); `None` lifts the limit.
    SetScope(Option<Vec<ddc_model::ElKey>>),
    /// The cheaper connection of the quick family, and whether the next turn starts with one.
    SetQuick(Option<ddc_ai::family_quick::Link>, bool),
    /// The family texts open in the family editor and not loaded; sent before each turn.
    SetOpenFamilies(Vec<super::quick_family::OpenText>),
    /// The next turn reads this attached file as a floor plan.
    SetPlanFile(Option<u32>),
    /// Attached files and the requirements the person confirmed; replaces the last ones.
    SetAttachments(Vec<Arc<super::attach::AttachData>>, Vec<ddc_io::attach::facts::Fact>),
    /// The person corrected one drafted value on the card; only the draft changes.
    SetValue {
        item: u32,
        field: super::value_edit::Field,
        value: super::value_edit::Value,
    },
    /// The person asked for a building services layout again, its building having changed.
    LayAgain(u32),
    /// The person looked at these agent items; ones that joined since stay unreviewed.
    Reviewed(Vec<u32>),
    /// `head` was read before the copy started, so an edit during the copy still reads as stale.
    Sync {
        source: SourceCopy,
        head: u64,
        /// Live rows changed since the worker's last head (`Model::plan_changes`); `None`:
        /// unknown, the whole plan is compiled again by intent.
        changes: Option<ddc_model::Changes>,
    },
    /// `stamped`: the value sources the Apply recorded on live, (cells, source); the copy
    /// records the same, so it stays the exact base of the next draft.
    Applied {
        head: u64,
        op_seq: i64,
        stamped: Option<(Vec<(String, i64, String)>, ddc_model::ValueSrc)>,
    },
    View(ViewCtx),
    /// The live editor's project file and whether it holds work that file does not.
    File {
        project: Option<std::path::PathBuf>,
        unsaved: bool,
    },
    /// Every write of the call lands in the connection's own draft, never on the live model.
    Mcp {
        call: McpCall,
        /// The project's saved yes to pictures: all a connected agent goes by.
        pictures: bool,
        /// The live head the call was made at: a copy older than this may not answer it.
        need: u64,
    },
    /// The person's picture answers for external agents, ahead of their calls.
    SetAgentPictures(super::picture_consent::Answers),
    /// Access was revoked: open groups are dropped; the drafts stay for the person.
    McpCut,
    /// The person's Discard of a connection's draft.
    AgentDiscard(String),
    /// The model moved since the draft was drawn: compile it again on the fresh copy.
    AgentRecheck(String),
    /// Another draft went into the live model: this one is checked against the rows it
    /// changed (`changes` since this draft's base); only the items it touched conflict.
    AgentRebase {
        actor: String,
        changes: ddc_model::Changes,
    },
    /// The person's ticks on the draft card.
    AgentChecked {
        actor: String,
        list: Vec<(u32, bool)>,
    },
    /// The person's Apply of draft `number` went into the live model.
    AgentApplied {
        actor: String,
        number: u32,
    },
    /// A design option merged whole or by parts: it becomes the card, compiled against live.
    Merge(Box<super::opt_merge::MergeCard>),
    Reject,
    /// The person's Apply on an `ops_propose` card: the worker hands the envelope back.
    TakeProposal(u32),
    /// How the UI thread's run of a taken card ended.
    SettleProposal {
        id: u32,
        to: ProposalState,
        /// The live head the card holds for from now on; `None` keeps its base.
        rebase: Option<u64>,
    },
    RejectProposal(u32),
    End,
}

pub enum FromWorker {
    Text(String),
    Tool {
        name: String,
        ok: Option<bool>,
        err: Option<String>,
        /// The step's number (`StepLink`), the same at its start and its end.
        seq: u32,
        /// At the end of a step: the elements the draft creates by table, after it.
        made: Option<Vec<(String, u32)>>,
    },
    Plan(Arc<PlanView>),
    Usage(UsageTotals),
    Sent(String),
    /// One model step of the turn, for the step feed and the journal export.
    Step(ddc_ai::StepRecord),
    Audit(AuditEntry),
    /// With `NeedSync`, that one goes first: who sends again on reading the error gets a new copy.
    Failed(AiError),
    Idle,
    /// The worker started a turn by itself (`replan::auto_text`): busy until its `Idle`.
    AutoTurn,
    TurnEnd(TurnEnd),
    Ready {
        base: PathBuf,
        work: PathBuf,
    },
    Preparing {
        done: u64,
        total: u64,
    },
    /// Tokens the model wrote into tool-call arguments (an estimate): progress, not a stall.
    Progress {
        tokens: u64,
    },
    Synced {
        head: u64,
    },
    NeedSync,
    Snapshot {
        max_px: u32,
        reply: mpsc::Sender<Result<ImageData, String>>,
    },
    /// Every external agent's draft with something in it; `ack` counts the person's draft
    /// messages the worker has handled. `late`: some card does not show its last write yet.
    AgentDrafts {
        list: Vec<Arc<AgentDraftView>>,
        ack: u64,
        late: bool,
    },
    McpDone,
    /// An agent's `request_apply`: the card is put before the person; only they apply.
    AgentApplyAsked {
        actor: String,
    },
    RuleDraft {
        rule: RuleDef,
        text: String,
    },
    IssueDraft(Box<ddc_model::Topic>),
    ClashReview(Box<super::coord_tool::ReviewDraft>),
    /// The draft so far while a turn runs, step by step.
    Partial(PartialMsg),
    ExportOffer {
        cat: String,
        filter: Option<String>,
        columns: Vec<String>,
        group: Option<String>,
        opts: Box<crate::ai::sched_tool::ExportOpts>,
    },
    /// Sheets offered for one DWG file: their numbers (none: all), how many, the file name.
    DwgOffer {
        numbers: Vec<String>,
        n: usize,
        path: Option<String>,
    },
    /// A family offered as a 3D file: name, type, extension (glb, step, stp), the file name.
    FamilyExportOffer {
        name: String,
        ty: Option<String>,
        ext: String,
        path: Option<String>,
    },
    /// The open project offered for saving: its file name.
    SaveOffer {
        file: String,
    },
    /// Text documents offered as one PDF: their keys.
    DocsOffer {
        keys: Vec<String>,
        /// Their titles, for the card.
        titles: String,
    },
    /// A checked family definition for the family editor; the project is not touched.
    FamilyDraft {
        name: String,
        text: String,
        base_family: Option<String>,
        /// Rounds of the repair loop used and its estimated tokens.
        repair: (u32, u64),
        /// From an external agent: waits in the person's list, never opens by itself.
        queued: bool,
    },
    /// A schedule the assistant laid out: the card opens it as the view's own.
    ScheduleMade(Box<crate::ai::sched_tool::Made>),
    /// The open `ops_propose` cards, sent whenever one changes.
    Proposals(Vec<ProposalCard>),
    /// The envelope of a card the person applies; only the UI thread runs it on live.
    ProposalTaken {
        id: u32,
        envelope: Box<ddc_ops::Envelope>,
        base_head: u64,
    },
    ProposalRefused {
        id: u32,
        code: String,
    },
    /// The answer to a Reject: where the card ended.
    ProposalEnded {
        id: u32,
        state: ProposalState,
    },
    /// The item could not take the corrected value; the draft kept the old one.
    ValueRefused {
        item: u32,
        why: String,
    },
    /// A view tool's change of the screen; the UI thread runs it, the model is not touched.
    View(super::view_tools::ViewCmd),
    /// A result that names elements: the chat shows it as a card with Show, Isolate, Select.
    Found(super::view_tools::Found),
    /// Information requirements the assistant read, or its report offered for saving.
    Req(ReqOffer),
    /// `merge_copy`: the merge window opens on this file with the assistant's picks.
    Merge(crate::collab::MergeOffer),
    /// `source_reimport`: the IFC source is re-imported as Re-import in the Origin panel does.
    Reimport(crate::source_watch::ReimportOffer),
    /// `undo_last` was called for the journal step `seq` (only a run without a window offers it).
    UndoAsked { seq: i64 },
    /// A picture was not taken; the panel asks about it or says so.
    PictureSkipped(super::picture_consent::Skip),
}

/// What `load_requirements`, `requirements_report` and `export_ids_report` hand the person;
/// nothing is stored or written to disk until they press the card's button.
#[derive(Clone, Debug)]
pub enum ReqOffer {
    Draft { rules: Vec<RuleDef>, source: String },
    Export,
    /// An IDS check report; the card renders it in the person's language when they save it.
    Ids { rep: Box<ddc_io::ids::Report>, source: String, fmt: super::ids_out::Fmt },
}

/// What the panel reads each frame; the plan itself is `UiSession::plan`.
#[derive(Clone, Debug)]
pub enum UiEvent {
    Text(String),
    Tool {
        name: String,
        ok: Option<bool>,
        /// The tool's own failure text, when it failed.
        err: Option<String>,
        /// The refusal code of that failure (`refusal::AI_CODES`), untranslated.
        code: Option<&'static str>,
        /// The failure as the model got it (cause and detail), for logs and evals.
        detail: Option<String>,
        /// The step's number: plan items it added carry it in `PlanView::origin`.
        seq: u32,
        /// At the end of a step: the elements the draft creates by table, after it.
        made: Option<Vec<(String, u32)>>,
    },
    Usage(UsageTotals),
    Sent(SentEntry),
    /// One model step ended (role, model, tokens, cost, time, tools): the step feed.
    Step(ddc_ai::StepRecord),
    Failed(AiError),
    TurnDone(TurnEnd),
    /// The plan was recompiled after the person's own edits.
    Replanned,
    /// Agent changes nobody confirmed in time left the card.
    AgentExpired,
    /// An agent asked the person to review its draft; the panel opens on the card.
    AgentApplyAsked(String),
    /// A follow-up removed every item of the card on show.
    DraftEmptied,
    /// A corrected value did not compile with its item; the card keeps the old value.
    ValueRefused {
        item: u32,
        why: String,
    },
    Preparing {
        done: u64,
        total: u64,
    },
    /// A part of the person's Apply is written: the rows so far.
    Applying(super::exec::Part),
    /// The model is writing tool-call arguments: about this many more tokens.
    Progress {
        tokens: u64,
    },
    RuleDraft {
        rule: RuleDef,
        text: String,
    },
    IssueDraft(Box<ddc_model::Topic>),
    ClashReview(Box<super::coord_tool::ReviewDraft>),
    ExportOffer {
        cat: String,
        filter: Option<String>,
        columns: Vec<String>,
        group: Option<String>,
        opts: Box<crate::ai::sched_tool::ExportOpts>,
    },
    /// Sheets offered for one DWG file: their numbers (none: all), how many, the file name.
    DwgOffer {
        numbers: Vec<String>,
        n: usize,
        path: Option<String>,
    },
    /// A family offered as a 3D file: name, type, extension (glb, step, stp), the file name.
    FamilyExportOffer {
        name: String,
        ty: Option<String>,
        ext: String,
        path: Option<String>,
    },
    /// The open project offered for saving: its file name.
    SaveOffer {
        file: String,
    },
    /// Text documents offered as one PDF: their keys.
    DocsOffer {
        keys: Vec<String>,
        /// Their titles, for the card.
        titles: String,
    },
    ScheduleMade(Box<crate::ai::sched_tool::Made>),
    FamilyDraft {
        name: String,
        text: String,
        base_family: Option<String>,
        /// Rounds of the repair loop used and its estimated tokens.
        repair: (u32, u64),
        /// From an external agent: waits in the person's list, never opens by itself.
        queued: bool,
    },
    /// The person's Apply of an `ops_propose` card ended: the journal seq, or why not.
    /// `reload_error`: the step is written and undoable, only the view did not update yet.
    ProposalApplied {
        id: u32,
        result: Result<i64, AiError>,
        reload_error: Option<String>,
    },
    /// The worker's answer to the person's Reject: where the card ended. `Approved` when its
    /// Apply had already run.
    ProposalEnded {
        id: u32,
        state: ProposalState,
    },
    View(super::view_tools::ViewCmd),
    Found(super::view_tools::Found),
    Req(ReqOffer),
    /// `undo_last` was called for the journal step `seq` (only a run without a window offers it).
    UndoAsked(i64),
}

pub struct Done {
    pub reply: Reply,
    pub images: Vec<ImageData>,
}

pub type Handler = fn(&mut Core, &J, &CallCx<'_>) -> Result<Done, String>;

/// Skipped elements named in a no-effect error, at most this many.
const NO_EFFECT_SHOWN: usize = 10;

/// The coded error of an item that would write nothing, with why each element was left out.
fn no_effect_text(skips: &[super::rel_value::Skip]) -> String {
    let none = ErrorCode::NoEffect;
    if skips.is_empty() {
        return CmdError::wire(none, "the call is valid but changes nothing: no element matched");
    }
    let shown: Vec<String> = skips
        .iter()
        .take(NO_EFFECT_SHOWN)
        .map(|s| format!("{}:{} {}", s.cat, s.id, fmt::text(&s.why)))
        .collect();
    let why = format!(
        "every matched element was left out ({}): {}",
        skips.len(),
        shown.join("; ")
    );
    CmdError::wire(none, why)
}

fn handler(name: &str) -> Option<Handler> {
    tools_read::HANDLERS
        .iter()
        .chain(tools_write::HANDLERS.iter())
        .chain(super::view_tools::HANDLERS.iter())
        .chain(super::cloud_tools::HANDLERS.iter())
        .chain(super::mep_tools::HANDLERS.iter())
        .chain(super::cover_cmds::HANDLERS.iter())
        .chain(super::conn_tools::HANDLERS.iter())
        .chain(super::project_tools::HANDLERS.iter())
        .chain(super::gen_tools::HANDLERS.iter())
        .chain(super::norm_tools::HANDLERS.iter())
        .chain(super::fam_tools::HANDLERS.iter())
        .chain(super::plant_tools::HANDLERS.iter())
        .chain(super::station_tool::HANDLERS.iter())
        .chain(super::version_tools::HANDLERS.iter())
        .chain(super::modal_tool::HANDLERS.iter())
        .find(|h| h.0 == name)
        .map(|h| h.1)
}

pub(crate) fn open_editor(path: &Path, units: Units) -> Result<Editor, AiError> {
    let mut ed = Editor::new_in_memory()?;
    ed.replace_model(Model::open_copy(&path.to_string_lossy())?)?;
    ed.set_units(units);
    Ok(ed)
}

impl Core {
    /// The address of the model in use, as the audit names it.
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }
}

/// The heart of the worker. The field order matters: connections close before `copies` removes
/// their files.
pub struct Core {
    /// As the editor last told it (`ToWorker::File`).
    pub(crate) live_file: Option<std::path::PathBuf>,
    live_unsaved: bool,
    pub ed: Editor,
    /// Session language of refusal texts the chat model reads (`refusal::langs`, else English).
    pub(crate) lang: &'static str,
    before: Option<Editor>,
    /// The shapes drawn last: the card at the end of a turn shows what its last step drew.
    shapes: partial::Shapes,
    /// Files on desktop, memory in the browser build (`MemCopies`): the same calls.
    copies: Box<dyn CopyStore>,
    pub sets: Sets,
    pub plan: PlanState,
    reach: ddc_ai::limits::Reach,
    pub view: ViewCtx,
    pub findings: HashMap<String, FindingRef>,
    next_finding: u32,
    baseline: Option<Baseline>,
    live_head: u64,
    copy_head: u64,
    /// The live head whose content the copy had at `copy_head`; 0: not known.
    copy_of: u64,
    /// Elements of the IDS checks: of the open project, shared with the Checks tab, and of a draft.
    pub(super) ids_kept: ddc_io::ids::Kept,
    pub(super) ids_draft: ddc_io::ids::Kept,
    base_seq: i64,
    rx: mpsc::Receiver<ToWorker>,
    deferred: VecDeque<ToWorker>,
    tx: mpsc::Sender<FromWorker>,
    pub gens: Vec<&'static dyn Generator>,
    pub rules: Vec<&'static dyn CheckRule>,
    /// Rows per page of a plan diff read in pages (`DIFF_LIMIT`).
    pub(crate) diff_page: usize,
    pub max_chars: usize,
    pub allow_snapshots: Arc<AtomicBool>,
    pub(crate) images: bool,
    /// Checked calls of the running batch still to come: only the last one is looked at.
    batch_left: usize,
    /// The external agent whose call runs; `None` for the chat.
    pub(super) agent: Option<String>,
    /// The person's picture answers for external agents; `None` where no window keeps any.
    pub(super) agent_pictures: Option<super::picture_consent::Answers>,
    /// The consent asked again when a picture leaves.
    pub(super) pictures: Arc<super::picture_consent::Live>,
    /// The marks of the draft as the last build step left them, with what they were read at.
    seen_marks: Option<((u64, i64), super::see_result::Marks)>,
    session: String,
    endpoint: String,
    model_name: String,
    keep_text: bool,
    /// The sheet a tool just drew on: its picture goes back with the answer.
    pub(crate) show_sheet: Option<i64>,
    /// Parts of a long `run_script` sent with `more`; empty at every turn start.
    pub script_parts: String,
    /// Floor plans `plan_rooms` laid out, for building and correcting them by id.
    pub layouts: super::plan_rooms::Layouts,
    flagged: u32,
    ack: u64,
    /// Agent items the person has not looked at since they joined the card.
    unreviewed: BTreeSet<u32>,
    pub(crate) stop: CancelToken,
    /// Per agent, the last tool its client cancelled; `draft_status` tells it once.
    pub(crate) cancelled_calls: std::collections::HashMap<String, String>,
    /// Set while an agent's call runs: its client may cancel that call alone.
    pub(crate) client_cancel: Option<CancelToken>,
    /// An idle UI paints no frames: the worker wakes it after every message.
    wake: Arc<OnceLock<egui::Context>>,
    /// The card shows a plan: emptying it has to reach the UI too.
    published: bool,
    /// How often the copy was taken back to its base: a mark of an earlier count is replayed.
    rebuilt: u64,
    /// The last recompile failed, so `plan.steps` do not describe the scratch copy.
    broken: bool,
    /// An agent's plan is on the copy: a sync must not show it as the chat's card.
    quiet: bool,
    mcp_items: BTreeMap<u32, &'static str>,
    confirm_ttl: Duration,
    /// Since when the oldest agent change waits on the card, and whose it is.
    waiting: Option<(Instant, String)>,
    /// One draft per external agent connection, apart from the chat's card.
    drafts: agent_draft::AgentDrafts,
    /// Envelopes from `ops_propose`, waiting for the person's Apply.
    pub proposals: mcp_ops::Proposals,
    pub critic_cycles: u8,
    /// Reviews of this turn that handed findings back, and every finding they told.
    pub critic_rounds: u8,
    pub critic_told: critic_hook::Seen,
    /// Findings the last critic round left open; the card shows them with the round count.
    pub critic_left: usize,
    /// Realism findings the model had before this request's first draft step; the critic does not
    /// hand them back as tasks.
    pub critic_before: Option<critic_hook::Seen>,
    /// What the last review of this turn found: the same set again is no progress.
    pub critic_last: Option<critic_hook::Seen>,
    /// The last whole-model critique by the change head it was taken at.
    pub critic_seen: Option<(u64, critic_hook::Seen)>,
    /// The write, check, fix loop of family drafts; fresh at every request.
    pub fam_repair: ddc_ai::family_repair::RepairBook,
    /// Set while an external agent's `family_draft` runs: the draft is queued for the person.
    pub fam_from_agent: bool,
    /// Family names `define_family` refused and has not accepted since.
    pub refused_families: Vec<String>,
    /// Where the quick family goes: the chat's own connection and the cheaper one, if chosen.
    pub quick: super::quick_family::Links,
    /// The next turn was asked for with the quick family button.
    pub quick_next: bool,
    /// Requests a tool made itself, until the conversation takes them.
    pub side: Vec<ddc_ai::family_quick::SideStep>,
    /// Texts of checked family drafts by id, for `load_family` with `draft`.
    pub fam_drafts: super::quick_family::Drafts,
    /// Set by `SetRun`: whether the run applies its plan by itself.
    pub run_apply: Option<bool>,
    pub run_own: Result<(i64, String), String>,
    /// The surface runs an accepted `undo_step` (a file run, an agent's draft); the chat window does not.
    pub hist_open: bool,
    /// The elements the newest plan item changed: a moved wall takes its neighbours along.
    pub last_changed: Vec<ddc_model::ElKey>,
    /// No person looks at this run (a file run, `ddc ai`): a screen-only request says so.
    pub windowless: bool,
    /// The surface has an editor history a `redo_step` may use.
    pub hist_redo: bool,
    /// The undo or redo the last call accepted, until the surface takes it.
    pub hist_ask: Option<super::history::Ask>,
    /// The language of the last request in the person's own words.
    pub run_lang: String,
    /// How much the turns ask; whether this request already had its one "decide" turn, whether
    /// one follows the turn that just ended, and the plan items the turn started with.
    pub ask: super::ask_level::AskLevel,
    pub ask_retried: bool,
    pub ask_retry: bool,
    pub ask_items0: usize,
    /// Values the `measure` tool returned this turn, each with its source.
    pub measured: Vec<(f64, &'static str)>,
    /// The tool call running now, on the reporter the task card reads (`tool_progress`).
    pub tools_now: super::tool_progress::Slot,
    /// What the person wrote in this chat; quotes are checked against it.
    pub user_words: Vec<String>,
    /// What read tools saw since the last item: it joins the next item of this turn.
    pub reads: super::readset::ReadSet,
    /// The mode of the person's last turn; an automatic turn needs a dialog to follow, and
    /// runs in `replan::AUTO_MODE` whatever this was.
    pub last_mode: Option<Mode>,
    pub auto_replan: bool,
    /// Held items an automatic turn was already started for.
    pub prompted: HashSet<u32>,
    /// Set for one `AgentRebase`: the draft replays by its conflicts, not whole.
    rebase: Option<ddc_model::Changes>,
    /// Images the person attached for comparison; `get_reference` hands them to the model.
    pub reference: Vec<ddc_ai::ImageData>,
    /// The pointed-at context that goes before the text of the next turn only.
    point: Option<String>,
    scope: Option<Vec<ddc_model::ElKey>>,
    /// The limit as the window sent it.
    scope_base: Option<Vec<ddc_model::ElKey>>,
    /// The attached file the next turn reads as a floor plan.
    plan_file: Option<u32>,
    /// A plan read for the person drafts rooms in closed spaces no label names too; the chat
    /// model's own call leaves them to place_rooms.
    pub(super) plan_spaces: bool,
    /// Files attached to the chat; tools read only the shared ones.
    pub attachments: Vec<Arc<super::attach::AttachData>>,
    /// Pictures placed under the plan by `place_underlay`; `render_plan` can draw them.
    pub placed: Vec<Arc<super::place_underlay::Placed>>,
    /// Requirements the person confirmed on the card.
    pub requirements: Vec<ddc_io::attach::facts::Fact>,
    /// Marks on the change journal and the findings that stood at each.
    pub checkpoints: super::checkpoints::Checkpoints,
    target: catalog::Target,
    /// A turn waiting for the host page's answer (browser build): what its end still needs.
    turn_wait: Option<TurnWait>,
    /// The family check the calls of the waiting step need (browser build).
    pub(super) fam_wait: Option<super::fam_wait::Wait>,
    /// The calls got every report they waited for.
    pub(super) fam_ready: bool,
    /// Generator variants built a frame each ahead of their call (browser build).
    pub(super) gen_ahead: super::gen_wait::Ahead,
    /// When the running turn began; its length goes to the log with the turn.
    turn_t0: Option<Instant>,
    /// The chat tool step running now, if any.
    step_link: Arc<StepLink>,
    /// The ghost that grows while a turn runs.
    partial: partial::Partial,
}

/// See [`Core::mark_draft`].
struct DraftMark {
    plan: PlanState,
    top: i64,
    rebuilt: u64,
}

struct TurnWait {
    kept: Option<String>,
    last: Option<ddc_ai::UsageTotals>,
}

/// Step numbers unique in the process: a new session never reuses an old chat's numbers.
static NEXT_STEP: AtomicU32 = AtomicU32::new(0);

/// The running chat tool step, shared by the event sink and the tool host on the worker thread:
/// the sink numbers the step, the host stamps the items it adds and leaves what the draft holds.
#[derive(Default)]
pub struct StepLink {
    seq: AtomicU32,
    made: std::sync::Mutex<Option<Vec<(String, u32)>>>,
    /// Tool calls of the running turn, and what it has spent against its limits.
    calls: AtomicU32,
    spend: std::sync::Mutex<Spend>,
}

/// The running turn's use of its limits, for [`StepLink::spent_share`].
#[derive(Default)]
struct Spend {
    max_calls: u32,
    max_tokens: u64,
    max_cost: Option<f64>,
    /// The session's cost when the turn started.
    cost0: Option<f64>,
    last: Option<ddc_ai::UsageTotals>,
}

impl StepLink {
    /// The limits of the turns to come.
    pub fn set_limits(&self, l: &Limits) {
        if let Ok(mut s) = self.spend.lock() {
            s.max_calls = l.max_tool_calls;
            s.max_tokens = l.max_turn_tokens;
            s.max_cost = l.max_cost;
        }
    }

    /// A turn starts: its spend counts from here.
    pub fn turn_begin(&self) {
        self.calls.store(0, Ordering::Relaxed);
        if let Ok(mut s) = self.spend.lock() {
            if let Some(c) = s.last.take().and_then(|u| u.cost) {
                s.cost0 = Some(c);
            }
        }
    }

    pub fn usage(&self, u: ddc_ai::UsageTotals) {
        if let Ok(mut s) = self.spend.lock() {
            s.last = Some(u);
        }
    }

    /// The largest share of a limit the running turn has used: tool calls, tokens or money.
    pub fn spent_share(&self) -> f64 {
        let Ok(s) = self.spend.lock() else {
            return 0.0;
        };
        let part = |used: f64, max: f64| if max > 0.0 { used / max } else { 0.0 };
        let calls = part(f64::from(self.calls.load(Ordering::Relaxed)), f64::from(s.max_calls));
        let Some(u) = s.last else {
            return calls;
        };
        let tokens = part(u.turn.budget() as f64, s.max_tokens as f64);
        let money = match (s.max_cost, u.cost) {
            (Some(max), Some(now)) => part((now - s.cost0.unwrap_or(0.0)).max(0.0), max),
            _ => 0.0,
        };
        calls.max(tokens).max(money)
    }

    /// Numbers a step that starts now.
    pub fn begin(&self) -> u32 {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let seq = NEXT_STEP.fetch_add(1, Ordering::Relaxed) + 1;
        self.seq.store(seq, Ordering::Relaxed);
        if let Ok(mut m) = self.made.lock() {
            *m = None;
        }
        seq
    }

    /// The running step's number; 0 outside a step.
    pub fn current(&self) -> u32 {
        self.seq.load(Ordering::Relaxed)
    }

    pub fn leave(&self, made: Vec<(String, u32)>) {
        if let Ok(mut m) = self.made.lock() {
            *m = Some(made);
        }
    }

    /// Ends the step: its number and what it left.
    pub fn end(&self) -> (u32, Option<Vec<(String, u32)>>) {
        let seq = self.seq.swap(0, Ordering::Relaxed);
        (seq, self.made.lock().ok().and_then(|mut m| m.take()))
    }
}

/// The conversation's events as worker messages; `last` keeps the latest usage for the audit.
fn turn_events<'a>(
    tx: mpsc::Sender<FromWorker>,
    stop: CancelToken,
    link: Arc<StepLink>,
    last: &'a mut Option<ddc_ai::UsageTotals>,
) -> impl FnMut(ConvoEvent) + 'a {
    move |e: ConvoEvent| {
        if stop.is_cancelled() {
            return;
        }
        let m = match e {
            ConvoEvent::Text(t) => FromWorker::Text(t),
            ConvoEvent::ToolStart { name } => FromWorker::Tool {
                name,
                ok: None,
                err: None,
                seq: link.begin(),
                made: None,
            },
            ConvoEvent::ToolEnd {
                name,
                is_error,
                detail,
            } => {
                let (seq, made) = link.end();
                FromWorker::Tool {
                    name,
                    ok: Some(!is_error),
                    err: detail,
                    seq,
                    made,
                }
            }
            ConvoEvent::Usage(u) => {
                *last = Some(u);
                link.usage(u);
                FromWorker::Usage(u)
            }
            ConvoEvent::Sent(s) => FromWorker::Sent(s),
            ConvoEvent::Progress { tokens } => FromWorker::Progress { tokens },
            ConvoEvent::Step(r) => FromWorker::Step(r),
        };
        let _ = tx.send(m);
    }
}

impl Core {
    /// The largest share of a limit the running turn has used (`StepLink::spent_share`).
    pub fn spent_share(&self) -> f64 {
        self.step_link.spent_share()
    }

    /// The newest journal step of the live model this copy was taken from; later steps on the
    /// copy are scratch work of plan items.
    pub fn base_op_seq(&self) -> i64 {
        self.base_seq
    }

    /// An idle UI paints no frames, and an agent's call must not wait for the next mouse move.
    pub fn send(&self, m: FromWorker) {
        // an ended session lands nothing: its UI may already belong to another project
        if self.stop.is_cancelled() {
            return;
        }
        let _ = self.tx.send(m);
        if let Some(c) = self.wake.get() {
            c.request_repaint();
        }
    }

    fn entry(
        &self,
        actor: &str,
        event: &str,
        plan: Option<String>,
        text: Option<String>,
        status: &str,
    ) -> AuditEntry {
        AuditEntry {
            session: self.session.clone(),
            actor: actor.to_string(),
            event: event.to_string(),
            endpoint: Some(self.endpoint.clone()),
            model: Some(self.model_name.clone()),
            text,
            plan,
            status: status.to_string(),
            ..AuditEntry::default()
        }
    }

    /// The worker only reports: the audit is written by the UI thread into the live file.
    pub fn audit(&self, event: &str, plan: Option<String>, text: Option<String>, status: &str) {
        self.audit_as("assistant", event, plan, text, status);
    }

    pub fn audit_as(
        &self,
        actor: &str,
        event: &str,
        plan: Option<String>,
        text: Option<String>,
        status: &str,
    ) {
        self.send(FromWorker::Audit(
            self.entry(actor, event, plan, text, status),
        ));
    }

    /// Marks for a new frozen set. With a plan on the copy a row shows the plan's own edits, not
    /// what the live model holds, so such a set is checked by category only.
    pub fn marks_of(&self, keys: &[Key]) -> Vec<u32> {
        if !self.plan.items.is_empty() {
            return vec![];
        }
        let now = rows::marks(&self.ed);
        keys.iter()
            .map(|k| now.get(&(k.table(), k.id)).map_or(0, |x| x.1))
            .collect()
    }

    pub fn selection_keys(&self) -> Vec<Key> {
        let door = |id: i64| match self.ed.model.opening_kind(id).as_deref() {
            Ok("window") => "window",
            _ => "door",
        };
        self.view
            .selection
            .iter()
            .filter_map(|s| {
                rows::key_of_sel(*s, &door).or_else(|| {
                    let (Sel::Ext(_, id) | Sel::Anno(id)) = *s else { return None };
                    let f = crate::elem::of_sel(*s)?;
                    Some(Key { cat: super::sets::ref_cat(f.table)?, id })
                })
            })
            .collect()
    }

    pub fn remember_finding(&mut self, f: &Finding) -> String {
        self.next_finding += 1;
        let id = format!("f{}", self.next_finding);
        self.findings.insert(
            id.clone(),
            FindingRef {
                id: id.clone(),
                rule: f.rule.to_string(),
                key: f.key(),
                elements: f.elements.clone(),
                fix: f.fix.clone(),
            },
        );
        if let Some(old) = self.next_finding.checked_sub(FINDINGS_KEPT) {
            self.findings.remove(&format!("f{old}"));
        }
        id
    }

    pub fn resolve_target(&mut self, t: &Targets) -> Result<Vec<Key>, plan::PlanError> {
        let cx = CompileCx {
            ed: &mut self.ed,
            slots: &mut self.plan.slots,
            sets: &self.sets,
            gens: &self.gens,
            rules: &self.rules,
            declared: HashSet::new(),
            skips: vec![],
        };
        let (keys, reads) = super::readset::record(|| plan::resolve(&cx, t));
        self.reads.merge(reads);
        keys
    }

    /// Base snapshot and the folder for design option copies of this session.
    pub fn option_paths(&self) -> Result<(PathBuf, PathBuf), String> {
        let dir = self.copies.dir().ok_or(NO_FOLDER)?;
        Ok((self.copies.base().to_path_buf(), dir.join("options")))
    }

    /// The folder for agents' dry runs; copies in memory have none.
    pub(super) fn scratch_dir(&self) -> Result<PathBuf, String> {
        Ok(self.copies.dir().ok_or(NO_FOLDER)?.to_path_buf())
    }

    /// Items added since item `before` belong to the running chat step; the step leaves what
    /// the draft now creates for the status line.
    pub(crate) fn stamp_step(&mut self, before: u32) {
        let seq = self.step_link.current();
        if seq == 0 {
            return;
        }
        for it in self.plan.items.iter().filter(|i| i.id > before) {
            self.plan.origin.entry(it.id).or_insert(seq);
        }
        self.step_link.leave(self.plan.made_by_table());
    }

    pub fn next_item_id(&self) -> u32 {
        self.plan.next_item + 1
    }

    fn ensure_baseline(&mut self) -> Result<(), AiError> {
        if self.baseline.is_none() {
            self.baseline = Some(Baseline::capture(&self.ed.model)?);
        }
        Ok(())
    }

    /// Takes item `id` back when it is the whole plan and every row is as the base holds it;
    /// after other items it stays, it may take one of them back. Unknown counts as changed.
    pub(super) fn take_back_unchanged(&mut self, id: u32) -> Result<bool, String> {
        let alone = matches!(self.plan.items.as_slice(), [it] if it.id == id);
        if !alone || !self.ed.model.same_content(self.copies.base()).unwrap_or(false) {
            return Ok(false);
        }
        self.plan.items.clear();
        self.plan.slot_owner.retain(|_, owner| *owner != id);
        self.replan().map_err(|e| e.to_string())?;
        Ok(true)
    }

    /// Refuses an operation that names something outside `scope`; else the scope with its parts.
    fn scope_check(
        &mut self,
        scope: &[ddc_model::ElKey],
        op: &PlanOp,
    ) -> Result<(Vec<ddc_model::ElKey>, std::collections::BTreeSet<ddc_model::ElKey>), String> {
        use super::edit_scope::{named, Named};
        let inside = super::edit_scope::closure(&self.ed.model, scope)?;
        let asked: Vec<ddc_model::ElKey> = match named(op) {
            Named::Targets(all) => {
                let mut keys = vec![];
                for t in all {
                    keys.extend(self.resolve_target(t).map_err(|e| e.0)?.iter().map(super::sets::Key::el));
                }
                keys
            }
            Named::Keys(keys) => keys,
            Named::Nothing => vec![],
            Named::Geometry(slot0, ops) => match super::edit_scope::geometry_targets(slot0, ops) {
                Some(keys) => keys,
                None => return Err(self.scope_refusal(scope, &[])),
            },
            Named::Anywhere => return Err(self.scope_refusal(scope, &[])),
        };
        let beyond: Vec<_> = asked.into_iter().filter(|k| !inside.contains(k)).collect();
        if !beyond.is_empty() {
            return Err(self.scope_refusal(scope, &beyond));
        }
        Ok((scope.to_vec(), super::edit_scope::with_annotations(&self.ed.model, &inside)?))
    }

    /// Says the refusal to the person in the chat; the returned text goes to the model.
    fn scope_refusal(&mut self, scope: &[ddc_model::ElKey], beyond: &[ddc_model::ElKey]) -> String {
        let only = super::edit_scope::names(scope);
        let line = crate::tr("ai.sel_edit.refused", &[("only", &only)]);
        self.send(FromWorker::Text(format!("\n\n{line}\n\n")));
        let other = super::edit_scope::names(beyond);
        format!("refused: the edit is limited to {only}; this would change {}", if other.is_empty() { "other things" } else { &other })
    }

    /// Runs the operation on the scratch copy at once; a failure leaves neither item nor change.
    pub fn add_item(
        &mut self,
        title: String,
        why: String,
        op: PlanOp,
        actor: &str,
    ) -> Result<(u32, (usize, usize, usize)), String> {
        self.ensure_baseline().map_err(|e| e.to_string())?;
        let id = self.next_item_id();
        let mut depends_on = self.plan.depends_of(&op);
        depends_on.extend(self.plan.depends_on_created(&op, &self.sets));
        depends_on.sort_unstable();
        depends_on.dedup();
        let limit = match self.scope.clone() {
            Some(scope) => Some(self.scope_check(&scope, &op)?),
            None => None,
        };
        let head = self.ed.model.change_head();
        let top = self.ed.model.op_top().map_err(|e| e.to_string())?;
        let slots = self.plan.slots.clone();
        let meta = self.ed.model.meta_values().map_err(|e| e.to_string())?;
        let runs = plan::runs_of(&self.ed, &op);
        let mut cx = CompileCx {
            ed: &mut self.ed,
            slots: &mut self.plan.slots,
            sets: &self.sets,
            gens: &self.gens,
            rules: &self.rules,
            declared: HashSet::new(),
            skips: vec![],
        };
        let span = ddc_model::perf::span("draft.compile");
        let ((compiled, compile_reads), torn) =
            ddc_model::with_deferred_follow(|| super::readset::record(|| plan::compile_one(&mut cx, &op)));
        drop(span);
        let declared = std::mem::take(&mut cx.declared);
        let skips = std::mem::take(&mut cx.skips);
        self.plan.torn.extend(torn);
        let steps = match compiled {
            Ok(s) => s,
            Err(e) => {
                self.plan.slot_owner.retain(|_, owner| *owner != id);
                self.audit_as(
                    actor,
                    "tool_write",
                    None,
                    plan::audit_text(&title, &why),
                    "failed",
                );
                // every element was left out: name each one and why
                let none = CmdError::from_text(&e.0).code == ErrorCode::NoEffect;
                return Err(if none && !skips.is_empty() { no_effect_text(&skips) } else { e.0 });
            }
        };
        let touched = self.ed.model.changes_since(head);
        // a valid call that writes nothing is reported, never kept as an empty item
        // a setting of the project is kept in `meta`, which the changed rows leave out
        let no_settings = self.ed.model.meta_values().is_ok_and(|now| now == meta);
        if touched.is_empty() && no_settings && !matches!(op, PlanOp::Tool(super::modify_plan::ToolAct::Picture(_))) {
            self.plan.slots = slots;
            self.plan.slot_owner.retain(|_, owner| *owner != id);
            self.audit_as(
                actor,
                "tool_write",
                None,
                plan::audit_text(&title, &why),
                "failed",
            );
            return Err(no_effect_text(&skips));
        }
        let geometry = matches!(op, PlanOp::Geometry { .. });
        let mut tally = plan::ItemTally::new(&steps);
        if !self.plan.items.is_empty() {
            tally = tally.after_others(&touched);
        }
        let mut beyond: Vec<ddc_model::ElKey> = vec![];
        let read = match &limit {
            Some((scope, before)) => super::edit_scope::closure(&self.ed.model, scope).and_then(|after| {
                self.ed
                    .model
                    .diff_pages(self.copies.base(), &touched, self.diff_page, &mut |page| {
                        beyond.extend(page.rows.iter().filter_map(|r| super::edit_scope::outside(r, before, &after, geometry)));
                        tally.add(&page)
                    })
                    .map_err(|e| e.to_string())
            }),
            None => self
                .ed
                .model
                .diff_pages(self.copies.base(), &touched, self.diff_page, &mut |page| tally.add(&page))
                .map_err(|e| e.to_string()),
        };
        let read = match (read, beyond.is_empty(), &limit) {
            (Ok(_), false, Some((scope, _))) => Err(self.scope_refusal(scope, &beyond)),
            (read, ..) => read.map(|_| ()),
        };
        match read {
            Ok(()) => {}
            Err(e) => {
                // an item the model hears failed must not stay on the copy
                let undone = self
                    .ed
                    .model
                    .rollback_to(top)
                    .map_err(AiError::from)
                    .and_then(|_| self.ed.reload().map_err(AiError::from));
                if let Err(u) = undone {
                    self.broken = true;
                    self.send(FromWorker::NeedSync);
                    self.send(FromWorker::Failed(u));
                }
                self.plan.slots = slots;
                self.plan.slot_owner.retain(|_, owner| *owner != id);
                self.audit_as(
                    actor,
                    "tool_write",
                    None,
                    plan::audit_text(&title, &why),
                    "failed",
                );
                return Err(e);
            }
        };
        self.last_changed = tally.changed();
        let counts = tally.finish(&self.plan, &touched);
        let made: HashSet<ddc_model::ElKey> =
            steps.iter().flat_map(super::exec::created_keys).collect();
        // a converted or cut element lives on in what the call made of it
        if let (true, Some(scope)) = (geometry, &mut self.scope) {
            scope.extend(made.iter().cloned());
        }
        self.plan.next_item = id;
        self.plan.units.insert(id, self.ed.tool.units);
        self.plan.steps.push((id, steps));
        self.plan.declared.insert(id, declared);
        if !skips.is_empty() {
            self.plan.skips.insert(id, skips);
        }
        if let Some(n) = runs.and_then(|before| plan::redrawn(&self.ed, &before)) {
            self.plan.redrawn.insert(id, n);
        }
        let mut reads = std::mem::take(&mut self.reads);
        reads.merge(compile_reads);
        reads.merge(plan::named_reads(&op, &self.sets));
        let writes = super::readset::ReadSet::from_changes_except(&touched, &made);
        let sets = super::readset::ItemSets {
            fp: super::conflict::written_fp(self.ed.model.sql(), &writes),
            reads,
            writes,
            base: self.live_head,
        };
        let item = plan::PlanItem {
            id,
            title: title.clone(),
            why: why.clone(),
            op,
            checked: true,
            depends_on,
            actor: actor.to_string(),
            conflict: None,
            sets: Arc::new(sets),
        };
        super::replan::place(&mut self.plan, item);
        let entry = self.entry(
            actor,
            "tool_write",
            Some(format!("{id}: +{} ~{} -{}", counts.0, counts.1, counts.2)),
            plan::audit_text(&title, &why),
            "ok",
        );
        self.send(FromWorker::Audit(entry));
        Ok((id, counts))
    }

    /// After this the scratch copy equals the base, by proof rather than by trust in the journal.
    pub fn rollback(&mut self) -> Result<(), AiError> {
        self.rebuilt += 1;
        self.ed.model.rollback_to(self.base_seq)?;
        self.ed.reload()?;
        let touched = self.ed.model.changes_since(self.copy_head);
        if !self
            .ed
            .model
            .diff_from(self.copies.base(), &touched, 1)?
            .rows
            .is_empty()
        {
            self.close_scratch()?;
            self.copies.reset_work()?;
            self.open_scratch()?;
        }
        Ok(())
    }

    /// A failure leaves the old steps behind: `broken` keeps them from being applied until a new
    /// copy of the live model brings the scratch back to a known state.
    pub fn replan(&mut self) -> Result<(), AiError> {
        let res = self.rollback().and_then(|()| {
            plan::replay(
                &mut self.plan,
                &mut self.ed,
                &self.sets,
                &self.gens,
                &self.rules,
            )
            .map_err(AiError::from)
        });
        self.broken = res.is_err();
        if self.broken {
            self.send(FromWorker::NeedSync);
        }
        res
    }

    /// The draft as it is before a call that may change it.
    fn mark_draft(&self) -> Option<DraftMark> {
        Some(DraftMark { plan: self.plan.clone(), top: self.ed.model.op_top().ok()?, rebuilt: self.rebuilt })
    }

    /// Takes back all a stopped call did to the draft, its finished items too: a person reads
    /// one call as one step, and the model is told nothing of it is in the draft.
    fn restore_draft(&mut self, was: DraftMark) {
        ddc_geom::cancel::shielded(|| {
            self.plan = was.plan;
            let back = if self.rebuilt == was.rebuilt && !self.broken {
                self.ed
                    .model
                    .rollback_to(was.top)
                    .and_then(|_| self.ed.reload())
                    .map_err(AiError::from)
            } else {
                self.replan()
            };
            if let Err(e) = back {
                self.broken = true;
                self.send(FromWorker::NeedSync);
                self.send(FromWorker::Failed(e));
            }
        });
    }

    fn close_scratch(&mut self) -> Result<(), AiError> {
        self.ed.replace_model(Model::open(":memory:")?)?;
        Ok(())
    }

    fn open_scratch(&mut self) -> Result<(), AiError> {
        let mut work = Model::open_copy(&self.copies.work().to_string_lossy())?;
        // a throwaway copy, made again from the live model after a crash: its commits (one
        // per drafted operation) need not wait for the disk
        work.sql()
            .execute_batch("PRAGMA synchronous=OFF")
            .map_err(ddc_model::Error::from)?;
        // the end of the session, or the stop of the tool call that runs now; a sync between calls
        // has no call to stop
        let stop = self.stop.clone();
        work.set_stop(Some(Arc::new(move || stop.is_cancelled() || ddc_geom::cancel::requested())));
        self.ed.replace_model(work)?;
        self.ed.set_units(self.view.units);
        let _open = crate::dependent_ui::Keep::new();
        self.ed.set_level(self.view.level);
        self.copy_head = self.ed.model.change_head();
        self.base_seq = self.ed.model.op_top()?;
        self.rebuilt += 1;
        Ok(())
    }

    /// The live head whose content the copy has now; `None` for a draft.
    pub(super) fn head_of_copy(&self) -> Option<u64> {
        (self.copy_of != 0 && self.plan.items.is_empty() && self.ed.model.change_head() == self.copy_head).then_some(self.copy_of)
    }

    fn set_view(&mut self, view: ViewCtx) {
        if view.units != self.view.units {
            self.ed.set_units(view.units);
        }
        if view.level != self.view.level {
            let _open = crate::dependent_ui::Keep::new();
            self.ed.set_level(view.level);
        }
        self.view = view;
    }

    /// Validation of a page of what the plan changed: the checks of the whole model run with the
    /// first page, the later pages add the checks of their own rows. The rule findings of all
    /// pages go to `rules`, capped for the whole plan: the card's issues and the critic's tasks.
    fn plan_checks(
        &self,
        b: &Baseline,
        diff: &[plan::ElemDiff],
        first: bool,
        rules: &mut validate::RuleFindings,
    ) -> Vec<PlanIssue> {
        let span = ddc_model::perf::span("draft.view.validate");
        let issues = if first {
            validate::validate(&self.ed, b, diff)
        } else {
            validate::validate_page(&self.ed, b, diff)
        };
        drop(span);
        let _s = ddc_model::perf::span("draft.view.rules");
        rules.add(&self.ed.model, &plan::all_rules(&self.rules), diff);
        issues
    }

    /// Tells this session's window that a picture was not taken: no consent, or a `blind` model.
    pub(super) fn picture_skipped(&self, blind: bool) {
        use super::picture_consent::Skip;
        self.send(FromWorker::PictureSkipped(match &self.agent {
            Some(a) => Skip::Agent(a.clone()),
            None if blind => Skip::Blind,
            None => Skip::Chat,
        }));
    }

    /// What tells the draft from the live model now, by element: equal marks, equal elements.
    /// The compare of the step before is reused while nothing was written since.
    /// `None` when the rows could not be compared.
    pub(super) fn draft_marks(&mut self) -> Option<super::see_result::Marks> {
        let writes = self.ed.model.sql().query_row("SELECT total_changes()", [], |r| r.get::<_, i64>(0)).ok()?;
        let at = (self.copy_head, writes);
        if let Some((_, m)) = self.seen_marks.as_ref().filter(|m| m.0 == at) {
            return Some(m.clone());
        }
        let _s = ddc_model::perf::span("ai.see_result.marks");
        let touched = self.draft_changes();
        let mut marks = super::see_result::Marks::new();
        if !touched.is_empty() {
            let mut page = |d: ddc_model::ModelDiff| super::see_result::mark_rows(&d, &mut marks);
            self.ed.model.diff_pages(self.copies.base(), &touched, self.diff_page, &mut page).ok()?;
        }
        self.seen_marks = Some((at, marks.clone()));
        Some(marks)
    }

    pub fn draft_changes(&self) -> ddc_model::Changes {
        self.ed.model.changes_since(self.copy_head)
    }

    /// Family rules of what the draft changed, within the budget of one reply.
    pub(super) fn family_rule_findings(&self) -> Vec<ddc_model::checks::Finding> {
        let c = self.draft_changes();
        let touched: Vec<(String, i64)> = ["comp", "comp_family", "comp_type", "wall", "wall_type"]
            .iter()
            .flat_map(|t| c.ids(t).map(move |id| (t.to_string(), id)))
            .collect();
        ddc_model::checks::family_rules_touched(&self.ed.model, &touched, ddc_model::checks::AFTER_CHANGE_BUDGET)
            .unwrap_or_default()
    }

    /// The plan checks on the copy as it stands after a draft step; empty before a baseline.
    pub fn check_issues(&self) -> Vec<PlanIssue> {
        let Some(b) = self.baseline.as_ref().filter(|_| !self.broken) else {
            return vec![];
        };
        let touched = self.ed.model.changes_since(self.copy_head);
        let reused = plan::reused_ids(&self.plan);
        let mut issues = vec![];
        let mut rules = validate::RuleFindings::default();
        let mut first = true;
        let read = self.ed.model.diff_pages(self.copies.base(), &touched, self.diff_page, &mut |raw| {
            let page = plan::split_reused(plan::group_diff(&raw), &reused);
            issues.extend(self.plan_checks(b, &page, std::mem::take(&mut first), &mut rules))
        });
        if read.is_err() {
            return vec![];
        }
        rules.extend(self.family_rule_findings());
        issues.extend(rules.finish());
        issues
    }

    /// What the checks found is kept with the variant on show, for the comparison of variants.
    fn note_variant_audit(&mut self, issues: &[PlanIssue]) {
        let (blocks, warns) = audit_counts(issues);
        let on = self.plan.variant;
        if let Some(v) = self.plan.variants.iter_mut().find(|v| v.id == on) {
            v.audit = Some((blocks, warns));
        }
    }

    /// The full picture of the plan on the scratch copy.
    pub fn build_view(&mut self, with_preview: bool) -> Result<PlanView, AiError> {
        let _s = ddc_model::perf::span("draft.view");
        if self.broken && !self.plan.items.is_empty() {
            let mut v = self.empty_view();
            v.items = self.plan.items.clone();
            v.issues = vec![validate::replan_issue()];
            v.variants = self.plan.variants.clone();
            v.variant = self.plan.variant;
            return Ok(v);
        }
        let span = ddc_model::perf::span("draft.view.diff");
        let touched = self.ed.model.changes_since(self.copy_head);
        let reused = plan::reused_ids(&self.plan);
        // the first page is the card; the later ones are counted and checked, then dropped
        let mut first: Option<(Vec<plan::ElemDiff>, bool, usize)> = None;
        let mut tally = validate::Tally::default();
        let mut later: Vec<PlanIssue> = vec![];
        let mut rules = validate::RuleFindings::default();
        let scan = self.ed.model.diff_pages(self.copies.base(), &touched, self.diff_page, &mut |raw| {
            let page = plan::split_reused(plan::group_diff(&raw), &reused);
            tally.add(&page);
            if first.is_none() {
                // the card's own page is validated below, once its rows know their items
                if self.baseline.is_some() {
                    rules.add(&self.ed.model, &plan::all_rules(&self.rules), &page);
                }
                first = Some((page, raw.truncated, raw.rows.len()));
            } else if let Some(b) = &self.baseline {
                later.extend(self.plan_checks(b, &page, false, &mut rules));
            }
        })?;
        let (mut diff, truncated, shown_rows) = first.unwrap_or_default();
        drop(span);
        let span = ddc_model::perf::span("draft.view.group");
        let secondary = plan::attribute(&mut diff, &self.plan, &self.ed);
        drop(span);
        let mut issues: Vec<PlanIssue> = vec![];
        let mut qty = vec![];
        if let Some(b) = &self.baseline {
            issues = {
                let _s = ddc_model::perf::span("draft.view.validate");
                validate::validate(&self.ed, b, &diff)
            };
            issues.extend(later);
            rules.extend(self.family_rule_findings());
            issues.extend(rules.finish());
            issues.extend(materials::issues(&self.plan.items, &b.material_names));
            let _q = ddc_model::perf::span("draft.view.qty");
            qty = validate::qty_deltas(&self.ed.model, b)?;
        }
        let caps = validate::PlanCaps::read(&self.ed.model).under(&self.ed.model, self.reach);
        issues.extend(gate_issues_sized(&caps, self.target, &self.plan, tally.size));
        let mut mass = validate::mass_issues_of(&self.ed.model, &tally, self.plan.allow_large);
        let (torn, many) = super::rel_value::torn_issues(&self.ed.model, &self.plan.torn, self.plan.allow_large);
        issues.extend(torn);
        mass.extend(many);
        if self.target == catalog::Target::Main {
            issues.extend(mass.iter().cloned());
        }
        // once ticked the blocks are gone: the card and its checkbox still say what is deleted
        if self.plan.allow_large && !mass.iter().any(|i| i.text_key == "ai.issue.wipe") {
            let asked = validate::mass_issues_of(&self.ed.model, &tally, false);
            let over = (tally.size.deleted > caps.delete_above).then_some(tally.size.deleted);
            if let Some(n) = super::receipt::mass_blocked(&asked).map(|m| m.0).or(over) {
                issues.push(PlanIssue {
                    level: IssueLevel::Warn,
                    item: None,
                    el: None,
                    text_key: "ai.issue.delete_allowed",
                    args: vec![n.to_string()],
                    names: vec![],
                });
            }
        }
        // a deletion the person has to confirm says which runs are only drawn anew
        if !validate::mass_issues_of(&self.ed.model, &tally, false).is_empty() || tally.size.deleted > caps.delete_above {
            issues.extend(super::rel_value::run_issues(&self.plan, tally.size.deleted));
        }
        issues.extend(super::rel_value::skip_issues(&self.plan));
        issues.extend(validate::truncation_issues(shown_rows, scan.total));
        self.note_variant_audit(&issues);
        let span = ddc_model::perf::span("draft.view.preview");
        let shown = if with_preview && !diff.is_empty() {
            self.shapes_of(&diff, preview::max_elements())?
        } else {
            preview::PreviewSet::default()
        };
        drop(span);
        let _t = ddc_model::perf::span("draft.view.tail");
        // model text reaches the card here: nothing in it may hide or reorder what the person reads
        for c in diff.iter_mut().flat_map(|e| e.cells.iter_mut()) {
            c.col = fmt::visible(&c.col);
            c.before = c.before.as_deref().map(fmt::visible);
            c.after = c.after.as_deref().map(fmt::visible);
        }
        for a in issues.iter_mut().flat_map(|i| i.args.iter_mut()) {
            *a = fmt::visible(a);
        }
        for q in &mut qty {
            q.key = fmt::visible(&q.key);
        }
        // no visible change means no undo step: the run_op would have nothing to record; a
        // verified mark is a real step the card does not list as a row (value_src is not diffed)
        let marks_only = !touched.all && touched.rows.contains_key(ddc_model::value_src::TABLE);
        let mut compiled = self.plan.compiled(self.live_head);
        if diff.is_empty() && !marks_only {
            // a drafted picture is no row of the diff and is still to be laid
            compiled.steps = Arc::new(compiled.steps.iter().filter(|s| matches!(s, super::exec::ModelStep::Picture(_))).cloned().collect());
        }
        let mut main_issues = if self.target == catalog::Target::Main {
            vec![]
        } else {
            gate_issues_sized(&caps, catalog::Target::Main, &self.plan, tally.size)
        };
        if self.target != catalog::Target::Main {
            main_issues.extend(mass);
        }
        Ok(PlanView {
            items: self.plan.items.clone(),
            diff,
            secondary,
            qty,
            issues,
            main_issues,
            preview: Arc::new(shown),
            compiled,
            stale: false,
            variants: self.plan.variants.clone(),
            variant: self.plan.variant,
            truncated,
            scan,
            flagged: self.flagged,
            ack: self.ack,
            gated: self.target,
            allow_large: self.plan.allow_large,
            unreviewed: self
                .unreviewed
                .iter()
                .copied()
                .filter(|id| self.plan.items.iter().any(|i| i.id == *id))
                .collect(),
            expires_in: self.confirm_time_left(),
            // dropping every item drops the files with them
            deliver: self.plan.deliver.filter(|_| !self.plan.items.is_empty()).map(|o| {
                let gone = self.plan.deliver_item.is_some_and(|id| !self.plan.items.iter().any(|i| i.id == id && i.checked));
                if gone { crate::deliver::Outputs { pdf: false, ifc: false, ..o } } else { o }
            }),
            self_check: critic_hook::self_check(self),
            origin: self.plan.origin_of_items(),
        })
    }

    fn empty_view(&self) -> PlanView {
        PlanView {
            items: vec![],
            diff: vec![],
            secondary: 0,
            qty: vec![],
            issues: vec![],
            main_issues: vec![],
            preview: Arc::new(preview::PreviewSet::default()),
            compiled: CompiledPlan {
                base_head: self.live_head,
                steps: Arc::new(vec![]),
            },
            stale: false,
            variants: vec![],
            variant: 0,
            truncated: false,
            scan: ddc_model::DiffScan::default(),
            flagged: self.flagged,
            ack: self.ack,
            gated: self.target,
            allow_large: self.plan.allow_large,
            unreviewed: vec![],
            expires_in: None,
            deliver: None,
            self_check: None,
            origin: Default::default(),
        }
    }

    fn publish(&mut self) {
        self.partial.note_card();
        match self.build_view(true) {
            Ok(v) => {
                self.published = !v.items.is_empty();
                self.send(FromWorker::Plan(Arc::new(v)));
            }
            Err(e) => {
                self.send(FromWorker::Failed(e));
                // the old card must not stay appliable once its plan cannot be described
                let v = self.empty_view();
                self.send(FromWorker::Plan(Arc::new(v)));
            }
        }
    }

    fn publish_shown(&mut self) {
        if !self.quiet && (!self.plan.items.is_empty() || self.published) {
            self.publish();
        }
    }

    fn refresh(&mut self) {
        if let Err(e) = self.replan() {
            self.send(FromWorker::Failed(e));
        }
        self.publish();
    }

    /// Item and slot numbers keep counting: the conversation may still mention the old ones.
    fn clear_plan(&mut self) {
        self.plan = PlanState {
            next_item: self.plan.next_item,
            next_slot: self.plan.next_slot,
            ..PlanState::default()
        };
    }

    fn take_copy(&mut self, source: SourceCopy) -> Result<(), AiError> {
        let tx = self.tx.clone();
        let stop = self.stop.clone();
        match source {
            SourceCopy::File(p) => {
                self.copies.prepare(&p, &mut |done, total| {
                    let _ = tx.send(FromWorker::Preparing { done, total });
                    !stop.is_cancelled()
                })?;
            }
            SourceCopy::Done(p) => {
                self.copies.adopt(&p)?;
            }
            SourceCopy::Bytes(b) => {
                self.copies.adopt_bytes(&b)?;
            }
        }
        Ok(())
    }

    /// A new copy of the live model, then the plan again by intent: filters are recalculated and
    /// references to what is gone become conflicts of their items.
    fn sync(
        &mut self,
        source: SourceCopy,
        head: u64,
        changes: Option<ddc_model::Changes>,
    ) -> Result<(), AiError> {
        self.broken = true;
        self.before = None;
        self.shapes = Default::default();
        self.close_scratch()?;
        let copied = self.take_copy(source);
        self.open_scratch()?;
        copied?;
        (self.live_head, self.copy_of) = (head, head);
        self.baseline = None;
        if self.sets.wants_marks() {
            let now = rows::marks(&self.ed);
            self.sets.revalidate(&now);
        }
        if !self.plan.items.is_empty() {
            self.ensure_baseline()?;
            match changes {
                // only the items the change touched conflict; the rest replay as they were
                Some(ch) if !ch.all => {
                    let conn = self.ed.model.sql();
                    let hit = super::conflict::conflicts_named(
                        &self.plan.items,
                        &ch,
                        &|t, id| super::conflict::row_gone(conn, t, id),
                        &|id| super::conflict::level_name(conn, id),
                    );
                    let hit = super::services::without_layouts(&self.plan.items, hit);
                    super::conflict::hold(&mut self.plan, hit, &self.sets);
                    plan::replay_checked(
                        &mut self.plan,
                        &mut self.ed,
                        &self.sets,
                        &self.gens,
                        &self.rules,
                        head,
                    )?;
                }
                // project settings, a lost window or unknown: the whole plan again by intent
                _ => plan::replay(
                    &mut self.plan,
                    &mut self.ed,
                    &self.sets,
                    &self.gens,
                    &self.rules,
                )?,
            }
        }
        self.broken = false;
        Ok(())
    }

    /// `between`: a turn is running, so no automatic turn starts from here.
    fn on_sync(
        &mut self,
        source: SourceCopy,
        head: u64,
        changes: Option<ddc_model::Changes>,
        between: bool,
    ) {
        match self.sync(source, head, changes) {
            Ok(()) => {
                // the UI hears of the turn before the copy, so it never reads as idle between
                // auto_text marks the items prompted: asked mid-turn, the turn's end would skip them
                // before any turn the items are still marked, so the first turn's end does not replan them
                let text = (!between).then(|| super::replan::auto_text(self)).flatten();
                if let Some(text) = text.filter(|_| self.last_mode.is_some()) {
                    self.send(FromWorker::AutoTurn);
                    let view = self.view.clone();
                    let mode = super::replan::AUTO_MODE;
                    self.deferred.push_front(ToWorker::Turn { text, view, mode, need: self.live_head });
                }
                self.send(FromWorker::Synced { head });
                self.publish_shown();
            }
            Err(e) => {
                self.send(FromWorker::NeedSync);
                self.send(FromWorker::Failed(e));
                self.publish_shown();
            }
        }
    }

    /// The live model took the plan, so the scratch copy is the new base.
    fn on_applied(
        &mut self,
        head: u64,
        stamped: Option<(Vec<(String, i64, String)>, ddc_model::ValueSrc)>,
    ) {
        let _s = ddc_model::perf::span("worker.applied");
        self.before = None;
        self.shapes = Default::default();
        let mut res = Ok(());
        if let Some((cells, src)) = &stamped {
            let _s = ddc_model::perf::span("worker.applied.stamp");
            let refs: Vec<(&str, i64, &str)> =
                cells.iter().map(|(t, id, n)| (t.as_str(), *id, n.as_str())).collect();
            res = self.ed.model.record_value_src(&refs, src).map(|_| ());
        }
        self.copy_of = 0;
        // a copy without the Apply's records is not the live model: never promote it
        let promote = ddc_model::perf::span("worker.applied.promote");
        match res.and_then(|()| self.copies.promote_work(&self.ed.model)) {
            Ok(()) => (self.live_head, self.copy_of) = (head, head),
            // the head stays behind: what needs the applied model waits for the fresh copy
            Err(e) => {
                self.send(FromWorker::NeedSync);
                self.send(FromWorker::Failed(e.into()));
            }
        }
        drop(promote);
        self.copy_head = self.ed.model.change_head();
        self.base_seq = self.ed.model.op_top().unwrap_or(self.base_seq);
        self.baseline = None;
        self.clear_plan();
        self.published = false;
        if self.sets.wants_marks() {
            let _s = ddc_model::perf::span("worker.applied.marks");
            let now = rows::marks(&self.ed);
            self.sets.remark(&now);
        }
    }

    fn next_msg(&mut self) -> Option<ToWorker> {
        loop {
            self.draw_due_views();
            if let Some(m) = self.deferred.pop_front() {
                return Some(m);
            }
            let wake = match (self.confirm_time_left(), self.views_due()) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let Some(left) = wake else {
                return self.rx.recv().ok();
            };
            match self.rx.recv_timeout(left) {
                Ok(m) => return Some(m),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if self.confirm_time_left() == Some(Duration::ZERO) {
                        self.expire_waiting();
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    /// Between tool calls only a new copy is taken at once; everything else waits for the turn.
    fn drain_inbox(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                ToWorker::Sync {
                    source,
                    head,
                    changes,
                } => self.on_sync(source, head, changes, true),
                ToWorker::File { project, unsaved } => (self.live_file, self.live_unsaved) = (project, unsaved),
                other => self.deferred.push_back(other),
            }
        }
    }

    /// Shared by the chat and the MCP bridge: same catalog, same access check, same handlers.
    pub fn note_measured(&mut self, value: f64, source: &'static str) {
        self.measured.push((value, source));
    }

    pub fn call_tool(
        &mut self,
        name: &str,
        args: &J,
        cx: &CallCx<'_>,
        images: bool,
    ) -> ToolOutcome {
        if cx.cancel.is_cancelled() {
            return CmdError::new(ErrorCode::Cancelled, "cancelled").outcome();
        }
        // the host checks again what the registry gate checked: a caller may skip the gate
        let Some(spec) = catalog::find(name) else {
            return CmdError::from_text(&format!("unknown tool: {}", name.chars().take(64).collect::<String>())).outcome();
        };
        if !catalog::allowed(spec, cx.mode, images) {
            return CmdError::new(ErrorCode::NotAllowed, "not_allowed").outcome();
        }
        // writes that do not go through `add_item`
        if self.scope.is_some() && (matches!(spec.kind, catalog::Kind::Export) || name == "restore_version" || name.contains("option")) {
            return CmdError::new(ErrorCode::NotAllowed, "not available while the edit is limited to the selection").outcome();
        }
        let mut read_as: Vec<String> =
            catalog::borrowed(spec, args).into_iter().map(|(said, meant)| format!("`{said}` read as `{meant}`")).collect();
        let named = catalog::aliased(spec, args);
        let args = named.as_ref().unwrap_or(args);
        // a read is asked about what this session queued by the refs its answers gave
        let mut real = matches!(spec.kind, catalog::Kind::Query | catalog::Kind::View).then(|| args.clone());
        if real.as_mut().is_some_and(|a| !super::said::real_refs(a, &self.plan.slot_refs())) {
            real = None;
        }
        let args = real.as_ref().unwrap_or(args);
        if name == "create_elements" {
            read_as.extend(super::tools_write::item_aliases(&mut args.clone()));
        }
        if let Err(e) = catalog::validate(spec, args) {
            return CmdError::invalid(spec, args, &e).outcome();
        }
        let Some(run) = handler(name) else {
            return CmdError::from_text(&format!("unknown tool: {}", name.chars().take(64).collect::<String>())).outcome();
        };
        let can_see = images;
        self.show_sheet = None;
        if critic_hook::is_checked_tool(name) {
            critic_hook::remember_before(self);
        }
        let ctl = super::tool_progress::begin(&self.tools_now, name);
        super::tool_progress::note_args(&self.tools_now, args);
        let limit = super::tool_progress::box_of(&self.tools_now, name);
        let tok = ctl.token().following(cx.cancel.flag()).until(Instant::now() + limit);
        let tok = match &self.client_cancel {
            Some(c) => tok.following(c.flag()),
            None => tok,
        };
        let boxed = super::tool_progress::time_box(&tok, limit);
        let was = matches!(spec.kind, catalog::Kind::Edit | catalog::Kind::Session)
            .then(|| self.mark_draft())
            .flatten();
        // the draft as this call finds it: the look reports only what the call made of it
        let builds = critic_hook::BUILD_TOOLS.contains(&name);
        let marks = builds.then(|| ddc_geom::cancel::scope(&tok, || self.draft_marks())).flatten();
        let checked = critic_hook::is_checked_tool(name);
        // a move, copy or delete has no critic: it still hears what it broke
        let sound = (spec.kind == catalog::Kind::Edit && !checked).then(|| super::sanity::geometry(&self.ed.model));
        let rooms = (spec.kind == catalog::Kind::Edit).then(|| super::sanity::enclosed_rooms(&self.ed.model));
        let last = self.batch_left <= 1;
        if checked {
            self.batch_left = self.batch_left.saturating_sub(1);
        }
        // the look and the critic's note ride on the reply: their room stays free in the budget
        let full = self.max_chars;
        if checked {
            let look = if builds { super::see_result::room(full) } else { 0 };
            self.max_chars = full.saturating_sub(critic_hook::note_room(full) + look);
        }
        // kernel loops of the tool and of its checks see a Cancel from the task card or the time box
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ddc_geom::cancel::scope(&tok, || run(self, args, cx))
        }));
        // restored on a panic too: a later call of this session keeps its whole budget
        self.max_chars = full;
        let ran = ran.unwrap_or_else(|p| std::panic::resume_unwind(p));
        // an answer made without meeting the stop is whole and stays
        let stopped = tok.is_cancelled() && (ran.is_err() || tok.heard());
        let note = match &ran {
            Ok(_) if critic_hook::is_checked_tool(name) && !tok.is_cancelled() => {
                ddc_geom::cancel::scope(&tok, || critic_hook::critic_note(self))
            }
            _ => None,
        };
        // still inside the call: a Cancel or the end of its time stops the look; only the latter keeps the step
        let (mut seen, mut views) = (None, vec![]);
        if ran.is_ok() && !stopped {
            let part = tok.part(Instant::now() + limit);
            if builds {
                seen = Some(ddc_geom::cancel::scope(&part, || {
                    super::see_result::look(self, can_see, last, marks.as_ref(), &ctl, name)
                }));
            }
            if critic_hook::is_draft_tool(name) && last {
                if can_see {
                    views = ddc_geom::cancel::scope(&part, || critic_hook::snapshots(self));
                } else {
                    self.picture_skipped(true);
                }
            }
        }
        #[cfg(test)]
        super::tool_progress::run_before_end(&tok, &ctl);
        // a person's Cancel counts until the call has ended, heard by the work or not
        let asked = cx.cancel.is_cancelled() || ctl.asked();
        let stopped = stopped || (was.is_some() && asked);
        if let Some(b) = boxed {
            b.stop();
        }
        super::tool_progress::end_as(&self.tools_now, stopped || ran.is_err());
        let note = note.filter(|_| !tok.heard());
        if stopped {
            let drafting = was.is_some();
            if let Some(was) = was {
                self.restore_draft(was);
            }
            return if asked {
                let kept = ". Nothing of this call is in the draft; the draft before it is kept.";
                let text = format!("cancelled{}", if drafting { kept } else { "" });
                CmdError::new(ErrorCode::Cancelled, text).outcome()
            } else {
                CmdError::new(ErrorCode::Limit, super::tool_progress::time_box_text(name)).outcome()
            };
        }
        match ran {
            Ok(done) => {
                // one list: what was understood and what the step broke
                let mut lines = read_as;
                if let Some(had) = &sound {
                    lines.extend(super::sanity::new_since(&self.ed.model, had));
                }
                if let Some(had) = &rooms {
                    lines.extend(super::sanity::opened_rooms(&self.ed.model, had));
                }
                let done = super::tools_write::with_warnings(done, &lines);
                let Done { reply, mut images } = done;
                self.flagged += reply.flagged;
                let mut text = reply.text;
                if let Some(w) = super::said::units_warning(args).filter(|_| spec.kind == catalog::Kind::Edit) {
                    text = super::modify_cmds::with_field(&text, "units_warning", &w);
                }
                if let Some((seen, img)) = seen {
                    // what the note does not need is free for the reply and the look
                    let kept = note.as_ref().map_or(0, |_| critic_hook::note_room(self.max_chars));
                    text = super::see_result::with_look_within(&text, &seen, self.max_chars.saturating_sub(kept));
                    images.extend(img);
                }
                if let Some(note) = note {
                    text = critic_hook::with_note(&text, &note, self.max_chars);
                }
                images.extend(views);
                if let Some(id) = self.show_sheet.take().filter(|_| can_see && self.allow_snapshots.load(Ordering::Relaxed)) {
                    if let Some((img, sheet)) = super::sheet_edit::picture(self, id) {
                        text = super::modify_cmds::with_field(&text, "picture", &sheet);
                        images.push(img);
                    }
                }
                ToolOutcome {
                    text,
                    images: images.into_iter().filter_map(super::picture_consent::fit).collect(),
                    is_error: false,
                    flagged: reply.flagged,
                }
            }
            Err(e) => {
                let r = fmt::error_with(&e, || {
                    let mut r = super::advice::advise(self, name, args).or_else(|| super::advice::elsewhere(self, name, args, &e, spec.kind == catalog::Kind::Edit))?;
                    r.args = r.args.filter(|a| catalog::validate(spec, a).is_ok());
                    Some(r)
                });
                self.flagged += r.flagged;
                let text = if read_as.is_empty() { r.text } else { format!("{}\n{}", r.text, read_as.join("; ")) };
                ToolOutcome {
                    text,
                    images: vec![],
                    is_error: true,
                    flagged: r.flagged,
                }
            }
        }
    }

    /// The project depth setting and the depth the request names ("D4", or a Russian "up to working drawings"), for
    /// the planner; the request wins for this turn, the setting is not changed by it.
    fn depth_note(&self, text: &str) -> String {
        use ddc_model::Discipline;
        let s = self.ed.model.depth_settings().unwrap_or_default();
        let mut parts = vec![format!("depth=D{}", s.project)];
        for d in Discipline::ALL {
            parts.push(match s.of(d) {
                Some(x) => format!("{}=D{x}", d.as_str()),
                None => format!("{}=off", d.as_str()),
            });
        }
        if let Some(d) = ddc_model::depth::parse_words(text) {
            parts.push(format!("asked_depth=D{d}"));
        }
        parts.join(" ")
    }

    fn context_note(&self) -> String {
        let mut parts = Vec::new();
        if !self.view.hide_view {
            parts.push(format!("view={}", fmt::text(&self.view.view)));
        }
        if !self.view.hide_level {
            parts.push(format!("level_id={}", self.view.level));
        }
        parts.push(format!("selected={}", self.view.selection.len()));
        parts.push(format!("plan_items={}", self.plan.items.len()));
        parts.join(" ")
    }

    /// Element counts per level and category, so a "how many" question needs no tool call.
    /// The most common categories only, and few levels at most: a big model stays a short line.
    pub(crate) fn counts_note(&self) -> String {
        let all = rows::rows(&self.ed);
        let mut per: HashMap<(i64, &'static str), usize> = HashMap::new();
        let mut total: HashMap<&'static str, usize> = HashMap::new();
        for r in all.iter() {
            *per.entry((r.level, r.cat)).or_default() += 1;
            *total.entry(r.cat).or_default() += 1;
        }
        let mut cats: Vec<(&'static str, usize)> = total.into_iter().collect();
        cats.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        cats.truncate(COUNT_CATS);
        let mut levels = self.ed.levels();
        levels.push((0, "no level".to_string(), 0.0));
        let mut lines = Vec::new();
        let mut shown = 0;
        for (id, name, _) in &levels {
            let items: Vec<String> = cats
                .iter()
                .filter_map(|(c, _)| per.get(&(*id, *c)).map(|n| format!("{c} {n}")))
                .collect();
            if items.is_empty() {
                continue;
            }
            if shown == COUNT_LEVELS {
                lines.push("more levels: call model_summary".to_string());
                break;
            }
            shown += 1;
            lines.push(format!("{} (level_id={id}): {}", fmt::clip(name, 40), items.join(", ")));
        }
        if lines.is_empty() {
            return "counts: the model has no elements".to_string();
        }
        format!("counts (exact, by level): {}", lines.join("; "))
    }

    fn turn(&mut self, text: String, view: ViewCtx, mode: Mode, conv: &mut Conversation) {
        self.set_view(view);
        let mode = read_mode(mode, &text, self.point.is_some() || self.plan_file.is_some());
        self.last_mode = Some(mode);
        let run = match self.run_apply {
            Some(true) => " run=command_line: the program applies the plan when you finish and reports the real result; describe the change itself, never write that it is not applied or waits for a decision",
            Some(false) => " run=command_line: the plan is only shown, not applied",
            None => "",
        };
        let decide = text == super::ask_level::DECIDE_TEXT;
        if text != crate::ai::ui::connect::CONTINUE_TEXT && !decide {
            self.run_lang = super::run_end::answer_language_for(&text, ddc_ui::i18n::current().code());
        }
        self.ask_retried &= decide;
        self.ask_items0 = self.plan.items.len();
        let mut note = format!(
            "{}{} {} answer_language={}{run}",
            self.context_note(),
            self.open_note(),
            self.depth_note(&text),
            self.run_lang
        );
        if mode == Mode::ReadOnly {
            note.push('\n');
            note.push_str(&self.counts_note());
        }
        let mut last = None;
        self.critic_cycles = 0;
        self.critic_rounds = 0;
        self.critic_told.clear();
        self.critic_left = 0;
        self.critic_before = None;
        self.critic_last = None;
        self.fam_repair.reset_all();
        self.measured.clear();
        self.reads = Default::default();
        let kept = self.keep_text.then(|| fmt::clip(&text, TEXT_KEPT));
        super::scope_tools::remember(&mut self.user_words, &text);
        let asked = text.clone();
        let text = match self.point.take() {
            Some(b) => format!("{b}{text}"),
            None => text,
        };
        // a limited edit goes the plain way: no shortcut that places a family or reads a plan
        let text = match &self.scope {
            Some(s) => format!("{}{text}", super::edit_scope::brief(s)),
            None => text,
        };
        let plan_file = self.plan_file.take().filter(|_| mode == Mode::Propose && self.scope.is_none());
        self.turn_t0 = Some(Instant::now());
        self.step_link.turn_begin();
        self.partial_begin();
        let quick = std::mem::take(&mut self.quick_next) && mode == Mode::Propose && self.scope.is_none();
        let drawing = self.attachments.iter().any(|a| a.shared && (a.kind.is_drawing() || a.kind == ddc_io::attach::Kind::Image));
        let sel = super::tool_hints::selected(&self.view.selection);
        let generated = self.plan.items.iter().any(|i| matches!(i.op, super::plan::PlanOp::Project(_)))
            || !super::project_plan::stored(&self.ed.model).is_ok_and(|p| p.is_empty());
        conv.set_by_hand(!self.ed.walls.is_empty() && !generated);
        conv.preload(super::tool_hints::tools_for(&asked, ddc_ui::i18n::current(), &sel, drawing));
        if plan_file.is_none() && self.scope.is_none() && self.exact_family(&asked, mode) {
            self.after_turn(Ok(TurnEnd::Answered), kept, None);
            return;
        }
        let res = {
            let mut on_event = turn_events(
                self.tx.clone(),
                self.stop.clone(),
                self.step_link.clone(),
                &mut last,
            );
            match plan_file {
                Some(id) => Ok(super::plan_read::turn(self, conv, id, text, &mut on_event)),
                None => match quick.then(|| super::quick_family::turn(self, conv, &text, &mut on_event)).flatten() {
                    Some(end) => Ok(end),
                    None => conv.run_turn(text, note, mode, &mut *self, &mut on_event),
                },
            }
        };
        self.ask_check(&res, conv);
        self.say_left_out(&res, conv.left_out());
        self.after_turn(res, kept, last);
    }

    /// A turn stopped with work left says so at the end of its answer.
    fn say_left_out(&mut self, res: &Result<TurnEnd, ddc_ai::ProviderError>, unrun: &[String]) {
        if let Some(line) = res.as_ref().ok().and_then(|end| stopped_line(end, unrun)) {
            self.send(FromWorker::Text(format!("\n\n{line}")));
        }
    }

    /// "Just do it": a turn that only asked gets one more turn that decides with defaults.
    fn ask_check(&mut self, res: &Result<TurnEnd, ddc_ai::ProviderError>, conv: &Conversation) {
        let reply = conv
            .messages()
            .last()
            .filter(|m| m.role == ddc_ai::Role::Assistant)
            .map(|m| {
                m.parts
                    .iter()
                    .filter_map(|p| match p {
                        ddc_ai::Part::Text(t) => Some(t.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        let answered = matches!(res, Ok(TurnEnd::Answered)) && self.last_mode == Some(Mode::Propose);
        let added = self.plan.items.len() > self.ask_items0;
        self.ask_retry = super::ask_level::retry_after(self.ask, self.ask_retried, added, answered, &reply);
        self.ask_retried |= self.ask_retry;
    }

    /// A request that only names a known family and its values becomes the plan item without a
    /// model; anything else, or a type the plan refuses, goes to the model.
    fn exact_family(&mut self, text: &str, mode: Mode) -> bool {
        if mode != Mode::Propose || !text.contains('=') {
            return false;
        }
        let all = super::fam_find::known(&self.ed.model, crate::complib::user_dir().as_deref());
        let Some(args) = super::fam_find::exact(&all, text) else {
            return false;
        };
        let cancel = self.stop.clone();
        let cx = CallCx { mode, cancel: &cancel, actor: "chat", lang: self.lang };
        if self.call("create_elements", &args, &cx).is_error {
            return false;
        }
        let name = args["title"].as_str().unwrap_or_default();
        self.send(FromWorker::Text(crate::tr("ai.fam_find.exact", &[("name", name)])));
        true
    }

    /// Goes on with a turn that waited for the host page (browser build).
    fn resume(&mut self, conv: &mut Conversation) {
        let Some(w) = self.turn_wait.take() else {
            return;
        };
        let mut last = w.last;
        let res = {
            let mut on_event = turn_events(
                self.tx.clone(),
                self.stop.clone(),
                self.step_link.clone(),
                &mut last,
            );
            conv.resume_turn(&mut *self, &mut on_event)
        };
        self.ask_check(&res, conv);
        self.say_left_out(&res, conv.left_out());
        self.after_turn(res, w.kept, last);
    }

    /// One step without waiting (browser build, no threads): a waiting turn goes on once the
    /// host page answered, then the messages that came meanwhile. `false`: the session is over.
    pub(crate) fn step(&mut self, conv: &mut Conversation) -> bool {
        if self.confirm_time_left() == Some(Duration::ZERO) {
            self.expire_waiting();
        }
        loop {
            if self.turn_wait.is_some() {
                self.resume(conv);
                if self.turn_wait.is_some() {
                    // as between tool calls: only a new copy is taken while the turn waits
                    self.drain_inbox();
                    return true;
                }
            }
            self.draw_due_views();
            let m = match self.deferred.pop_front() {
                Some(m) => m,
                None => match self.rx.try_recv() {
                    Ok(m) => m,
                    Err(mpsc::TryRecvError::Empty) => return true,
                    Err(mpsc::TryRecvError::Disconnected) => return false,
                },
            };
            if self.stop.is_cancelled() {
                lifecycle::discard_msg(m);
                return false;
            }
            if !self.handle(m, conv) {
                return false;
            }
        }
    }

    fn after_turn(
        &mut self,
        res: Result<TurnEnd, ddc_ai::ProviderError>,
        kept: Option<String>,
        last: Option<ddc_ai::UsageTotals>,
    ) {
        if matches!(&res, Err(e) if ddc_ai::host_bridge::is_pending(e)) {
            self.turn_wait = Some(TurnWait { kept, last });
            return;
        }
        super::fam_wait::end(self);
        super::gen_wait::forget(self);
        ddc_ai::family_check::forget_stopped();
        let status = match &res {
            Ok(TurnEnd::Answered) => "ok",
            Ok(TurnEnd::LimitHit(_)) => "limit",
            Ok(TurnEnd::Cancelled) => "cancelled",
            Err(_) => "failed",
        };
        let took = self.turn_t0.take().map(|t| format!("ms={}", t.elapsed().as_millis()));
        let mut entry = self.entry("user", "turn", took, kept, status);
        if let Some(u) = last {
            entry.tok_in = u.turn.input_tokens;
            entry.tok_out = u.turn.output_tokens;
            entry.cost = u.cost.filter(|_| !u.estimated && !u.unpriced);
        }
        self.send(FromWorker::Audit(entry));
        if matches!(res, Ok(TurnEnd::Cancelled)) {
            self.audit_as("user", "cancel", None, None, "ok");
        }
        // a provider error mid-turn keeps its reason in the log, not only "failed"
        if let Err(e) = &res {
            let why: String = provider_text(e).chars().take(TURN_ERR_CHARS).collect();
            self.audit("turn_error", None, Some(why), "failed");
        }
        self.publish_shown();
        self.partial_end();
        if !self.plan.items.is_empty() {
            let summary = format!(
                "items={} compiled={} flagged={}",
                self.plan.items.len(),
                self.plan.steps.len(),
                self.flagged
            );
            self.audit("plan", Some(summary), None, "ok");
        }
        let go_on = super::replan::after_turn(&res);
        match res {
            Ok(end) => self.send(FromWorker::TurnEnd(end)),
            Err(e) => self.send(FromWorker::Failed(AiError::Provider(provider_text(&e)))),
        }
        // places a replan freed and this turn did not fill: a later item goes last, as new
        self.plan.refill.clear();
        if std::mem::take(&mut self.ask_retry) {
            self.send(FromWorker::Text(crate::tr("ai.ask.deciding", &[])));
            self.send(FromWorker::AutoTurn);
            let (text, view) = (super::ask_level::DECIDE_TEXT.to_string(), self.view.clone());
            self.deferred.push_front(ToWorker::Turn { text, view, mode: Mode::Propose, need: self.live_head });
            return;
        }
        // a live edit came in while the turn ran (`drain_inbox`): its replan turn starts now,
        // and the UI stays busy across both
        if let Some(text) = go_on.then(|| super::replan::auto_text(self)).flatten() {
            self.send(FromWorker::AutoTurn);
            let view = self.view.clone();
            let mode = super::replan::AUTO_MODE;
            self.deferred.push_front(ToWorker::Turn { text, view, mode, need: self.live_head });
            return;
        }
        self.send(FromWorker::Idle);
    }

    /// A new variant is another layout under the same slots: `wall:n2` would silently become some
    /// other wall, so what was built on the old one waits for the person's decision.
    fn set_variant(&mut self, v: u32) {
        if v == self.plan.variant {
            return;
        }
        let Some(info) = self.plan.variants.iter().find(|x| x.id == v).cloned() else {
            return;
        };
        self.plan.variant = v;
        let last = self
            .plan
            .items
            .iter_mut()
            .rev()
            .find_map(|i| match &mut i.op {
                PlanOp::Generate { seed, .. } => Some((i.id, seed)),
                _ => None,
            });
        let Some((root, seed)) = last else {
            return;
        };
        *seed = info.seed;
        let mut gone: HashSet<u32> = HashSet::new();
        gone.insert(root);
        for it in &mut self.plan.items {
            if let Some(d) = it.depends_on.iter().copied().find(|d| gone.contains(d)) {
                it.checked = false;
                it.conflict = Some(format!("variant changed: depended on item {d}"));
                gone.insert(it.id);
            }
        }
    }

    /// The person's correction of one drafted value: the plan is compiled again on the copy with
    /// it. A value the item cannot take is refused and the draft keeps the old one.
    fn set_value(
        &mut self,
        item: u32,
        field: &super::value_edit::Field,
        value: &super::value_edit::Value,
    ) {
        let Some(at) = self.plan.items.iter().position(|i| i.id == item) else {
            self.publish();
            return;
        };
        let old = self.plan.items[at].op.clone();
        let had = Some(&self.plan.items[at])
            .filter(|i| i.checked)
            .and_then(|i| i.conflict.clone());
        let mut op = old.clone();
        if !super::value_edit::write(&mut op, field, value) {
            // the person typed it: a value the draft cannot take is said, never dropped
            let why = super::value_edit::refusal(field, value, self.view.units, crate::ui_is_ru());
            self.send(FromWorker::ValueRefused { item, why });
            self.publish();
            return;
        }
        self.plan.items[at].op = op;
        let res = self.replan().map_err(|e| e.to_string());
        // an unticked item is not compiled: it is checked when ticked again
        let now = self
            .plan
            .items
            .iter()
            .find(|i| i.id == item && i.checked)
            .and_then(|i| i.conflict.clone());
        let why = value_refusal(res, had.as_deref(), now.as_deref());
        match why {
            Some(why) => {
                if let Some(i) = self.plan.items.iter_mut().find(|i| i.id == item) {
                    i.op = old;
                }
                self.send(FromWorker::ValueRefused { item, why });
                self.refresh();
            }
            None => self.publish(),
        }
    }

    /// Computes an out-of-date layout on the building as it is now; the task card shows the
    /// system and the count, and its Cancel leaves the item out of date.
    fn lay_again(&mut self, item: u32) {
        let old = |i: &&mut plan::PlanItem| {
            i.id == item && i.conflict.as_deref().is_some_and(super::services::is_out_of_date)
        };
        if let Some(it) = self.plan.items.iter_mut().find(old) {
            if let Some(l) = super::services::layout_of(&it.op) {
                l.again(super::tool_progress::begin(&self.tools_now, "layout_services"));
                it.checked = true;
                // new rows: the print of the old ones says nothing about them
                let mut sets = (*it.sets).clone();
                sets.fp = 0;
                it.sets = Arc::new(sets);
                self.plan.held.remove(&item);
                let res = self.replan();
                super::tool_progress::end(&self.tools_now);
                if let Err(e) = res {
                    self.send(FromWorker::Failed(e));
                }
            }
        }
        self.publish();
    }

    fn handle(&mut self, m: ToWorker, conv: &mut Conversation) -> bool {
        // everything but an agent's call finds the copy on the chat's plan, as it always did
        if !matches!(&m, ToWorker::Mcp { .. } | ToWorker::View(_)) {
            self.finish_burst();
        }
        match m {
            ToWorker::Turn { need, .. } if self.live_head < need => {
                // the refresh sent ahead of this turn failed and has told the person why
                self.audit("turn_error", None, Some("the model copy is out of date".into()), "failed");
                self.send(FromWorker::Idle);
            }
            ToWorker::Turn { text, view, mode, .. } => {
                self.script_parts.clear();
                self.turn(text, view, mode, conv)
            }
            ToWorker::SetChecked(list) => {
                self.ack += 1;
                for (id, on) in list {
                    if let Some(i) = self.plan.items.iter_mut().find(|i| i.id == id) {
                        i.checked = on;
                    }
                }
                self.refresh();
            }
            ToWorker::DropItem(id) => {
                self.ack += 1;
                self.plan.items.retain(|i| i.id != id);
                if let Err(e) = self.replan() {
                    self.send(FromWorker::Failed(e));
                }
                self.refresh();
            }
            ToWorker::SetVariant(v) => {
                self.ack += 1;
                self.set_variant(v);
                self.refresh();
            }
            ToWorker::Reviewed(seen) => {
                self.ack += 1;
                for id in &seen {
                    self.unreviewed.remove(id);
                }
                self.publish();
            }
            ToWorker::SetAgentPictures(answers) => {
                self.agent_pictures = Some(answers);
            }
            ToWorker::SetReference(images) => {
                self.reference = images;
            }
            ToWorker::SetScope(sent) => super::edit_scope::relimit(&mut self.scope, &mut self.scope_base, sent),
            ToWorker::SetPoint(block) => {
                self.point = block;
            }
            ToWorker::SetQuick(link, next) => {
                self.quick.cheap = link;
                self.quick_next = next;
            }
            ToWorker::SetOpenFamilies(open) => self.take_open_texts(open),
            ToWorker::SetPlanFile(id) => {
                self.plan_file = id;
            }
            ToWorker::SetAttachments(files, facts) => {
                self.attachments = files;
                self.requirements = facts;
            }
            ToWorker::SetRun { apply, own } => {
                self.windowless = true;
                conv.set_undo_tool(true);
                self.run_apply = Some(apply);
                self.run_own = own;
            }
            ToWorker::SetAskLevel(l) => {
                self.ask = l;
                conv.set_system_note(l.directive());
            }
            ToWorker::SetIdsKept(k) => self.ids_kept = k,
            ToWorker::SetLimits(l, reach) => {
                self.max_chars = l.max_result_chars;
                self.step_link.set_limits(&l);
                conv.set_limits(l);
                if self.reach != reach {
                    self.reach = reach;
                    self.refresh();
                }
            }
            ToWorker::AllowLarge(on) => {
                self.ack += 1;
                self.plan.allow_large = on;
                self.publish();
            }
            ToWorker::SetValue { item, field, value } => {
                self.ack += 1;
                self.set_value(item, &field, &value);
            }
            ToWorker::LayAgain(item) => {
                self.ack += 1;
                self.lay_again(item);
            }
            ToWorker::Sync {
                    source,
                    head,
                    changes,
                } => self.on_sync(source, head, changes, false),
            ToWorker::Applied { head, stamped, .. } => {
                self.ack += 1;
                self.unreviewed.clear();
                self.settle_items(true);
                self.on_applied(head, stamped);
                // the ack tells the UI the copy now holds the Apply and its value records
                self.send(FromWorker::Plan(Arc::new(self.empty_view())));
            }
            ToWorker::View(view) => self.set_view(view),
            ToWorker::File { project, unsaved } => (self.live_file, self.live_unsaved) = (project, unsaved),
            ToWorker::Mcp { call, pictures, need } => self.on_mcp(call, pictures, need),
            ToWorker::McpCut => self.drop_groups("revoked"),
            ToWorker::AgentDiscard(actor) => {
                self.drafts.ack += 1;
                let _ = self.discard_draft(&actor, "user");
            }
            ToWorker::AgentRecheck(actor) => self.draft_recheck(&actor),
            ToWorker::AgentRebase { actor, changes } => {
                self.rebase = Some(changes);
                self.draft_recheck(&actor);
                self.rebase = None;
            }
            ToWorker::AgentChecked { actor, list } => self.draft_checked(&actor, &list),
            ToWorker::AgentApplied { actor, number } => {
                self.drafts.ack += 1;
                self.draft_applied(&actor, number);
            }
            ToWorker::Merge(card) => self.open_merge(*card),
            ToWorker::Reject => {
                self.ack += 1;
                self.unreviewed.clear();
                self.settle_items(false);
                self.clear_plan();
                if let Err(e) = self.rollback() {
                    self.send(FromWorker::Failed(e));
                }
                self.audit("reject", None, None, "ok");
                self.publish();
            }
            ToWorker::TakeProposal(id) => self.take_proposal(id),
            ToWorker::SettleProposal { id, to, rebase } => self.settle_proposal(id, to, rebase),
            ToWorker::RejectProposal(id) => self.reject_proposal(id),
            ToWorker::End => return false,
        }
        true
    }

    fn restore_chat_plan(&mut self, chat: PlanState) {
        let (next_item, next_slot) = (self.plan.next_item, self.plan.next_slot);
        self.plan = chat;
        self.plan.next_item = next_item;
        self.plan.next_slot = next_slot;
        let had_plan = !self.plan.items.is_empty();
        let res = self.rollback().and_then(|()| {
            if had_plan {
                self.ensure_baseline()?;
                plan::replay(
                    &mut self.plan,
                    &mut self.ed,
                    &self.sets,
                    &self.gens,
                    &self.rules,
                )?;
            }
            Ok(())
        });
        self.broken = res.is_err();
        if let Err(e) = res {
            self.send(FromWorker::NeedSync);
            self.send(FromWorker::Failed(e));
        }
        self.publish();
    }
}

impl ToolHost for Core {
    /// Chat tools can only add plan items on the scratch copy: the sole way from here to the live
    /// model is the person's Apply, whatever produced the call, a native call or a text block.
    fn call(&mut self, name: &str, args: &J, cx: &CallCx<'_>) -> ToolOutcome {
        if self.stop.is_cancelled() {
            self.script_parts.clear();
            return CmdError::new(ErrorCode::Cancelled, "cancelled").outcome();
        }
        self.drain_inbox();
        // a step the rate held back shows before the next one runs
        self.partial_tick(cx.cancel.is_cancelled());
        if let Some(held) = self.chat_history(name, args, cx) {
            return held;
        }
        let images = self.images;
        let before = self.plan.next_item;
        let out = self.call_tool(name, args, cx, images);
        self.stamp_step(before);
        self.partial_tick(cx.cancel.is_cancelled());
        out
    }

    fn prepare(&mut self, calls: &[(String, J)]) -> bool {
        self.batch_left = calls.iter().filter(|c| critic_hook::is_checked_tool(&c.0)).count();
        !ddc_ai::family_check::is_stepped()
            || (super::fam_wait::ready(self, calls) && super::gen_wait::ready(self, calls))
    }

    fn take_side_steps(&mut self) -> Vec<ddc_ai::family_quick::SideStep> {
        std::mem::take(&mut self.side)
    }

    fn self_check_views(&mut self, changed: &[(String, J)], cancel: &ddc_ai::CancelToken) -> ddc_ai::CheckViews {
        if self.stop.is_cancelled() {
            return Default::default();
        }
        if !self.images {
            self.picture_skipped(true);
            return Default::default();
        }
        if !self.allow_snapshots.load(Ordering::Relaxed) {
            return ddc_ai::CheckViews { views: vec![], skipped: Some(super::self_check::NO_CONSENT.into()) };
        }
        self.drain_inbox();
        if !self.allow_snapshots.load(Ordering::Relaxed) {
            self.picture_skipped(false);
            return Default::default();
        }
        let mut out = super::self_check::views(self, changed, cancel);
        out.views = out.views.into_iter()
            .filter_map(|v| super::picture_consent::fit(v.image).map(|image| ddc_ai::CheckView { caption: v.caption, image }))
            .collect();
        out
    }

    fn erp_read(&mut self, args: &J) -> ToolOutcome {
        match super::erp_read::answer(args) {
            Ok(text) => ToolOutcome::ok(text),
            Err(e) => ToolOutcome::error(e),
        }
    }

    fn undo_last(&mut self) -> ToolOutcome {
        if self.scope.is_some() {
            return ToolOutcome::error("not available while the edit is limited to the selection");
        }
        if !self.plan.items.is_empty() {
            return ToolOutcome::error("the plan has items: drop them first, then undo");
        }
        match self.run_own.clone() {
            Ok((seq, what)) => {
                self.send(FromWorker::UndoAsked { seq });
                let end = if self.run_apply == Some(true) {
                    "the program takes it back when you finish and lists what came back"
                } else {
                    "not done in this run: it needs --apply and --out"
                };
                ToolOutcome::ok(json!({"undo": "queued", "change": fmt::text(&what), "note": end}).to_string())
            }
            Err(e) => ToolOutcome::error(e),
        }
    }
}

struct WorkerInit {
    cfg: SessionCfg,
    source: SourceCopy,
    head: u64,
    view: ViewCtx,
    rx: mpsc::Receiver<ToWorker>,
    tx: mpsc::Sender<FromWorker>,
    cancel: CancelToken,
    stop: CancelToken,
    live: ddc_ai::convo::LiveLimits,
    wake: Arc<OnceLock<egui::Context>>,
    /// The copies in memory (stepped session, browser build), not in a temp folder.
    memory: bool,
    tools_now: super::tool_progress::Slot,
    pictures: Arc<super::picture_consent::Live>,
}

fn open_core(init: WorkerInit) -> Result<(Core, Conversation), AiError> {
    let WorkerInit {
        cfg,
        source,
        head,
        view,
        rx,
        tx,
        cancel,
        stop,
        live,
        wake,
        memory,
        tools_now,
        pictures,
    } = init;
    let copies: Box<dyn CopyStore> = if memory {
        Box::new(MemCopies::new(&cfg.session)?)
    } else {
        Box::new(PlanCopies::new(&cfg.session)?)
    };
    let mut gens: Vec<&'static dyn Generator> = ddc_gen::registry().to_vec();
    gens.extend(cfg.extra_generators.iter().copied());
    let quick_of = super::quick_family::Links::new(cfg.provider.clone(), cfg.profile.clone());
    let mut conv = Conversation::new(
        cfg.provider,
        cfg.profile.clone(),
        cfg.limits.clone(),
        cancel,
    );
    let lang = if crate::ui_lang_now() { "ru" } else { ddc_ai::refusal::lang(ddc_ui::i18n::current().code()) };
    conv.set_lang(lang);
    conv.share_live(live);
    conv.set_snapshots(cfg.allow_snapshots.clone());
    let asked = pictures.clone();
    conv.set_picture_check(Arc::new(move || asked.chat()));
    let mut core = Core {
        client_cancel: None,
        cancelled_calls: Default::default(),
        live_file: None,
        live_unsaved: false,
        ed: Editor::new_in_memory()?,
        lang,
        before: None,
        shapes: Default::default(),
        copies,
        sets: Sets::default(),
        plan: PlanState::default(),
        reach: ddc_ai::limits::Reach::Normal,
        view,
        findings: HashMap::new(),
        next_finding: 0,
        baseline: None,
        live_head: head,
        copy_head: 0,
        copy_of: head,
        ids_kept: Default::default(),
        ids_draft: Default::default(),
        base_seq: 0,
        rx,
        deferred: VecDeque::new(),
        tx,
        gens,
        rules: cfg.extra_rules,
        diff_page: DIFF_LIMIT,
        max_chars: cfg.limits.max_result_chars,
        allow_snapshots: cfg.allow_snapshots,
        images: cfg.profile.images,
        batch_left: 0,
        agent: None,
        agent_pictures: None,
        pictures,
        seen_marks: None,
        session: cfg.session,
        // the journal travels with the project: the host only, never a path or query key
        endpoint: ddc_ai::profile::url_origin(&cfg.profile.base_url),
        model_name: cfg.profile.model,
        keep_text: cfg.keep_text,
        script_parts: String::new(),
        layouts: super::plan_rooms::Layouts::default(),
        show_sheet: None,
        target: cfg.target,
        flagged: 0,
        ack: 0,
        unreviewed: BTreeSet::new(),
        stop,
        wake,
        published: false,
        rebuilt: 0,
        broken: false,
        quiet: false,
        mcp_items: BTreeMap::new(),
        confirm_ttl: cfg.confirm_ttl,
        waiting: None,
        drafts: agent_draft::AgentDrafts::default(),
        proposals: mcp_ops::Proposals::default(),
        critic_cycles: 0,
        critic_rounds: 0,
        critic_told: Default::default(),
        critic_left: 0,
        critic_before: None,
        critic_last: None,
        critic_seen: None,
        fam_repair: Default::default(),
        fam_from_agent: false,
        refused_families: Vec::new(),
        quick: quick_of,
        quick_next: false,
        side: Vec::new(),
        fam_drafts: Default::default(),
        run_apply: None,
        run_own: Err("undo is not available here".into()),
        hist_open: false,
        last_changed: Vec::new(),
        windowless: false,
        hist_redo: false,
        hist_ask: None,
        run_lang: "the language of the request".to_string(),
        ask: Default::default(),
        ask_retried: false,
        ask_retry: false,
        ask_items0: 0,
        measured: Vec::new(),
        tools_now,
        user_words: Vec::new(),
        reads: Default::default(),
        last_mode: None,
        auto_replan: cfg.auto_replan,
        prompted: HashSet::new(),
        rebase: None,
        reference: Vec::new(),
        point: None,
        scope: None,
        scope_base: None,
        plan_file: None,
        plan_spaces: false,
        attachments: Vec::new(),
        placed: Vec::new(),
        requirements: Vec::new(),
        checkpoints: Default::default(),
        turn_wait: None,
        fam_wait: None,
        fam_ready: false,
        gen_ahead: Default::default(),
        turn_t0: None,
        step_link: {
            let link = Arc::new(StepLink::default());
            link.set_limits(&cfg.limits);
            link
        },
        partial: Default::default(),
    };
    core.take_copy(source)?;
    core.open_scratch()?;
    Ok((core, conv))
}

/// Why a corrected value is refused: it does not compile, or it brings a conflict the item did
/// not have (a new one or another one). A conflict the item already had and keeps unchanged is
/// not the value's doing, so the value is taken and the card goes on showing that conflict.
fn value_refusal(
    compiled: Result<(), String>,
    had: Option<&str>,
    now: Option<&str>,
) -> Option<String> {
    match compiled {
        Err(e) => Some(e),
        Ok(()) => now.filter(|c| had != Some(*c)).map(str::to_owned),
    }
}

fn worker(init: WorkerInit) {
    let Some((mut core, mut conv)) = open_worker(init) else {
        return;
    };
    while let Some(m) = core.next_msg() {
        // checked before every message: a late answer must not land in an ended session
        if core.stop.is_cancelled() {
            lifecycle::discard_msg(m);
            break;
        }
        if !core.handle(m, &mut conv) {
            break;
        }
    }
    core.discard_pending();
}

/// The worker's start, shared by the thread (desktop) and the stepped session (browser):
/// the copies open and Ready / Synced / Idle go out; `None` when it failed or was stopped.
fn open_worker(init: WorkerInit) -> Option<(Core, Conversation)> {
    let tx = init.tx.clone();
    let head = init.head;
    let orphan = match &init.source {
        SourceCopy::Done(p) => Some(p.clone()),
        SourceCopy::File(_) | SourceCopy::Bytes(_) => None,
    };
    let (mut core, conv) = match open_core(init) {
        Ok(x) => x,
        Err(e) => {
            if let Some(p) = orphan {
                lifecycle::remove_snap(&p);
            }
            let _ = tx.send(FromWorker::Failed(e));
            let _ = tx.send(FromWorker::Idle);
            return None;
        }
    };
    if core.stop.is_cancelled() {
        core.discard_pending();
        return None;
    }
    let _ = tx.send(FromWorker::Ready {
        base: core.copies.base().to_path_buf(),
        work: core.copies.work().to_path_buf(),
    });
    let _ = tx.send(FromWorker::Synced { head });
    let _ = tx.send(FromWorker::Idle);
    Some((core, conv))
}

/// The worker without a thread (browser build): `UiSession::pump_core` steps it every frame.
pub(crate) struct Stepped {
    core: Core,
    conv: Conversation,
    /// Dropped when the stepped worker ends, as the thread's end drops its sender.
    _done: mpsc::Sender<()>,
}

static SNAP_SEQ: AtomicU64 = AtomicU64::new(0);

/// `memory`: the copies live in memory, so a project in memory goes over as its bytes.
fn source_of(ed: &Editor, memory: bool) -> Result<SourceCopy, AiError> {
    let file: String = ed
        .model
        .sql()
        .query_row("PRAGMA database_list", [], |r| r.get(2))
        .map_err(|e| AiError::Internal(e.to_string()))?;
    if !file.is_empty() {
        return Ok(SourceCopy::File(PathBuf::from(file)));
    }
    if memory {
        return Ok(SourceCopy::Bytes(ed.model.to_bytes()?.into()));
    }
    let n = SNAP_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = ddc_model::temp_dir().join(format!("ddc-ai-snap-{}-{n}.db", ddc_model::process_id()));
    ed.model.snapshot_to(&path)?;
    Ok(SourceCopy::Done(path))
}

pub type SnapshotRequest = (u32, mpsc::Sender<Result<ImageData, String>>);

/// Read fresh at every use. A file that cannot answer asks for the person, not for less care.
pub fn live_policy(ed: &Editor) -> McpPolicy {
    match ed.model.ai_policy(POLICY_KEY) {
        Ok(v) => crate::ai::mcp_bridge::session_policy(McpPolicy::from_setting(v.as_deref())),
        Err(_) => McpPolicy::Confirm,
    }
}

/// The UI-side handle. `pump_core` must run once a frame on the thread that owns the live `Editor`.
pub struct UiSession {
    /// The worker's tool call running now (`tool_progress`).
    pub(crate) tools_now: super::tool_progress::Slot,
    pictures: Arc<super::picture_consent::Live>,
    /// The worker without a thread (browser build), stepped in `pump_core`.
    stepped: Option<Box<Stepped>>,
    /// What the worker was last told of the project file (`ToWorker::File`).
    told_file: Option<(Option<std::path::PathBuf>, bool)>,
    /// The worker's copies are in memory: syncs carry the model's bytes, never a temp file.
    memory: bool,
    tx: mpsc::Sender<ToWorker>,
    rx: mpsc::Receiver<FromWorker>,
    cancel: CancelToken,
    stop: CancelToken,
    /// Limits raised while a turn runs reach the turn through here.
    live: ddc_ai::convo::LiveLimits,
    session: String,
    endpoint: String,
    model_name: String,
    usage: Option<UsageTotals>,
    wake: Arc<OnceLock<egui::Context>>,
    head: u64,
    /// The live head of the newest copy sent: the worker has it once `head` reaches this.
    asked: u64,
    plan: Option<Arc<PlanView>>,
    /// When the card last arrived: the agent changes' countdown runs from there.
    plan_at: Instant,
    busy: bool,
    stale: bool,
    sync_out: bool,
    /// Card items waiting for their re-import to land; Apply is off until it has.
    reimport_waits: Vec<u32>,
    next_sync: Option<Instant>,
    force_sync: bool,
    sent: u64,
    acked: u64,
    alive: bool,
    events: VecDeque<UiEvent>,
    snapshots: VecDeque<SnapshotRequest>,
    paths: Option<(PathBuf, PathBuf)>,
    join: Option<thread::JoinHandle<Option<()>>>,
    /// Disconnects when the worker thread returns, panics included.
    done: Option<mpsc::Receiver<()>>,
    gesture: bool,
    agent_out: usize,
    /// The external agents' drafts as the worker last drew them.
    agent_drafts: Vec<Arc<AgentDraftView>>,
    /// A card does not show the last write of its draft yet: no Apply until it is drawn.
    agent_late: bool,
    /// The editor's redo step the assistant's last undo left, with the step's title.
    ai_redo: Option<(u64, String)>,
    /// Draft messages sent to the worker and the count it has handled.
    agent_sent: u64,
    agent_acked: u64,
    /// An Apply whose memory the worker still holds: trimmed once it has answered.
    trim_after_apply: bool,
    model_epoch: u64,
    agent_batches: BTreeMap<String, u64>,
    /// `(option, note)` of the merge card on show: its Apply marks the option merged.
    merge_of: Option<(i64, Option<String>)>,
    /// Open `ops_propose` cards as the worker last reported them.
    proposals: Vec<ProposalCard>,
    /// A card handed to Apply whose envelope has not come back yet.
    proposal_out: Option<u32>,
    /// The card in `proposal_out` was rejected before the worker handed it back: it is not run.
    proposal_dropped: bool,
    /// An Apply was written but the view reload failed: retried each pump, Apply waits for it.
    resync_due: bool,
    /// The card as of the person's last look; Apply waits until a revision is acknowledged.
    redraft: crate::ai::ui::plan_delta::Redraft,
    /// The person's own value edits in flight and the rows a recompile on resync changed.
    track: crate::ai::ui::plan_delta::CardTrack,
    /// Requests sent in this session and the last one's text: the source of applied values.
    asks: u32,
    last_ask: String,
    /// Recorded instead of this session's own request and clock; the kind stays the plan's.
    origin: Option<ddc_model::ValueSrc>,
    /// The growing ghost of the running turn: (turn, set), and what arrived, for checks.
    partial: Option<(u64, Arc<preview::PreviewSet>)>,
    partial_log: Vec<PartialNote>,
    /// Pictures the worker did not take, until the panel's next frame.
    picture_skips: std::collections::BTreeSet<super::picture_consent::Skip>,
    #[cfg(test)]
    partial_last: Option<Arc<preview::PreviewSet>>,
}

/// One partial snapshot as the UI took it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PartialNote {
    pub turn: u64,
    pub seq: u32,
    pub reset: bool,
    /// Shaped and counted elements on show after it.
    pub shaped: usize,
    pub omitted: usize,
}

/// Who an Apply of `items` says set the values: a generator, a check fix, or the assistant.
pub(crate) fn src_kind(items: &[plan::PlanItem]) -> ddc_model::SrcKind {
    use ddc_model::SrcKind;
    let on: Vec<&plan::PlanItem> = items.iter().filter(|i| i.checked).collect();
    let built = |op: &plan::PlanOp| {
        matches!(op, plan::PlanOp::Generate { .. } | plan::PlanOp::Project(_) | plan::PlanOp::Plant(_))
    };
    if on.iter().any(|i| built(&i.op)) {
        SrcKind::Generator
    } else if !on.is_empty() && on.iter().all(|i| matches!(i.op, plan::PlanOp::Fix(_))) {
        SrcKind::RuleFix
    } else {
        SrcKind::Ai
    }
}

impl UiSession {
    /// One step of the threadless worker: what came meanwhile, a waiting turn once answered.
    fn step_worker(&mut self) {
        let Some(s) = self.stepped.as_mut() else {
            return;
        };
        let Stepped { core, conv, .. } = &mut **s;
        // no tool may check a family in place here: the frame would stand still
        if ddc_ai::family_check::stepped(|| core.step(conv)) {
            if core.fam_wait.is_some() || core.gen_ahead.waits() {
                if let Some(ctx) = self.wake.get() {
                    ctx.request_repaint();
                }
            }
        } else if let Some(mut s) = self.stepped.take() {
            s.core.discard_pending();
        }
    }

    /// A worker thread on desktop; in the browser (no threads) the stepped worker.
    pub fn start(ed: &Editor, cfg: SessionCfg, view: ViewCtx) -> Result<UiSession, AiError> {
        Self::start_mode(ed, cfg, view, cfg!(target_arch = "wasm32"))
    }

    /// The worker runs inside `pump_core`, a step per frame, never blocking: the browser
    /// build's mode (a provider over the host page answers "pending" until the reply is in).
    pub fn start_stepped(ed: &Editor, cfg: SessionCfg, view: ViewCtx) -> Result<UiSession, AiError> {
        Self::start_mode(ed, cfg, view, true)
    }

    fn start_mode(ed: &Editor, cfg: SessionCfg, view: ViewCtx, stepped: bool) -> Result<UiSession, AiError> {
        ddc_model::set_audit_scrubber(ddc_ai::secret::scrub_known);
        let head = ed.model.change_head();
        let source = source_of(ed, stepped)?;
        let (to_tx, to_rx) = mpsc::channel();
        let (from_tx, from_rx) = mpsc::channel();
        let cancel = CancelToken::new();
        let stop = CancelToken::new();
        let live = ddc_ai::convo::LiveLimits::default();
        let session = cfg.session.clone();
        let endpoint = ddc_ai::profile::url_origin(&cfg.profile.base_url);
        let model_name = cfg.profile.model.clone();
        let wake = Arc::new(OnceLock::new());
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let tools_now = super::tool_progress::Slot::default();
        let pictures = Arc::new(super::picture_consent::Live::default());
        let init = WorkerInit {
            cfg,
            source,
            head,
            view,
            rx: to_rx,
            tx: from_tx,
            cancel: cancel.clone(),
            stop: stop.clone(),
            live: live.clone(),
            wake: wake.clone(),
            memory: stepped,
            tools_now: tools_now.clone(),
            pictures: pictures.clone(),
        };
        let (join, stepped_worker) = if stepped {
            // a failed open already sent Failed + Idle; the dropped sender then ends the session
            let s = open_worker(init).map(|(core, conv)| Box::new(Stepped { core, conv, _done: done_tx }));
            (None, s)
        } else {
            // the worker never writes the live model: proposals come back and run on the main thread;
            // a crash drops the channel and pump_core reports the internal error
            let generators = ddc_ai::toolset::generator_tools_override();
            let join = crate::jobs::spawn_guarded(
                "ai-worker",
                move || {
                    let _on = ddc_ai::toolset::inherit_generator_tools(generators);
                    let _done = done_tx;
                    worker(init)
                },
                |_| {},
            )
            .map_err(|e| AiError::Internal(e.to_string()))?;
            (Some(join), None)
        };
        let mut s = UiSession {
            told_file: None,
            tools_now,
            pictures,
            stepped: stepped_worker,
            memory: stepped,
            tx: to_tx,
            rx: from_rx,
            cancel,
            stop,
            live,
            session,
            endpoint,
            model_name,
            usage: None,
            wake,
            head,
            asked: head,
            plan: None,
            plan_at: Instant::now(),
            busy: true,
            stale: false,
            sync_out: false,
            reimport_waits: vec![],
            next_sync: None,
            force_sync: false,
            sent: 0,
            acked: 0,
            alive: true,
            events: VecDeque::new(),
            snapshots: VecDeque::new(),
            paths: None,
            join,
            done: Some(done_rx),
            gesture: false,
            agent_out: 0,
            agent_drafts: Vec::new(),
            agent_late: false,
            ai_redo: None,
            agent_sent: 0,
            agent_acked: 0,
            trim_after_apply: false,
            model_epoch: crate::ai::mcp_bridge::model_epoch(),
            agent_batches: BTreeMap::new(),
            merge_of: None,
            proposals: Vec::new(),
            proposal_out: None,
            proposal_dropped: false,
            resync_due: false,
            redraft: Default::default(),
            track: Default::default(),
            asks: 0,
            last_ask: String::new(),
            origin: None,
            partial: None,
            partial_log: vec![],
            picture_skips: Default::default(),
            #[cfg(test)]
            partial_last: None,
        };
        s.tell_file(ed);
        Ok(s)
    }

    pub fn plan(&self) -> Option<&Arc<PlanView>> {
        self.plan.as_ref()
    }

    /// The ghost of the running turn so far; gone at once on Stop.
    pub fn partial(&self) -> Option<Arc<preview::PreviewSet>> {
        self.partial
            .as_ref()
            .filter(|_| !self.cancel.is_cancelled())
            .map(|p| p.1.clone())
    }

    /// The partial snapshots of the last turn in the order they arrived.
    pub fn partial_log(&self) -> &[PartialNote] {
        &self.partial_log
    }

    fn on_partial(&mut self, m: PartialMsg) {
        let (turn, seq, reset, set) = match m {
            PartialMsg::End { turn } => {
                if self.partial.as_ref().is_some_and(|p| p.0 <= turn) {
                    self.partial = None;
                }
                return;
            }
            PartialMsg::Delta { turn, seq, reset, set } => (turn, seq, reset, set),
        };
        if self.cancel.is_cancelled() {
            return;
        }
        let prev = self.partial.take();
        let acc = match prev {
            Some((t, mut acc)) if t == turn && !reset => {
                preview::absorb(Arc::make_mut(&mut acc), &set);
                acc
            }
            prev => {
                // a full snapshot: only what the ghost or the card did not show yet is new
                let before = prev
                    .as_ref()
                    .map(|p| &p.1.kinds)
                    .or(self.plan.as_ref().map(|p| &p.preview.kinds));
                let mut all = (*set).clone();
                all.fresh = set
                    .kinds
                    .keys()
                    .filter(|k| !before.is_some_and(|b| b.contains_key(*k)))
                    .cloned()
                    .collect();
                Arc::new(all)
            }
        };
        if seq == 0 {
            self.partial_log.clear();
        }
        self.partial_log.push(PartialNote {
            turn,
            seq,
            reset,
            shaped: acc.kinds.len(),
            omitted: acc.omitted,
        });
        #[cfg(test)]
        {
            self.partial_last = Some(acc.clone());
        }
        self.partial = Some((turn, acc));
    }

    /// What a follow-up changed since the person last looked; None when nothing did.
    pub fn redraft(&self) -> Option<&crate::ai::ui::plan_delta::PlanDelta> {
        Some(self.redraft.delta()).filter(|d| !d.is_empty())
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Nothing is running, in flight or waiting for a decision (scripted shots wait for this).
    pub fn is_settled(&self) -> bool {
        !self.busy && !self.sync_out && self.proposal_out.is_none()
    }

    pub fn is_stale(&self) -> bool {
        self.stale
    }

    pub fn head(&self) -> u64 {
        self.head
    }

    pub fn base_path(&self) -> Option<&Path> {
        self.paths.as_ref().map(|p| p.0.as_path())
    }

    pub fn work_path(&self) -> Option<&Path> {
        self.paths.as_ref().map(|p| p.1.as_path())
    }

    pub fn drain_events(&mut self) -> Vec<UiEvent> {
        self.events.drain(..).collect()
    }

    pub(crate) fn take_picture_skips(&mut self) -> std::collections::BTreeSet<super::picture_consent::Skip> {
        std::mem::take(&mut self.picture_skips)
    }

    pub fn take_snapshot_requests(&mut self) -> Vec<SnapshotRequest> {
        self.snapshots.drain(..).collect()
    }

    fn send(&self, m: ToWorker) {
        if let Err(mpsc::SendError(m)) = self.tx.send(m) {
            lifecycle::discard_msg(m);
        }
    }

    /// Without a plan the copy is refreshed only here, not on every edit: a full copy of a big
    /// model per keystroke would be absurd.
    pub fn send_turn(
        &mut self,
        ed: &Editor,
        text: String,
        view: ViewCtx,
        mode: Mode,
    ) -> Result<(), AiError> {
        if self.busy {
            return Err(AiError::Busy);
        }
        self.ready_for_turn(ed)?;
        self.tell_file(ed);
        self.cancel.reset();
        self.busy = true;
        self.partial = None;
        self.partial_log.clear();
        if text == crate::ai::ui::connect::CONTINUE_TEXT {
            self.redraft.on_continue();
        } else {
            self.redraft.on_send();
        }
        self.track.clear();
        self.asks += 1;
        self.last_ask = ddc_model::value_src::prompt_summary(&text);
        self.send(ToWorker::Turn { text, view, mode, need: self.asked });
        Ok(())
    }

    /// Sends the copy the next turn needs; an error means that the turn cannot be sent now.
    pub fn ready_for_turn(&mut self, ed: &Editor) -> Result<(), AiError> {
        if self.busy {
            return Ok(());
        }
        if self.force_sync && !self.sync_out {
            return self.try_sync(ed);
        }
        self.sync_if_stale(ed)
    }

    fn acked_send(&mut self, m: ToWorker) {
        self.sent += 1;
        self.send(m);
    }

    /// The pictures of an applied draft go under the plan, beside what is there.
    fn lay_pictures(&mut self, applied: &plan::CompiledPlan) {
        for s in applied.steps.iter() {
            if let super::exec::ModelStep::Picture(p) = s {
                self.events.push_back(UiEvent::View(super::view_tools::ViewCmd::PlaceBeside(p.clone())));
            }
        }
    }

    /// Apply stays off until the worker confirms it recompiled with these ticks.
    pub fn set_checked(&mut self, list: Vec<(u32, bool)>) {
        self.acked_send(ToWorker::SetChecked(list));
    }

    pub fn set_variant(&mut self, id: u32) {
        self.acked_send(ToWorker::SetVariant(id));
    }

    /// One drafted value corrected on the card. Only the draft changes; Apply stays off until
    /// the worker has compiled the item with it, and a value it cannot take is refused.
    pub fn set_value(
        &mut self,
        item: u32,
        field: crate::ai::value_edit::Field,
        value: crate::ai::value_edit::Value,
    ) {
        let own = crate::ai::ui::plan_delta::OwnEdit {
            item,
            field: field.clone(),
            value: value.clone(),
        };
        self.acked_send(ToWorker::SetValue { item, field, value });
        self.track.own_edit(own, self.sent);
    }

    /// The out-of-date layout of a draft item computed again on the worker.
    pub fn lay_again(&mut self, item: u32) {
        if !self.busy {
            self.cancel.reset();
        }
        self.acked_send(ToWorker::LayAgain(item));
    }

    /// Rows a recompile against the changed live model touched; None when it touched none.
    pub fn rebased(&self) -> Option<&crate::ai::ui::plan_delta::PlanDelta> {
        self.track.rebased()
    }

    /// The person confirms they looked at the card with the agent's items on it.
    /// Also acknowledges a revised draft; its counts come back for the chat history.
    /// `rev`: the card revision the person saw (`plan_rev` when it was drawn).
    pub fn review(&mut self, rev: Option<u64>) -> Option<crate::ai::ui::plan_delta::Note> {
        // only what the card showed: items an agent adds before the worker reads this stay locked
        let seen = self.plan.as_ref().map(|p| p.unreviewed.clone()).unwrap_or_default();
        let note = self.redraft.acknowledge(rev);
        if note.is_none() || !seen.is_empty() {
            self.acked_send(ToWorker::Reviewed(seen));
        }
        note
    }

    pub fn set_reference(&mut self, images: Vec<ddc_ai::ImageData>) {
        self.send(ToWorker::SetReference(images));
    }

    /// Goes before the turn on the same channel.
    pub fn set_quick(&mut self, cheap: Option<ddc_ai::family_quick::Link>, next: bool) {
        self.send(ToWorker::SetQuick(cheap, next));
    }

    /// Goes before the turn on the same channel; the block is used by that turn only.
    pub fn set_point(&mut self, block: Option<String>) {
        self.send(ToWorker::SetPoint(block));
    }

    /// Goes before the turn on the same channel; see [`super::edit_scope`].
    pub fn set_scope(&mut self, scope: Option<Vec<ddc_model::ElKey>>) {
        self.send(ToWorker::SetScope(scope));
    }

    /// Goes before the turn on the same channel, so the turn builds on the person's own changes.
    pub fn set_open_families(&mut self, open: Vec<super::quick_family::OpenText>) {
        self.send(ToWorker::SetOpenFamilies(open));
    }

    /// Goes before the turn on the same channel: that turn reads the file as a floor plan.
    pub fn set_plan_file(&mut self, id: Option<u32>) {
        self.send(ToWorker::SetPlanFile(id));
    }

    /// Goes before the turn on the same channel, so the turn's tools see these files.
    pub fn set_attachments(
        &mut self,
        files: Vec<Arc<super::attach::AttachData>>,
        facts: Vec<ddc_io::attach::facts::Fact>,
    ) {
        self.send(ToWorker::SetAttachments(files, facts));
    }

    /// The limits and mode of the turns to come; the caps of the shown plan follow at once.
    pub fn set_limits(&mut self, l: Limits, reach: ddc_ai::limits::Reach) {
        self.live.set(l.clone());
        self.send(ToWorker::SetLimits(l, reach));
    }

    /// The turns to come use the elements of the Checks tab's last IDS check, and leave theirs.
    pub fn set_ids_kept(&mut self, k: ddc_io::ids::Kept) {
        self.send(ToWorker::SetIdsKept(k));
    }

    /// How much the next turns ask: the prompt's directive and the "Just do it" retry.
    pub fn set_ask_level(&mut self, l: super::ask_level::AskLevel) {
        self.send(ToWorker::SetAskLevel(l));
    }

    /// A run without a window (`headless`): see `ToWorker::SetRun`.
    pub fn set_run(&mut self, apply: bool, own: Result<(i64, String), String>) {
        self.send(ToWorker::SetRun { apply, own });
    }

    pub fn allow_large(&mut self, on: bool) {
        self.acked_send(ToWorker::AllowLarge(on));
    }

    pub fn reject(&mut self) {
        self.plan = None;
        self.redraft.clear();
        self.track.clear();
        self.merge_of = None;
        self.acked_send(ToWorker::Reject);
    }

    fn tell_file(&mut self, ed: &Editor) {
        self.pictures.set_file(ed.model.sql().path());
        let now = (ed.project.path().map(std::path::Path::to_path_buf), ed.is_dirty());
        if self.told_file.as_ref() != Some(&now) {
            let (project, unsaved) = now.clone();
            self.told_file = Some(now);
            self.send(ToWorker::File { project, unsaved });
        }
    }

    /// Whatever the call does, its writes wait in the connection's draft for the person. The
    /// draft is drawn on the current model, or Apply would refuse it as stale.
    pub fn mcp(&mut self, ed: &Editor, call: McpCall) {
        self.agent_call(ed, call, None);
    }

    fn agent_call(&mut self, ed: &Editor, call: McpCall, view: Option<ViewCtx>) {
        self.tell_file(ed);
        let need = match self.sync_if_stale(ed) {
            Ok(()) => self.asked,
            // no copy could be made, and the one the worker has is not enough
            Err(e) => {
                self.events.push_back(UiEvent::Failed(e));
                ed.model.change_head()
            }
        };
        if let Some(v) = view {
            self.send(ToWorker::View(v));
        }
        self.agent_out += 1;
        // never the chat's switch: its yes, or a local chat provider, is not this agent's
        let pictures = super::ui::connect::snapshots_on(&ed.model);
        self.send(ToWorker::Mcp { call, pictures, need });
    }

    /// A refresh on its way does not count for a change made after it was sent.
    fn sync_if_stale(&mut self, ed: &Editor) -> Result<(), AiError> {
        if ed.model.plan_stale(self.asked) {
            self.try_sync(ed)?;
        }
        Ok(())
    }

    /// What the agent reads must be the current model and what the person sees now.
    pub fn mcp_call(&mut self, ed: &Editor, call: McpCall, view: Option<ViewCtx>) {
        self.agent_call(ed, call, view);
    }

    /// Also for calls already under way: their pictures are asked about once more before the reply.
    pub fn tell_agent_pictures(&self, answers: super::picture_consent::Answers) {
        self.pictures.set_agents(answers);
    }

    /// The person's one-time yes for the chat's address stands beside the project's answer.
    pub fn set_pictures_once(&self, on: bool) {
        self.pictures.set_once(on);
    }

    pub fn set_agent_pictures(&self, answers: super::picture_consent::Answers) {
        self.tell_agent_pictures(answers.clone());
        self.send(ToWorker::SetAgentPictures(answers));
    }

    pub fn mcp_cut(&self) {
        self.send(ToWorker::McpCut);
    }

    /// Open `ops_propose` cards, newest last.
    pub fn proposals(&self) -> &[ProposalCard] {
        &self.proposals
    }

    pub fn proposal_applying(&self) -> Option<u32> {
        self.proposal_out
    }

    /// The person's Apply on an `ops_propose` card. The worker hands the envelope back and
    /// `pump_core` runs it on live through `Editor::run_ops`: one journal entry, one undo
    /// step, all or nothing. The result arrives as `UiEvent::ProposalApplied`.
    pub fn apply_proposal(&mut self, id: u32) -> Result<(), AiError> {
        if !self.alive {
            return Err(AiError::Internal(crate::jobs::internal_error()));
        }
        if self.proposal_out.is_some() || self.resync_due || !self.agent_free() {
            return Err(AiError::Busy);
        }
        let waiting = self
            .proposals
            .iter()
            .any(|c| c.id == id && c.state == ProposalState::Waiting);
        if !waiting {
            return Err(AiError::EmptyPlan);
        }
        self.proposal_out = Some(id);
        self.proposal_dropped = false;
        self.send(ToWorker::TakeProposal(id));
        Ok(())
    }

    /// The person's Reject. An Apply asked before it has not run yet (the run and this are on
    /// one thread), so it is called off here. The card and the note wait for the worker's answer
    /// (`UiEvent::ProposalEnded`): the list here may lag behind what the worker knows.
    pub fn reject_proposal(&mut self, id: u32) {
        self.proposal_dropped |= self.proposal_out == Some(id);
        self.send(ToWorker::RejectProposal(id));
    }

    /// The last gate of a card's Apply, on the UI thread with the live model. `Err`: nothing
    /// was written. `Ok((seq, Some(e)))`: the entry and its undo step are recorded and only the
    /// view reload failed; the card must still settle Approved, or a second Apply journals twice.
    fn run_proposal(
        &mut self,
        ed: &mut Editor,
        env: ddc_ops::Envelope,
        base_head: u64,
    ) -> Result<(i64, Option<String>), AiError> {
        if self.model_epoch != crate::ai::mcp_bridge::model_epoch() {
            return Err(AiError::Internal("another project was opened".to_string()));
        }
        if self.gesture {
            return Err(AiError::Busy);
        }
        if ed.model.plan_stale(base_head) {
            return Err(AiError::Stale);
        }
        let top = ed.model.op_top()?;
        let pushes = ed.pushes;
        let locked = super::storey_lock::before(&ed.model, None)?;
        let access = super::access::before(&ed.model)?;
        // inside the write: what is refused, or cannot be checked, never becomes a step
        let mut refused = None;
        let run = ddc_model::with_held_runs(locked.runs(), || {
            ed.run_ops_if(env, &mut |m| {
                let why = match locked.refusal(m)? {
                    None => access.refusal(m)?,
                    why => why,
                };
                refused.clone_from(&why);
                why.map_or(Ok(()), |w| Err(ddc_model::Error::Invalid(w)))
            })
        });
        access.end(&ed.model);
        if let Some(why) = refused {
            return Err(AiError::Model(why));
        }
        if ed.pushes == pushes {
            // no undo step: the executor wrote nothing or rolled its write back
            run?;
            return Err(AiError::EmptyPlan);
        }
        let mut reload_error = run.err().map(|e| e.to_string());
        let seq = match ed.model.op_top() {
            Ok(seq) => seq,
            Err(e) => {
                if reload_error.is_none() {
                    reload_error = Some(e.to_string());
                }
                top + 1
            }
        };
        Ok((seq, reload_error))
    }

    /// After an Apply whose reload failed: the view and the worker copy catch up once the
    /// model reads again.
    fn resync(&mut self, ed: &mut Editor) {
        if self.resync_due && ed.reload().is_ok() {
            self.resync_due = false;
            self.force_sync = true;
        }
    }

    /// A setting drafts are checked by has changed: they are made again on a new copy.
    pub fn recheck_drafts(&mut self) {
        self.force_sync = true;
    }

    /// An applied proposal waits for the view to reload; no Apply runs until it has.
    pub fn resync_due(&self) -> bool {
        self.resync_due
    }

    fn on_proposal_taken(
        &mut self,
        ed: &mut Editor,
        id: u32,
        env: ddc_ops::Envelope,
        base_head: u64,
    ) {
        if self.proposal_out == Some(id) {
            self.proposal_out = None;
            if std::mem::take(&mut self.proposal_dropped) {
                // the worker heard the reject before this: the card it settles is closed
                self.send(ToWorker::SettleProposal { id, to: ProposalState::Waiting, rebase: None });
                return;
            }
        }
        // the person applies; the proposing agent is kept beside it
        let by = match &env.actor {
            ddc_ops::Actor::Agent { name } => Some(name.clone()),
            _ => None,
        };
        let fresh = !ed.model.plan_stale(base_head);
        let was = ed.model.edit_state(&[]).ok();
        let run = self.run_proposal(ed, env, base_head);
        // a failed run that was taken back left the content the card was previewed on; only its
        // own rows are in the change journal, so the card holds for the head after them
        let head = ed.model.change_head();
        let rebase = (fresh
            && run.is_err()
            && head != base_head
            && was.is_some()
            && ed.model.edit_state(&[]).ok() == was
            && !ed.model.plan_changes(base_head).all)
            .then_some(head);
        let reload_error = run.as_ref().ok().and_then(|(_, e)| e.clone());
        let result = run.map(|(seq, _)| seq);
        if let Some(e) = &reload_error {
            eprintln!("assistant proposal {id}: applied, view reload failed: {e}");
            self.resync_due = true;
        }
        let to = match &result {
            Ok(_) => ProposalState::Approved,
            Err(AiError::Stale) => ProposalState::Stale,
            Err(_) => ProposalState::Waiting,
        };
        let (seq, status) = match &result {
            Ok(seq) if reload_error.is_some() => (Some(*seq), "ok_reload_failed"),
            Ok(seq) => (Some(*seq), "ok"),
            Err(AiError::Stale) => (None, "stale"),
            Err(AiError::EmptyPlan) => (None, "empty"),
            Err(_) => (None, "failed"),
        };
        let e = AuditEntry {
            session: self.session.clone(),
            actor: "user".to_string(),
            event: "apply".to_string(),
            plan: Some(format!("proposal={id}")),
            text: by,
            op_seq: seq,
            status: status.to_string(),
            ..AuditEntry::default()
        };
        audit_write(&ed.model, &e);
        self.send(ToWorker::SettleProposal { id, to, rebase });
        self.events.push_back(UiEvent::ProposalApplied {
            id,
            result,
            reload_error,
        });
    }

    /// The person is dragging or in the middle of a tool: an agent's write must not land under it.
    pub fn set_gesture(&mut self, on: bool) {
        self.gesture = on;
    }

    /// Every later Apply records `origin` as the source of its values: a replay of a known
    /// request names that request and its time.
    pub fn set_origin(&mut self, origin: ddc_model::ValueSrc) {
        self.origin = Some(origin);
    }

    /// Who an Apply of `items` says set the values. AI values start unverified; one clock read,
    /// so a redo records the same time.
    fn source_of(&self, items: &[plan::PlanItem], request: &str, prompt: &str) -> ddc_model::ValueSrc {
        let kind = src_kind(items);
        match &self.origin {
            Some(o) => ddc_model::ValueSrc { kind, ..o.clone() },
            None => ddc_model::ValueSrc::ai(kind, ddc_model::value_src::now_s(), &self.session, request, prompt),
        }
    }

    pub fn session_id(&self) -> &str {
        &self.session
    }

    pub fn model_epoch(&self) -> u64 {
        self.model_epoch
    }

    /// Batches of this agent applied in this session, for the indicator.
    pub fn agent_batches(&self, client: &str) -> u64 {
        let own = format!("{ACTOR_PREFIX}{client}");
        // further connections of the same name: `draft_actor`
        let more = format!("{own} (");
        self.agent_batches.iter().filter(|(a, _)| **a == own || a.starts_with(&more)).map(|(_, n)| *n).sum()
    }

    /// Calls still in the worker.
    pub fn agent_active(&self) -> bool {
        self.agent_out > 0
    }

    /// Operations waiting in the external agents' drafts, all connections together.
    pub fn agent_writes_waiting(&self) -> usize {
        self.agent_drafts.iter().map(|d| d.ops.len()).sum()
    }

    /// The external agents' drafts on show, one per connection.
    pub fn agent_drafts(&self) -> &[Arc<AgentDraftView>] {
        &self.agent_drafts
    }

    pub fn agent_draft(&self, actor: &str) -> Option<&Arc<AgentDraftView>> {
        self.agent_drafts.iter().find(|d| d.actor == actor)
    }

    /// The live model moved since this draft was compiled: Apply waits for a re-check.
    pub fn agent_draft_stale(&self, ed: &Editor, actor: &str) -> bool {
        self.agent_draft(actor)
            .is_none_or(|d| ed.model.plan_stale(d.base_head()))
    }

    /// The worker's copy belongs to an agent until this is true: the card's steps would not match.
    fn agent_free(&self) -> bool {
        self.agent_out == 0 && self.agent_acked == self.agent_sent
    }

    /// Every card shows all writes answered with "queued" so far.
    pub fn agent_cards_current(&self) -> bool {
        !self.agent_late
    }

    fn agent_send(&mut self, m: ToWorker) {
        self.agent_sent += 1;
        self.send(m);
    }

    /// Nothing in flight that a draft's Apply would have to wait for; staleness is apart.
    pub fn agent_ready(&self) -> bool {
        self.agent_free() && !self.agent_late && !self.busy && !self.sync_out && self.alive
    }

    /// The person's Apply of the draft revision `rev` they saw: one undo step on the live model,
    /// checked against the diff on show like the chat's card.
    pub fn apply_agent_draft(
        &mut self,
        ed: &mut Editor,
        actor: &str,
        rev: u64,
    ) -> Result<i64, AiError> {
        if !self.alive {
            return Err(AiError::Internal(crate::jobs::internal_error()));
        }
        let Some(d) = self.agent_draft(actor).cloned() else {
            return Err(AiError::EmptyPlan);
        };
        if d.rev != rev {
            return Err(AiError::ReviewNeeded);
        }
        // an Apply ends the whole draft: a write the card does not show would be lost with it
        if self.busy || self.sync_out || !self.agent_free() || self.agent_late {
            return Err(AiError::Busy);
        }
        let by = vec![d.name.clone()];
        let p = &d.plan;
        if ed.model.plan_stale(d.base_head()) {
            self.audit_apply(ed, "user", None, &p.compiled, "stale", None, &by);
            return Err(AiError::Stale);
        }
        if d.blocked() {
            self.audit_apply(ed, "user", None, &p.compiled, "blocked", None, &by);
            return Err(AiError::Blocked);
        }
        if let Some(h) = d.history.clone() {
            return self.apply_history(ed, actor, &d, &h);
        }
        if p.compiled.steps.is_empty() {
            return Err(AiError::EmptyPlan);
        }
        if self.model_epoch != crate::ai::mcp_bridge::model_epoch() {
            return Err(AiError::Internal("another project was opened".to_string()));
        }
        let top = ed.model.op_top()?;
        let base = self.paths.as_ref().map(|x| x.0.clone()).unwrap_or_default();
        let shown = super::apply_verify::Shown {
            base: &base,
            diff: &p.diff,
            truncated: p.truncated,
            scan: p.scan,
            limit: DIFF_LIMIT,
        };
        let audit = AuditEntry {
            session: self.session.clone(),
            actor: "user".to_string(),
            endpoint: Some(self.endpoint.clone()),
            model: Some(self.model_name.clone()),
            ..AuditEntry::default()
        };
        let ru = crate::ui_is_ru();
        // the agent's own prompt never reaches the app: the record names the draft instead
        let src = self.source_of(&p.items, &format!("{actor}#{}", d.number), "");
        // pictures alone write no row: there is nothing to verify, they are laid below
        let pictures = super::exec::pictures_only(&p.compiled.steps);
        let wrote = if pictures {
            Ok(None)
        } else {
            super::apply_verify::apply_verified_src(ed, &p.compiled, None, Some(src), &shown, &audit, ru)
        };
        match wrote {
            Ok(None) => self.lay_pictures(&p.compiled),
            Ok(Some(e)) => self.events.push_back(UiEvent::Failed(e)),
            Err(e) => {
                let status = if matches!(e, AiError::Stale | AiError::Diverged(_)) {
                    "stale"
                } else {
                    "failed"
                };
                self.audit_apply(ed, "user", None, &p.compiled, status, None, &by);
                if status == "stale" {
                    self.send_sync(ed);
                }
                return Err(e);
            }
        }
        let op_seq = applied_seq(ed.model.op_top(), top, &mut self.events);
        let title = p
            .items
            .iter()
            .filter(|i| i.checked)
            .map(|i| i.title.as_str())
            .collect::<Vec<_>>()
            .join("; ");
        let text = plan::audit_text(&title, "");
        let text = Some(format!(
            "{}draft=#{}",
            text.map(|t| format!("{t}\n")).unwrap_or_default(),
            d.number
        ));
        let step = (!pictures).then_some(op_seq);
        self.audit_apply(ed, "user", step, &p.compiled, "ok", text, &by);
        self.agent_draft_done(ed, actor, d.number);
        Ok(op_seq)
    }

    /// An agent's draft went in or took a step back: the worker's copy and the other drafts follow.
    fn agent_draft_done(&mut self, ed: &Editor, actor: &str, number: u32) {
        *self.agent_batches.entry(actor.to_string()).or_default() += 1;
        self.trim_after_apply = true;
        self.agent_drafts.retain(|x| x.actor != actor);
        self.agent_send(ToWorker::AgentApplied {
            actor: actor.to_string(),
            number,
        });
        // a fresh copy of the live model: the chat's card and the other drafts compare to it
        self.send_sync(ed);
        // each other draft: only its items whose sets this Apply touched conflict
        let others: Vec<(String, u64)> = self
            .agent_drafts
            .iter()
            .map(|o| (o.actor.clone(), o.base_head()))
            .collect();
        for (actor, base) in others {
            let changes = ed.model.plan_changes(base);
            self.agent_send(ToWorker::AgentRebase { actor, changes });
        }
    }

    /// The person's Apply of an agent's undo or redo: the step goes back through the editor's own
    /// history when it holds it. One more audit row says who asked and who agreed.
    fn apply_history(
        &mut self,
        ed: &mut Editor,
        actor: &str,
        d: &AgentDraftView,
        h: &super::history::Ask,
    ) -> Result<i64, AiError> {
        use super::history::{self, Kind, Who};
        if self.model_epoch != crate::ai::mcp_bridge::model_epoch() {
            return Err(AiError::Internal("another project was opened".to_string()));
        }
        let done = match h.kind {
            Kind::Undo => history::undo_in_editor(ed, h).map(|(lines, redo)| {
                let own = h.who == Who::Assistant;
                self.ai_redo = redo.filter(|_| own).map(|e| (e, h.what.clone()));
                lines
            }),
            Kind::Redo => {
                let slot = self.ai_redo.take();
                let lines = history::redo_in_editor(ed, slot.as_ref().map(|s| s.0));
                lines.map(|l| (l, slot.map(|s| s.1)))
                    .map(|(l, title)| {
                        // the redone step is the assistant's again: a later undo_step finds it
                        let e = AuditEntry {
                            session: self.session.clone(),
                            actor: "user".to_string(),
                            event: "apply".to_string(),
                            text: title.clone(),
                            plan: Some("redo".to_string()),
                            op_seq: ed.model.op_top().ok(),
                            status: "ok".to_string(),
                            ..AuditEntry::default()
                        };
                        audit_write(&ed.model, &e);
                        l
                    })
            }
        };
        let lines = match done {
            Ok(l) => l,
            Err(e) => {
                let word = if h.kind == Kind::Undo { "undo" } else { "redo" };
                let a = AuditEntry {
                    session: self.session.clone(),
                    actor: "user".to_string(),
                    event: word.to_string(),
                    text: Some(format!("{}\ndraft=#{}", h.title(), d.number)),
                    status: "refused".to_string(),
                    ..AuditEntry::default()
                };
                audit_write(&ed.model, &a);
                return Err(AiError::Model(e));
            }
        };
        let word = if h.kind == Kind::Undo { "undo" } else { "redo" };
        let a = AuditEntry {
            session: self.session.clone(),
            actor: "user".to_string(),
            event: word.to_string(),
            endpoint: Some(self.endpoint.clone()),
            model: Some(self.model_name.clone()),
            text: Some(format!("{}\ndraft=#{} {}", h.title(), d.number, lines.join("; "))),
            op_seq: None,
            status: "ok".to_string(),
            ..AuditEntry::default()
        };
        audit_write(&ed.model, &a);
        self.agent_draft_done(ed, actor, d.number);
        Ok(ed.model.op_top().unwrap_or(0))
    }

    /// The person's Discard: the draft goes, the live model never saw it.
    pub fn discard_agent_draft(&mut self, actor: &str) {
        self.agent_drafts.retain(|x| x.actor != actor);
        self.agent_send(ToWorker::AgentDiscard(actor.to_string()));
    }

    /// Compiles the draft again against the live model as it is now.
    pub fn recheck_agent_draft(&mut self, ed: &Editor, actor: &str) {
        if ed.model.plan_stale(self.head) || self.agent_draft_stale(ed, actor) {
            self.send_sync(ed);
        }
        self.agent_send(ToWorker::AgentRecheck(actor.to_string()));
    }

    /// Ticks on the draft card: "Apply selected" takes only the ticked operations.
    pub fn set_agent_checked(&mut self, actor: &str, list: Vec<(u32, bool)>) {
        self.agent_send(ToWorker::AgentChecked {
            actor: actor.to_string(),
            list,
        });
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn end(&mut self) {
        self.cancel.cancel();
        self.stop.cancel();
        self.send(ToWorker::End);
        self.alive = false;
    }

    /// Agent changes on the card, with the time left before they count as rejected.
    pub fn agent_waiting(&self) -> Option<super::agent_view::Waiting> {
        let p = self.plan.as_ref()?;
        super::agent_view::waiting_of(&p.items, p.expires_in, self.plan_at.elapsed())
    }

    pub fn can_apply(&self) -> bool {
        let Some(p) = &self.plan else {
            return false;
        };
        !p.blocked()
            && !p.main_gate_blocks()
            && self.reimport_waits.is_empty()
            && p.ack == self.sent
            && !self.stale
            && !self.sync_out
            && !self.busy
            && !p.compiled.steps.is_empty()
            && p.unreviewed.is_empty()
            && self.redraft.apply_armed()
            && self.agent_free()
    }

    fn audit_apply(
        &self,
        ed: &Editor,
        actor: &str,
        op_seq: Option<i64>,
        plan: &CompiledPlan,
        status: &str,
        text: Option<String>,
        proposers: &[String],
    ) {
        let note = apply_note(proposers);
        let mut e = AuditEntry {
            text: match (text, note) {
                (Some(a), Some(b)) => Some(format!("{a}\n{b}")),
                (a, b) => a.or(b),
            },
            session: self.session.clone(),
            actor: actor.to_string(),
            event: "apply".to_string(),
            endpoint: Some(self.endpoint.clone()),
            model: Some(self.model_name.clone()),
            plan: Some(format!("steps={}", plan.steps.len())),
            op_seq,
            status: status.to_string(),
            ..AuditEntry::default()
        };
        if let Some(u) = self.usage {
            e.tok_in = u.turn.input_tokens;
            e.tok_out = u.turn.output_tokens;
            e.cost = u.cost.filter(|_| !u.estimated && !u.unpriced);
        }
        audit_write(&ed.model, &e);
    }

    /// Revision of the card on show; bumped by every card the worker sends.
    pub fn plan_rev(&self) -> u64 {
        self.redraft.rev()
    }

    /// Apply of the card revision `rev` the person saw: a newer card arrived meanwhile is refused.
    pub fn apply_rev(&mut self, ed: &mut Editor, rev: u64) -> Result<i64, AiError> {
        let job = self.apply_rev_begin(ed, rev)?;
        self.apply_here(ed, job)
    }

    /// [`Self::apply_rev`] up to the write, which the caller runs (`apply_job`) and hands to
    /// [`Self::apply_end`].
    pub fn apply_rev_begin(&mut self, ed: &mut Editor, rev: u64) -> Result<ApplyJob, AiError> {
        if rev != self.redraft.rev() {
            return Err(AiError::ReviewNeeded);
        }
        self.apply_begin(ed)
    }

    /// The person's Apply: one `run_op`, one undo step, nothing else.
    pub fn apply(&mut self, ed: &mut Editor) -> Result<i64, AiError> {
        let job = self.apply_begin(ed)?;
        self.apply_here(ed, job)
    }

    fn apply_here(&mut self, ed: &mut Editor, mut job: ApplyJob) -> Result<i64, AiError> {
        let ran = job.write.take().map(|w| {
            let ran = run_here(ed, &w);
            job.write = Some(w);
            ran
        });
        let (done, parts) = match ran {
            Some((d, p)) => (Some(d), p),
            None => (None, vec![]),
        };
        self.apply_end(ed, job, done, parts)
    }

    /// The first half of [`Self::apply`]: the refusals, and the write to run.
    pub fn apply_begin(&mut self, ed: &mut Editor) -> Result<ApplyJob, AiError> {
        let Some(p) = self.plan.clone() else {
            return Err(AiError::EmptyPlan);
        };
        if self.busy || p.ack != self.sent || self.sync_out || !self.agent_free() || !self.reimport_waits.is_empty() {
            return Err(AiError::Busy);
        }
        // a revision the person has not seen is not the one they meant to apply
        if !p.unreviewed.is_empty() || !self.redraft.apply_armed() {
            return Err(AiError::ReviewNeeded);
        }
        let by = plan::proposers(&p.items);
        if p.blocked() {
            self.audit_apply(ed, "user", None, &p.compiled, "blocked", None, &by);
            return Err(AiError::Blocked);
        }
        if p.main_gate_blocks() {
            self.audit_apply(ed, "user", None, &p.compiled, "draft_gate", None, &by);
            return Err(AiError::Blocked);
        }
        if self.model_epoch != crate::ai::mcp_bridge::model_epoch() {
            return Err(AiError::Internal("another project was opened".to_string()));
        }
        // read before the write: a failed read after the commit must not undo the bookkeeping
        let top = ed.model.op_top()?;
        let mut job = ApplyJob { p: p.clone(), by, top, stamp: None, begun: Err(AiError::Stale), write: None, alone: None };
        if self.stale || super::exec::pictures_only(&p.compiled.steps) {
            return Ok(job);
        }
        // checked against the base copy the card was diffed with; no copy: refused
        let base = self.paths.as_ref().map(|x| x.0.clone()).unwrap_or_default();
        let audit = AuditEntry {
            session: self.session.clone(),
            actor: "user".to_string(),
            endpoint: Some(self.endpoint.clone()),
            model: Some(self.model_name.clone()),
            ..AuditEntry::default()
        };
        let ru = crate::ui_is_ru();
        let src = self.source_of(&p.items, &format!("{}#{}", self.session, self.asks), &self.last_ask);
        let before = super::exec::CellValues::read(&ed.model, &p.compiled.steps)?;
        job.stamp = Some((before, src.clone()));
        let merge = self.merge_of.clone();
        let (card, at) = (p.clone(), base.clone());
        // the check owns what it reads: it may run on the worker that holds the model
        let verify: super::apply_verify::Check<'static> = Box::new(move |m: &Model, since: u64| {
            let shown = super::apply_verify::Shown {
                base: &at,
                diff: &card.diff,
                truncated: card.truncated,
                scan: card.scan,
                limit: DIFF_LIMIT,
            };
            super::apply_verify::check(m, &shown, since)
        });
        let c = &p.compiled;
        match super::apply_verify::begin(ed, c, merge, Some(src), &base, verify, &audit, ru) {
            Ok((pending, w)) => {
                job.begun = Ok(Begun { pending, audit, ru });
                job.write = Some(w);
            }
            Err(e) => job.begun = Err(e),
        }
        Ok(job)
    }

    /// The second half of [`Self::apply`] once the write ran (`done`, with the `parts` it reported).
    pub fn apply_end(
        &mut self,
        ed: &mut Editor,
        job: ApplyJob,
        done: Option<super::apply_verify::Written>,
        parts: Vec<super::exec::Part>,
    ) -> Result<i64, AiError> {
        let _s = ddc_model::perf::span("apply.total");
        let ApplyJob { p, by, top, stamp, begun, write, alone } = job;
        // nothing to write: the pictures are laid below, unless the model moved on
        let pictures = !self.stale && super::exec::pictures_only(&p.compiled.steps);
        let res = match (begun, write, done) {
            (Err(_), None, None) if pictures => Ok(None),
            (Err(e), _, _) => Err(e),
            (Ok(b), Some(w), Some(done)) => {
                let r = super::apply_verify::finish(ed, b.pending, &w, done, &p.compiled, &b.audit, b.ru);
                if let (Ok(_), Some(last)) = (&r, parts.last()) {
                    if parts.len() > 1 {
                        let (rows, n) = (last.rows.to_string(), parts.len().to_string());
                        let msg = crate::tr("ai.apply.parts", &[("rows", &rows), ("parts", &n)]);
                        ed.say(crate::status::Severity::Info, msg);
                    }
                }
                self.events.extend(parts.into_iter().map(UiEvent::Applying));
                r
            }
            _ => Err(AiError::Internal("the Apply lost its write".to_string())),
        };
        match res {
            Ok(None) => self.lay_pictures(&p.compiled),
            Ok(Some(e)) => self.events.push_back(UiEvent::Failed(e)),
            Err(AiError::Diverged(t)) => {
                // the draft stays; a new copy re-previews it against the model as it is now
                self.stale = true;
                self.send_sync(ed);
                return Err(AiError::Diverged(t));
            }
            Err(AiError::Stale) => {
                self.audit_apply(ed, "user", None, &p.compiled, "stale", None, &by);
                self.stale = true;
                self.send_sync(ed);
                return Err(AiError::Stale);
            }
            Err(e) => {
                self.audit_apply(ed, "user", None, &p.compiled, "failed", None, &by);
                return Err(e);
            }
        }
        let op_seq = applied_seq(ed.model.op_top(), top, &mut self.events);
        let title = p
            .items
            .iter()
            .filter(|i| i.checked)
            .map(|i| i.title.as_str())
            .collect::<Vec<_>>()
            .join("; ");
        let why = p
            .items
            .iter()
            .filter(|i| i.checked && !i.why.is_empty())
            .map(|i| i.why.as_str())
            .collect::<Vec<_>>()
            .join("; ");
        let text = plan::audit_text(&title, &why);
        // no model step, so none for a later undo_step to find: undoing the drawing takes it back
        let step = (!pictures).then_some(op_seq);
        self.audit_apply(ed, "user", step, &p.compiled, "ok", text, &by);
        if let Some(Err(e)) = alone.map(|w| w.end(&ed.model, true)) {
            self.events.push_back(UiEvent::Failed(e.into()));
        }
        self.head = ed.model.change_head();
        self.trim_after_apply = true;
        self.asked = self.head;
        // a failed read leaves the copy short of the records: a fresh copy replaces it
        let stamped = stamp.and_then(|(before, src)| match before.changed(&ed.model) {
            Ok(cells) => (!cells.is_empty()).then_some((cells, src)),
            Err(_) => {
                self.force_sync = true;
                None
            }
        });
        self.acked_send(ToWorker::Applied {
            head: self.head,
            op_seq,
            stamped,
        });
        self.plan = None;
        // the next draft is a first draft, not a revision of the applied one
        self.redraft.clear();
        self.track.clear();
        self.stale = false;
        // the merge mark went in with the Apply's journal entry
        self.merge_of = None;
        Ok(op_seq)
    }

    fn send_sync(&mut self, ed: &Editor) {
        if let Err(e) = self.try_sync(ed) {
            self.events.push_back(UiEvent::Failed(e));
        }
    }

    fn try_sync(&mut self, ed: &Editor) -> Result<(), AiError> {
        match source_of(ed, self.memory) {
            Ok(source) => {
                self.sync_out = true;
                self.force_sync = false;
                self.next_sync = Some(Instant::now() + SYNC_GAP);
                self.asked = ed.model.change_head();
                self.send(ToWorker::Sync {
                    source,
                    head: self.asked,
                    // since the last copy known to be in: one still on its way may fail
                    changes: Some(ed.model.plan_changes(self.head)),
                });
                Ok(())
            }
            Err(e) => {
                self.next_sync = Some(Instant::now() + SYNC_RETRY);
                Err(e)
            }
        }
    }

    pub fn pump_core(&mut self, ed: &mut Editor) {
        // Save As moves the project: agents must see the new file at once
        self.tell_file(ed);
        self.step_worker();
        if !self.reimport_waits.is_empty() {
            for (id, landed) in crate::source_watch::take_settled() {
                let before = self.reimport_waits.len();
                self.reimport_waits.retain(|w| *w != id);
                if !landed && self.reimport_waits.len() < before {
                    self.acked_send(ToWorker::DropItem(id));
                }
            }
        }
        loop {
            match self.rx.try_recv() {
                Ok(m) => self.on_message(m, ed),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    if self.alive {
                        self.alive = false;
                        self.busy = false;
                        self.sync_out = false;
                        self.agent_out = 0;
                        self.agent_acked = self.agent_sent;
                        self.agent_late = false;
                        self.events.push_back(UiEvent::Failed(AiError::Internal(
                            crate::jobs::internal_error(),
                        )));
                    }
                    break;
                }
            }
        }
        let answered = !self.sync_out
            && self.acked == self.sent
            && self.agent_acked == self.agent_sent;
        if self.trim_after_apply && answered {
            self.trim_after_apply = false;
            crate::mem_trim::due();
            crate::mem_trim::run_if_due();
        }
        self.resync(ed);
        if !self.alive {
            return;
        }
        // a worker without a thread draws the late card only when a frame steps it
        if let Some(c) = self.wake.get().filter(|_| self.agent_late) {
            c.request_repaint_after(agent_draft::VIEW_GAP);
        }
        let moved = ed.model.plan_stale(self.head);
        self.stale = moved
            || self
                .plan
                .as_ref()
                .is_some_and(|p| ed.model.plan_stale(p.compiled.base_head));
        let due = self.next_sync.is_none_or(|t| Instant::now() >= t);
        let wanted =
            self.force_sync || (moved
                && (self.plan.is_some() || self.busy || !self.agent_drafts.is_empty()));
        if wanted && !self.sync_out && due {
            self.send_sync(ed);
        }
    }

    fn on_message(&mut self, m: FromWorker, ed: &mut Editor) {
        match m {
            FromWorker::Text(t) => self.events.push_back(UiEvent::Text(t)),
            FromWorker::Tool { name, ok, err, seq, made } => {
                if ok == Some(false) {
                    let e = tool_error_entry(&self.session, &self.endpoint, &self.model_name, &name, err.as_deref());
                    audit_write(&ed.model, &e);
                }
                // the model got the refusal as JSON; the person reads it in the UI language
                let code = err.as_deref().and_then(super::refusals::code_of);
                let detail = err.clone();
                let err = err.map(|e| super::refusals::human(&e));
                self.events.push_back(UiEvent::Tool { name, ok, err, code, detail, seq, made })
            }
            FromWorker::Plan(v) => {
                self.acked = v.ack;
                self.plan_at = Instant::now();
                if v.items.is_empty() && self.plan.is_some() && self.redraft.showing() {
                    self.events.push_back(UiEvent::DraftEmptied);
                }
                let keyed = crate::ai::ui::plan_delta::keyed(&v.items, &v.diff);
                let mine = self.track.take_own(v.ack);
                self.redraft.adopt(&keyed, &mine);
                self.track.on_plan(&keyed);
                let fixes = self.redraft.on_plan(&keyed);
                self.plan = if v.items.is_empty() { None } else { Some(v) };
                // the card is what the draft holds: the partial ghost has served
                self.partial = None;
                if !fixes.is_empty() {
                    self.set_checked(fixes);
                }
            }
            FromWorker::Usage(u) => {
                self.usage = Some(u);
                self.events.push_back(UiEvent::Usage(u));
            }
            FromWorker::Step(r) => self.events.push_back(UiEvent::Step(r)),
            FromWorker::Sent(s) => self.events.push_back(UiEvent::Sent(SentEntry::now(
                &self.endpoint,
                &self.model_name,
                &s,
            ))),
            FromWorker::Audit(e) => {
                if e.event == "reject" && e.status == "timeout" && e.actor.starts_with(ACTOR_PREFIX) {
                    self.events.push_back(UiEvent::AgentExpired);
                }
                audit_write(&ed.model, &e);
            }
            FromWorker::Failed(e) => self.events.push_back(UiEvent::Failed(e)),
            FromWorker::Idle => self.busy = false,
            FromWorker::Partial(m) => self.on_partial(m),
            FromWorker::AutoTurn => {
                self.busy = true;
                self.redraft.end_own();
            }
            FromWorker::TurnEnd(end) => self.events.push_back(UiEvent::TurnDone(end)),
            FromWorker::Ready { base, work } => self.paths = Some((base, work)),
            FromWorker::Progress { tokens } => self.events.push_back(UiEvent::Progress { tokens }),
            FromWorker::Preparing { done, total } => {
                self.events.push_back(UiEvent::Preparing { done, total })
            }
            FromWorker::Synced { head } => {
                // a second copy of the same state can land after an Apply has moved the head on
                self.head = self.head.max(head);
                if let Some(p) = self.plan.as_ref().filter(|_| self.sync_out) {
                    // the recompiled card follows this message: its rows are compared with these
                    self.track.on_synced(crate::ai::ui::plan_delta::keyed(&p.items, &p.diff));
                    self.events.push_back(UiEvent::Replanned);
                }
                self.asked = self.asked.max(head);
                self.sync_out = self.head < self.asked;
            }
            FromWorker::NeedSync => {
                self.sync_out = false;
                self.asked = self.head;
                self.next_sync = Some(Instant::now() + SYNC_RETRY);
                self.force_sync = true;
            }
            FromWorker::Snapshot { max_px, reply } => self.snapshots.push_back((max_px, reply)),
            FromWorker::AgentDrafts { list, ack, late } => {
                self.agent_acked = ack;
                self.agent_late = late;
                // a picture older than the person's last Apply or Discard would bring it back
                if ack == self.agent_sent {
                    self.agent_drafts = list;
                }
            }
            FromWorker::AgentApplyAsked { actor } => {
                self.events.push_back(UiEvent::AgentApplyAsked(actor))
            }
            FromWorker::Proposals(list) => self.proposals = list,
            FromWorker::ProposalTaken {
                id,
                envelope,
                base_head,
            } => self.on_proposal_taken(ed, id, *envelope, base_head),
            FromWorker::ProposalRefused { id, code } => {
                if self.proposal_out == Some(id) {
                    self.proposal_out = None;
                    self.proposal_dropped = false;
                }
                let result = Err(AiError::Model(code));
                self.events.push_back(UiEvent::ProposalApplied {
                    id,
                    result,
                    reload_error: None,
                });
            }
            FromWorker::ProposalEnded { id, state } => {
                self.events.push_back(UiEvent::ProposalEnded { id, state })
            }
            FromWorker::ValueRefused { item, why } => {
                self.events.push_back(UiEvent::ValueRefused { item, why })
            }
            FromWorker::McpDone => self.agent_out = self.agent_out.saturating_sub(1),
            FromWorker::ClashReview(d) => self.events.push_back(UiEvent::ClashReview(d)),
            FromWorker::RuleDraft { rule, text } => {
                self.events.push_back(UiEvent::RuleDraft { rule, text })
            }
            FromWorker::IssueDraft(t) => self.events.push_back(UiEvent::IssueDraft(t)),
            FromWorker::ExportOffer {
                cat,
                filter,
                columns,
                group,
                opts,
            } => self.events.push_back(UiEvent::ExportOffer {
                cat,
                filter,
                columns,
                group,
                opts,
            }),
            FromWorker::DwgOffer { numbers, n, path } => {
                self.events.push_back(UiEvent::DwgOffer { numbers, n, path })
            }
            FromWorker::FamilyExportOffer { name, ty, ext, path } => {
                self.events.push_back(UiEvent::FamilyExportOffer { name, ty, ext, path })
            }
            FromWorker::SaveOffer { file } => self.events.push_back(UiEvent::SaveOffer { file }),
            FromWorker::DocsOffer { keys, titles } => self.events.push_back(UiEvent::DocsOffer { keys, titles }),
            FromWorker::View(cmd) => self.events.push_back(UiEvent::View(cmd)),
            FromWorker::Found(f) => self.events.push_back(UiEvent::Found(f)),
            FromWorker::ScheduleMade(m) => self.events.push_back(UiEvent::ScheduleMade(m)),
            FromWorker::FamilyDraft {
                name,
                text,
                base_family,
                repair,
                queued,
            } => self.events.push_back(UiEvent::FamilyDraft {
                name,
                text,
                base_family,
                repair,
                queued,
            }),
            FromWorker::Req(offer) => self.events.push_back(UiEvent::Req(offer)),
            FromWorker::Merge(mut offer) => {
                // the worker edits its own copy of the file: the window belongs to the UI's model
                offer.model = ed.model.db_path();
                crate::collab::offer(offer)
            }
            FromWorker::Reimport(offer) => {
                if let Some(id) = offer.item {
                    // item numbers restart with a session: drop what an older one left
                    let _ = crate::source_watch::take_settled();
                    self.reimport_waits.push(id);
                }
                crate::source_watch::offer(offer);
            }
            FromWorker::UndoAsked { seq } => self.events.push_back(UiEvent::UndoAsked(seq)),
            FromWorker::PictureSkipped(s) => {
                self.picture_skips.insert(s);
            }
        }
    }

    /// What a wait for idle is still waiting on, for a test that timed out.
    pub fn idle_report(&self) -> String {
        format!(
            "busy={} sync_out={} acked={}/{} agent_active={} agent_acked={}/{} agent_late={} proposal_out={} plan={} stale={} alive={} running={:?}",
            self.busy, self.sync_out, self.acked, self.sent, self.agent_active(), self.agent_acked,
            self.agent_sent, self.agent_late, self.proposal_out.is_some(), self.plan.is_some(), self.stale, self.alive,
            super::tool_progress::running(&self.tools_now)
        )
    }

    /// The running tool call as the task card shows it.
    pub fn tool_now(&self) -> Option<crate::jobs::JobView> {
        super::tool_progress::view_of(&self.tools_now)
    }

    /// Cancel on the card: the call stops at its next check and the turn ends with it.
    pub fn cancel_tool(&self) {
        if let Some(p) = super::tool_progress::current(&self.tools_now) {
            p.cancel();
        }
        self.cancel();
    }

    /// Time per tool in this session.
    pub fn tool_times(&self) -> std::collections::BTreeMap<String, super::tool_progress::ToolTime> {
        super::tool_progress::times(&self.tools_now)
    }

    /// Every finished tool call of this session with its time and its limit.
    pub fn tool_log(&self) -> Vec<super::tool_progress::CallTime> {
        super::tool_progress::log(&self.tools_now)
    }

    /// For tests: the next `layout_services` ends after `plans` routing plans, not by its time;
    /// the later ones end when they are done.
    pub fn end_layout_after(&self, plans: usize) {
        super::tool_progress::end_layout_after(&self.tools_now, plans);
    }

    /// For tests and for shutting down: pumps until the worker has answered everything sent.
    pub fn wait_idle(&mut self, ed: &mut Editor, timeout: Duration) -> bool {
        let until = Instant::now() + timeout;
        loop {
            self.pump_core(ed);
            let settled = !self.busy
                && !self.sync_out
                && self.acked == self.sent
                && !self.agent_active()
                && self.agent_acked == self.agent_sent
                && !self.agent_late
                && self.proposal_out.is_none();
            if settled && !(self.plan.is_some() && self.stale) {
                return true;
            }
            if !self.alive || Instant::now() > until {
                return false;
            }
            thread::sleep(Duration::from_millis(2));
        }
    }
}

impl Detach for UiSession {
    fn detach(&mut self) {
        self.end();
        self.tx = mpsc::channel().0;
        if let Some(mut s) = self.stepped.take() {
            s.core.discard_pending();
        }
        // with no signal and no handle left, the drop that follows has nothing to wait for
        self.done = None;
        self.join = None;
    }
}

impl Drop for UiSession {
    fn drop(&mut self) {
        // past the wait the worker is left alone: it lands nothing and removes its files itself
        self.finish(JOIN_WAIT);
        // trimmed on a later frame, when the fields are gone too
        crate::mem_trim::due();
    }
}

struct ShotTag;

/// Said to the model instead of a picture with boxes in place of letters.
pub(super) const NO_FACE: &str = "no picture: the font of a character on screen could not be loaded; try again in a few seconds";

struct PendingShot {
    max_px: u32,
    reply: mpsc::Sender<Result<ImageData, String>>,
}

/// The session of this UI thread; the panel starts it, reads it and ends it through here.
pub fn with_session<R>(f: impl FnOnce(&mut Option<UiSession>) -> R) -> R {
    SESSION.with(|s| f(&mut s.borrow_mut()))
}

/// The panel reports where the plan or 3D view is drawn: the snapshot shows that rectangle.
pub fn set_view_rect(r: Option<egui::Rect>) {
    VIEW_RECT.with(|v| v.set(r));
}

/// The canvas rectangle of the last painted frame on this thread.
pub fn view_rect() -> Option<egui::Rect> {
    VIEW_RECT.with(Cell::get)
}

/// True from an assistant's request for the window's picture until the frame is taken: that
/// frame carries no notes to the person (toasts).
pub fn shot_pending() -> bool {
    SHOTS.with(|q| !q.borrow().is_empty())
}

/// A request for the window's picture as the assistant's worker sends it; the reply comes later.
#[cfg(test)]
pub fn queue_shot(max_px: u32) -> mpsc::Receiver<Result<ImageData, String>> {
    let (reply, rx) = mpsc::channel();
    SHOTS.with(|q| q.borrow_mut().push(PendingShot { max_px, reply }));
    rx
}

/// Once a frame on the UI thread.
pub fn pump(app: &mut crate::shell::EditorApp, ctx: &egui::Context) {
    let requests = SESSION.with(|s| {
        let mut s = s.borrow_mut();
        let Some(u) = s.as_mut() else {
            return vec![];
        };
        let _ = u.wake.get_or_init(|| ctx.clone());
        u.pump_core(&mut app.ed);
        if u.is_busy() || u.agent_active() {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
        u.take_snapshot_requests()
    });
    if !requests.is_empty() {
        SHOTS.with(|q| {
            q.borrow_mut().extend(
                requests
                    .into_iter()
                    .map(|(max_px, reply)| PendingShot { max_px, reply }),
            )
        });
        SHOT_HELD.set(true);
    }
    if SHOT_HELD.get() {
        match ddc_ui::i18n_fonts::faces(ctx) {
            Faces::Ready => {
                SHOT_HELD.set(false);
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(ShotTag)));
                ctx.request_repaint();
            }
            Faces::Loading => ctx.request_repaint_after(Duration::from_millis(100)),
            Faces::Failed => {
                SHOT_HELD.set(false);
                for shot in SHOTS.with(|q| std::mem::take(&mut *q.borrow_mut())) {
                    let _ = shot.reply.send(Err(NO_FACE.into()));
                }
            }
        }
    }
    let image = ctx.input(|i| {
        i.raw.events.iter().find_map(|e| match e {
            egui::Event::Screenshot {
                user_data, image, ..
            } if user_data
                .data
                .as_ref()
                .is_some_and(|d| d.downcast_ref::<ShotTag>().is_some()) =>
            {
                Some(image.clone())
            }
            _ => None,
        })
    });
    let Some(image) = image else {
        return;
    };
    let ppp = ctx.pixels_per_point();
    let rect = VIEW_RECT.with(Cell::get).map(|r| {
        [
            (r.min.x * ppp) as usize,
            (r.min.y * ppp) as usize,
            (r.width() * ppp) as usize,
            (r.height() * ppp) as usize,
        ]
    });
    for shot in SHOTS.with(|q| std::mem::take(&mut *q.borrow_mut())) {
        let _ = shot.reply.send(shot_data(&image, rect, shot.max_px));
    }
}

fn shot_data(
    image: &egui::ColorImage,
    rect: Option<[usize; 4]>,
    max_px: u32,
) -> Result<ImageData, String> {
    let (rgba, width, height) = crop_scale(image, rect, max_px);
    if width == 0 || height == 0 {
        return Err("empty view".to_string());
    }
    let bytes = encode_png(&rgba, width, height)?;
    Ok(ImageData {
        mime: "image/png",
        bytes: Arc::new(bytes),
        width,
        height,
    })
}

/// Crops to `[x, y, w, h]` in pixels and shrinks so the longer side fits `max_px`.
fn crop_scale(
    image: &egui::ColorImage,
    rect: Option<[usize; 4]>,
    max_px: u32,
) -> (Vec<u8>, u32, u32) {
    let [full_w, full_h] = image.size;
    let [x0, y0, w, h] = rect.unwrap_or([0, 0, full_w, full_h]);
    let x0 = x0.min(full_w);
    let y0 = y0.min(full_h);
    let w = w.min(full_w - x0);
    let h = h.min(full_h - y0);
    if w == 0 || h == 0 {
        return (vec![], 0, 0);
    }
    let longest = w.max(h);
    let limit = (max_px.max(1) as usize).min(longest);
    let out_w = (w * limit / longest).max(1);
    let out_h = (h * limit / longest).max(1);
    let mut rgba = Vec::with_capacity(out_w * out_h * 4);
    for oy in 0..out_h {
        let sy = y0 + oy * h / out_h;
        for ox in 0..out_w {
            let sx = x0 + ox * w / out_w;
            rgba.extend_from_slice(&image.pixels[sy * full_w + sx].to_array());
        }
    }
    (rgba, out_w as u32, out_h as u32)
}

pub(crate) fn encode_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Blocking findings and warnings of a plan.
fn audit_counts(issues: &[PlanIssue]) -> (u32, u32) {
    let n = |l: validate::IssueLevel| issues.iter().filter(|i| i.level == l).count() as u32;
    (n(validate::IssueLevel::Block), n(validate::IssueLevel::Warn))
}

/// Caps and confirms follow the session's own target: only a draft skips the main model's caps.
/// The person's Apply between its halves: the session's half, and the write that runs on the
/// editor's model or on a worker that holds it (`apply_job`).
pub struct ApplyJob {
    p: Arc<PlanView>,
    by: Vec<String>,
    top: i64,
    stamp: Option<(super::exec::CellValues, ddc_model::ValueSrc)>,
    /// Refused before the write (stale, no base copy), or begun.
    begun: Result<Begun, AiError>,
    write: Option<super::apply_verify::Write<'static>>,
    /// An Apply nobody pressed is listed with the runs of the tools.
    alone: Option<ddc_model::tool_steps::ToolWork>,
}

struct Begun {
    pending: super::exec::Pending,
    audit: AuditEntry,
    ru: bool,
}

impl ApplyJob {
    /// The same Apply as one the ask level makes without the person's press.
    pub fn alone(mut self, m: &Model) -> Result<ApplyJob, AiError> {
        self.alone = Some(ddc_model::tool_steps::ToolWork::begin(m)?);
        Ok(self)
    }

    /// The write to run elsewhere; [`Self::put_write`] brings it back for [`UiSession::apply_end`].
    pub fn take_write(&mut self) -> Option<super::apply_verify::Write<'static>> {
        self.write.take()
    }

    pub fn put_write(&mut self, w: super::apply_verify::Write<'static>) {
        self.write = Some(w);
    }

    /// Changes the card counted: what the progress of the write goes by.
    pub fn rows(&self) -> usize {
        self.p.scan.total
    }
}

/// Runs `w` on the editor's model, hearing its parts.
pub fn run_here(
    ed: &mut Editor,
    w: &super::apply_verify::Write<'_>,
) -> (super::apply_verify::Written, Vec<super::exec::Part>) {
    let parts = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
    let heard = parts.clone();
    let done = super::exec::with_progress(Box::new(move |x| heard.borrow_mut().push(x)), || {
        w.run(&mut ed.model)
    });
    let parts = std::mem::take(&mut *parts.borrow_mut());
    (done, parts)
}

fn gate_issues(
    caps: &validate::PlanCaps,
    target: catalog::Target,
    plan: &PlanState,
    diff: &[plan::ElemDiff],
) -> Vec<PlanIssue> {
    gate_issues_sized(caps, target, plan, validate::PlanSize::of(diff))
}

/// [`gate_issues`] for the size of the whole plan, read in pages.
fn gate_issues_sized(
    caps: &validate::PlanCaps,
    target: catalog::Target,
    plan: &PlanState,
    size: validate::PlanSize,
) -> Vec<PlanIssue> {
    validate::plan_issues_with(caps, &plan.items, size, target, plan.allow_large)
}

/// A draft plan is gated as a draft, but Apply lands in the main model: its caps are shown too.
#[cfg(test)]
fn main_issues_of(
    caps: &validate::PlanCaps,
    target: catalog::Target,
    plan: &PlanState,
    diff: &[plan::ElemDiff],
) -> Vec<PlanIssue> {
    if target == catalog::Target::Main {
        return vec![];
    }
    gate_issues(caps, catalog::Target::Main, plan, diff)
}

/// The journal seq of a committed Apply. A failed read after the commit settles it as applied
/// with the view not refreshed (the step is `top + 1`), never as a failed Apply.
thread_local! {
    /// Log writes that failed since the panel last looked: (an applied change, anything else).
    static AUDIT_LOST: Cell<(bool, bool)> = const { Cell::new((false, false)) };
}

/// Writes one entry of the assistant log. A failure is kept for the panel's warning, so an
/// Apply never lands silently without its entry; the change itself stays.
pub fn audit_write(m: &Model, e: &AuditEntry) -> bool {
    match m.audit_append(e) {
        Ok(_) => true,
        Err(err) => {
            eprintln!("assistant audit: {}", ddc_ai::secret::scrub_known(&err.to_string()));
            let applied = e.event == "apply" && e.status.starts_with("ok");
            AUDIT_LOST.with(|c| {
                let (a, o) = c.get();
                c.set((a || applied, o || !applied));
            });
            false
        }
    }
}

/// Longest tool error text kept in the log.
const AUDIT_ERR_CHARS: usize = 2000;
const TURN_ERR_CHARS: usize = 300;

/// A failed tool call as a log entry: the tool and the full reason, not only that it failed.
fn tool_error_entry(session: &str, endpoint: &str, model: &str, name: &str, err: Option<&str>) -> AuditEntry {
    let why: String = err.unwrap_or("").chars().take(AUDIT_ERR_CHARS).collect();
    AuditEntry {
        session: session.to_string(),
        actor: "assistant".to_string(),
        event: "tool_error".to_string(),
        endpoint: Some(endpoint.to_string()),
        model: Some(model.to_string()),
        text: Some(format!("{name}: {why}")),
        status: "failed".to_string(),
        ..AuditEntry::default()
    }
}

/// What failed to reach the log since the last call, and forgets it.
pub fn take_audit_lost() -> (bool, bool) {
    AUDIT_LOST.with(|c| c.replace((false, false)))
}

fn applied_seq(
    read: Result<i64, ddc_model::Error>,
    top: i64,
    events: &mut VecDeque<UiEvent>,
) -> i64 {
    match read {
        Ok(seq) => seq,
        Err(e) => {
            events.push_back(UiEvent::Failed(AiError::AppliedNotRefreshed(e.in_words())));
            top + 1
        }
    }
}

#[cfg(test)]
mod bigmodel_tests;
#[cfg(test)]
mod partial_tests;
#[cfg(test)]
mod late_sync_tests;

#[cfg(test)]
mod opening_type_name_tests;

#[cfg(test)]
mod qto_e2e_tests;
#[cfg(test)]
mod modal_tool_tests;
#[cfg(test)]
#[path = "session/daily_tests.rs"]
mod daily_tests;

#[cfg(test)]
mod tool_error_tests {
    use super::*;

    #[test]
    fn a_failed_tool_leaves_its_reason_in_the_log() {
        let e = tool_error_entry("s", "ep", "m", "create_geometry", Some("door GF-D06 does not fit the wall"));
        assert_eq!((e.event.as_str(), e.status.as_str()), ("tool_error", "failed"));
        assert_eq!(e.text.as_deref(), Some("create_geometry: door GF-D06 does not fit the wall"));
        let long = "x".repeat(AUDIT_ERR_CHARS * 2);
        let e = tool_error_entry("s", "ep", "m", "t", Some(&long));
        assert_eq!(e.text.unwrap().chars().count(), AUDIT_ERR_CHARS + 3);
    }
}

/// A question sent while proposing is answered as a read: no plan, no question back. A point the
/// person picked or a plan file means the request is about a change.
fn read_mode(mode: Mode, text: &str, about_change: bool) -> Mode {
    if mode == Mode::Propose && !about_change && ddc_ai::question::is_read_question(text) {
        Mode::ReadOnly
    } else {
        mode
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn op_top_error_after_commit_settles_as_applied() {
        let mut ev = VecDeque::new();
        assert_eq!(applied_seq(Ok(9), 4, &mut ev), 9);
        assert!(ev.is_empty(), "a good read says nothing");
        let read = Err(ddc_model::Error::Invalid("disk read".into()));
        assert_eq!(applied_seq(read, 4, &mut ev), 5, "the committed step, not a failure");
        assert_eq!(ev.len(), 1, "said once");
        match ev.pop_front() {
            Some(UiEvent::Failed(AiError::AppliedNotRefreshed(t))) => {
                assert!(t.contains("disk read"), "{t}")
            }
            other => panic!("expected applied, not refreshed: {other:?}"),
        }
    }

    #[test]
    fn every_catalog_tool_has_one_handler_and_back() {
        for s in catalog::catalog() {
            assert!(handler(s.name).is_some(), "no handler for {}", s.name);
        }
        for (name, _) in tools_read::HANDLERS
            .iter()
            .chain(tools_write::HANDLERS.iter())
            .chain(super::super::norm_tools::HANDLERS.iter())
            .chain(super::super::plant_tools::HANDLERS.iter())
        {
            assert!(
                catalog::find(name).is_some(),
                "{name} is not in the catalog"
            );
        }
    }

    #[test]
    fn handlers_match_the_declared_access() {
        for (name, _) in tools_read::HANDLERS
            .iter()
            .chain(super::super::norm_tools::HANDLERS.iter())
        {
            assert!(
                matches!(catalog::find(name).unwrap().access, Access::Read),
                "{name}"
            );
        }
        for (name, _) in tools_write::HANDLERS.iter().chain(super::super::plant_tools::HANDLERS.iter()) {
            assert!(
                !matches!(catalog::find(name).unwrap().access, Access::Read),
                "{name}"
            );
        }
    }

    fn image(w: usize, h: usize) -> egui::ColorImage {
        let mut pixels = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                pixels.push(egui::Color32::from_rgb(x as u8, y as u8, 0));
            }
        }
        egui::ColorImage {
            size: [w, h],
            source_size: egui::vec2(w as f32, h as f32),
            pixels,
        }
    }

    #[test]
    fn crop_takes_the_view_rectangle() {
        let (rgba, w, h) = crop_scale(&image(10, 10), Some([2, 3, 4, 5]), 1280);
        assert_eq!((w, h), (4, 5));
        assert_eq!(&rgba[..4], &[2, 3, 0, 255]);
    }

    #[test]
    fn scale_fits_the_longer_side_and_keeps_shape() {
        let (rgba, w, h) = crop_scale(&image(200, 100), None, 50);
        assert_eq!((w, h), (50, 25));
        assert_eq!(rgba.len(), 50 * 25 * 4);
    }

    #[test]
    fn a_rectangle_outside_the_image_is_empty() {
        assert_eq!(crop_scale(&image(4, 4), Some([9, 9, 3, 3]), 100).1, 0);
    }

    #[test]
    fn session_passes_core_target() {
        let n = validate::LARGE_PLAN + 1;
        let diff: Vec<plan::ElemDiff> = (0..n)
            .map(|i| plan::ElemDiff {
                key: ("walls".to_string(), i as i64),
                kind: ddc_model::RowKind::Changed,
                item: Some(1),
                level: None,
                label: String::new(),
                cells: vec![],
            })
            .collect();
        let mut st = PlanState::default();
        assert!(gate_issues(&validate::PlanCaps::default(), catalog::Target::Draft, &st, &diff).is_empty());
        assert!(!gate_issues(&validate::PlanCaps::default(), catalog::Target::Main, &st, &diff).is_empty());
        st.allow_large = true;
        assert!(gate_issues(&validate::PlanCaps::default(), catalog::Target::Main, &st, &diff).is_empty());
    }

    fn gated_view(gated: catalog::Target, n: usize, compiled: CompiledPlan) -> PlanView {
        let diff: Vec<plan::ElemDiff> = (0..n)
            .map(|i| plan::ElemDiff {
                key: ("walls".to_string(), i as i64),
                kind: ddc_model::RowKind::Changed,
                item: Some(1),
                level: None,
                label: String::new(),
                cells: vec![],
            })
            .collect();
        let st = PlanState::default();
        PlanView {
            items: vec![],
            issues: gate_issues(&validate::PlanCaps::default(), gated, &st, &diff),
            main_issues: main_issues_of(&validate::PlanCaps::default(), gated, &st, &diff),
            diff,
            secondary: 0,
            qty: vec![],
            preview: Arc::new(preview::PreviewSet::default()),
            compiled,
            stale: false,
            variants: vec![],
            variant: 0,
            truncated: false,
            scan: ddc_model::DiffScan::default(),
            flagged: 0,
            ack: 0,
            gated,
            allow_large: st.allow_large,
            unreviewed: vec![],
            expires_in: None,
            deliver: None,
            self_check: None,
            origin: Default::default(),
        }
    }

    fn no_steps(ed: &Editor) -> CompiledPlan {
        CompiledPlan {
            base_head: ed.model.change_head(),
            steps: Arc::new(vec![]),
        }
    }

    #[test]
    fn draft_plan_over_cap_refused_on_main_apply() {
        let ed = Editor::new_in_memory().unwrap();
        let mut v = gated_view(
            catalog::Target::Draft,
            validate::LARGE_PLAN + 1,
            no_steps(&ed),
        );
        assert!(!v.blocked(), "the draft gate let it through");
        assert!(v.main_gate_blocks(), "the main model's caps refuse it");
        let mut st = PlanState::default();
        st.allow_large = true;
        v.main_issues = main_issues_of(&validate::PlanCaps::default(), catalog::Target::Draft, &st, &v.diff);
        assert!(!v.main_gate_blocks(), "the person's confirm still counts");
    }

    #[test]
    fn draft_plan_over_cap_shows_allow_large() {
        let ed = Editor::new_in_memory().unwrap();
        let v = gated_view(
            catalog::Target::Draft,
            validate::LARGE_PLAN + 1,
            no_steps(&ed),
        );
        assert!(v.issues.is_empty(), "the draft gate itself is silent");
        assert!(v
            .main_issues
            .iter()
            .any(|i| i.text_key == "ai.issue.too_large"));
        assert!(super::super::ui::logic::allow_large_offer(
            &v.issues,
            &v.main_issues,
            v.allow_large
        ));
    }

    #[test]
    fn can_apply_false_for_draft_plan_over_cap() {
        let ed = Editor::new_in_memory().unwrap();
        let mut v = gated_view(
            catalog::Target::Draft,
            validate::LARGE_PLAN + 1,
            no_steps(&ed),
        );
        assert!(v.main_gate_blocks(), "over the cap: Apply must be off");
        // the toggle republishes a view gated with the confirm: nothing stale to invalidate
        let mut st = PlanState::default();
        st.allow_large = true;
        v.allow_large = true;
        v.main_issues = main_issues_of(&validate::PlanCaps::default(), catalog::Target::Draft, &st, &v.diff);
        assert!(!v.main_gate_blocks());
        let small = gated_view(catalog::Target::Draft, 1, no_steps(&ed));
        assert!(!small.main_gate_blocks() && small.main_issues.is_empty());
    }

    #[test]
    fn draft_plan_within_cap_applies_one_undo() {
        let mut ed = Editor::new_in_memory().unwrap();
        let top = ed.model.op_top().unwrap();
        let next: i64 = ed
            .model
            .sql()
            .query_row("SELECT coalesce(max(id),0)+1 FROM wall", [], |r| r.get(0))
            .unwrap();
        let spec = ddc_model::WallSpec {
            a: (0.0, 0.0),
            b: (4.0, 0.0),
            level: ed.level,
            base_offset: 0.0,
            height: 3.0,
            wall_type: ed.types[0].id,
            offset0: None,
        };
        let compiled = CompiledPlan {
            base_head: ed.model.change_head(),
            steps: Arc::new(vec![super::super::ModelStep::Walls {
                specs: vec![spec],
                expect: vec![next],
            }]),
        };
        let v = gated_view(catalog::Target::Draft, 1, compiled);
        assert!(!v.blocked() && !v.main_gate_blocks());
        super::super::exec::apply_checked(&mut ed, &v.compiled).unwrap();
        assert_eq!(ed.model.op_top().unwrap(), top + 1, "one undo step");
        ed.undo();
        assert_eq!(ed.model.op_top().unwrap(), top);
    }

    #[test]
    fn main_plan_gates_unchanged() {
        let ed = Editor::new_in_memory().unwrap();
        let v = gated_view(
            catalog::Target::Main,
            validate::LARGE_PLAN + 1,
            no_steps(&ed),
        );
        assert!(v.blocked(), "main caps block it as before");
        assert!(!v.main_gate_blocks(), "no second gate for a main plan");
        let small = gated_view(catalog::Target::Main, 1, no_steps(&ed));
        assert!(!small.blocked() && !small.main_gate_blocks());
    }

    #[test]
    fn value_edit_on_conflicted_item_keeps_old_conflict_only() {
        let old = "variant changed: depended on item 3";
        // the item's own conflict, unchanged by the value: the value is taken
        assert_eq!(value_refusal(Ok(()), Some(old), Some(old)), None);
        // the value cleared it: taken
        assert_eq!(value_refusal(Ok(()), Some(old), None), None);
        // a new conflict, or another one than before: refused with that reason
        let new = "the wall overlaps item 2";
        assert_eq!(value_refusal(Ok(()), None, Some(new)), Some(new.to_string()));
        assert_eq!(value_refusal(Ok(()), Some(old), Some(new)), Some(new.to_string()));
        // a value that does not compile is refused whatever the item had
        let err = Err("zero length".to_string());
        assert_eq!(value_refusal(err, Some(old), Some(old)), Some("zero length".to_string()));
        // the refusal says what to do next, in both languages
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ru] {
            let cat = ddc_ui::Catalog::new(lang);
            let line = cat.tf("ai.value.refused", &[("why", new)]);
            assert!(line.contains(new), "{lang:?}: {line}");
            let next = cat.t("ai.value.refused_next");
            assert!(!next.is_empty() && next != "ai.value.refused_next", "{lang:?}");
            let ru = next.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c));
            assert_eq!(ru, lang == ddc_ui::Lang::Ru, "{lang:?}: {next}");
        }
    }

    #[test]
    fn png_has_the_signature() {
        let bytes = encode_png(&[0, 0, 0, 255], 1, 1).unwrap();
        assert_eq!(&bytes[..4], &[0x89, b'P', b'N', b'G']);
    }
}

/// "Stopped ..., left out: ...": the calls a stop left unrun, else the unfinished rest of the
/// request. `None` for an answered turn and for the person's own stop with nothing unrun.
fn stopped_line(end: &TurnEnd, unrun: &[String]) -> Option<String> {
    let mut names: Vec<(&str, usize)> = Vec::new();
    for n in unrun {
        match names.iter_mut().find(|x| x.0 == n) {
            Some(x) => x.1 += 1,
            None => names.push((n, 1)),
        }
    }
    let list = names.iter().map(|(n, k)| {
        let key = crate::ai::ui::logic::tool_key(n);
        let name = crate::tr(&key, &[]);
        let name = if name == key { n.to_string() } else { name };
        if *k > 1 { format!("{name} \u{d7}{k}") } else { name }
    });
    let calls = (!unrun.is_empty()).then(|| crate::tr("ai.stopped.calls", &[("calls", &list.collect::<Vec<_>>().join(", "))]));
    match end {
        TurnEnd::Answered => None,
        TurnEnd::Cancelled => calls.map(|left| crate::tr("ai.stopped.person", &[("left", &left)])),
        TurnEnd::LimitHit(w) => {
            let what = crate::tr(crate::ai::ui::logic::turn_limit_name(w), &[]);
            let left = calls.unwrap_or_else(|| crate::tr("ai.stopped.rest", &[]));
            Some(crate::tr("ai.stopped.line", &[("what", &what), ("left", &left)]))
        }
    }
}
