// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc tool <name> <json> [--project in.ddc] [--out out.ddc]`: one tool of the assistant's
//! catalog (the ones MCP offers) on a project, no window and no model. A read prints its
//! answer; a write is queued and, with `--out`, applied to a copy as one undo step and saved.
//! `ddc tool list` and `ddc tool show <name>` print the catalog itself: names, summaries and
//! argument schemas are read from `ddc_ai::catalog`, never restated here.

use std::ffi::OsString;
use std::path::PathBuf;

use ddc_ai::catalog::{self, Access, ToolSpec};
use ddc_ai::convo::Mode;
use ddc_app::ai::headless::tool_attached;
use ddc_app::ai::headless::calls_attached;
use serde_json::{json, Value};

use crate::{EXIT_FAILED, EXIT_OK, LOG_SCHEMA};

pub const USAGE: &str = "ddc tool <name> [<json>|@file.json] [--project <in.ddc>] [--out <out.ddc>] [--attach <file>]... [--force] [--json]
ddc tool list [--json]
ddc tool show <name> [--json]
ddc tool help [<topic>] [--json]
ddc tool --batch <calls.json> [--project <in.ddc>] [--out <out.ddc>] [--force] [--json]

Runs one tool of the assistant's catalog (the ones an MCP agent sees) on a copy of the project:
no window, no model, no key. A read prints its answer. A write is queued; with --out it is
applied as one undo step and saved to --out (never over --project). The deletion of many
elements, in one run or over several, is not saved: a person confirms it in the editor.
--attach <file> (repeatable) attaches a drawing or picture as the chat does: ids 1, 2, ... in order.

  list         every tool: name, read or write, one-line description
  show <name>  the description and the argument schema of one tool
  help <topic> the longer notes a description points to (help field_notes); no topic: the list
  <json>       the arguments, one JSON object (quote it), or @file.json
  --batch      a file with a list of calls, [{\"tool\": \"create_elements\", \"args\": {...}}, ...], run in
               order in one process on one copy of the project: a later call sees what an earlier one
               queued. Each call's answer is reported. With --out the whole list is applied as one
               undo step; if any call fails nothing is applied or saved.
  where        ddc tool list marks every tool: cli (runs here), window (needs the images of the
               open window, or only changes its view: show, isolate, color) or chat (needs the person
               or the model of the editor's chat); only cli tools run in ddc tool

Element filter: a tool argument named filter (or target) takes one text, the same words as
the editor's search box:
  category=wall      a category: wall, door, window, floor, room, ... (a bare word works: wall)
  level=2            a level; quote a name in full: level=\"Floor 3\". A bare level=3 is the
                     third level by elevation
  type=Masonry       any property: key=value. Also != < <= > >= and ~ (text contains)
  fire_rating=empty  empty or none: the property is not set
  #12                one element by id; a word with no operator matches type, name or mark
Words are joined by AND; use  or , not  and (...) for the rest. Numbers are in the project's
units with a point decimal (width>=1.5).

Examples:
  ddc tool query_elements '{\"filter\":\"category=wall\"}' --project house.ddc
  ddc tool quantities '{\"target\":\"door level=2\",\"group_by\":\"type\"}' --project house.ddc
  ddc tool create_elements '{\"title\":\"Wall\",\"cat\":\"wall\",\"items\":[{\"a\":[0,0],\"b\":[5,0]}]}' --project house.ddc --out house2.ddc

Unknown tool or wrong argument: the error names the valid tools or fields. Run ddc tool list.

Work in stages, as an agent with a window does: one concern per stage, check it (ddc tool
run_checks), look at it (ddc render <project> writes a PNG, with --plan <level> a plan), correct,
then the next stage. ddc tool help workflow has the method; every saved write answers with the
next steps.
";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Call,
    List,
    Show,
    Help,
    Batch,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolArgs {
    pub action: Action,
    pub name: String,
    pub args: Value,
    pub project: Option<PathBuf>,
    pub out: Option<PathBuf>,
    /// Files attached as the chat would: ids 1..n in order, all shared.
    pub attach: Vec<PathBuf>,
}

/// `rest` is what follows `tool`; gives the arguments, `--json` and `--quiet`.
pub fn parse(rest: &[OsString]) -> Result<(ToolArgs, bool, bool, bool), String> {
    let (mut json, mut quiet, mut force) = (false, false, false);
    let (mut project, mut out) = (None, None);
    let mut attach: Vec<PathBuf> = vec![];
    let mut pos: Vec<String> = vec![];
    let mut batch: Option<String> = None;
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        let a = a.to_string_lossy().into_owned();
        match a.as_str() {
            "--json" => json = true,
            "--quiet" | "-q" => quiet = true,
            "--force" | "--overwrite" => force = true,
            "--project" => {
                project = Some(PathBuf::from(it.next().ok_or("--project needs a file")?))
            }
            "--attach" => attach.push(PathBuf::from(it.next().ok_or("--attach needs a file")?)),
            "--out" | "-o" => out = Some(PathBuf::from(it.next().ok_or("--out needs a file")?)),
            "--batch" => batch = Some(it.next().ok_or("--batch needs a file")?.to_string_lossy().into_owned()),
            s if s.starts_with("--") => return Err(format!("tool: unknown option {s}")),
            _ => pos.push(a),
        }
    }
    if let Some(f) = batch {
        if !pos.is_empty() {
            return Err("tool: --batch takes the calls from its file, not a tool name".into());
        }
        let calls = batch_calls(&std::fs::read_to_string(&f).map_err(|e| format!("{f}: {e}"))?)?;
        if let Some(o) = &out {
            if let Some(p) = &project {
                if crate::export::same_file(o, p) {
                    return Err("tool: --out must differ from --project".into());
                }
            }
            crate::export::check_new(o, &[], force)?;
        }
        let args = ToolArgs { action: Action::Batch, name: String::new(), args: Value::Array(calls), project, out, attach };
        return Ok((args, json, quiet, force));
    }
    let name = pos.first().cloned().ok_or("tool: missing the tool name (try ddc tool list)")?;
    if name == ddc_ai::toolset::HELP {
        if pos.len() > 2 {
            return Err("tool help: takes one topic (try ddc tool help)".into());
        }
        let topic = pos.get(1).cloned().unwrap_or_else(|| "topics".into());
        let args = ToolArgs { action: Action::Help, name, args: json!({"topic": topic}), project: None, out: None, attach: vec![] };
        return Ok((args, json, quiet, force));
    }
    if name == "list" || name == "show" {
        let (action, want) = if name == "list" { (Action::List, 1) } else { (Action::Show, 2) };
        if pos.len() != want {
            return Err(match action {
                Action::List => "tool list: takes no arguments".into(),
                _ => "tool show: needs exactly one tool name (try ddc tool list)".into(),
            });
        }
        let name = pos.get(1).cloned().unwrap_or_default();
        let args = ToolArgs { action, name, args: json!({}), project: None, out: None, attach: vec![] };
        return Ok((args, json, quiet, force));
    }
    if pos.len() > 2 {
        return Err("tool: too many arguments; quote the JSON".into());
    }
    let text = match pos.get(1) {
        None => "{}".to_string(),
        Some(t) => match t.strip_prefix('@') {
            Some(f) => std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?,
            None => t.clone(),
        },
    };
    let args: Value = serde_json::from_str(&text)
        .map_err(|e| format!("tool: the arguments are not JSON: {e}"))?;
    if !args.is_object() {
        return Err("tool: the arguments must be a JSON object".into());
    }
    if let Some(o) = &out {
        if let Some(p) = &project {
            if crate::export::same_file(o, p) {
                return Err("tool: --out must differ from --project".into());
            }
        }
        crate::export::check_new(o, &[], force)?;
    }
    Ok((
        ToolArgs {
            action: Action::Call,
            name,
            args,
            project,
            out,
            attach,
        },
        json,
        quiet,
        force,
    ))
}

/// The calls of a batch file: a list of `{"tool": name, "args": {...}}`, normalised so that every
/// one has an object `args`.
fn batch_calls(text: &str) -> Result<Vec<Value>, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("tool: the batch file is not JSON: {e}"))?;
    let list = v.as_array().ok_or("tool: the batch file must be a list of {\"tool\", \"args\"}")?;
    if list.is_empty() {
        return Err("tool: the batch file has no calls".into());
    }
    let mut out = vec![];
    for (i, c) in list.iter().enumerate() {
        let n = i + 1;
        let name = c["tool"].as_str().ok_or_else(|| format!("tool: call {n} has no \"tool\" name"))?;
        let args = match &c["args"] {
            Value::Null => json!({}),
            a if a.is_object() => a.clone(),
            _ => return Err(format!("tool: call {n}: args must be a JSON object")),
        };
        out.push(json!({"tool": name, "args": args}));
    }
    Ok(out)
}

/// Where a tool runs: `cli` here, `window` only with the open window's images, `chat` above the
/// tier a command-line call reaches.
pub fn where_runs(s: &ToolSpec) -> &'static str {
    let ceiling = ddc_ai::registry::mode_ceiling(Mode::Propose);
    if s.kind == catalog::Kind::View {
        "window"
    } else if card_export(s.name).is_some() {
        "chat"
    } else if catalog::allowed_at(s, ceiling, false) {
        // a card to the person, or a model asked for itself: only the editor has either
        if ddc_ai::mcp::tools::runs_on_command_line(s.name) { "cli" } else { "chat" }
    } else if catalog::allowed_at(s, ceiling, true) {
        "window"
    } else {
        "chat"
    }
}

/// Tools that only offer a file on a card, and the command that writes it here: run without a
/// card they answer "offered" and no file appears.
fn card_export(name: &str) -> Option<&'static str> {
    match name {
        "export_dwg" => Some("ddc open <in.ddc> --export dwg <out.dwg>"),
        "export_schedule" => Some("ddc open <in.ddc> --export xlsx <out.xlsx> (every table of the model); read one schedule with ddc tool schedule"),
        "family_export" => Some("ddc family-export <family.ddcf> <out.glb|out.step>"),
        _ => None,
    }
}

/// The command-line way of a tool that only an MCP connection has.
fn mcp_only(name: &str) -> Option<&'static str> {
    Some(match name {
        "export_ifc" => "ddc open <in.ddc> --export ifc <out.ifc>",
        "export_pdf" => "ddc open <in.ddc> --export pdf <out.pdf> (add --auto-sheets for a project without sheets)",
        "export_xlsx" => "ddc open <in.ddc> --export xlsx <out.xlsx> (the take-off: --export estimate <out.xlsx>)",
        "export_energy" => "ddc open <in.ddc> --export gbxml <out.gbxml> or --export idf <out.idf>",
        "project_info" => "ddc info <in.ddc> --json",
        "journal_read" => "ddc open <in.ddc> --export journal <out.json>",
        "changeset_begin" | "changeset_commit" | "changeset_abort" => "ddc tool --batch <calls.json> --project <in.ddc> --out <out.ddc> applies the whole list as one undo step, or nothing",
        "draft_status" | "discard_draft" | "request_apply" | "plan_status" | "save_project" | "ops_dry_run" | "ops_propose" => {
            "no drafts here: a write without --out changes nothing, with --out <out.ddc> it is applied and saved"
        }
        _ => return None,
    })
}

/// The tools a command-line call reaches: the chat's catalog at the proposing tier, without
/// the tools that need images or only change what the open window shows.
fn tools() -> Vec<&'static ToolSpec> {
    catalog::catalog().iter().filter(|s| where_runs(s) == "cli").collect()
}

fn is_read(s: &ToolSpec) -> bool {
    s.access == Access::Read && s.read_only()
}

fn mode_word(s: &ToolSpec) -> &'static str {
    if is_read(s) {
        "read"
    } else {
        "write"
    }
}

/// The first thing `ddc tool list` says: the way of working that makes a model good.
const WORKFLOW_LINE: &str = "Work in stages: write one stage, check it (run_checks), render it (ddc render <project>), look at the PNG, correct, then the next stage. ddc tool help workflow";

/// `ddc tool help workflow`: the method, the same text an MCP agent gets.
fn workflow_text() -> String {
    format!("{}\n\n{}\n", ddc_ai::guidance::STAGES, ddc_ai::guidance::STAGES_CLI)
}

/// The first sentence, cut to one line.
fn one_line(text: &str) -> String {
    let t = text.trim();
    let end = t.find(". ").map_or(t.len(), |i| i + 1);
    let first = t[..end].trim_end_matches('.');
    if first.chars().count() > 100 {
        let cut: String = first.chars().take(97).collect();
        format!("{}...", cut.trim_end())
    } else {
        first.to_string()
    }
}

/// One schema node as a short phrase: `string`, `integer`, `array of object`, `a | b | c`.
fn type_word(v: &Value) -> String {
    if let Some(e) = v.get("enum").and_then(Value::as_array) {
        return e.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" | ");
    }
    if let Some(o) = v.get("oneOf").and_then(Value::as_array) {
        return o.iter().map(type_word).collect::<Vec<_>>().join(" or ");
    }
    match v.get("type").and_then(Value::as_str) {
        Some("array") => format!("array of {}", v.get("items").map_or("any".into(), type_word)),
        Some(t) => t.to_string(),
        None => "any".to_string(),
    }
}

/// The fields of an object schema, indented; nested objects one level deeper.
fn fields(schema: &Value, depth: usize, out: &mut String) {
    let Some(props) = schema.get("properties").and_then(Value::as_object) else { return };
    let req: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|r| r.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    for (k, v) in props {
        let pad = "  ".repeat(depth);
        let need = if req.contains(&k.as_str()) { "required" } else { "optional" };
        let d = v.get("description").and_then(Value::as_str).unwrap_or("");
        let sep = if d.is_empty() { "" } else { ": " };
        out.push_str(&format!("{pad}{k} ({}, {need}){sep}{d}\n", type_word(v)));
        if depth < 4 {
            fields(v, depth + 1, out);
            if let Some(items) = v.get("items") {
                fields(items, depth + 1, out);
            }
            if let Some(o) = v.get("oneOf").and_then(Value::as_array) {
                for x in o {
                    fields(x, depth + 1, out);
                }
            }
        }
    }
}

fn input_schema(s: &ToolSpec) -> Value {
    (s.input)().to_json()
}

fn list(json_out: bool) -> (String, i32) {
    let here = tools().len();
    let all: Vec<&ToolSpec> = catalog::catalog().iter().collect();
    if json_out {
        let t: Vec<Value> = all
            .iter()
            .map(|s| json!({"name": s.name, "access": mode_word(s), "where": where_runs(s), "kind": s.kind.as_str(), "summary": one_line(s.summary)}))
            .collect();
        let v = json!({"schema": LOG_SCHEMA, "command": "tool list", "exit": EXIT_OK, "workflow": WORKFLOW_LINE, "tools": t});
        return (v.to_string(), EXIT_OK);
    }
    let w = all.iter().map(|s| s.name.len()).max().unwrap_or(0);
    let mut s = format!("{WORKFLOW_LINE}\n\n");
    for t in &all {
        let mark = match where_runs(t) {
            "cli" => String::new(),
            w => format!("[{w} only, not in ddc tool] "),
        };
        s += &format!("{:<w$}  {:<5}  {mark}{}\n", t.name, mode_word(t), one_line(t.summary));
    }
    s += &format!("{here} of {} tools run here; ddc tool show <name> prints the arguments\n", all.len());
    (s, EXIT_OK)
}

/// What a command line does instead of a chat tool that needs images (render_sheet).
const CHAT_ONLY: &str = "makes an image, so it runs in the chat only; sheets on the command line: ddc open <in.ddc> --export svg <out.svg> --auto-sheets";
/// The same for the tools that draw a picture of the model: the command line has `ddc render`.
const CHAT_ONLY_PICTURE: &str = "makes an image, so it runs in the chat only; sheets on the command line: ddc open <in.ddc> --export svg <out.svg> --auto-sheets; a picture without a window: ddc render <project.ddc> (3D) or ddc render <project.ddc> --plan <level>";
/// A catalog tool above the tier a command line runs at.
const NOT_HERE: &str = "not offered by ddc tool, it runs in the chat only";

/// A tool that answers with a card, or starts something only the editor window goes on with.
const NEEDS_THE_PERSON: &str = "needs the person in the editor window (a card or a window of its own), so it runs in the chat only";
const NO_VERSIONS: &str = "works on the versions the editor keeps of its open project, so it runs in the chat only; here every write goes to a new --out file: keep the file before it as the earlier version";
const NO_REDO: &str = "a run on a file has no redo (the editor's chat only); call the tool that made the step again";
const ASKS_A_MODEL: &str = "asks a language model itself, so it runs in the editor's chat only";

/// What a command line does instead of a tool that only changes the open window's view.
const VIEW_ONLY: &str = "only changes what the open window shows (selection, hiding, colors), so it runs in the chat only; to find the elements use: ddc tool query_elements";

/// Why a catalog tool is missing from `tools()`.
fn why_not_here(name: &str) -> String {
    if let Some(cmd) = card_export(name) {
        return format!("writes its file only after the person clicks a card, so it runs in the chat only; on the command line: {cmd}");
    }
    if catalog::find(name).is_some_and(|s| s.kind == catalog::Kind::View) {
        return VIEW_ONLY.to_string();
    }
    let images = [catalog::VIEW_SNAPSHOT, catalog::RENDER_PLAN, catalog::RENDER_3D, catalog::RENDER_SHEET, catalog::GET_REFERENCE];
    let why = if name == "family_quick" {
        ASKS_A_MODEL
    } else if name == "redo_step" {
        NO_REDO
    } else if ["list_versions", "compare_versions", "save_version"].contains(&name) {
        NO_VERSIONS
    } else if ddc_ai::mcp::tools::NEEDS_WINDOW.contains(&name) {
        NEEDS_THE_PERSON
    } else if [catalog::VIEW_SNAPSHOT, catalog::RENDER_PLAN, catalog::RENDER_3D].contains(&name) {
        CHAT_ONLY_PICTURE
    } else if images.contains(&name) {
        CHAT_ONLY
    } else {
        NOT_HERE
    };
    why.to_string()
}

/// The catalog tools a text names that a command line cannot call, by whole word.
fn chat_only_named(text: &str) -> Vec<&'static str> {
    let here: Vec<&str> = tools().iter().map(|s| s.name).collect();
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    catalog::catalog()
        .iter()
        .map(|s| s.name)
        .filter(|n| !here.contains(n))
        .filter(|n| {
            text.match_indices(n).any(|(i, _)| {
                !text[..i].chars().next_back().is_some_and(word) && !text[i + n.len()..].chars().next().is_some_and(word)
            })
        })
        .collect()
}

/// The names to offer for a mistyped tool name: the nearest one first, then all.
fn unknown_tool(name: &str) -> String {
    if catalog::find(name).is_some() {
        return format!("{name}: {}", why_not_here(name));
    }
    if let Some(way) = mcp_only(name) {
        return format!("{name}: a tool of an MCP connection only; on the command line: {way}");
    }
    let all = tools();
    let names: Vec<&str> = all.iter().map(|s| s.name).collect();
    let shown: String = name.chars().filter(|c| !c.is_control()).take(60).collect();
    let near = ddc_ai::schema::closest_name(name, &names)
        .map(|n| format!("; did you mean {n}"))
        .unwrap_or_default();
    format!("unknown tool: {shown}{near}; the tools are: {} (ddc tool list)", names.join(", "))
}

fn show(name: &str, json_out: bool) -> (String, i32) {
    let Some(s) = tools().into_iter().find(|s| s.name == name) else {
        let e = unknown_tool(name);
        let t = if json_out {
            json!({"schema": LOG_SCHEMA, "command": "tool show", "exit": EXIT_FAILED, "error": e}).to_string()
        } else {
            crate::error_line("tool", &e)
        };
        return (t, EXIT_FAILED);
    };
    let schema = input_schema(s);
    let mut text = ddc_ai::limits::with_limits(s.name, s.summary);
    let named = chat_only_named(&format!("{text} {schema}"));
    for n in named {
        text += &format!("
Note: {n} {}", why_not_here(n));
    }
    if json_out {
        let v = json!({"schema": LOG_SCHEMA, "command": "tool show", "exit": EXIT_OK, "name": s.name,
            "access": mode_word(s), "where": where_runs(s), "kind": s.kind.as_str(), "summary": text, "input_schema": schema});
        return (v.to_string(), EXIT_OK);
    }
    let mut out = format!("{} ({}, runs in: {})\n{}\n\nArguments:\n", s.name, mode_word(s), where_runs(s), text);
    let before = out.len();
    fields(&schema, 1, &mut out);
    if out.len() == before {
        out += "  none\n";
    }
    out += &format!("\nExample: ddc tool {} '{{...}}' --project <in.ddc>\n", s.name);
    (out, EXIT_OK)
}

/// `help <topic>`: the chat's help notes, which the descriptions point to.
fn help(args: &Value, json_out: bool) -> (String, i32) {
    if args["topic"].as_str().is_some_and(|t| t.trim().eq_ignore_ascii_case("workflow")) {
        if json_out {
            let v = json!({"schema": LOG_SCHEMA, "command": "tool help", "exit": EXIT_OK, "error": false,
                "result": {"stages": ddc_ai::guidance::STAGES, "command_line": ddc_ai::guidance::STAGES_CLI}});
            return (v.to_string(), EXIT_OK);
        }
        return (workflow_text(), EXIT_OK);
    }
    let mut loaded = std::collections::BTreeSet::new();
    let r = ddc_ai::toolset::meta_call(ddc_ai::toolset::HELP, Some(args), Mode::Propose, false, &mut loaded);
    let code = if r.is_error { EXIT_FAILED } else { EXIT_OK };
    if json_out {
        let result = serde_json::from_str::<Value>(&r.text).unwrap_or(Value::String(r.text.clone()));
        let v = json!({"schema": LOG_SCHEMA, "command": "tool help", "exit": code, "error": r.is_error, "result": result});
        return (v.to_string(), code);
    }
    let body = serde_json::from_str::<Value>(&r.text)
        .ok()
        .and_then(|v| v.as_object().filter(|o| o.len() == 1).and_then(|o| o.values().next().cloned()))
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or(r.text);
    match r.is_error {
        true => (crate::error_line("tool", &body), code),
        false if args["topic"].as_str() == Some("topics") => {
            (format!("{body}\nworkflow [method]: work in stages, check, render, look, correct (ddc tool help workflow)\n"), code)
        }
        false => (format!("{body}\n"), code),
    }
}

/// Before any project is opened: the tool must exist and the arguments must fit its schema.
/// The error names the valid tools, or the valid fields.
pub(crate) fn check(name: &str, args: &Value) -> Result<(), String> {
    let Some(s) = tools().into_iter().find(|s| s.name == name) else {
        return Err(unknown_tool(name));
    };
    catalog::validate_said(s, args).map_err(|e| {
        let mut f = String::new();
        fields(&input_schema(s), 0, &mut f);
        let names: Vec<String> = f
            .lines()
            .filter(|l| !l.starts_with(' '))
            .filter_map(|l| l.split(" (").next())
            .map(String::from)
            .collect();
        let valid = if names.is_empty() { "no fields".to_string() } else { names.join(", ") };
        format!("{name}: {e}; fields: {valid} (ddc tool show {name})")
    })
}

/// The line that counts what a saved write deleted.
fn deleted(n: usize) -> String {
    if n == 0 { String::new() } else { format!("deleted {n} element(s) in the saved file\n") }
}

/// The next steps of a saved write, for the JSON answers: empty when nothing was saved.
fn next_of(saved: Option<&std::path::Path>) -> Vec<String> {
    saved.map(|o| ddc_ai::guidance::next_steps(&o.display().to_string())).unwrap_or_default()
}

/// The file that was asked for with --out and does not exist after the run.
fn unwritten(a: &ToolArgs, saved: bool) -> Option<String> {
    let out = a.out.as_ref().filter(|_| !saved)?;
    Some(format!("nothing was written to {}: the run saved no change", out.display()))
}

fn batch(a: &ToolArgs, json_out: bool) -> (String, i32) {
    let calls: Vec<(String, Value)> = a
        .args
        .as_array()
        .map(|l| l.iter().map(|c| (c["tool"].as_str().unwrap_or_default().to_string(), c["args"].clone())).collect())
        .unwrap_or_default();
    // every call is checked before a project is opened: one bad call runs nothing
    let bad: Vec<(usize, String)> =
        calls.iter().enumerate().filter_map(|(i, (n, args))| check(n, args).err().map(|e| (i + 1, e))).collect();
    if !bad.is_empty() {
        let t = if json_out {
            let list: Vec<Value> = bad.iter().map(|(i, e)| json!({"call": i, "error": e})).collect();
            json!({"schema": LOG_SCHEMA, "command": "tool batch", "exit": EXIT_FAILED, "error": true, "rejected": list}).to_string()
        } else {
            bad.iter().map(|(i, e)| crate::error_line("tool", &format!("call {i}: {e}"))).collect()
        };
        return (t, EXIT_FAILED);
    }
    let r = calls_attached(a.project.as_deref(), a.out.as_deref(), &a.attach, &calls);
    let failed = r.error.is_some() || r.calls.iter().any(|c| c.is_error);
    let code = if failed { EXIT_FAILED } else { EXIT_OK };
    if json_out {
        let list: Vec<Value> = r
            .calls
            .iter()
            .zip(&calls)
            .enumerate()
            .map(|(i, (c, (n, _)))| {
                let result = serde_json::from_str::<Value>(&c.text).unwrap_or(Value::String(c.text.clone()));
                json!({"call": i + 1, "tool": n, "error": c.is_error, "queued": c.items, "result": result})
            })
            .collect();
        let mut v = json!({
            "schema": LOG_SCHEMA, "command": "tool batch", "exit": code, "error": failed, "calls": list,
            "queued": r.items, "saved": r.saved, "deleted": r.deleted, "failure": r.error,
            "out": a.out.as_ref().filter(|_| r.saved).map(|o| o.to_string_lossy().into_owned()),
            "next": next_of(a.out.as_deref().filter(|_| r.saved)),
        });
        if let Some(n) = unwritten(a, r.saved) {
            v["note"] = json!(n);
        }
        return (v.to_string(), code);
    }
    let mut s = String::new();
    for (i, (c, (n, _))) in r.calls.iter().zip(&calls).enumerate() {
        let state = if c.is_error { "error" } else { "ok" };
        s += &format!("[{}] {n}: {state}\n{}\n", i + 1, c.text);
    }
    if let Some(e) = &r.error {
        s += &crate::error_line("tool", e);
    } else if r.saved {
        let saved = a.out.as_ref().map(|o| o.display().to_string()).unwrap_or_default();
        s += &format!("applied {} item(s) as one step, saved {saved}\n{}", r.items, deleted(r.deleted));
        for l in ddc_ai::guidance::next_steps(&saved) {
            s += &format!("{l}\n");
        }
    } else if r.items > 0 && !failed {
        s += &format!("queued {} item(s); pass --out <file> to apply and save\n", r.items);
    }
    if let Some(n) = unwritten(a, r.saved) {
        s += &format!("{n}\n");
    }
    (s, code)
}

pub fn run(a: &ToolArgs, json_out: bool, _quiet: bool) -> (String, i32) {
    match a.action {
        Action::List => return list(json_out),
        Action::Show => return show(&a.name, json_out),
        Action::Help => return help(&a.args, json_out),
        Action::Batch => return batch(a, json_out),
        Action::Call => {}
    }
    if let Err(e) = check(&a.name, &a.args) {
        let t = if json_out {
            json!({"schema": LOG_SCHEMA, "command": "tool", "exit": EXIT_FAILED, "tool": a.name, "error": true, "result": e}).to_string()
        } else {
            crate::error_line("tool", &e)
        };
        return (t, EXIT_FAILED);
    }
    let r = tool_attached(a.project.as_deref(), a.out.as_deref(), &a.attach, &a.name, &a.args);
    let code = if r.is_error { EXIT_FAILED } else { EXIT_OK };
    if json_out {
        let result =
            serde_json::from_str::<Value>(&r.text).unwrap_or(Value::String(r.text.clone()));
        let mut v = json!({
            "schema": LOG_SCHEMA, "command": "tool", "exit": code, "tool": a.name,
            "error": r.is_error, "result": result, "queued": r.items, "saved": r.saved, "deleted": r.deleted,
            "out": a.out.as_ref().filter(|_| r.saved).map(|o| o.to_string_lossy().into_owned()),
            "next": next_of(a.out.as_deref().filter(|_| r.saved)),
        });
        if let Some(n) = unwritten(a, r.saved) {
            v["note"] = json!(n);
        }
        return (v.to_string(), code);
    }
    let mut s = if r.is_error {
        crate::error_line("tool", &r.text)
    } else {
        format!("{}\n", r.text)
    };
    if r.items > 0 && !r.is_error {
        match (&a.out, r.saved) {
            (Some(o), true) => {
                s += &format!("applied {} item(s), saved {}\n{}", r.items, o.display(), deleted(r.deleted));
                for l in ddc_ai::guidance::next_steps(&o.display().to_string()) {
                    s += &format!("{l}\n");
                }
            }
            _ => {
                s += &format!(
                    "queued {} item(s); pass --out <file> to apply and save\n",
                    r.items
                )
            }
        }
    }
    if let Some(n) = unwritten(a, r.saved) {
        s += &format!("{n}\n");
    }
    (s, code)
}

#[cfg(test)]
#[path = "tool_tests.rs"]
mod tests;
