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
use ddc_ai::mcp::stdio::StdioConfig;
use ddc_ai::mcp::{self, McpConfig};
use ddc_ai::{Secret, ToolOutcome};
use ddc_app::ai::headless::LiveProject;
use serde_json::{json, Value};

use crate::mcp::McpArgs;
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

struct Session {
    live: LiveProject,
    out: PathBuf,
    /// Writes since the last save.
    fresh: usize,
    last: Instant,
    saved: bool,
    /// Why the queued work is not in `out`.
    held: Option<String>,
}

impl Session {
    fn save(&mut self) {
        self.fresh = 0;
        if self.live.queued() == 0 {
            // everything was taken back: the file of this run holds nothing that still stands
            if std::mem::take(&mut self.saved) {
                let _ = std::fs::remove_file(&self.out);
            }
            self.held = None;
            return;
        }
        match self.live.save_unconfirmed(&self.out) {
            Ok(()) => (self.saved, self.held) = (true, None),
            Err(e) => {
                eprintln!("ddc mcp stdio: not saved: {e}");
                self.held = Some(e);
            }
        }
    }

    fn answer(&mut self, name: &str, args: &Value) -> ToolOutcome {
        let out = self.out.to_string_lossy().into_owned();
        match name {
            "project_info" => self.tool("get_context", args),
            "request_apply" | "save_project" => {
                self.save();
                match &self.held {
                    Some(e) => ToolOutcome::error(e.clone()),
                    None if !self.saved => ToolOutcome::error("nothing to save yet: no change was made"),
                    None => ToolOutcome::ok(
                        json!({"state": "applied", "saved_to": out, "note": "no window: no Apply click; the input file is unchanged. Open the saved file in the editor to look at it"}).to_string(),
                    ),
                }
            }
            "draft_status" => {
                let state = match (self.saved && self.fresh == 0, self.live.queued()) {
                    (_, 0) => "none",
                    (true, _) => "applied",
                    _ => "open",
                };
                ToolOutcome::ok(json!({"queued": self.live.queued(), "file": out, "not_saved": self.held, "last": {"state": state}}).to_string())
            }
            "export_ifc" | "export_energy" | "export_pdf" | "export_xlsx" => ToolOutcome::error(format!(
                "no window writes exports here: call request_apply, then run `ddc open \"{out}\" --export <ifc|pdf|xlsx|gbxml|...> <file>`"
            )),
            "changeset_begin" | "changeset_commit" | "changeset_abort" | "discard_draft" | "ops_dry_run" | "ops_propose"
            | "journal_read" | "plan_status" => ToolOutcome::error(format!(
                "{name} needs the editor window. Without it every write is kept and saved; take one back with drop_item and its item number"
            )),
            _ => self.tool(name, args),
        }
    }

    fn tool(&mut self, name: &str, args: &Value) -> ToolOutcome {
        if let Err(e) = crate::tool::check(name, args) {
            return ToolOutcome::error(e);
        }
        let mut o = self.live.invoke(name, args);
        if !o.is_error && ddc_ai::catalog::find(name).is_some_and(|s| matches!(s.kind, Kind::Edit | Kind::Session)) {
            self.fresh += 1;
            self.last = Instant::now();
        }
        if let Some(e) = &self.held {
            o.text = format!("{}\nnot saved: {e}", o.text);
        }
        o
    }
}

/// Runs until stdin closes. Returns the process exit code; stdout carries only the protocol.
pub fn run(a: &McpArgs) -> i32 {
    let fail = |e: String| {
        eprintln!("ddc mcp stdio: {e}");
        EXIT_FAILED
    };
    let out = target(a.project.as_deref(), a.out.as_deref());
    let token = match mcp::generate_token() {
        Ok(t) => t,
        Err(e) => return fail(format!("token: {e}")),
    };
    let (tx, rx) = mpsc::channel();
    let server = McpConfig { port: 0, token: Secret::new(mcp::reveal(&token)) };
    let handle = match mcp::serve_with(server, crate::serve::limits(), tx) {
        Ok(h) => h,
        Err(e) => return fail(format!("cannot listen on 127.0.0.1: {e}")),
    };
    let from = a.project.as_ref().map_or_else(|| "a new empty project".to_string(), |p| format!("a copy of {}", p.display()));
    let note = format!(
        "No editor window: these tools work on {from}. Changes are saved by themselves to {} (request_apply saves at once; the input is never written). There is no Apply click to wait for. Run `ddc guide` for the steps.",
        out.display()
    );
    let cfg = StdioConfig { port: handle.port(), token, compact: a.compact, core: a.core };
    let closed = Arc::new(AtomicBool::new(false));
    let done = closed.clone();
    let bridge = std::thread::Builder::new().name("mcp-stdio".into()).spawn(move || {
        let mut output = Noted { out: io::stdout(), line: vec![], note };
        let r = mcp::stdio::run(&cfg, &mut io::stdin().lock(), &mut output);
        done.store(true, Ordering::SeqCst);
        r
    });
    let bridge = match bridge {
        Ok(b) => b,
        Err(e) => return fail(format!("cannot start: {e}")),
    };

    let started = Instant::now();
    eprintln!("ddc mcp stdio: opening {from}");
    // a project that cannot be opened or written is told to the agent, call by call
    let mut session = crate::serve::can_write(&out)
        .and_then(|()| LiveProject::open(a.project.as_deref()))
        .map(|live| Session { live, out: out.clone(), fresh: 0, last: Instant::now(), saved: false, held: None });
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
                if closed.load(Ordering::SeqCst) {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    handle.stop();
    let mut code = EXIT_OK;
    if let Ok(s) = &mut session {
        if s.fresh > 0 {
            s.save();
        }
        if s.held.is_some() {
            code = EXIT_FAILED;
        }
    }
    match bridge.join() {
        Ok(Ok(())) => code,
        _ => EXIT_FAILED,
    }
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
    fn only_the_answer_to_initialize_gets_the_note() {
        let mut n = Noted { out: Vec::new(), line: vec![], note: "NOTE".into() };
        n.write_all(b"{\"id\":1,\"result\":{\"serverInfo\":{},\"instructions\":\"rest\"}}\n{\"id\":2,").unwrap();
        n.write_all(b"\"result\":{}}\n").unwrap();
        let text = String::from_utf8(n.out).unwrap();
        assert!(text.contains("NOTE\\nrest") && text.ends_with("{\"id\":2,\"result\":{}}\n"), "{text}");
        assert_eq!(text.matches("NOTE").count(), 1);
    }
}
