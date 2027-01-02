// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The command registry: every model command, read or edit, with a
//! stable id, a version, typed input and result schemas and an en/ru text key. Chat, external
//! agents, scripts and the command line all reach the model through `call`; a failure is always
//! a coded error, never a silent nothing.

use crate::catalog::{self, Client, Retired, Target, Tier, TierPolicy, ToolSpec};
use crate::refusal::{self, Refusal, RefusalCode};
use crate::limits;
use crate::convo::{CallCx, Mode, ToolHost, ToolOutcome};
use crate::mcp::tools as mcp_tools;
use crate::J;
use serde_json::json;
use std::sync::OnceLock;

/// Version of the export document; bumped when its own shape changes.
pub const REGISTRY_VERSION: u32 = 1;
/// Prefix of the en/ru description keys: `api.cmd.<id>`.
pub const TEXT_PREFIX: &str = "api.cmd.";
pub const MAX_SHOWN_ID: usize = crate::limits::SHOWN_ID.us();

pub use crate::catalog::{Answer, Effect, Kind};

/// Where a command is offered. Chat commands are also offered to agents and the command line;
/// the group, draft and file commands need a caller with its own draft, so the chat lacks them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    All,
    AgentOnly,
}

impl Surface {
    pub fn as_str(self) -> &'static str {
        match self {
            Surface::All => "all",
            Surface::AgentOnly => "agent",
        }
    }
}

/// Who is calling: decides which surfaces it reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    Chat,
    /// An external agent over MCP.
    Agent,
    /// The command line and scripts run outside the chat; they work a draft like an agent.
    Cli,
}

impl Caller {
    pub fn reaches(self, s: Surface) -> bool {
        s == Surface::All || self != Caller::Chat
    }
}

#[derive(Clone, Copy)]
pub struct Command {
    pub spec: &'static ToolSpec,
    pub version: u32,
    pub kind: Kind,
    pub surface: Surface,
}

impl std::fmt::Debug for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Command")
            .field("id", &self.id())
            .field("version", &self.version)
            .field("kind", &self.kind)
            .field("surface", &self.surface)
            .finish()
    }
}

impl Command {
    pub fn id(&self) -> &'static str {
        self.spec.name
    }

    pub fn text_key(&self) -> String {
        format!("{TEXT_PREFIX}{}", self.id())
    }

    pub fn input_schema(&self) -> J {
        (self.spec.input)().to_json()
    }

    pub fn result_schema(&self) -> J {
        let ok = match self.spec.answer {
            Answer::PlanItem => plan_item_schema(),
            Answer::Data => json!({"type": "object", "required": ["untrusted"],
                "properties": {"untrusted": {"const": "data"}}}),
        };
        json!({"oneOf": [ok, error_schema()]})
    }

    pub fn validate(&self, args: &J) -> Result<(), CmdError> {
        catalog::validate(self.spec, args).map_err(|e| CmdError::invalid(self.spec, args, &e))
    }
}

/// Every command in a stable order: the chat catalog, then the agent-only commands. Kind,
/// version, effect and answer live on the one definition (`ToolSpec`).
pub fn commands() -> &'static [Command] {
    static ALL: OnceLock<Vec<Command>> = OnceLock::new();
    ALL.get_or_init(|| {
        let make = |spec: &'static ToolSpec, surface| Command {
            spec,
            version: spec.version,
            kind: spec.kind,
            surface,
        };
        let chat = catalog::catalog().iter().map(|s| make(s, Surface::All));
        let here = mcp_tools::only_here().iter().map(|s| make(s, Surface::AgentOnly));
        chat.chain(here).collect()
    })
}

pub fn find(id: &str) -> Option<&'static Command> {
    commands().iter().find(|c| c.id() == id)
}

/// Stable machine codes; the message beside them is for people.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCode {
    UnknownCommand,
    InvalidArgs,
    NotAllowed,
    NotFound,
    /// The command was valid but would change nothing: said aloud, never silent.
    NoEffect,
    Conflict,
    Limit,
    Cancelled,
    /// The caller's session is busy (a group is open, the worker is full): try again later.
    Busy,
    Failed,
}

pub const ERROR_CODES: [ErrorCode; 10] = [
    ErrorCode::UnknownCommand,
    ErrorCode::InvalidArgs,
    ErrorCode::NotAllowed,
    ErrorCode::NotFound,
    ErrorCode::NoEffect,
    ErrorCode::Conflict,
    ErrorCode::Limit,
    ErrorCode::Cancelled,
    ErrorCode::Busy,
    ErrorCode::Failed,
];

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::UnknownCommand => "unknown_command",
            ErrorCode::InvalidArgs => "invalid_args",
            ErrorCode::NotAllowed => "not_allowed",
            ErrorCode::NotFound => "not_found",
            ErrorCode::NoEffect => "no_effect",
            ErrorCode::Conflict => "conflict",
            ErrorCode::Limit => "limit",
            ErrorCode::Cancelled => "cancelled",
            ErrorCode::Busy => "busy",
            ErrorCode::Failed => "failed",
        }
    }

    pub fn parse(s: &str) -> Option<ErrorCode> {
        ERROR_CODES.into_iter().find(|c| c.as_str() == s)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CmdError {
    pub code: ErrorCode,
    pub message: String,
    /// JSON path of the offending argument, `args.items[2].cat`.
    pub path: Option<String>,
    /// Element references the error is about, `door:7`.
    pub refs: Vec<String>,
    /// The typed refusal when the failing side named one; otherwise `refusal()` derives it.
    pub refusal: Option<Refusal>,
    /// What to change, more exact than the refusal's generic advice (`contract::repair`).
    pub hint: Option<String>,
    /// The call's arguments with that change made, when it can be made mechanically.
    pub suggested: Option<J>,
}

/// `stair: Comfort { riser: r, tread: t, value: v }` (a debug print) as a sentence with the range.
fn comfort_text(s: &str) -> Option<String> {
    let (head, body) = s.split_once("Comfort {")?;
    let num = |k: &str| -> Option<f64> {
        let i = body.find(&format!("{k}: "))? + k.len() + 2;
        body[i..].split([',', ' ', '}']).next()?.parse().ok()
    };
    let (riser, value) = (num("riser")?, num("value")?);
    let (word, t) = match num("tread") {
        Some(t) => ("tread", t),
        None => ("going", num("going")?),
    };
    let (lo, hi) = ddc_geom::stair::COMFORT;
    Some(format!(
        "{head}2 x riser + {word} = {value:.3} m is outside the allowed {lo:.2}..{hi:.2} m \
         (riser {riser}, {word} {t}); change the {word} or the riser height so 2R + T is in range"
    ))
}

impl ErrorCode {
    /// The refusal code of an error that named none.
    /// A stale plan names itself (`AiError::Stale`, a `status: stale` reply), never by wording.
    pub fn refusal_code(self) -> RefusalCode {
        match self {
            ErrorCode::UnknownCommand => RefusalCode::UnknownTool,
            ErrorCode::InvalidArgs => RefusalCode::InvalidArgs,
            ErrorCode::NotAllowed => RefusalCode::NotAllowedInMode,
            ErrorCode::NotFound => RefusalCode::UnknownTarget,
            ErrorCode::NoEffect => RefusalCode::NoEffect,
            ErrorCode::Conflict => RefusalCode::PlanConflict,
            ErrorCode::Limit => RefusalCode::LimitExceeded,
            ErrorCode::Cancelled => RefusalCode::Cancelled,
            ErrorCode::Busy => RefusalCode::Busy,
            ErrorCode::Failed => RefusalCode::Internal,
        }
    }

    /// The registry code a refusal keeps in the older `code` field.
    pub fn of_refusal(c: RefusalCode) -> ErrorCode {
        match c {
            RefusalCode::InvalidArgs | RefusalCode::DraftInvalid | RefusalCode::NameTaken => {
                ErrorCode::InvalidArgs
            }
            RefusalCode::UnknownTarget | RefusalCode::UnknownFamily => ErrorCode::NotFound,
            RefusalCode::NoEffect => ErrorCode::NoEffect,
            RefusalCode::ToolRetired | RefusalCode::UnknownTool => ErrorCode::UnknownCommand,
            RefusalCode::SnapshotsOff
            | RefusalCode::NotAllowedInMode
            | RefusalCode::NeedsConfirmation
            | RefusalCode::MassDeleteBlocked => ErrorCode::NotAllowed,
            RefusalCode::Busy => ErrorCode::Busy,
            RefusalCode::PlanStale | RefusalCode::PlanConflict | RefusalCode::SinceExpired => {
                ErrorCode::Conflict
            }
            RefusalCode::LimitExceeded | RefusalCode::TextTooLarge => ErrorCode::Limit,
            RefusalCode::Cancelled => ErrorCode::Cancelled,
            RefusalCode::SnapshotUnavailable | RefusalCode::RepairStopped | RefusalCode::Internal => {
                ErrorCode::Failed
            }
            // the spine's own codes never reach an AI caller
            _ => ErrorCode::Failed,
        }
    }
}

/// A command id as its static name: how a refusal read back from text names its fixes.
pub fn known_command(name: &str) -> Option<&'static str> {
    find(name).map(Command::id)
}

const NOT_FOUND: &[&str] = &["no element", "no level", "no item", "no option", "no set ", "not found", "gone"];
const CONFLICT: &[&str] = &["stale", "changed since", "conflict"];
const LIMIT: &[&str] = &["too many", "too large", "limit", "low on", "free disk", "memory is low"];
const NO_EFFECT: &[&str] = &["nothing is selected", "nothing to "];
// a handler's plain refusal of the request is never an editor failure (`internal`)
const INVALID: &[&str] = &[
    "must", "expected", "bad ", "unknown ", "needs ", "is empty", "give ", "is unknown",
    "is needed", "is not a ", ": only ", "cannot be ", "cannot assign", "cannot vary",
    "zero length", "geometry: ", "zerolength", "is still referenced by", "is ambiguous",
];
/// Read last, so a sentence that also names its fix (`has no wall type; give type`) stays invalid.
const ABSENT: &[&str] = &["has no ", "no longer"];

impl CmdError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> CmdError {
        let message = message.into();
        CmdError {
            code,
            refs: refs_in(&message),
            path: None,
            message,
            refusal: None,
            hint: None,
            suggested: None,
        }
    }

    pub fn refused(r: Refusal) -> CmdError {
        let message = r.detail.clone().unwrap_or_else(|| refusal::message(&r, "en"));
        let mut e = CmdError::new(ErrorCode::of_refusal(r.code), message);
        e.path = r.arg_of("path").map(str::to_string);
        e.refusal = Some(r);
        e
    }

    /// The typed refusal: the one named, or derived from the code, path and message.
    pub fn refusal(&self) -> Refusal {
        if let Some(r) = &self.refusal {
            return r.clone();
        }
        let mut r = refusal::of(self.code.refusal_code()).detail(self.message.clone());
        if let Some(p) = &self.path {
            r = r.arg("path", p.clone());
        }
        r
    }

    /// A schema failure of `args`, with the hint and the corrected arguments the schema allows.
    pub fn invalid(spec: &ToolSpec, args: &J, err: &str) -> CmdError {
        let mut e = CmdError::from_text(err);
        if let Some(r) = crate::contract::repair(&(spec.input)(), args, err) {
            e.hint = Some(r.hint);
            e.suggested = r.args;
        }
        e
    }

    /// How a handler names its failure: `code: message`, which `from_text` reads back exactly.
    pub fn wire(code: ErrorCode, message: impl std::fmt::Display) -> String {
        format!("{}: {message}", code.as_str())
    }

    /// A handler's text: a leading `code: ` (see `wire`) wins. Only older handlers that do not
    /// name a code yet fall through to the reading of their wording.
    pub fn from_text(text: &str) -> CmdError {
        if let Some(r) = refusal::from_wire(text, &known_command) {
            return CmdError::refused(r);
        }
        if let Some((head, rest)) = text.split_once(": ") {
            if let Some(code) = ErrorCode::parse(head) {
                return CmdError::new(code, rest).way_out();
            }
        }
        if let Some(code) = ErrorCode::parse(text) {
            return CmdError::new(code, text);
        }
        // the model's own rule refusals (`Error::Invalid`) are fixable arguments, never internal
        if let Some(rest) = text.strip_prefix("invalid: ") {
            return CmdError::new(ErrorCode::InvalidArgs, comfort_text(rest).unwrap_or_else(|| rest.to_string()))
                .way_out();
        }
        let lower = text.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
        // the argument validator always names the path first: `args.x: expected string`
        if text.starts_with("args") {
            if let Some((path, _)) = text.split_once(": ") {
                let mut e = CmdError::new(ErrorCode::InvalidArgs, text);
                e.path = Some(path.to_string());
                return e;
            }
        }
        let code = if lower.starts_with("unknown tool") {
            ErrorCode::UnknownCommand
        } else if has(NO_EFFECT) {
            ErrorCode::NoEffect
        } else if has(NOT_FOUND) {
            ErrorCode::NotFound
        } else if has(CONFLICT) {
            ErrorCode::Conflict
        } else if has(LIMIT) {
            ErrorCode::Limit
        } else if has(INVALID) {
            ErrorCode::InvalidArgs
        } else if has(ABSENT) {
            ErrorCode::NotFound
        } else {
            ErrorCode::Failed
        };
        CmdError::new(code, text).way_out()
    }

    /// The hint for a refusal whose words name what blocks it but not the way out.
    fn way_out(mut self) -> CmdError {
        let lower = self.message.to_lowercase();
        if lower.contains(" is still referenced by ") || lower.contains(" still holds ") {
            self.hint = Some("Delete or move the elements named in the error first (or give them another type), then repeat the call".into());
        } else if lower.contains("zerolength") {
            self.hint = Some("Two points of one wall or line are the same point: give a start and an end that differ".into());
        }
        self
    }

    /// The wire form, at most `ERROR_REPLY` bytes: a longer one has its long texts cut, each cut
    /// marked. The corrected call is kept whole or left out, never cut.
    pub fn to_text(&self) -> String {
        let max = limits::ERROR_REPLY.us();
        let whole = self.whole_text();
        if whole.len() <= max {
            return whole;
        }
        if let Some(once) = self.detail_once().filter(|t| t.len() <= max) {
            return once;
        }
        for keep in [800, 600, 400, 200, 100, 40] {
            let short = self.shortened(keep).wire_text();
            if short.len() <= max {
                return short;
            }
        }
        let mut least = self.shortened(40);
        least.suggested = None;
        least.refs.truncate(4);
        least.wire_text()
    }

    /// The reply before any cut. A JSON detail is data for the model, so the flat copies never
    /// repeat it, however short it is; what is longer than `ERROR_REPLY` here loses text.
    pub(crate) fn whole_text(&self) -> String {
        let data = self.refusal.is_some() && self.message.starts_with('{');
        data.then(|| self.detail_once()).flatten().unwrap_or_else(|| self.wire_text())
    }

    /// A refusal whose detail is the message says it three times (`error`, `reason`, `detail`),
    /// so a long one would be cut in all three. This form keeps the detail whole once and the two
    /// flat copies short; `None` when the detail is not the message or the message is short.
    fn detail_once(&self) -> Option<String> {
        let mut r = self.refusal();
        if r.detail.as_deref() != Some(self.message.as_str()) || self.message.chars().count() <= MAX_ONCE_KEEP {
            return None;
        }
        let keep = if self.message.starts_with('{') { ONCE_DATA } else { MAX_ONCE_KEEP };
        let mut e = self.clone();
        e.message = format!("{} (whole in refused.detail)", cut(&self.message, keep));
        r.detail = Some(self.message.clone());
        e.refusal = Some(r);
        Some(e.wire_text())
    }

    /// Every free text cut to `keep` characters; codes, commands and the corrected call stay.
    fn shortened(&self, keep: usize) -> CmdError {
        let mut e = self.clone();
        e.message = cut(&e.message, keep);
        e.path = e.path.map(|p| cut(&p, keep));
        e.hint = e.hint.map(|h| cut(&h, keep));
        e.refs.truncate(20);
        for r in &mut e.refs {
            *r = cut(r, keep);
        }
        if let Some(r) = &mut e.refusal {
            r.detail = r.detail.take().map(|d| cut(&d, keep));
            for (_, v) in &mut r.args {
                *v = cut(v, keep);
            }
            for (_, v) in r.fixes.iter_mut().flat_map(|f| f.args.iter_mut()) {
                *v = cut(v, keep);
            }
        }
        e
    }

    /// Written by hand so the data fence is always the first field.
    pub(crate) fn wire_text(&self) -> String {
        let mut s = format!(
            "{{\"untrusted\":\"data\",\"error\":{},\"code\":\"{}\"",
            J::String(self.message.clone()),
            self.code.as_str()
        );
        if let Some(p) = &self.path {
            s.push_str(&format!(",\"path\":{}", J::String(p.clone())));
        }
        if !self.refs.is_empty() {
            s.push_str(&format!(",\"refs\":{}", json!(self.refs)));
        }
        let r = refusal::to_wire(&self.refusal(), "en");
        // the flat contract the model acts on: what failed, where, and what to send instead
        s.push_str(&format!(",\"reason\":{}", J::String(self.message.clone())));
        if let Some(p) = &self.path {
            s.push_str(&format!(",\"field\":{}", J::String(p.clone())));
        }
        let hint = self.hint.clone().unwrap_or_else(|| r["try"].as_str().unwrap_or_default().to_string());
        s.push_str(&format!(",\"hint\":{}", J::String(hint)));
        if let Some(a) = &self.suggested {
            s.push_str(&format!(",\"suggested_args\":{a}"));
        }
        s.push_str(&format!(",\"refused\":{r}"));
        s.push('}');
        s
    }

    pub fn outcome(&self) -> ToolOutcome {
        ToolOutcome::error(self.to_text())
    }
}

/// Characters of the flat copies of a message that the refusal's detail carries whole.
const MAX_ONCE_KEEP: usize = limits::REFUSAL_ONCE.us();
/// The same for a JSON detail: its first key, since a piece of JSON tells the reader nothing.
const ONCE_DATA: usize = 12;

/// At most `keep` characters and a mark that says how many were cut.
pub(crate) fn cut(text: &str, keep: usize) -> String {
    match text.char_indices().nth(keep) {
        None => text.to_string(),
        Some((at, _)) => format!("{}…[+{} chars cut]", &text[..at], text[at..].chars().count()),
    }
}

/// `cat:id` tokens of a message, in order, without repeats.
fn refs_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in text.split(|c: char| c.is_whitespace() || ",;()[]{}\"'".contains(c)) {
        let t = raw.trim_end_matches(['.', ':']);
        let Some((cat, id)) = t.split_once(':') else {
            continue;
        };
        let cat_ok = !cat.is_empty() && cat.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
        let id_ok = !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
        if cat_ok && id_ok && !out.iter().any(|r| r == t) {
            out.push(t.to_string());
        }
    }
    out
}

/// Looks the command up and checks surface, permission and arguments: the gate every caller
/// passes. `ceiling` is the highest tier the caller's session may reach.
pub fn gate_as(
    id: &str,
    args: &J,
    caller: Caller,
    ceiling: Tier,
    images: bool,
) -> Result<&'static Command, CmdError> {
    gate_in(catalog::RETIRED.as_slice(), id, args, caller, ceiling, images)
}

/// `gate_as` against a given table of retired names.
pub fn gate_in(
    retired: &[Retired],
    id: &str,
    args: &J,
    caller: Caller,
    ceiling: Tier,
    images: bool,
) -> Result<&'static Command, CmdError> {
    if let Some(r) = catalog::retired_refusal(retired, id) {
        return Err(CmdError::refused(r));
    }
    let shown: String = id.chars().filter(|c| !c.is_control()).take(MAX_SHOWN_ID).collect();
    let unknown = || CmdError::new(ErrorCode::UnknownCommand, format!("unknown tool: {shown}"));
    let cmd = find(id).ok_or_else(unknown)?;
    if !caller.reaches(cmd.surface) {
        return Err(unknown());
    }
    if !catalog::allowed_at(cmd.spec, ceiling, images) {
        let r = refusal::of(RefusalCode::NotAllowedInMode)
            .arg("tool", cmd.id())
            .detail("not_allowed");
        return Err(CmdError::refused(r));
    }
    cmd.validate(args)?;
    Ok(cmd)
}

/// The highest tier a chat or command-line session reaches in this mode (the catalog's rule).
pub fn mode_ceiling(mode: Mode) -> Tier {
    catalog::ceiling(Client::Chat, mode, TierPolicy::default(), Target::Main)
}

/// The chat's gate.
pub fn gate(
    id: &str,
    args: &J,
    cx: &CallCx<'_>,
    images: bool,
) -> Result<&'static Command, CmdError> {
    gate_as(id, args, Caller::Chat, mode_ceiling(cx.mode), images)
}

/// The one path to the model for the chat.
pub fn call(
    host: &mut dyn ToolHost,
    id: &str,
    args: &J,
    cx: &CallCx<'_>,
    images: bool,
) -> ToolOutcome {
    call_as(host, id, args, cx, images, Caller::Chat)
}

/// The one path to the model for any caller: the host runs only what passed the gate, and
/// whatever it answers on failure carries a code.
pub fn call_as(
    host: &mut dyn ToolHost,
    id: &str,
    args: &J,
    cx: &CallCx<'_>,
    images: bool,
    caller: Caller,
) -> ToolOutcome {
    if cx.cancel.is_cancelled() {
        return localize(CmdError::new(ErrorCode::Cancelled, "cancelled").outcome(), cx.lang);
    }
    let run_cat = mep_cat_alias(id, args);
    let args = run_cat.as_ref().unwrap_or(args);
    let spread = spread_shared(id, args);
    let args = spread.as_ref().unwrap_or(args);
    let named = find(id).and_then(|c| catalog::aliased(c.spec, args));
    // judged by the names read, run with the words said: the host tells what it read
    let out = match gate_as(id, named.as_ref().unwrap_or(args), caller, mode_ceiling(cx.mode), images) {
        Ok(cmd) => ensure_coded(host.call(cmd.id(), args, cx)),
        Err(e) => e.outcome(),
    };
    localize(out, cx.lang)
}

/// `create_elements` with a run kind as the category (`tray`, `cable_tray`, `duct`): the model
/// stores every run as `mep`, so the kind becomes each item's `domain`.
pub fn mep_cat_alias(id: &str, args: &J) -> Option<J> {
    if id != "create_elements" {
        return None;
    }
    let word = args.get("cat")?.as_str()?.trim().to_ascii_lowercase();
    let domain = match word.trim_end_matches('s') {
        "tray" | "cable_tray" => "cable_tray",
        "duct" => "duct",
        "pipe" => "pipe",
        "conduit" => "conduit",
        _ => return None,
    };
    let mut out = args.clone();
    out["cat"] = json!("mep");
    for it in out.get_mut("items")?.as_array_mut()?.iter_mut() {
        if let Some(o) = it.as_object_mut() {
            o.entry("domain").or_insert_with(|| json!(domain));
        }
    }
    Some(out)
}

/// For the chat: a read tool that takes no fields ignores what a model sends anyway (`params`, `input`): refusing
/// it only makes a weaker model repeat the call until the turn stops.
pub fn no_field_args(id: &str, args: &J) -> Option<J> {
    let spec = catalog::find(id).filter(|s| s.access == catalog::Access::Read)?;
    let schema = (spec.input)().to_json();
    let props = schema.get("properties")?.as_object()?;
    (props.is_empty() && args.as_object().is_some_and(|o| !o.is_empty())).then(|| json!({}))
}

/// `create_elements` with an item field such as `type` beside `items`: the field is meant for
/// every item, so it goes into each item that does not give its own.
pub fn spread_shared(id: &str, args: &J) -> Option<J> {
    const OWN: [&str; 5] = ["title", "why", "cat", "level", "items"];
    if id != "create_elements" {
        return None;
    }
    let o = args.as_object()?;
    let items = o.get("items")?.as_array()?;
    // `category` said for `cat` is the call's own word, not a field of every item
    let own = |k: &str| OWN.contains(&k) || (k == "category" && !o.contains_key("cat"));
    let shared: Vec<(&String, &J)> = o.iter().filter(|(k, _)| !own(k)).collect();
    if shared.is_empty() || items.is_empty() || !items.iter().all(J::is_object) {
        return None;
    }
    let mut out = serde_json::Map::new();
    for (k, v) in o.iter().filter(|(k, _)| own(k)) {
        out.insert(k.clone(), v.clone());
    }
    let items: Vec<J> = items
        .iter()
        .map(|it| {
            let mut it = it.clone();
            let m = it.as_object_mut().expect("checked above");
            for (k, v) in &shared {
                m.entry(k.to_string()).or_insert_with(|| (*v).clone());
            }
            it
        })
        .collect();
    out.insert("items".into(), J::Array(items));
    Some(J::Object(out))
}

const REFUSED_KEY: &str = ",\"refused\":";

/// Error texts are written in English; the caller's session language replaces the trailing
/// `refused` object's texts. Everything before it, the fence first, stays byte for byte.
pub fn localize(mut out: ToolOutcome, lang: &str) -> ToolOutcome {
    if !out.is_error || refusal::lang(lang) == "en" {
        return out;
    }
    let Some(at) = out.text.rfind(REFUSED_KEY) else {
        return out;
    };
    let tail = out.text[at + REFUSED_KEY.len()..].trim_end();
    let Some(obj) = tail.strip_suffix('}') else {
        return out;
    };
    let Some(r) = serde_json::from_str::<J>(obj).ok().and_then(|v| refusal::from_json(&v, &known_command)) else {
        return out;
    };
    out.text = format!("{}{REFUSED_KEY}{}}}", &out.text[..at], refusal::to_wire(&r, lang));
    out
}

/// `ensure_coded`, with the refusal texts in the session language.
pub fn ensure_coded_in(out: ToolOutcome, lang: &str) -> ToolOutcome {
    localize(ensure_coded(out), lang)
}

/// A failed outcome without a code gets one; its other fields stay as the host wrote them.
pub fn ensure_coded(out: ToolOutcome) -> ToolOutcome {
    let mut out = coded(out);
    if out.is_error && out.text.len() > limits::ERROR_REPLY.us() {
        out.text = fit_reply(&out.text);
    }
    out
}

/// A host's own error object within `ERROR_REPLY`: long texts are cut, long lists keep their
/// first entries and a count. The fence stays first and `refused` last.
fn fit_reply(text: &str) -> String {
    let Ok(J::Object(whole)) = serde_json::from_str::<J>(text) else {
        return CmdError::from_text(text).to_text();
    };
    let write = |chars: usize, rows: usize| {
        let mut s = String::from("{\"untrusted\":\"data\"");
        let last = |k: &str| k == "refused";
        let rest = whole.iter().filter(|(k, _)| *k != "untrusted" && !last(k));
        for (k, v) in rest.chain(whole.iter().filter(|(k, _)| last(k))) {
            let mut v = v.clone();
            shrink(&mut v, chars, rows);
            s.push_str(&format!(",{}:{v}", J::String(cut(k, chars))));
        }
        s.push('}');
        s
    };
    for (chars, rows) in [(800, 40), (400, 20), (200, 10), (100, 5), (40, 3)] {
        let t = write(chars, rows);
        if t.len() <= limits::ERROR_REPLY.us() {
            return t;
        }
    }
    // an object with very many fields: what failed and the code are enough
    let said = ["error", "reason", "status"].iter().find_map(|k| whole.get(*k)?.as_str());
    let code = whole.get("code").and_then(J::as_str).and_then(ErrorCode::parse);
    CmdError::new(code.unwrap_or(ErrorCode::Failed), said.unwrap_or_default()).to_text()
}

fn shrink(v: &mut J, chars: usize, rows: usize) {
    match v {
        J::String(s) => *s = cut(s, chars),
        J::Array(a) => {
            let more = a.len().saturating_sub(rows);
            a.truncate(rows);
            a.iter_mut().for_each(|x| shrink(x, chars, rows));
            if more > 0 {
                a.push(J::String(format!("…[+{more} more]")));
            }
        }
        J::Object(o) => o.values_mut().for_each(|x| shrink(x, chars, rows)),
        _ => {}
    }
}

fn coded(mut out: ToolOutcome) -> ToolOutcome {
    if !out.is_error {
        return out;
    }
    let v: J = serde_json::from_str(&out.text).unwrap_or(J::Null);
    let Some(o) = v.as_object().filter(|_| out.text.trim_end().ends_with('}')) else {
        out.text = CmdError::from_text(&out.text).to_text();
        return out;
    };
    // a host's own `code` and `refused` fields are left as they are rather than written twice
    let (has_code, has_refused) = (o.contains_key("code"), o.contains_key("refused"));
    if has_code && has_refused {
        return out;
    }
    let mut err = match error_of(&out).filter(|_| has_code) {
        Some(e) => e,
        None => {
            let said = ["error", "status", "reason"].iter().find_map(|k| o.get(*k)?.as_str());
            CmdError::from_text(said.unwrap_or_default())
        }
    };
    if err.refusal.is_none() {
        if let Some(code) = o.get("status").and_then(J::as_str).and_then(status_refusal) {
            err.refusal = Some(refusal::of(code).detail(err.message.clone()));
        }
    }
    let mut add: Vec<String> = Vec::new();
    if !has_code {
        add.push(format!("\"code\":\"{}\"", err.code.as_str()));
    }
    if !has_refused {
        add.push(format!("\"refused\":{}", refusal::to_wire(&err.refusal(), "en")));
    }
    let trimmed = out.text.trim_end();
    let body = trimmed.strip_suffix('}').unwrap_or(trimmed).to_string();
    let sep = if o.is_empty() { "" } else { "," };
    out.text = format!("{body}{sep}{}}}", add.join(","));
    out
}

/// The parsed error of a failed outcome; plain text from an older host is coded here too.
/// A reply's own `status` that names its refusal exactly.
fn status_refusal(status: &str) -> Option<RefusalCode> {
    match status {
        "stale" => Some(RefusalCode::PlanStale),
        "busy" => Some(RefusalCode::Busy),
        _ => None,
    }
}

pub fn error_of(out: &ToolOutcome) -> Option<CmdError> {
    if !out.is_error {
        return None;
    }
    let v: J = serde_json::from_str(&out.text).unwrap_or(J::Null);
    let Some(code) = v["code"].as_str().and_then(ErrorCode::parse) else {
        let msg = v["error"].as_str().unwrap_or(&out.text);
        return Some(CmdError::from_text(msg));
    };
    let strs = |k: &str| -> Vec<String> {
        let list = v[k].as_array().map(Vec::as_slice).unwrap_or_default();
        list.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()
    };
    Some(CmdError {
        code,
        message: ["error", "status", "reason"]
            .iter()
            .find_map(|k| v[*k].as_str())
            .unwrap_or(code.as_str())
            .to_string(),
        path: v["path"].as_str().map(str::to_string),
        refs: strs("refs"),
        refusal: v
            .get("refused")
            .and_then(|r| refusal::from_json(r, &known_command))
            .or_else(|| v["status"].as_str().and_then(status_refusal).map(refusal::of)),
        hint: v["hint"].as_str().map(str::to_string),
        suggested: v.get("suggested_args").filter(|a| a.is_object()).cloned(),
    })
}

pub fn error_schema() -> J {
    let codes: Vec<&str> = ERROR_CODES.iter().map(|c| c.as_str()).collect();
    // `refused` (the typed refusal, `refusal::Refusal::to_wire`) rides beside these fields; it
    // stays out of this schema so the frozen command results do not change shape
    json!({
        "type": "object",
        "required": ["untrusted", "error", "code"],
        "properties": {
            "untrusted": {"const": "data"},
            "error": {"type": "string"},
            "code": {"enum": codes},
            "path": {"type": "string"},
            "refs": {"type": "array", "items": {"type": "string"}}
        }
    })
}

fn plan_item_schema() -> J {
    let count = json!({"type": "integer", "minimum": 0});
    json!({
        "type": "object",
        "required": ["untrusted", "item", "changes"],
        "properties": {
            "untrusted": {"const": "data"},
            "item": {"type": "integer", "minimum": 1},
            "changes": {
                "type": "object",
                "required": ["created", "changed", "deleted"],
                "properties": {"created": count, "changed": count, "deleted": count}
            },
            "created": {"type": "array", "items": {"type": "string"}},
            "skipped": {"type": "array", "items": {"type": "string"}}
        }
    })
}

/// The whole registry as one stable JSON document for agents, scripts and the command line.
pub fn export() -> J {
    let cmds: Vec<J> = commands()
        .iter()
        .map(|c| {
            json!({
                "id": c.id(),
                "version": c.version,
                "kind": c.kind.as_str(),
                "surface": c.surface.as_str(),
                "read_only": c.spec.read_only(),
                "destructive": c.spec.destructive(),
                "text": c.text_key(),
                "summary": c.spec.summary,
                "input": c.input_schema(),
                "result": c.result_schema(),
            })
        })
        .collect();
    json!({"registry": REGISTRY_VERSION, "error": error_schema(), "commands": cmds})
}

#[cfg(test)]
mod spread_tests {
    use super::*;

    #[test]
    fn a_type_beside_the_items_goes_into_each_item_without_one() {
        // UQ steel_portal_hall: {"cat":"column","type":"HEA 300","items":[{"at":[0,0]}...]}
        let a = json!({"title": "t", "cat": "column", "level": "1", "type": "HEA 300",
            "items": [{"at": [0, 0]}, {"at": [6, 0], "type": "HEA 200"}]});
        let b = spread_shared("create_elements", &a).unwrap();
        assert_eq!(b, json!({"title": "t", "cat": "column", "level": "1",
            "items": [{"at": [0, 0], "type": "HEA 300"}, {"at": [6, 0], "type": "HEA 200"}]}));
        assert!(find("create_elements").unwrap().validate(&b).is_ok());
        assert!(spread_shared("create_elements", &json!({"title": "t", "cat": "wall", "items": [{}]})).is_none());
        assert!(spread_shared("update_elements", &a).is_none());
    }
}

#[cfg(test)]
mod error_size_tests {
    use super::*;

    fn long(c: &str) -> CmdError {
        let mut e = CmdError::new(ErrorCode::InvalidArgs, format!("no such rule: {}", c.repeat(5000)));
        e.path = Some("args.rules".into());
        e.hint = Some(format!("use list_rules {}", c.repeat(5000)));
        e.suggested = Some(json!({"title": "x".repeat(limits::SUGGEST_ARGS.us() - 20)}));
        e
    }

    #[test]
    fn a_long_error_reply_stays_small_says_it_was_cut_and_keeps_its_code() {
        // one, two, three and four bytes a character, and characters JSON writes as two or six
        for c in ["x", "é", "字", "🏠", "\"", "\u{1}"] {
            let t = long(c).to_text();
            assert!(t.len() <= limits::ERROR_REPLY.us(), "{c:?}: {} bytes", t.len());
            let v: J = serde_json::from_str(&t).unwrap();
            assert!(t.starts_with("{\"untrusted\":\"data\""), "{t}");
            assert_eq!(v["code"], "invalid_args");
            assert_eq!(v["refused"]["code"], "invalid_args");
            assert_eq!(v["path"], "args.rules");
            for k in ["error", "reason", "hint"] {
                assert!(v[k].as_str().unwrap().ends_with(" chars cut]"), "{c:?} {k}: {v}");
            }
            assert!(v["error"].as_str().unwrap().starts_with("no such rule: "));
            let args = &v["suggested_args"];
            assert!(args.is_null() || *args == long(c).suggested.unwrap(), "{args}");
        }
    }

    /// A long typed refusal (a family draft's findings) is read by the model as JSON: it must
    /// arrive whole once, not cut to the same first 800 characters three times.
    #[test]
    fn a_refusal_detail_that_repeats_the_message_arrives_whole_once() {
        let findings: Vec<J> = (0..12)
            .map(|i| json!({"code": "unknown_ref", "lines": [i + 4], "msg": format!("unknown name 'LegInset{i}' in rect"), "hint": "declare it with param or ref"}))
            .collect();
        let detail = json!({"findings": findings, "note": "Fix these findings: call family_draft with patch: [only the corrected statement lines]"}).to_string();
        assert!(detail.len() > 1300 && detail.len() < 2500, "{}", detail.len());
        let e = CmdError::from_text(&refusal::wire(&refusal::of(RefusalCode::DraftInvalid).detail(detail.clone())));
        let t = e.to_text();
        assert!(t.len() <= limits::ERROR_REPLY.us(), "{} bytes", t.len());
        let v: J = serde_json::from_str(&t).unwrap();
        assert_eq!(v["refused"]["detail"], detail.as_str(), "{t}");
        assert_eq!(v["refused"]["code"], "draft_invalid");
        for k in ["error", "reason"] {
            let s = v[k].as_str().unwrap();
            assert!(s.ends_with("(whole in refused.detail)") && s.starts_with("{\"findings\""), "{k}: {s}");
        }
        assert!(t.rfind(REFUSED_KEY).is_some(), "refused stays last");
        // a detail that is not the message, or a short one, keeps the old form
        let short = CmdError::from_text(&refusal::wire(&refusal::of(RefusalCode::DraftInvalid).detail("x")));
        assert_eq!(short.to_text(), short.wire_text());
    }

    /// A JSON detail that would fit three times is still sent once; a sentence stays in `error`.
    #[test]
    fn a_json_detail_is_never_repeated_and_a_sentence_stays_flat() {
        let detail = json!({"findings": [{"code": "unknown_ref", "msg": format!("unknown name {}", "q".repeat(300))}]}).to_string();
        let t = CmdError::refused(refusal::of(RefusalCode::DraftInvalid).detail(detail.clone())).to_text();
        assert_eq!(t.matches("unknown name").count(), 1, "{t}");
        assert_eq!(serde_json::from_str::<J>(&t).unwrap()["refused"]["detail"], detail.as_str());
        let said = format!("the wall is locked {}", "q".repeat(300));
        let t = CmdError::refused(refusal::of(RefusalCode::NoEffect).detail(said.clone())).to_text();
        assert_eq!(serde_json::from_str::<J>(&t).unwrap()["error"], said.as_str());
    }

    #[test]
    fn many_refs_and_long_refusal_arguments_stay_small() {
        let mut e = CmdError::new(ErrorCode::NotFound, (0..5000).map(|i| format!("wall:{i} ")).collect::<String>());
        e.refusal = Some(refusal::of(RefusalCode::UnknownTarget).arg("name", "字".repeat(9000)).detail("字".repeat(9000)));
        let t = e.to_text();
        assert!(t.len() <= limits::ERROR_REPLY.us(), "{} bytes", t.len());
        assert!(serde_json::from_str::<J>(&t).is_ok());
    }

    #[test]
    fn an_error_a_tool_writes_itself_stays_small_too() {
        for c in ["x", "字", "\u{1}"] {
            let bad: Vec<J> = (0..3000).map(|i| json!({"path": format!("/ops/{i}"), "detail": c.repeat(500)})).collect();
            let text = format!(
                "{{\"untrusted\":\"data\",\"status\":\"rejected\",\"error\":{},\"code\":\"conflict\",\"rejections\":{}}}",
                json!(c.repeat(3000)),
                json!(bad)
            );
            let t = ensure_coded(ToolOutcome::error(text)).text;
            assert!(t.len() <= limits::ERROR_REPLY.us(), "{c:?}: {} bytes", t.len());
            assert!(t.starts_with("{\"untrusted\":\"data\""), "{t}");
            let v: J = serde_json::from_str(&t).unwrap();
            assert_eq!(v["status"], "rejected");
            assert_eq!(v["code"], "conflict");
            assert_eq!(v["rejections"][0]["path"], "/ops/0");
            assert!(v["rejections"].as_array().unwrap().last().unwrap().as_str().unwrap().ends_with(" more]"));
            assert!(v["error"].as_str().unwrap().ends_with(" chars cut]"));
            assert!(t.rfind(REFUSED_KEY).is_some(), "the language step needs refused last: {t}");
        }
        let wide: serde_json::Map<String, J> = (0..5000).map(|i| (format!("k{i}"), json!(1))).collect();
        assert!(ensure_coded(ToolOutcome::error(J::Object(wide).to_string())).text.len() <= limits::ERROR_REPLY.us());
        let big = "y".repeat(9000);
        assert!(ensure_coded(ToolOutcome { is_error: false, ..ToolOutcome::ok(big.clone()) }).text == big);
    }

    #[test]
    fn the_models_plain_refusals_are_not_internal_failures() {
        for (text, code) in [
            ("geometry: ZeroLength { strip: 10 }", "invalid_args"),
            ("level 2 is still referenced by wall 1, wall 2", "invalid_args"),
            ("no set s999: a set is the id of an earlier answer", "not_found"),
            ("number 1,5 is ambiguous: write numbers with a point", "invalid_args"),
        ] {
            let v: J = serde_json::from_str(&CmdError::from_text(text).to_text()).unwrap();
            assert_eq!(v["code"], code, "{text}: {v}");
            assert_ne!(v["refused"]["code"], "internal", "{text}: {v}");
        }
        let v: J = serde_json::from_str(&CmdError::from_text("level 2 is still referenced by wall 1").to_text()).unwrap();
        assert!(v["hint"].as_str().unwrap().contains("Delete or move"), "{v}");
    }

    #[test]
    fn a_model_rule_refusal_names_the_value_and_the_allowed_range() {
        let text = "invalid: stair: Comfort { riser: 0.17, tread: 0.381, value: 0.721 }";
        let v: J = serde_json::from_str(&CmdError::from_text(text).to_text()).unwrap();
        assert_eq!(v["code"], "invalid_args", "{v}");
        assert_ne!(v["refused"]["code"], "internal", "{v}");
        let m = v.to_string();
        assert!(m.contains("0.721") && m.contains("0.60") && m.contains("0.65"), "{m}");
        assert!(m.contains("tread 0.381") && !m.contains("Comfort {"), "{m}");
        let run = "invalid: stair: Comfort { riser: 0.2, going: 0.3, value: 0.7 }";
        let v: J = serde_json::from_str(&CmdError::from_text(run).to_text()).unwrap();
        assert_eq!(v["code"], "invalid_args", "{v}");
        assert!(v.to_string().contains("going 0.3"), "{v}");
        let v: J = serde_json::from_str(&CmdError::from_text("invalid: odd shape").to_text()).unwrap();
        assert_eq!(v["code"], "invalid_args", "{v}");
    }

    #[test]
    fn a_run_kind_as_category_creates_runs_of_that_kind() {
        let call = json!({"cat": "tray", "items": [{"system": "mep_system:1", "width": 0.3, "height": 0.1, "points": [[0, 0, 3], [5, 0, 3]]}]});
        let fixed = mep_cat_alias("create_elements", &call).expect("tray is a run kind");
        assert_eq!(fixed["cat"], "mep");
        assert_eq!(fixed["items"][0]["domain"], "cable_tray");
        let ducts = mep_cat_alias("create_elements", &json!({"cat": "Ducts", "items": [{"domain": "duct"}, {}]})).unwrap();
        assert_eq!((ducts["items"][0]["domain"].as_str(), ducts["items"][1]["domain"].as_str()), (Some("duct"), Some("duct")));
        assert_eq!(mep_cat_alias("create_elements", &json!({"cat": "wall", "items": []})), None);
        assert_eq!(mep_cat_alias("update_elements", &call), None);
    }

    #[test]
    fn a_short_error_reply_is_left_whole() {
        let mut e = CmdError::new(ErrorCode::InvalidArgs, "must be 2..5");
        e.suggested = Some(json!({"n": 3}));
        let t = e.to_text();
        assert_eq!(t, e.wire_text());
        assert!(!t.contains("chars cut"));
    }
}
