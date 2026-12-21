// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc tool serve`: the editor's MCP endpoint without a window, for scripts, notebooks and CI.
//! Same server, same catalog and checks as `ddc tool`; one project stays open between calls.
//! It stops when its standard input closes, so a parent that dies takes it along.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use ddc_ai::mcp::{self, McpConfig, McpLimits};
use ddc_ai::{Secret, ToolOutcome};
use ddc_app::ai::headless::LiveProject;
use serde_json::json;

use crate::{EXIT_FAILED, EXIT_OK};

pub const USAGE: &str = "ddc tool serve [--project <in.ddc>] [--out <out.ddc>] [--port N] [--token-file <file>]

Serves the assistant's tool catalog over MCP (Streamable HTTP on 127.0.0.1) with no window, for
scripts, notebooks and CI; the Python package `ocd` connects to it. One project stays open
between calls. Prints one JSON line {\"ready\": true, \"port\": N} when it listens and stops
when its standard input closes.

  --project     the project to open (a copy); none: an empty project
  --out         when the server stops, every queued write is applied as one undo step and
                saved here; without it nothing is written. Reads always see the queued writes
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
            "--json" | "--quiet" | "-q" => {}
            _ => return Err(format!("tool serve: unknown argument {w} (ddc tool serve --help)")),
        }
    }
    if let (Some(o), Some(p)) = (&a.out, &a.project) {
        if crate::export::same_file(o, p) {
            return Err("tool serve: --out must differ from --project".into());
        }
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
    std::fs::write(f, mcp::reveal(&t)).map_err(|e| format!("{}: {e}", f.display()))?;
    Ok(t)
}

fn stdin_closed() -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let f = flag.clone();
    let _ = std::thread::Builder::new().name("serve-stdin".into()).spawn(move || {
        let mut buf = [0u8; 256];
        let mut input = std::io::stdin();
        while matches!(input.read(&mut buf), Ok(n) if n > 0) {}
        f.store(true, Ordering::SeqCst);
    });
    flag
}

pub fn run(a: &ServeArgs, _json_out: bool, _quiet: bool) -> (String, i32) {
    let fail = |e: String| (crate::error_line("tool serve", &e), EXIT_FAILED);
    let token = match token(a) {
        Ok(t) => t,
        Err(e) => return fail(e),
    };
    let mut live = match LiveProject::open(a.project.as_deref()) {
        Ok(l) => l,
        Err(e) => return fail(e),
    };
    let (tx, rx) = mpsc::channel();
    let handle = match mcp::serve_with(McpConfig { port: a.port, token }, McpLimits::default(), tx) {
        Ok(h) => h,
        Err(e) => return fail(format!("cannot listen on 127.0.0.1:{}: {e}", a.port)),
    };
    let ready = json!({"ready": true, "port": handle.port(), "endpoint": format!("http://127.0.0.1:{}/mcp", handle.port())});
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{ready}");
    let _ = out.flush();
    let closed = stdin_closed();
    let mut calls = 0usize;
    while !closed.load(Ordering::SeqCst) {
        let call = match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(c) => c,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if !call.gate.start() {
            continue;
        }
        let o = match crate::tool::check(&call.name, &call.args) {
            Ok(()) => live.invoke(&call.name, &call.args),
            Err(e) => ToolOutcome::error(e),
        };
        calls += 1;
        let _ = call.reply.send(o);
    }
    handle.stop();
    let queued = live.queued();
    let (saved, error) = match &a.out {
        Some(o) => match live.finish(o) {
            Ok(s) => (s, None),
            Err(e) => (false, Some(e)),
        },
        None => (false, None),
    };
    let code = if error.is_some() { EXIT_FAILED } else { EXIT_OK };
    let out = a.out.as_ref().filter(|_| saved).map(|o| o.to_string_lossy().into_owned());
    let done = json!({"ready": false, "calls": calls, "queued": queued, "saved": saved, "out": out, "error": error});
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
