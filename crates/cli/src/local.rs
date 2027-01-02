// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc mcp stdio --project/--out`: the catalog over stdin and stdout with no editor window. The
//! server is the one of `ddc tool serve`, inside this process; the bridge is the one that talks to
//! the window. The handshake is answered at once, the project opens behind it.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;
use web_time::Instant;

use ddc_ai::catalog::Kind;
use ddc_ai::mcp::check::local_token;
use ddc_ai::mcp::stdio::{Opened, StdioConfig};
use ddc_ai::mcp::{self, McpCall, McpConfig};
use ddc_ai::{Secret, ToolOutcome};
use ddc_app::ai::headless::LiveProject;
use serde_json::{json, Value};

use crate::mcp::McpArgs;
use crate::served::{self, stamp, Files, Saved, Stamp};
use crate::{EXIT_FAILED, EXIT_OK};

/// Writes between two saves, and the quiet time after which one is made. A client may stop its
/// server without closing it, so the file is never far behind.
const SAVE_EVERY: usize = 5;
const SAVE_IDLE: Duration = Duration::from_secs(1);

/// `dir/stem.ddc`, or the first of `stem-2.ddc`, `stem-3.ddc`… that nothing has.
fn free_name(dir: &Path, stem: &str) -> PathBuf {
    let mut p = dir.join(format!("{stem}.ddc"));
    let mut n = 1;
    while p.exists() {
        n += 1;
        p = dir.join(format!("{stem}-{n}.ddc"));
    }
    p
}

/// Where the work goes: the named file if nothing is there, else a free name beside it; without
/// `--out`, `<project>-agent.ddc` beside the project. An existing file is never written.
fn target(project: Option<&Path>, out: Option<&Path>) -> PathBuf {
    let named = out.or(project).unwrap_or(Path::new("project.ddc"));
    let dir = named.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut stem = named.file_stem().map_or_else(|| "project".into(), |s| s.to_string_lossy().into_owned());
    if out.is_none() {
        stem.push_str("-agent");
    }
    free_name(dir, &stem)
}

/// Puts `note` in front of the server's instructions in the answer to `initialize`.
struct Noted<W> {
    out: W,
    line: Vec<u8>,
    note: String,
}

impl<W: Write> Write for Noted<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.line.extend_from_slice(data);
        while let Some(end) = self.line.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.line.drain(..=end).collect();
            match serde_json::from_slice::<Value>(&line) {
                Ok(mut v) if v["result"]["serverInfo"].is_object() => {
                    let rest = v["result"]["instructions"].as_str().unwrap_or_default();
                    v["result"]["instructions"] = format!("{}\n{rest}", self.note).into();
                    writeln!(self.out, "{v}")?;
                }
                _ => self.out.write_all(&line)?,
            }
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

fn stem_of(p: &Path) -> String {
    p.file_stem().map_or_else(|| "project".into(), |s| s.to_string_lossy().into_owned())
}

/// The answer with `not_saved` as a field: text after the object would leave it unreadable.
fn unsaved(text: &str, why: &str) -> String {
    match text.trim_end().strip_suffix('}').filter(|t| t.starts_with('{')) {
        Some(body) => {
            let comma = if body.len() > 1 { "," } else { "" };
            format!("{body}{comma}\"not_saved\":{}}}", json!(why))
        }
        None => format!("{text}\nnot saved: {why}"),
    }
}

struct Session {
    live: LiveProject,
    /// The project as it was opened, never written.
    input: Option<PathBuf>,
    out: PathBuf,
    /// Critic findings already said.
    said: String,
    /// What `out` was when this run last saw it; `None`: nothing was there.
    seen: Stamp,
    /// The copy kept of a file that is saved into, to put back when everything is taken back.
    before: Option<PathBuf>,
    /// Writes since the last save.
    fresh: usize,
    last: Instant,
    saved: bool,
    /// Why the queued work is not in `out`.
    held: Option<String>,
    /// Stem of the first file: a file the work moves to is named after it, so names never grow.
    stem: String,
    /// Why the work moved to another file than the one said at the start.
    moved: Option<String>,
}

impl Session {
    fn save(&mut self) {
        self.fresh = 0;
        if self.live.queued() == 0 {
            // everything was taken back: the file of this run holds nothing that still stands
            if std::mem::take(&mut self.saved) && stamp(&self.out) == self.seen {
                let _ = match &self.before {
                    Some(b) => put_back(b, &self.out),
                    None => std::fs::remove_file(&self.out),
                };
                self.seen = stamp(&self.out);
            }
            self.held = None;
            return;
        }
        // another program, another server or the person wrote the file: theirs stays
        if self.seen.is_some() && stamp(&self.out) != self.seen {
            self.elsewhere("it was changed by someone else");
        }
        let mut done = self.write();
        if let Err(e) = &done {
            // only a destination that refuses the file is worth another name
            if e.starts_with(&self.out.display().to_string()) {
                self.elsewhere(&e.clone());
                done = self.write();
            }
        }
        match done {
            Ok(()) => (self.saved, self.held, self.seen) = (true, None, stamp(&self.out)),
            Err(e) => {
                eprintln!("ddc mcp stdio: not saved: {e}");
                self.held = Some(e);
            }
        }
    }

    /// Saves into `out`. A new name is taken by creating it, so two servers never share one.
    fn write(&mut self) -> Result<(), String> {
        let mut taken = false;
        while self.seen.is_none() {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&self.out) {
                Ok(_) => (self.seen, taken) = (stamp(&self.out), true),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => self.elsewhere("another program made it"),
                Err(e) => return Err(format!("{}: {e}", self.out.display())),
            }
        }
        let done = self.live.save_unconfirmed(&self.out);
        if done.is_err() && taken && std::fs::metadata(&self.out).is_ok_and(|m| m.len() == 0) {
            let _ = std::fs::remove_file(&self.out);
            self.seen = None;
        }
        done
    }

    /// Goes on in a new file beside `out`.
    fn elsewhere(&mut self, why: &str) {
        let dir = self.out.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let new = free_name(dir, &format!("{}-agent", self.stem));
        let said = format!("{} is left as it is ({why}); saving to {}", self.out.display(), new.display());
        eprintln!("ddc mcp stdio: {said}");
        self.moved = Some(said);
        (self.out, self.before, self.seen) = (new, None, None);
    }

    fn answer(&mut self, name: &str, args: &Value) -> ToolOutcome {
        let out = self.out.to_string_lossy().into_owned();
        match name {
            "project_info" => self.tool("get_context", args),
            "request_apply" | "save_project" => {
                self.save();
                let out = self.out.to_string_lossy().into_owned();
                match &self.held {
                    Some(e) => ToolOutcome::error(e.clone()),
                    None if !self.saved => ToolOutcome::error("nothing to save yet: no change was made"),
                    None => {
                        let mut note = "no window: no Apply click; the input file is unchanged. Open the saved file in the editor to look at it".to_string();
                        if let Some(m) = &self.moved {
                            note = format!("{m}. {note}");
                        }
                        served::data(json!({"state": "applied", "saved_to": out, "note": note}))
                    }
                }
            }
            "draft_status" => {
                let state = match (self.saved && self.fresh == 0, self.live.queued()) {
                    (_, 0) => "none",
                    (true, _) => "applied",
                    _ => "open",
                };
                served::data(json!({"queued": self.live.queued(), "file": out, "not_saved": self.held, "last": {"state": state}}))
            }
            _ => match served::needs_window(name) {
                Some(why) => ToolOutcome::error(why),
                None => self.tool(name, args),
            },
        }
    }

    fn tool(&mut self, name: &str, args: &Value) -> ToolOutcome {
        // pictures and exports are those of `ddc tool serve`; saving is this file's own
        let mut saved = Saved::default();
        let mut files = Files { input: self.input.as_deref(), out: Some(&self.out), force: false, saved: &mut saved };
        if let Some(o) = served::answer(&self.live, name, args, &mut files) {
            return o;
        }
        if let Err(e) = crate::tool::check(name, args) {
            return ToolOutcome::error(served::for_client(name, &e));
        }
        let mut o = self.live.invoke(name, args);
        if o.is_error {
            o.text = served::for_client(name, &o.text);
        }
        served::once(&mut self.said, &mut o.text);
        if !o.is_error && ddc_ai::catalog::find(name).is_some_and(|s| matches!(s.kind, Kind::Edit | Kind::Session)) {
            self.fresh += 1;
            self.last = Instant::now();
        }
        if let Some(e) = &self.held {
            o.text = unsaved(&o.text, e);
        }
        o
    }
}

/// The server of one project file, on its own thread.
struct Local {
    port: u16,
    token: Secret,
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<bool>,
}

impl Local {
    /// The port answers at once; the project opens behind it and calls wait for it.
    fn start(project: Option<PathBuf>, out: PathBuf, before: Option<PathBuf>) -> Result<Local, String> {
        let token = mcp::generate_token().map_err(|e| format!("token: {e}"))?;
        let (tx, rx) = mpsc::channel();
        let server = McpConfig { port: 0, token: Secret::new(mcp::reveal(&token)) };
        let handle = mcp::serve_headless(server, crate::serve::limits(), tx).map_err(|e| format!("cannot listen on 127.0.0.1: {e}"))?;
        let port = handle.port();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        // the tools need the stack the command line gives its own commands
        let thread = std::thread::Builder::new()
            .name("mcp-project".into())
            .stack_size(16 << 20)
            .spawn(move || {
                let good = serve(project, out, before, rx, &stopped);
                handle.stop();
                good
            })
            .map_err(|e| format!("cannot start: {e}"))?;
        Ok(Local { port, token, stop, thread })
    }

    /// Saves what is left; false when work could not be saved.
    fn end(self) -> bool {
        self.stop.store(true, Ordering::SeqCst);
        self.thread.join().unwrap_or(false)
    }
}

/// The file as it was, back in one step.
fn put_back(from: &Path, to: &Path) -> io::Result<()> {
    let mut part = to.as_os_str().to_owned();
    part.push(".part");
    std::fs::copy(from, &part)?;
    std::fs::rename(&part, to)
}

fn serve(project: Option<PathBuf>, out: PathBuf, before: Option<PathBuf>, rx: mpsc::Receiver<McpCall>, stop: &AtomicBool) -> bool {
    let from = project.as_ref().map_or_else(|| "a new empty project".to_string(), |p| format!("a copy of {}", p.display()));
    let started = Instant::now();
    eprintln!("ddc mcp stdio: opening {from}");
    // saving into the opened file keeps the original in `before`
    let input = before.clone().or_else(|| project.clone());
    // a project that cannot be opened or written is told to the agent, call by call
    let mut session = crate::serve::can_write(&out)
        .and_then(|()| LiveProject::open(project.as_deref()))
        .map(|live| Session { live, input, out: out.clone(), said: String::new(), seen: before.as_ref().and_then(|_| stamp(&out)), before, fresh: 0, last: Instant::now(), saved: false, held: None, moved: None, stem: stem_of(&out) });
    match &session {
        Ok(_) => eprintln!("ddc mcp stdio: ready in {:.1} s, saving to {}", started.elapsed().as_secs_f64(), out.display()),
        Err(e) => eprintln!("ddc mcp stdio: {e}"),
    }
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(call) => {
                if !call.gate.start() {
                    continue;
                }
                let o = match &mut session {
                    Ok(s) => s.answer(&call.name, &call.args),
                    Err(e) => ToolOutcome::error(e.clone()),
                };
                let _ = call.reply.send(o);
                if let Ok(s) = &mut session {
                    if s.fresh >= SAVE_EVERY {
                        s.save();
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Ok(s) = &mut session {
                    if s.fresh > 0 && s.last.elapsed() >= SAVE_IDLE {
                        s.save();
                    }
                }
                if stop.load(Ordering::SeqCst) {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    match &mut session {
        Ok(s) => {
            if s.fresh > 0 {
                s.save();
            }
            s.held.is_none()
        }
        Err(_) => true,
    }
}

fn note(project: Option<&Path>, out: &Path) -> String {
    let from = project.map_or_else(|| "a new empty project".to_string(), |p| format!("a copy of {}", p.display()));
    format!(
        "No editor window: these tools work on {from}. Changes are saved by themselves to {} (request_apply saves at once). There is no Apply click to wait for. The resources of this server are its guides; docs_lookup searches them.",
        out.display()
    )
}

/// `--project`/`--out`: runs until stdin closes. Returns the process exit code; stdout carries
/// only the protocol.
pub fn run(a: &McpArgs) -> i32 {
    let fail = |e: String| {
        eprintln!("ddc mcp stdio: {e}");
        EXIT_FAILED
    };
    let out = target(a.project.as_deref(), a.out.as_deref());
    let local = match Local::start(a.project.clone(), out.clone(), None) {
        Ok(l) => l,
        Err(e) => return fail(e),
    };
    let cfg = StdioConfig { port: local.port, token: Secret::new(mcp::reveal(&local.token)), compact: a.compact, core: a.core };
    let mut output = Noted { out: io::stdout(), line: vec![], note: note(a.project.as_deref(), &out) };
    let bridged = mcp::stdio::run(&cfg, io::BufReader::new(io::stdin()), &mut output);
    match (local.end(), bridged) {
        (true, Ok(())) => EXIT_OK,
        (_, Err(e)) => fail(e.to_string()),
        _ => EXIT_FAILED,
    }
}

/// Where `open_project_file` works: the file to copy, the file to save into and the copy kept.
type Chosen = (Option<PathBuf>, PathBuf, Option<PathBuf>);

fn choose(path: &Path, overwrite: bool) -> Result<Chosen, String> {
    let text = path.to_string_lossy();
    if text.starts_with(r"\\") || text.starts_with("//") {
        return Err(format!("{text}: give a path on this computer's drives, not a network or device path"));
    }
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ddc")) {
        return Err(format!("{}: give a path that ends in .ddc", path.display()));
    }
    if !path.exists() {
        return Ok((None, path.to_path_buf(), None));
    }
    let project = Some(path.to_path_buf());
    if !overwrite {
        return Ok((project, target(Some(path), None), None));
    }
    let stem = path.file_stem().map_or_else(|| "project".into(), |s| s.to_string_lossy().into_owned());
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let before = free_name(dir, &format!("{stem}-before-agent"));
    std::fs::copy(path, &before).map_err(|e| format!("{}: {e}", before.display()))?;
    Ok((project, path.to_path_buf(), Some(before)))
}

/// No file named: the bridge to the editor window, which starts its own server when the agent
/// asks for a file while the editor is closed.
pub fn bridge(port: u16, a: &McpArgs) -> io::Result<bool> {
    let mut local: Option<Local> = None;
    let mut open = |args: &Value| -> Result<Opened, String> {
        let path = args["path"].as_str().filter(|p| !p.trim().is_empty()).ok_or("open_project_file needs a path")?;
        let (project, out, before) = choose(Path::new(path), args["overwrite"].as_bool().unwrap_or(false))?;
        let mut text = note(project.as_deref(), &out);
        if let Some(b) = &before {
            text += &format!(" The file as it was is kept in {}.", b.display());
        }
        let started = Local::start(project, out, before)?;
        let token = Secret::new(mcp::reveal(&started.token));
        let port = started.port;
        local = Some(started);
        Ok(Opened { port, token, text })
    };
    mcp::stdio::run_offering(port, a.compact, a.core, &local_token, &mut open, io::BufReader::new(io::stdin()), &mut io::stdout().lock())?;
    Ok(local.is_none_or(Local::end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_work_never_goes_over_an_existing_file() {
        let d = std::env::temp_dir().join(format!("ddc_local_names_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let house = d.join("house.ddc");
        std::fs::write(&house, b"x").unwrap();
        assert_eq!(target(Some(&house), None), d.join("house-agent.ddc"));
        assert_eq!(target(Some(&house), Some(&d.join("v2.ddc"))), d.join("v2.ddc"));
        assert_eq!(target(Some(&house), Some(&house)), d.join("house-2.ddc"));
        std::fs::write(d.join("house-agent.ddc"), b"x").unwrap();
        assert_eq!(target(Some(&house), None), d.join("house-agent-2.ddc"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_headless_list_holds_only_what_the_command_line_runs() {
        use ddc_ai::mcp::tools::Profile;
        for p in [Profile::Full, Profile::Compact, Profile::Core] {
            for t in p.headless_list().as_array().unwrap() {
                let name = t["name"].as_str().unwrap();
                assert!(served::needs_window(name).is_none(), "{name}");
                let own = served::PICTURES.contains(&name) || served::EXPORTS.contains(&name) || ddc_ai::mcp::tools::is_meta(name);
                if let Some(s) = ddc_ai::catalog::find(name).filter(|_| !own) {
                    assert_eq!(crate::tool::where_runs(s), "cli", "{name}");
                }
            }
        }
    }

    #[test]
    fn an_answer_stays_an_object_when_the_work_is_not_saved() {
        for (text, n) in [("{}", 1), ("{\"a\":\"b\"}", 2)] {
            let v: Value = serde_json::from_str(&unsaved(text, "the \"disk\" is full")).unwrap();
            assert_eq!((v["not_saved"].as_str(), v.as_object().unwrap().len()), (Some("the \"disk\" is full"), n));
        }
        assert_eq!(unsaved("plain", "full"), "plain\nnot saved: full");
        assert!(!note(None, Path::new("a.ddc")).contains("`ddc"), "an agent has no command line");
    }

    #[test]
    fn only_the_answer_to_initialize_gets_the_note() {
        let mut n = Noted { out: Vec::new(), line: vec![], note: "NOTE".into() };
        n.write_all(b"{\"id\":1,\"result\":{\"serverInfo\":{},\"instructions\":\"rest\"}}\n{\"id\":2,").unwrap();
        n.write_all(b"\"result\":{}}\n").unwrap();
        let text = String::from_utf8(n.out).unwrap();
        assert!(text.contains("NOTE\\nrest") && text.ends_with("{\"id\":2,\"result\":{}}\n"), "{text}");
        assert_eq!(text.matches("NOTE").count(), 1);
    }
}
