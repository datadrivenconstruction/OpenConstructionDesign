// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc tool serve`: the editor's MCP endpoint without a window, for scripts, notebooks and CI.
//! Same server, same catalog and checks as `ddc tool`; one project stays open between calls.
//! It stops when its standard input closes, so a parent that dies takes it along.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;
use web_time::Instant;

use ddc_ai::mcp::{self, McpConfig, McpLimits};
use ddc_ai::catalog::Kind;
use ddc_ai::{Secret, ToolOutcome};
use ddc_app::ai::headless::LiveProject;
use serde_json::json;

use crate::served::{self, Files, Saved};
use crate::{EXIT_FAILED, EXIT_OK};

pub const USAGE: &str = "ddc tool serve [--project <in.ddc>] [--out <out.ddc>] [--force] [--port N] [--token-file <file>]

Serves the assistant's tool catalog over MCP (Streamable HTTP on 127.0.0.1) with no window, for
scripts, notebooks and CI; the Python package `ocd` connects to it. One project stays open
between calls. Prints one JSON line {\"ready\": true, \"port\": N} when it listens and stops
when its standard input closes.

  --project     the project to open (a copy); none: an empty project
  --out         when the server stops, every queued write is applied as one undo step and
                saved here; without it nothing is written. Reads always see the queued writes.
                While it serves, the work so far is also kept in <out>.unsaved-<process>.ddc (named on the
                ready line), removed once --out is saved. The deletion of many elements is not
                saved to --out: that file keeps the work for a person to open and decide
  --force       replace an --out or --token-file that already exists (also --overwrite)
  --port        loopback port, default 0: any free port
  --token-file  write a new access token to this file; or set DDC_MCP_TOKEN
";

/// `rest` is what follows `tool serve`.
pub fn parse(rest: &[std::ffi::OsString]) -> Result<ServeArgs, String> {
    let mut a = ServeArgs::default();
    let mut it = rest.iter();
    while let Some(w) = it.next() {
        let w = w.to_string_lossy().into_owned();
        let mut val = |what: &str| -> Result<String, String> {
            it.next().map(|v| v.to_string_lossy().into_owned()).ok_or(format!("tool serve: {w} needs {what}"))
        };
        match w.as_str() {
            "--project" => a.project = Some(PathBuf::from(val("a file")?)),
            "--out" | "-o" => a.out = Some(PathBuf::from(val("a file")?)),
            "--token-file" => a.token_file = Some(PathBuf::from(val("a file")?)),
            "--port" => a.port = val("a number")?.parse().map_err(|_| "tool serve: --port needs a number 0..65535".to_string())?,
            "--force" | "--overwrite" => a.force = true,
            "--json" | "--quiet" | "-q" => {}
            _ => return Err(format!("tool serve: unknown argument {w} (ddc tool serve --help)")),
        }
    }
    if let (Some(o), Some(p)) = (&a.out, &a.project) {
        if crate::export::same_file(o, p) {
            return Err("tool serve: --out must differ from --project".into());
        }
    }
    if let Some(o) = &a.out {
        crate::export::check_new(o, &[], a.force).map_err(|e| format!("tool serve: {e}"))?;
    }
    Ok(a)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServeArgs {
    pub project: Option<PathBuf>,
    pub out: Option<PathBuf>,
    /// 0: any free loopback port, printed on the ready line.
    pub port: u16,
    /// Where a generated token is written; not needed when DDC_MCP_TOKEN is set.
    pub token_file: Option<PathBuf>,
    pub force: bool,
}

/// A file a token may replace: nothing, or an earlier token (32 random bytes in URL-safe
/// base64). Anything else, an empty file too, is somebody's data.
fn token_like(f: &Path) -> bool {
    match std::fs::metadata(f) {
        Err(_) => true,
        Ok(m) => {
            let byte = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
            m.len() <= 45 && std::fs::read_to_string(f).is_ok_and(|t| t.trim().len() == 43 && t.trim().bytes().all(byte))
        }
    }
}

/// Saving must be possible before any work is accepted.
pub(crate) fn can_write(out: &Path) -> Result<(), String> {
    let no = |why: String| format!("cannot write {}: {why}; choose another --out", out.display());
    if out.is_dir() {
        return Err(no("it is a folder".into()));
    }
    if std::fs::metadata(out).is_ok_and(|m| m.permissions().readonly()) {
        return Err(no("the file is read-only".into()));
    }
    let mut probe = out.as_os_str().to_owned();
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    probe.push(format!(".probe-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let probe = PathBuf::from(probe);
    std::fs::OpenOptions::new().write(true).create_new(true).open(&probe).map_err(|e| no(e.to_string()))?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

/// A name in `dir` nothing has yet, with this process in it: an earlier run's unsaved work is
/// never replaced, and two servers with one `--out` never share or remove each other's file.
fn unsaved_name(dir: &Path, out: &Path) -> PathBuf {
    let stem = out.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "project".into());
    let pid = std::process::id();
    let mut p = dir.join(format!("{stem}.unsaved-{pid}.ddc"));
    let mut n = 1;
    while p.exists() {
        n += 1;
        p = dir.join(format!("{stem}.unsaved-{pid}-{n}.ddc"));
    }
    p
}

fn user_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(std::env::temp_dir)
}

/// The unsaved work on disk: beside `--out`, or in the user's folder when that cannot be written.
struct Spare {
    out: PathBuf,
    path: PathBuf,
    written: bool,
}

impl Spare {
    fn new(out: &Path) -> Spare {
        let dir = out.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        Spare { out: out.to_path_buf(), path: unsaved_name(dir, out), written: false }
    }

    fn keep(&mut self, live: &LiveProject) -> Result<(), String> {
        if live.save_copy(&self.path).is_ok() {
            self.written = true;
            return Ok(());
        }
        let other = unsaved_name(&user_dir(), &self.out);
        live.save_copy(&other)?;
        eprintln!("ddc tool serve: cannot write {}; the unsaved work is kept in {}", self.path.display(), other.display());
        self.path = other;
        self.written = true;
        Ok(())
    }

    fn drop_file(&mut self) {
        if std::mem::take(&mut self.written) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Writes between two copies of the unsaved work, and the quiet time after which one is made.
const KEEP_EVERY: usize = 5;
const KEEP_IDLE: Duration = Duration::from_secs(2);

fn keep(live: &LiveProject, spare: &mut Option<Spare>) {
    let Some(s) = spare else { return };
    if live.queued() == 0 {
        s.drop_file();
    } else if let Err(e) = s.keep(live) {
        eprintln!("ddc tool serve: the unsaved work could not be kept: {e}");
    }
}

/// The token clients must send: DDC_MCP_TOKEN, or a new one written to `token_file` only.
fn token(a: &ServeArgs) -> Result<Secret, String> {
    if let Ok(t) = std::env::var("DDC_MCP_TOKEN") {
        if t.len() >= 16 {
            return Ok(Secret::new(t));
        }
        return Err("DDC_MCP_TOKEN is shorter than 16 characters".into());
    }
    let Some(f) = &a.token_file else {
        return Err("set DDC_MCP_TOKEN or pass --token-file <file> to receive a new token".into());
    };
    let t = mcp::generate_token().map_err(|e| format!("token: {e}"))?;
    if !a.force && !token_like(f) {
        return Err(format!("{} exists and is not a token file: pass --force (or --overwrite) to replace it", f.display()));
    }
    std::fs::write(f, mcp::reveal(&t)).map_err(|e| format!("{}: {e}", f.display()))?;
    Ok(t)
}

/// No window here: a call waits while the unsaved work of a large model is copied, so it gets
/// its whole time to be picked up.
pub(crate) fn limits() -> McpLimits {
    let d = McpLimits::default();
    McpLimits { pickup_wait: d.call_wait, ..d }
}

/// The answer to a JSON-RPC request written to stdin: an MCP client started the HTTP server.
fn wrong_server(line: &[u8]) -> Option<serde_json::Value> {
    let v: serde_json::Value = serde_json::from_slice(line).ok()?;
    v.get("jsonrpc")?;
    let id = v.get("id")?;
    let message = "`ddc tool serve` speaks MCP over HTTP, not over stdin: give the client the command `ddc mcp stdio` (add --out house.ddc to work without the editor window)";
    eprintln!("ddc tool serve: {message}");
    Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32600, "message": message}}))
}

fn stdin_closed() -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let f = flag.clone();
    let _ = std::thread::Builder::new().name("serve-stdin".into()).spawn(move || {
        let mut buf = [0u8; 4096];
        let mut input = std::io::stdin();
        // the first line, kept to tell a client that speaks MCP here that this is not its server
        let mut first = Some(Vec::new());
        while let Ok(n @ 1..) = input.read(&mut buf) {
            let Some(line) = &mut first else { continue };
            line.extend_from_slice(&buf[..n]);
            if let Some(end) = line.iter().position(|b| *b == b'\n') {
                if let Some(reply) = wrong_server(&line[..end]) {
                    let mut out = std::io::stdout();
                    let _ = writeln!(out, "{reply}");
                    let _ = out.flush();
                }
                first = None;
            } else if line.len() > 1 << 16 {
                first = None;
            }
        }
        f.store(true, Ordering::SeqCst);
    });
    flag
}

pub fn run(a: &ServeArgs, _json_out: bool, _quiet: bool) -> (String, i32) {
    let fail = |e: String| (crate::error_line("tool serve", &e), EXIT_FAILED);
    if let Some(e) = a.out.as_deref().and_then(|o| can_write(o).err()) {
        return fail(e);
    }
    let token = match token(a) {
        Ok(t) => t,
        Err(e) => return fail(e),
    };
    let mut live = match LiveProject::open(a.project.as_deref()) {
        Ok(l) => l,
        Err(e) => return fail(e),
    };
    let (tx, rx) = mpsc::channel();
    let handle = match mcp::serve_headless(McpConfig { port: a.port, token }, limits(), tx) {
        Ok(h) => h,
        Err(e) => return fail(format!("cannot listen on 127.0.0.1:{}: {e}", a.port)),
    };
    let mut spare = a.out.as_deref().map(Spare::new);
    let autosave = spare.as_ref().map(|s| s.path.to_string_lossy().into_owned());
    let ready = json!({"ready": true, "port": handle.port(), "endpoint": format!("http://127.0.0.1:{}/mcp", handle.port()), "autosave": autosave});
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{ready}");
    let _ = out.flush();
    let closed = stdin_closed();
    let mut calls = 0usize;
    let mut saved_out = Saved::default();
    let mut said = String::new();
    // writes since the last copy of the unsaved work
    let (mut fresh, mut last) = (0usize, Instant::now());
    while !closed.load(Ordering::SeqCst) {
        let call = match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(c) => c,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if fresh > 0 && last.elapsed() >= KEEP_IDLE {
                    keep(&live, &mut spare);
                    fresh = 0;
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if !call.gate.start() {
            continue;
        }
        let mut files = Files { input: a.project.as_deref(), out: a.out.as_deref(), force: a.force, saved: &mut saved_out };
        let before = live.queued();
        // the editor's project_info is the command line's get_context
        let name = if call.name == "project_info" { "get_context" } else { call.name.as_str() };
        let o = match served::needs_window(name).map(ToolOutcome::error).or_else(|| served::answer(&live, name, &call.args, &mut files)) {
            Some(o) => o,
            None => match crate::tool::check(name, &call.args) {
                Ok(()) => {
                    let mut o = live.invoke(name, &call.args);
                    if o.is_error {
                        o.text = served::for_client(name, &o.text);
                    }
                    o
                }
                Err(e) => ToolOutcome::error(served::for_client(name, &e)),
            },
        };
        calls += 1;
        let wrote = !o.is_error && ddc_ai::catalog::find(&call.name).is_some_and(|s| matches!(s.kind, Kind::Edit | Kind::Session));
        // a read of a session changes nothing, a dropped or new item does
        if live.queued() != before || ddc_ai::catalog::find(&call.name).is_some_and(|s| matches!(s.kind, Kind::Edit) && !o.is_error) {
            saved_out.current = false;
        }
        let mut o = o;
        served::once(&mut said, &mut o.text);
        let _ = call.reply.send(o);
        if wrote {
            fresh += 1;
            last = Instant::now();
            if fresh >= KEEP_EVERY {
                keep(&live, &mut spare);
                fresh = 0;
            }
        }
    }
    handle.stop();
    let queued = live.queued();
    let mut recovery = None;
    let (saved, error) = match (&a.out, &mut spare) {
        (Some(o), Some(spare)) if queued > 0 || saved_out.stamp.is_some() => {
            let mut files = Files { input: a.project.as_deref(), out: Some(o), force: a.force, saved: &mut saved_out };
            let done = if !files.may_write(o) {
                Err(format!("{} appeared while serving and is kept (--force replaces it)", o.display()))
            } else {
                files.write(&live, o)
            };
            match done {
                Ok(()) => {
                    spare.drop_file();
                    (true, None)
                }
                Err(e) => match spare.keep(&live) {
                    Ok(()) => {
                        let p = spare.path.to_string_lossy().into_owned();
                        let e = format!("{e}; the queued work is saved in {p}: open it, or copy it where you want it");
                        recovery = Some(p);
                        (false, Some(e))
                    }
                    Err(e2) => (false, Some(format!("{e}; the queued work could not be saved anywhere: {e2}"))),
                },
            }
        }
        (_, spare) => {
            if let Some(s) = spare {
                s.drop_file();
            }
            (false, None)
        }
    };
    let code = if error.is_some() { EXIT_FAILED } else { EXIT_OK };
    let out = a.out.as_ref().filter(|_| saved).map(|o| o.to_string_lossy().into_owned());
    let done = json!({"ready": false, "calls": calls, "queued": queued, "saved": saved, "out": out, "error": error, "recovery": recovery});
    (done.to_string(), code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn words(s: &str) -> Vec<OsString> {
        s.split_whitespace().map(OsString::from).collect()
    }

    #[test]
    fn a_call_waits_out_a_copy_of_the_unsaved_work() {
        assert_eq!(limits().pickup_wait, McpLimits::default().call_wait);
    }

    #[test]
    fn two_servers_of_one_out_have_their_own_unsaved_file() {
        let name = unsaved_name(Path::new("no-such-dir"), Path::new("house.ddc"));
        assert!(name.to_string_lossy().contains(&std::process::id().to_string()), "{}", name.display());
    }

    #[test]
    fn serve_arguments_parse_and_refuse_what_they_must() {
        let a = parse(&words("--project in.ddc --out out.ddc --port 4100 --token-file t.txt")).unwrap();
        assert_eq!(a.project, Some(PathBuf::from("in.ddc")));
        assert_eq!(a.out, Some(PathBuf::from("out.ddc")));
        assert_eq!((a.port, a.token_file), (4100, Some(PathBuf::from("t.txt"))));
        assert_eq!(parse(&[]).unwrap(), ServeArgs::default());
        assert!(parse(&words("--port 70000")).unwrap_err().contains("--port"));
        assert!(parse(&words("--project")).unwrap_err().contains("needs a file"));
        assert!(parse(&words("--bogus")).unwrap_err().contains("unknown argument"));
        assert!(parse(&words("--project a.ddc --out a.ddc")).unwrap_err().contains("differ"));
    }
}
