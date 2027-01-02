// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The connection check: what an agent's client does when it connects, step by step, against the
//! editor's server, with the reason and the next step for whatever fails. One code path for
//! `ddc mcp check` and the button in the editor's settings. The token is only sent to the loopback
//! address and never appears in a report.

use crate::secret::Secret;
use crate::J;
use serde_json::json;
use std::io::Read;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;
use web_time::Instant;

/// The editor's port until the person chooses another.
pub const DEFAULT_PORT: u16 = 47621;
const SETTINGS_FILE: &str = "mcp.json";

/// The switch and the port the editor stored in its data directory; off and the default port
/// when there is no readable file (the editor reads a damaged file the same way).
pub fn stored_settings() -> (bool, u16) {
    let parsed: Option<J> = crate::profile::default_data_dir()
        .and_then(|d| std::fs::read(d.join(SETTINGS_FILE)).ok())
        .and_then(|b| serde_json::from_slice(&b).ok());
    let Some(v) = parsed else { return (false, DEFAULT_PORT) };
    let port = v["port"].as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p >= 1024).unwrap_or(DEFAULT_PORT);
    (v["enabled"].as_bool().unwrap_or(false), port)
}

/// The token a client of this computer's editor uses: `DDC_MCP_TOKEN`, else the key store.
pub fn local_token() -> Option<Secret> {
    match std::env::var("DDC_MCP_TOKEN") {
        Ok(t) if !t.is_empty() => Some(Secret::new(t)),
        _ => super::load_token(crate::secret::default_store().as_ref()).ok().flatten(),
    }
}

/// The client name of the check itself: never counted as a client that connected.
pub const KEY_NAME: &str = "ddc mcp check";
const PROTOCOL: &str = "2025-06-18";
const MAX_BODY: u64 = crate::limits::MCP_REPLY.n();
/// A list longer than this costs an agent real context: the report names the short list.
const LONG_LIST: usize = 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Ready,
    /// Nothing listens on the port: the window is closed, the server is off or it did not start.
    NotRunning,
    /// A program answers on the port that is not the editor's server.
    NotOurs,
    /// No token is stored on this computer yet.
    NoToken,
    /// The server is the editor's but this token is not the one it uses.
    TokenRejected,
    /// The server answers but the editor window does not take calls.
    EditorNotTaking,
    /// Anything else: the step's detail says what.
    Broken,
}

impl Verdict {
    pub fn word(self) -> &'static str {
        match self {
            Verdict::Ready => "ready",
            Verdict::NotRunning => "not_running",
            Verdict::NotOurs => "not_ours",
            Verdict::NoToken => "no_token",
            Verdict::TokenRejected => "token_rejected",
            Verdict::EditorNotTaking => "editor_not_taking_calls",
            Verdict::Broken => "broken",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Step {
    pub name: &'static str,
    pub ok: bool,
    pub ms: u64,
    pub detail: String,
}

#[derive(Clone, Debug)]
pub struct Report {
    pub port: u16,
    pub steps: Vec<Step>,
    pub verdict: Verdict,
    /// What the person does next, in one or two sentences.
    pub next: String,
    pub tools: usize,
    pub list_bytes: usize,
}

impl Report {
    pub fn ok(&self) -> bool {
        self.verdict == Verdict::Ready
    }

    pub fn to_json(&self) -> J {
        let steps: Vec<J> = self
            .steps
            .iter()
            .map(|s| json!({"step": s.name, "ok": s.ok, "ms": s.ms, "detail": s.detail}))
            .collect();
        json!({"ok": self.ok(), "verdict": self.verdict.word(), "port": self.port, "steps": steps,
            "next": self.next, "tools": self.tools, "tools_list_bytes": self.list_bytes})
    }

    pub fn to_text(&self) -> String {
        let mut out = format!("MCP connection check, 127.0.0.1:{}\n", self.port);
        for s in &self.steps {
            let mark = if s.ok { "ok  " } else { "FAIL" };
            out += &format!("  {mark} {:<10} {:>5} ms  {}\n", s.name, s.ms, s.detail);
        }
        let head = if self.ok() { "Result: the connection works." } else { "Result: not connected." };
        out += &format!("{head}\nNext: {}\n", self.next);
        out
    }
}

enum Got {
    Reply { status: u16, session: Option<String>, body: J },
    Down(String),
}

struct Http {
    agent: ureq::Agent,
    base: String,
    bearer: Option<String>,
}

impl Http {
    fn new(port: u16, token: Option<&Secret>) -> Self {
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout_connect(Duration::from_secs(2))
            // loopback must never go through a proxy named in the environment
            .try_proxy_from_env(false)
            .build();
        Http {
            agent,
            base: format!("http://127.0.0.1:{port}"),
            bearer: token.map(|t| format!("Bearer {}", t.expose())),
        }
    }

    fn finish(r: Result<ureq::Response, ureq::Error>) -> Got {
        let resp = match r {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => return Got::Down(t.to_string()),
        };
        let status = resp.status();
        let session = resp.header("mcp-session-id").map(str::to_string);
        let mut raw = Vec::new();
        let _ = resp.into_reader().take(MAX_BODY).read_to_end(&mut raw);
        let body = serde_json::from_slice(&raw).unwrap_or(J::Null);
        Got::Reply { status, session, body }
    }

    fn get(&self, path: &str, wait: Duration) -> Got {
        Self::finish(self.agent.get(&format!("{}{path}", self.base)).timeout(wait).call())
    }

    fn post(&self, body: &J, session: Option<&str>, wait: Duration) -> Got {
        let mut req = self
            .agent
            .post(&format!("{}/mcp", self.base))
            .timeout(wait)
            .set("Content-Type", "application/json")
            .set("Accept", "application/json, text/event-stream");
        if let Some(b) = &self.bearer {
            req = req.set("Authorization", b);
        }
        if let Some(s) = session {
            req = req.set("Mcp-Session-Id", s);
        }
        Self::finish(req.send_string(&body.to_string()))
    }
}

fn ms(t: Instant) -> u64 {
    u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn rpc(id: u32, method: &str, params: J) -> J {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

struct Run {
    port: u16,
    steps: Vec<Step>,
}

impl Run {
    fn step(&mut self, name: &'static str, ok: bool, t: Instant, detail: impl Into<String>) {
        self.steps.push(Step { name, ok, ms: ms(t), detail: detail.into() });
    }

    fn end(self, verdict: Verdict, next: impl Into<String>, tools: usize, list_bytes: usize) -> Report {
        Report { port: self.port, steps: self.steps, verdict, next: next.into(), tools, list_bytes }
    }
}

/// Checks the editor's server on `port` with `token`; `wait` is how long the call that goes through
/// the editor window may take. Never panics and never prints.
pub fn run(port: u16, token: Option<&Secret>, wait: Duration) -> Report {
    let mut r = Run { port, steps: vec![] };
    let t = Instant::now();
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    if let Err(e) = TcpStream::connect_timeout(&addr, Duration::from_secs(2)) {
        r.step("listening", false, t, format!("nothing answers on 127.0.0.1:{port} ({e})"));
        let next = format!(
            "Open the editor window and turn on MCP server in the AI settings; it listens on port {port}. \
             If it is already on, the settings show why the server could not start (a port another program holds: choose another port there). \
             To work without the window, give the client the command `ddc mcp stdio --compact --out house.ddc`."
        );
        return r.end(Verdict::NotRunning, next, 0, 0);
    }
    r.step("listening", true, t, format!("a program accepts connections on 127.0.0.1:{port}"));
    let http = Http::new(port, token);

    let t = Instant::now();
    let ours = match http.get(super::server::HEALTH, Duration::from_secs(3)) {
        Got::Reply { status: 200, body, .. } if body["server"] == "ddc-editor" => {
            let v = body["version"].as_str().unwrap_or("?");
            r.step("server", true, t, format!("the editor's MCP server, version {v}"));
            true
        }
        Got::Reply { status, .. } => {
            r.step("server", false, t, format!("no health answer (HTTP {status}): an older editor version, or another program"));
            false
        }
        Got::Down(e) => {
            r.step("server", false, t, format!("no answer: {e}"));
            false
        }
    };
    if token.is_none() {
        return r.end(
            Verdict::NoToken,
            "No access token is stored on this computer: turn MCP server on in the editor's AI settings, which creates it, then copy the client configuration from there.",
            0,
            0,
        );
    }

    let t = Instant::now();
    let init = rpc(
        1,
        "initialize",
        json!({"protocolVersion": PROTOCOL, "capabilities": {}, "clientInfo": {"name": KEY_NAME, "version": "1"}}),
    );
    let (session, editor_version) = match http.post(&init, None, Duration::from_secs(10)) {
        Got::Reply { status: 200, session, body } if body["result"]["serverInfo"]["name"] == "ddc-editor" => {
            let v = body["result"]["serverInfo"]["version"].as_str().unwrap_or("?").to_string();
            let p = body["result"]["protocolVersion"].as_str().unwrap_or("?");
            r.step("handshake", true, t, format!("initialize answered, protocol {p}, editor {v}"));
            (session, v)
        }
        Got::Reply { status: 401, .. } => {
            r.step("handshake", false, t, "the server refused the token (HTTP 401)");
            return r.end(
                Verdict::TokenRejected,
                "The token stored on this computer is not the one the running editor uses: it was renewed, or this is another editor instance or an older version. \
                 Copy the client configuration again from the AI settings; `ddc mcp stdio` as the command of your AI client reads the current token itself and never goes stale.",
                0,
                0,
            );
        }
        Got::Reply { status, .. } => {
            r.step("handshake", false, t, format!("not an MCP answer (HTTP {status})"));
            let next = if ours {
                "The editor's server answered the health check but not the handshake: update the editor and try again.".to_string()
            } else {
                format!("Another program answers on port {port}, not the editor. Choose another port in the editor's AI settings, or close that program.")
            };
            return r.end(if ours { Verdict::Broken } else { Verdict::NotOurs }, next, 0, 0);
        }
        Got::Down(e) => {
            r.step("handshake", false, t, format!("no answer within 10 s: {e}"));
            return r.end(
                Verdict::Broken,
                "The port accepts connections but the handshake got no answer: a proxy setting, a firewall or antivirus on the loopback address, or another program. Try another port in the editor's AI settings.",
                0,
                0,
            );
        }
    };
    let mut notes = String::new();
    if editor_version != env!("CARGO_PKG_VERSION") && editor_version != "?" {
        notes = format!(" (this program is {}; use the same version for both)", env!("CARGO_PKG_VERSION"));
        if let Some(last) = r.steps.last_mut() {
            last.detail += &notes;
        }
    }

    let t = Instant::now();
    let list = rpc(2, "tools/list", json!({}));
    let (tools, bytes) = match http.post(&list, session.as_deref(), Duration::from_secs(20)) {
        Got::Reply { status: 200, body, .. } if body["result"]["tools"].is_array() => {
            let n = body["result"]["tools"].as_array().map_or(0, Vec::len);
            let bytes = body.to_string().len();
            let mut d = format!("{n} tools, {} KB, about {} tokens", bytes.div_ceil(1000), bytes / 4);
            if bytes > LONG_LIST {
                d += "; a long list: the short one is the address /mcp?tools=core";
            }
            r.step("tools", true, t, d);
            (n, bytes)
        }
        Got::Reply { status, .. } => {
            r.step("tools", false, t, format!("the tool list was refused (HTTP {status})"));
            return r.end(Verdict::Broken, "The handshake worked but the tool list did not: update the editor and try again.", 0, 0);
        }
        Got::Down(e) => {
            r.step("tools", false, t, format!("no answer: {e}"));
            return r.end(Verdict::Broken, "The tool list got no answer within 20 s: try again; if it stays, restart the editor.", 0, 0);
        }
    };

    let t = Instant::now();
    let call = rpc(3, "tools/call", json!({"name": "get_context", "arguments": {}}));
    let not_taking = "The server is up, but the editor window does not take calls now: bring it to the front (not minimized), close open dialogs and wait for a running operation, then check again.";
    match http.post(&call, session.as_deref(), wait) {
        Got::Reply { status: 200, body, .. } => {
            let text = body["result"]["content"][0]["text"].as_str().unwrap_or("");
            let refused = body["result"]["isError"].as_bool().unwrap_or(false);
            if refused && ["editor_not_taking_calls", "editor_running_long_operation"].iter().any(|r| text.contains(r)) {
                r.step("editor", false, t, "the editor window did not take the call");
                return r.end(Verdict::EditorNotTaking, not_taking, tools, bytes);
            }
            if refused {
                let why: String = text.chars().take(160).collect();
                r.step("editor", false, t, format!("the call was refused: {why}"));
                return r.end(Verdict::Broken, "The editor answered with a refusal: read the text above; AI settings show the access state.", tools, bytes);
            }
            r.step("editor", true, t, format!("a read call went through the editor window{notes}"));
        }
        Got::Reply { status, .. } => {
            r.step("editor", false, t, format!("HTTP {status}"));
            return r.end(Verdict::Broken, "A tool call was refused by the server: update the editor and try again.", tools, bytes);
        }
        Got::Down(e) => {
            r.step("editor", false, t, format!("no answer within {} s: {e}", wait.as_secs()));
            return r.end(Verdict::EditorNotTaking, not_taking, tools, bytes);
        }
    }
    r.end(
        Verdict::Ready,
        "Add the server to your AI client: in the AI settings copy the client configuration, or give the client the command `ddc mcp stdio`.",
        tools,
        bytes,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_port_says_not_running_with_the_next_step() {
        let free = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let r = run(port, Some(&Secret::new("t".repeat(32))), Duration::from_secs(1));
        assert_eq!(r.verdict, Verdict::NotRunning);
        assert!(!r.steps[0].ok);
        assert!(r.next.contains("AI settings"), "{}", r.next);
        assert!(!r.to_text().contains(&"t".repeat(32)), "the token never shows in a report");
    }
}
