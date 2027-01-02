// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc`: batch work on model files without the editor window.
//!
//! This layer only calls the io and model crates (open, count, export). When the typed command
//! registry lands, the `run` step can switch to it without touching the argument handling.

#[cfg(feature = "ai")]
pub mod ai;
#[cfg(feature = "ai")]
pub mod ai_photo;
pub mod ai_profile;
pub mod args;
pub mod cmd;
pub mod deliver;
pub mod export;
pub mod family_export;
#[cfg(feature = "link")]
pub mod gen;
pub mod ifc_diff;
pub mod replay;
pub mod info;
pub mod load;
pub mod material;
pub mod new;
pub mod check;
#[cfg(feature = "link")]
pub mod publish;
pub mod run;
pub mod site;
#[cfg(feature = "ai")]
pub mod mcp;
#[cfg(feature = "ai")]
mod local;
#[cfg(feature = "ai")]
pub mod render;
#[cfg(feature = "ai")]
pub mod serve;
#[cfg(feature = "ai")]
mod served;
#[cfg(feature = "ai")]
pub mod tool;

use serde_json::{json, Value};

/// Exit codes: everything done, partly done, nothing done (or bad usage).
/// `ddc guide`: also the AGENTS.md of the download.
pub const GUIDE: &str = include_str!("../../../packaging/AGENTS.md");

/// Writes against the project's setting of what the assistant and agents may change.
pub const IGNORE_ACCESS: &str = "--ignore-ai-access";

/// The kinds of elements a command that writes leaves as they are: the project's own setting,
/// or none of them when the person says so.
pub(crate) fn access_of(m: &ddc_model::Model, ignore: bool) -> Result<ddc_model::access::Access, String> {
    match ignore {
        true => Ok(ddc_model::access::Access::default()),
        false => ddc_model::access::Access::of(m).map_err(|e| format!("the assistant settings of the project: {e}")),
    }
}

pub const EXIT_OK: i32 = 0;
pub const EXIT_PARTIAL: i32 = 1;
pub const EXIT_FAILED: i32 = 2;
/// `ddc ai` only: the project's money limit left no room, so nothing was sent.
pub const EXIT_COST_LIMIT: i32 = 3;

pub const LOG_SCHEMA: &str = "ddc-cli-log/1";

/// Text of a JSON input file. Editors and shells on Windows write a UTF-8 BOM or UTF-16
/// (PowerShell 5 redirection); both are decoded here so every JSON input accepts them.
pub fn read_json_text(path: &std::path::Path) -> std::io::Result<String> {
    decode_json_text(&std::fs::read(path)?)
}

pub fn decode_json_text(b: &[u8]) -> std::io::Result<String> {
    let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_string());
    if let Some(rest) = b.strip_prefix(&[0xFF, 0xFE]).map(|r| (r, true)).or_else(|| b.strip_prefix(&[0xFE, 0xFF]).map(|r| (r, false))) {
        let (rest, le) = rest;
        if rest.len() % 2 != 0 {
            return Err(bad("UTF-16 text with an odd number of bytes"));
        }
        let u: Vec<u16> = rest
            .chunks_exact(2)
            .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
            .collect();
        return String::from_utf16(&u).map_err(|_| bad("invalid UTF-16 text"));
    }
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
    String::from_utf8(b.to_vec()).map_err(|_| bad("stream did not contain valid UTF-8"))
}

const HELP_HEAD: &str = "\
ddc <command> [options]     batch work on model files, no window, no GPU

  ddc open <file> --export <ifc|xlsx|estimate|cobie|gbxml|idf|csv|stl|obj|step|3mf|svg|pdf|dwg> <out> [--export <fmt> <out> ...]
      Open a file and write the exports. The input file is never overwritten, and an existing
      output is kept unless --force (alias --overwrite).
      ifc keeps the schema of an IFC input (IFC4X3_ADD2 otherwise); ifc2x3, ifc4 and ifc4x3
      choose it. csv: one row per element with its columns, GlobalId and properties.
      stl (binary) and obj (+ .mtl, a group per element key) take a unit: stl:mm, obj:m
      (metres by default). They hold the bodies the model itself builds; doors, windows and
      components need the editor's export (ddc-app --file <in> --export <out>).
      step (AP214) and step242 write exact faces of the solids, the other bodies as planar
      faces; millimetres by default (step:m). 3mf checks every body is watertight and takes
      um, mm (default), cm, in, ft or m: 3mf:cm. obj+rebar and glb+rebar add the reinforcing
      bars, which the plain obj and glb leave out with a warning. svg writes every sheet, the first at <out>,
      the others as <out stem>-<sheet number>.svg. pdf writes every sheet as a page of one file.
      dwg (AC1015) writes every sheet as a layout of one file; the export log lists what
      was not written or stored approximately. svg and pdf carry the open markups; dwg carries
      the schedules and headings in the document language of the project. An empty table is a
      warning; content a sheet leaves unresolved exits 1.
      --auto-sheets: a model without sheets gets one plan sheet per level (A3, 1:100) in the
      --phase existing|new|current|<name>: the phase of IFC elements the file gives no status
      (default: the current phase, and another program's elements are written back with no status).
      private copy first, so svg, pdf and dwg work on any project. --view plan:<level> writes only
      one plan sheet of that level. --units imperial|metric sets the units of svg, pdf and dwg
      captions and level marks (default: the project's display units, else metric).
      glb holds the bodies the model itself builds (like stl).
      gbxml (7.03, .gbxml or .xml) and idf (EnergyPlus 24.2) write the analytical energy model:
      spaces from the rooms, zones, surfaces with their neighbours, windows and doors, and
      constructions with layers and U-values from the wall, slab and roof types; what had to be
      assumed is printed as a warning.
      journal and journal-csv write the operation journal, oldest first (seq, kind, element,
      name, actor, title, why). --crs EPSG:<code> sets the coordinate system of the private copy
      first, so ifc carries IfcProjectedCRS and IfcMapConversion.
      ddc:1.6 or ddc:1.7 saves the project for that earlier release; each table or column it
      has no place for is printed as a warning with the rows it held.
  ddc guide
      How an AI agent works with these commands, from connecting to the hand-over.
  ddc deliver <file> --to <folder> [--name <name>] [--export <fmt>]... [--open] [--force]
      The hand-over: <folder>/<name>.ddc and the named exports, nothing else; --open starts the
      editor on it. The last line is the path of the project file. Exit 0 delivered, 1 not opened.
  ddc info <file> [--verify] [--json]
      Element counts by category, levels and import warnings. --verify also runs the integrity
      check of a .ddc and compares its content with the checksum its last save wrote, without
      changing the file; exit 2 when they differ or the file is damaged.
  ddc check <file> [--fail-on error|warning|never] [--motion] [--pictures] [--json]
      Run the model checks; exit 1 when a finding reaches the --fail-on level (default error).
  ddc ifc-diff <a.ifc> <b.ifc> [--json]
      Compare two IFC files by GlobalId: classes, attributes, property and quantity sets,
      classification references, relations and placements. Exit 0 equal, 1 differences,
      2 a file could not be read.
  ddc replay <from.ddc> <into.ddc> [--after SEQ] [--ignore-ai-access] [--json]
      Apply the journal entries of from.ddc after SEQ (default 0), oldest first, onto into.ddc,
      each as one undo step with its original actor. Exit 0 all replayed, 1 stopped at an entry
      without forward ops or one into.ddc refuses (nothing of it written), 2 a file failed.
      An entry that changes what the assistant settings of into.ddc keep from the assistant
      and agents is refused; --ignore-ai-access, for a person, applies it all the same.
  ddc batch <jobs.json>
      Run a list of independent jobs; a failed job does not stop the others.
      jobs.json: {\"jobs\": [{\"id\": \"a\", \"file\": \"in.ifc\", \"info\": true,
                  \"export\": [{\"format\": \"xlsx\", \"out\": \"out.xlsx\"}]}]}
      (a bare array of jobs works too)
      Relative \"file\" and \"out\" paths are taken from the folder of jobs.json, not from the
      current folder, so a jobs file works the same from anywhere. UTF-8 BOM and UTF-16 are read.
  ddc family-export <family.ddcf> <out.glb|.step|.stp> [--name <type>] [--force]
      Write the 3D body of a family (its first type, or --name) as glTF binary (PBR materials,
      parameters in extras) or STEP AP242.
  ddc new <out.ddc|.ifc> [--levels N] [--force]
      Write an empty project: N levels (default 1) 3 m apart and the standard wall types.
      An existing file is kept unless --force. Exit 0 written, 2 nothing written.
  ddc run <project> <script.lua>... --out <new.ddc|.ifc|.xlsx|.csv>
         [--param name=value]... [--level <name>] [--allow-many]
         [--max-ops N] [--update] [--force] [--append] [--keep-done] [--ignore-ai-access]
  ddc run --new <script.lua>... --out <new.ddc|.ifc|.xlsx|.csv> [--levels N] [...]
      Run geometry scripts in the order given on a private copy of the project (or, with
      --new, on a fresh empty project): one open, one save, to a NEW file (never the input).
      The model keeps each script under its file name. Run over such a model again, a
      script that builds what it built is skipped and a changed one replaces its own
      elements; elements changed or deleted by hand stay as they are and are named.
      --update   work on --out when it exists (instead of the project) and write it back
      --force    replace --out, and build every script again even if unchanged
      --append   add beside what the same script built before instead of replacing it
      --keep-done  when script k fails, save what scripts 1..k-1 built (default: save
                 nothing). The failed script adds nothing; later ones do not run.
      --max-ops  operations (lines plus loop turns) each script may run, default 200000,
                 at most 20000000; the CPU time limit grows with it. Ctrl+C stops the run.
      --ignore-ai-access  a script may change only what the assistant settings of the project
                 (\"What the AI assistant and agents may change\") allow, else it is refused
                 and changes nothing. A person at the command line can override that
                 with this flag; a program should ask the person instead.
      --param applies to every script that declares it. Script errors show line and
      column; each script reports its time. Exit 0 done, 2 failed.
";

/// Only in a build with the ERP link: other builds do not list what they cannot run.
const HELP_LINK: &str = "\n  ddc gen --brief <brief.json> --out <model.ddc> [--metrics <file.json>] [--force]
      (build with --features link) Generate a building from a ddc-brief/1 document and save it
      to a NEW .ddc. The log lists the brief fields the generator did not use and the values
      it derived, and the routing metrics of the services (the mep key), which --metrics also writes
      to a file. Exit 0 saved, 2 nothing saved (bad brief, unconfirmed values, build refused).

  ddc publish <file.ddc> --out <rev.ddcrev> [--parent <prev.ddcrev>] [--sheets] [--ifc] [--qto] [--brief <brief.json>]
         [--depth D1..D5] [--name <text>] [--author <text>] [--message <text>] [--project-id <uuid>]
         [--erp-url <url>] [--imported-from <file>] [--revision-id <uuid>] [--created-at <time>] [--force] [--allow-unreviewed]
         [--in-place]
      (build with --features link) Write a revision package (ddc-erp-link/1): model, geometry.glb,
      elements.parquet, diff against --parent, optional sheets (PDF) and IFC, manifest with sha256
      per file. --qto adds the quantities by classification code (qto.json): only for an ERP that
      takes them, others refuse the package. Element keys that were missing are minted into the package; the .ddc is
      left as it is unless --in-place saves them into it. The package is
      checked against the contract schemas and re-read before it replaces the output.
      Exit 0 written, 2 nothing written.
";

const HELP_TAIL: &str = "\n  ddc tool <name> [<json>|@file.json] [--project <in.ddc>] [--out <out.ddc>] [--force]
      (build with --features ai) One tool of the assistant's catalog, the ones an MCP agent
      sees, on a copy of the project: no window, no model, no key. A read prints its answer.
      A write is queued; with --out it is applied as one undo step and saved to --out.
      <json> is one object of arguments; a filter is a text such as category=wall or
      \"door level=2\". ddc tool --help has the filter syntax and examples.
  ddc tool list [--json]
      (build with --features ai) Every tool: name, read or write, one-line description.
  ddc tool show <name> [--json]
      (build with --features ai) The description and the argument schema of one tool.
  ddc tool serve [--project <in.ddc>] [--out <out.ddc>] [--port N] [--token-file <file>]
      (build with --features ai) The same catalog over MCP on 127.0.0.1, no window: one project
      stays open between calls (the Python package ocd connects here). Stops when stdin closes;
      with --out the queued writes are then applied as one undo step and saved there.
  ddc render <project.ddc> [--plan <level>] [--yaw <deg>] [--pitch <deg>] [--size <px>] [--out <file.png>]
      (build with --features ai) A PNG of the project with no window and no GPU, to look at after
      every stage: 3D from a compass angle with a legend of the category colours, or one level's
      plan on its sheet with the text shaped as in the PDF. The project is never changed.
  ddc mcp check [--port N] [--wait S] [--json]
      (build with --features ai) Checks the connection of an AI client to the running editor step
      by step (server on, the editor's own, token, handshake, tool list, a call through the
      window) and says what is wrong and what to do. Exit 0 connected, 1 not.
  ddc mcp stdio [--port N] [--core | --compact]
      (build with --features ai) The editor's MCP server over stdin and stdout for an AI client
      that starts a program: reads the current token itself and answers at once, also while the
      editor is closed.
  ddc mcp stdio (--project <in.ddc> | --out <new.ddc>) [--compact | --core]
      (build with --features ai) The same tools with no editor, on a copy of the project; changes
      are saved to --out or <project>-agent.ddc, never over an existing file.

  ddc ai \"<request>\" --profile <file|id|name> [--project <in.ddc>] [--out <out.ddc>]
         [--budget-usd N] [--max-tokens N] [--max-time-s N] [--auto-continue N] [--ai-unlimited]
         [--apply] [--apply-partial] [--allow-large] [--accept-family] [--accept-unasked]
         [--timeout-s N] [--ask-level just_do|balanced|ask_more]
      (build with --features ai) The editor's assistant without the window, the same session
      as the panel. Prints the cost of one step at most and the balance (when the server reports
      it), then the plan; with --apply the plan is applied as one undo step and saved to --out
      (never the input). Key: DDC_AI_KEY, else the system key store. --budget-usd stops the run
      at that cost. Exit 0 done, 1 plan not applied or budget reached, 2 failed.

  ddc material <file> [<name> --out <out.ddc>] [--texture builtin:KEY|file:PATH|embed:PATH|none]
         [--size M] [--rotation DEG] [--normal PATH|none] [--rough PATH|none] [--tone PATH|none] [--tone-size M]
      Pictures of one material; --tone repeats every --tone-size metres (1..2000) over the texture.
      Without a name it lists the materials that have pictures. Exit 0 done, 2 nothing saved.

  ddc site <file.geojson|file.city.json> --out <out.ddc> [--project <in.ddc>] [--crs <EPSG:n|project>]
         [--kind building|parcel|road|water|green|other] [--lod N] [--name <text>] [--height M] [--force]
      Site context from GeoJSON (parcels, roads, footprints) or CityJSON 1.1/2.0 (LOD1/LOD2
      buildings), converted to the project's coordinate system, drawn grey in plan and 3D. A project
      without a base point gets the UTM zone and base point of the data. Terrain from a GeoTIFF
      grid or XYZ points is a terrain import in the editor. Exit 0 saved, 2 nothing saved.

  ddc ai-profile list | add --name <name> [--preset gateway|local] [--url <address>] [--model <id>]
         [--protocol chat|blocks] [--auth bearer|none|header:<name>|query:<name>]
         [--price-in N] [--price-out N] [--context N] [--max-output N] [--key-env VAR]
         | remove <id|name>
      The assistant's connections, the same list as the editor's settings. The key is read from
      DDC_AI_KEY (or --key-env) and kept in the system key store, never in the list file.

Input: .ddc project, .ifc, .ifczip, .rvt (through an installed, trusted module), and the
       mesh formats .glb, .gltf, .step, .stp, .stl, .obj (STL/OBJ without units: see the
       import note in the log).

Options:
  --json     one JSON document on stdout (info: the info document; others: a log)
  --quiet    no progress lines on stderr
  --help, --version

Exit codes (one rule for every command): 0 everything done; 1 partly done (some job or
            export failed while others were written); 2 nothing done, or bad arguments.
            `run` writes one file, so it exits 0 (saved) or 2 (nothing saved), never 1.
            `ai` also exits 3: the project's money limit stopped it before anything was sent.
Progress goes to stderr, results to stdout.
";

/// The `--help` text of this build.
pub fn help() -> String {
    let link = if cfg!(feature = "link") { HELP_LINK } else { "" };
    format!("{HELP_HEAD}{link}{HELP_TAIL}")
}

/// `ddc <cmd> --help`: that command's part of `help()`, so each command prints its own text.
pub fn help_of(cmd: &str) -> Option<String> {
    let all = help();
    let head = format!("  ddc {cmd} ");
    let (mut out, mut inside) = (String::new(), false);
    for l in all.lines() {
        if l.starts_with("  ddc ") {
            inside = l.starts_with(&head);
        } else if !l.starts_with("    ") {
            inside = false;
        }
        if inside {
            out += l;
            out.push('\n');
        }
    }
    (!out.is_empty()).then(|| format!("{out}\nOptions: --json, --quiet. `ddc --help` lists every command and the exit codes.\n"))
}

/// One finished step of a command, for the log.
#[derive(Clone, Debug)]
pub struct Step {
    pub name: String,
    pub ok: bool,
    pub ms: f64,
    pub out: Option<String>,
    pub error: Option<String>,
    pub warnings: Vec<String>,
}

impl Step {
    pub fn to_json(&self) -> Value {
        json!({
            "step": self.name, "ok": self.ok, "ms": self.ms, "out": self.out,
            "error": self.error, "warnings": self.warnings,
        })
    }
}

impl Step {
    pub fn pass(name: &str, t: web_time::Instant, out: Option<String>, warnings: Vec<String>) -> Step {
        Step {
            name: name.into(),
            ok: true,
            ms: ms(t),
            out,
            error: None,
            warnings,
        }
    }

    pub fn fail(name: &str, t: web_time::Instant, error: String) -> Step {
        Step {
            name: name.into(),
            ok: false,
            ms: ms(t),
            out: None,
            error: Some(english_os(&error)),
            warnings: vec![],
        }
    }

    /// Step from a result of `guarded`: the output path and warnings, or the error.
    pub fn of(name: &str, t: web_time::Instant, r: Result<(Option<String>, Vec<String>), String>) -> Step {
        match r {
            Ok((out, w)) => Step::pass(name, t, out, w),
            Err(e) => Step::fail(name, t, e),
        }
    }
}

/// Runs `f`; a panic in a reader or writer becomes an error instead of a crash (exit 101).
pub fn guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    guarded_in("", f)
}

/// [`guarded`] for a named step: the error says the step and the panic's own text.
pub fn guarded_in<T>(step: &str, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|p| Err(panic_text(step, p.as_ref())))
}

/// `internal error in <step>: <text>` for a caught panic payload, on one line.
pub fn panic_text(step: &str, p: &(dyn std::any::Any + Send)) -> String {
    let raw = p
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_default();
    let one = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let one: String = if one.chars().count() > 300 { one.chars().take(299).chain(['\u{2026}']).collect() } else { one };
    let at = if step.is_empty() { String::new() } else { format!(" in {step}") };
    if one.is_empty() {
        format!("internal error{at}")
    } else {
        format!("internal error{at}: {one}")
    }
}

/// 0 when all steps are ok, 2 when none is, 1 otherwise (and 2 for no steps).
pub fn exit_of(steps: &[Step]) -> i32 {
    // opening alone is not work done when something was asked of the file
    let steps: Vec<&Step> = if steps.len() > 1 {
        steps.iter().filter(|s| s.name != "open").collect()
    } else {
        steps.iter().collect()
    };
    let ok = steps.iter().filter(|s| s.ok).count();
    // a file that leaves something empty is written, and is not a success
    let whole = steps.iter().all(|s| !s.warnings.iter().any(|w| w.starts_with(ddc_io::sheets::INCOMPLETE)));
    match (ok, steps.len()) {
        (_, 0) | (0, _) => EXIT_FAILED,
        (n, t) if n == t && whole => EXIT_OK,
        _ => EXIT_PARTIAL,
    }
}

pub fn ms(t: web_time::Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 1e5).round() / 100.0
}

/// One failure, the same in every command: `error: <what>: <message>`, then the next step.
pub fn error_line(what: &str, msg: &str) -> String {
    error_hint(what, msg, &hint_for(what))
}

/// As `error_line` with its own next step.
pub fn error_hint(what: &str, msg: &str, hint: &str) -> String {
    let msg = english_os(msg);
    // a long message (usage text) follows the hint, so the hint stays next to the error
    match msg.trim_end().split_once('\n') {
        Some((head, rest)) => format!("error: {what}: {head}\nhint: {hint}\n{rest}\n"),
        None => format!("error: {what}: {}\nhint: {hint}\n", msg.trim_end()),
    }
}

/// The next step after a failure of the command `cmd`.
pub fn hint_for(cmd: &str) -> String {
    match cmd {
        "ai" | "tool" => format!("check the profile with `ddc ai-profile`, then run `ddc {cmd} --help`"),
        "open" | "info" | "batch" => "check the file path and its format, then run `ddc --help`".into(),
        "usage" => "run `ddc --help` for the commands and options".into(),
        _ => format!("run `ddc --help` for the arguments of `{cmd}`"),
    }
}

/// An OS error text is in the system's language; the output is English, so it is replaced
/// by the kind of the error, keeping the code.
pub fn english_os(msg: &str) -> String {
    let Some(at) = msg.rfind("(os error ") else {
        return msg.to_string();
    };
    let Some(code) = msg[at + 10..].strip_suffix(')').and_then(|n| n.parse::<i32>().ok()) else {
        return msg.to_string();
    };
    let kind = std::io::Error::from_raw_os_error(code).kind();
    // a prefix the program wrote ("x.ifc: ...") stays; only the OS sentence after it goes
    let head = msg[..at].rfind(": ").map_or("", |i| &msg[..i + 2]);
    format!("{head}{kind} (os error {code})")
}

/// Progress line on stderr unless quiet.
pub fn progress(quiet: bool, msg: &str) {
    if !quiet {
        eprintln!("[ddc] {msg}");
    }
}

#[cfg(test)]
mod error_tests {
    /// An OS sentence in the system's language gives way to the English kind; the prefix stays.
    #[test]
    fn an_os_error_reads_in_english() {
        let code = std::fs::read("no_such_dir_ddc/x.ifc").unwrap_err().raw_os_error().unwrap();
        let msg = format!("x.ifc: Das System kann den angegebenen Pfad nicht finden. (os error {code})");
        let e = super::english_os(&msg);
        assert!(e.starts_with("x.ifc: ") && !e.contains("Das System"), "{e}");
        assert!(e.contains(&std::io::ErrorKind::NotFound.to_string()), "{e}");
        assert_eq!(super::english_os("no code here"), "no code here");
        let hint = super::hint_for("open");
        assert_eq!(super::error_line("open", &msg), format!("error: open: {e}\nhint: {hint}\n"));
    }
}

#[cfg(test)]
mod guarded_tests {
    use super::*;

    #[test]
    fn a_panic_names_the_step_and_says_why() {
        let r = guarded_in("export:svg", || -> Result<(), String> { panic!("bad vertex {}", 7) });
        assert_eq!(r, Err("internal error in export:svg: bad vertex 7".to_string()));
        let r = guarded_in("open", || -> Result<(), String> { panic!("cut\nshort") });
        assert_eq!(r, Err("internal error in open: cut short".to_string()));
        let r = guarded(|| -> Result<(), String> { panic!("x") });
        assert_eq!(r, Err("internal error: x".to_string()));
        assert_eq!(guarded_in("open", || Ok::<_, String>(3)), Ok(3));
    }
}
