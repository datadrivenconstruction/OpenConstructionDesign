// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The bridge for agents that speak only stdio: one JSON-RPC message per line, forwarded to the
//! running editor. It adds no authority: it needs the same token and passes the same checks.

use super::wire::encode_header_value;
use crate::secret::Secret;
use crate::J;
use serde_json::json;
use std::io::{self, BufRead, Read, Write};
use std::time::Duration;

const MAX_LINE: usize = crate::limits::MCP_LINE.us();
const MAX_REPLY: u64 = crate::limits::MCP_REPLY.n();
const CONNECT_TIMEOUT: Duration = crate::limits::MCP_CONNECT_TIMEOUT.dur();
const KEY_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
/// Outside the range the protocol reserves: errors of this bridge, not of the editor.
const BRIDGE_ERROR: i64 = -31000;

pub struct StdioConfig {
    pub port: u16,
    pub token: Secret,
    /// Ask for the compact tool list: core tools plus find, describe and call.
    pub compact: bool,
    /// Ask for the core profile: ten tools that reach the rest; wins over `compact`.
    pub core: bool,
}

/// The one tool the bridge offers while the editor cannot be reached.
pub const STATUS_TOOL: &str = "connection_status";

/// Offered beside it by a program that can serve a project file itself.
pub const OPEN_TOOL: &str = "open_project_file";

/// A server the program started for a project file, and what to tell the agent about it.
pub struct Opened {
    pub port: u16,
    pub token: Secret,
    pub text: String,
}

/// Gets the arguments of `open_project_file`.
pub type Opener<'a> = dyn FnMut(&J) -> Result<Opened, String> + 'a;

pub(crate) struct Bridge {
    agent: ureq::Agent,
    port: u16,
    url: String,
    token: Option<Secret>,
    bearer: String,
    session: Option<String>,
    version: Option<String>,
    /// The client's `initialize` parameters, kept when the bridge answered it itself because the
    /// editor was down: the editor gets the same handshake when it comes up.
    local_init: Option<J>,
    listed_offline: bool,
    /// `open_project_file` can be answered.
    offer: bool,
    /// Lines for the client that no request asked for.
    pub(crate) notes: Vec<J>,
}

fn bridge_error(id: Option<&J>, message: &str) -> J {
    let mut out = json!({"jsonrpc": "2.0", "error": {"code": BRIDGE_ERROR, "message": message}});
    if let Some(i) = id {
        out["id"] = i.clone();
    }
    out
}

fn read_reply(resp: ureq::Response) -> Option<J> {
    let mut body = Vec::new();
    resp.into_reader()
        .take(MAX_REPLY)
        .read_to_end(&mut body)
        .ok()?;
    serde_json::from_slice(&body).ok()
}

enum Sent {
    /// Status and the parsed body; none for 202 or a body that is not JSON.
    Reply(u16, Option<J>),
    /// Nothing answered: the editor is not running, or not on this port.
    Down,
}

fn bearer_of(token: Option<&Secret>) -> String {
    token.map_or_else(String::new, |t| format!("Bearer {}", t.expose()))
}

impl Bridge {
    pub(crate) fn new(port: u16, token: Option<Secret>, compact: bool, core: bool) -> Self {
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout_connect(CONNECT_TIMEOUT)
            .timeout_read(crate::limits::MCP_READ_TIMEOUT.get_dur())
            .try_proxy_from_env(false)
            .build();
        Bridge {
            agent,
            port,
            url: format!("http://127.0.0.1:{}/mcp{}", port, if core { "?tools=core" } else if compact { "?tools=compact" } else { "" }),
            bearer: bearer_of(token.as_ref()),
            token,
            session: None,
            version: None,
            local_init: None,
            listed_offline: false,
            offer: false,
            notes: vec![],
        }
    }

    fn send(&mut self, msg: &J) -> Sent {
        let method = msg["method"].as_str();
        let mut req = self
            .agent
            .post(&self.url)
            .set("Authorization", &self.bearer)
            .set("Content-Type", "application/json")
            .set("Accept", "application/json, text/event-stream");
        if let Some(version) = msg["params"]["_meta"][KEY_VERSION].as_str() {
            req = req.set("MCP-Protocol-Version", version);
            if let Some(m) = method {
                req = req.set("Mcp-Method", m);
            }
            if method == Some("tools/call") {
                if let Some(name) = msg["params"]["name"].as_str() {
                    req = req.set("Mcp-Name", &encode_header_value(name));
                }
            }
        } else {
            if let Some(v) = &self.version {
                req = req.set("MCP-Protocol-Version", v);
            }
            if let Some(s) = &self.session {
                req = req.set("Mcp-Session-Id", s);
            }
        }
        match req.send_string(&msg.to_string()) {
            Ok(resp) => {
                let session = resp.header("mcp-session-id").map(str::to_string);
                let status = resp.status();
                let reply = if status == 202 { None } else { read_reply(resp) };
                if method == Some("initialize") {
                    self.session = session.or(self.session.take());
                    self.version = reply
                        .as_ref()
                        .and_then(|r| r["result"]["protocolVersion"].as_str())
                        .map(str::to_string);
                }
                Sent::Reply(status, reply)
            }
            Err(ureq::Error::Status(code, resp)) => Sent::Reply(code, read_reply(resp)),
            Err(_) => Sent::Down,
        }
    }

    fn local_result(id: &J, result: J) -> J {
        json!({"jsonrpc": "2.0", "id": id, "result": result})
    }

    /// What the bridge says itself while the editor cannot be reached: the handshake and a list
    /// with one tool that explains, so the client shows a live server with a reason instead of a
    /// failed one.
    fn offline(&mut self, msg: &J, id: Option<&J>, method: Option<&str>) -> Option<J> {
        let id = id?;
        let why = "the editor is not reachable: is the server turned on in its settings?";
        let local = self.local_init.is_some();
        match method {
            Some("initialize") => {
                let asked = msg["params"]["protocolVersion"].as_str().unwrap_or_default();
                let version = if super::LEGACY_VERSIONS.contains(&asked) { asked } else { super::LEGACY_VERSIONS[0] };
                self.local_init = Some(msg["params"].clone());
                Some(Self::local_result(id, json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": true}},
                    "serverInfo": {"name": "ddc-editor-bridge", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": format!("The editor is not reachable now. Call {STATUS_TOOL} to see what is wrong and what to do; the editor's own tools appear here once it runs."),
                })))
            }
            Some("ping") if local => Some(Self::local_result(id, json!({}))),
            Some("tools/list") if local => {
                self.listed_offline = true;
                let mut tools = vec![json!({
                    "name": STATUS_TOOL,
                    "description": "Checks the connection to the OpenConstructionDesign editor and says what is wrong and what to do next. Takes no arguments.",
                    "inputSchema": {"type": "object", "properties": {}},
                })];
                if self.offer {
                    tools.push(json!({
                        "name": OPEN_TOOL,
                        "description": "Works without the editor window: opens or creates a project file at this path and switches to the editor's full tool list (also callable by name at once). An existing file is left as it is and the changes go to a new file beside it, unless overwrite is true.",
                        "inputSchema": {"type": "object", "required": ["path"], "properties": {
                            "path": {"type": "string", "description": "a .ddc project file; a new one is created"},
                            "overwrite": {"type": "boolean", "description": "true: save back into an existing file (a copy of it is kept beside it)"},
                        }},
                    }));
                }
                Some(Self::local_result(id, json!({"tools": tools})))
            }
            Some("tools/call") if local && msg["params"]["name"].as_str() == Some(STATUS_TOOL) => {
                let rep = super::check::run(self.port, self.token.as_ref(), Duration::from_secs(12));
                let mut text = rep.to_text();
                if self.offer {
                    text += &format!("Or call {OPEN_TOOL} with a path such as house.ddc to work without the window.\n");
                }
                let content = json!([{"type": "text", "text": text}]);
                Some(Self::local_result(id, json!({"content": content, "isError": !rep.ok()})))
            }
            _ => Some(bridge_error(Some(id), why)),
        }
    }

    /// The editor came up after the bridge answered the client's handshake itself: it gets the
    /// handshake now, and the client is told that the tool list changed.
    fn catch_up(&mut self) {
        let Some(params) = self.local_init.clone() else { return };
        let init = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": params});
        if !matches!(self.send(&init), Sent::Reply(200, _)) {
            return;
        }
        let ready = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        let _ = self.send(&ready);
        self.local_init = None;
        if std::mem::take(&mut self.listed_offline) {
            self.notes.push(json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}));
        }
    }

    /// The answer to `open_project_file`: from here on the client talks to the server it started.
    fn open(&mut self, id: &J, args: &J, opener: &mut Opener) -> J {
        let (text, failed) = match opener(args) {
            Ok(o) => {
                let query = self.url.find('?').map(|i| self.url[i..].to_string()).unwrap_or_default();
                self.url = format!("http://127.0.0.1:{}/mcp{query}", o.port);
                self.port = o.port;
                self.bearer = bearer_of(Some(&o.token));
                self.token = Some(o.token);
                (self.session, self.version, self.offer) = (None, None, false);
                self.local_init.get_or_insert_with(|| json!({"protocolVersion": super::LEGACY_VERSIONS[0], "capabilities": {}, "clientInfo": {"name": "stdio client"}}));
                self.listed_offline = true;
                self.catch_up();
                (o.text, false)
            }
            Err(e) => (e, true),
        };
        Self::local_result(id, json!({"content": [{"type": "text", "text": text}], "isError": failed}))
    }

    /// The reply line, if the message wants one.
    pub(crate) fn forward(&mut self, msg: &J, reload: Option<&dyn Fn() -> Option<Secret>>) -> Option<J> {
        let id = msg.get("id").filter(|i| !i.is_null());
        let method = msg["method"].as_str();
        if method != Some("initialize") && self.local_init.is_some() {
            self.catch_up();
        }
        let mut sent = self.send(msg);
        if matches!(sent, Sent::Reply(401, _)) {
            // the editor issued a new token since this bridge started: the key store has it
            if let Some(t) = reload.and_then(|f| f()).filter(|t| Some(t) != self.token.as_ref()) {
                self.bearer = bearer_of(Some(&t));
                self.token = Some(t);
                sent = self.send(msg);
            }
        }
        match sent {
            Sent::Down => self.offline(msg, id, method),
            Sent::Reply(status, reply) => {
                if (200..300).contains(&status) {
                    return match (id, reply) {
                        (None, _) => None,
                        (Some(_), Some(r)) => Some(r),
                        (Some(i), None) => Some(bridge_error(Some(i), "the editor sent no answer")),
                    };
                }
                let i = id?;
                match reply {
                    Some(mut r) if r.get("error").is_some() => {
                        // refused at the door, before the request was read: no id of its own
                        if r["id"].is_null() {
                            r["id"] = i.clone();
                        }
                        Some(r)
                    }
                    _ => Some(bridge_error(
                        Some(i),
                        &format!("the editor refused the request: HTTP {status}"),
                    )),
                }
            }
        }
    }
}

/// `None` at the end of input; `Some(None)` for a line over the limit, which is skipped whole.
fn read_line(input: &mut dyn BufRead, max: usize) -> io::Result<Option<Option<Vec<u8>>>> {
    let mut line = Vec::new();
    let mut too_long = false;
    loop {
        let chunk = input.fill_buf()?;
        if chunk.is_empty() {
            if line.is_empty() && !too_long {
                return Ok(None);
            }
            break;
        }
        let end = chunk.iter().position(|b| *b == b'\n');
        let take = end.map_or(chunk.len(), |p| p + 1);
        if line.len() + take > max {
            too_long = true;
            line.clear();
        } else if !too_long {
            line.extend_from_slice(&chunk[..take]);
        }
        input.consume(take);
        if end.is_some() {
            break;
        }
    }
    Ok(Some(if too_long { None } else { Some(line) }))
}

/// Ends when the input ends. Only protocol messages go to the output.
pub fn run(cfg: &StdioConfig, input: &mut dyn BufRead, output: &mut dyn Write) -> io::Result<()> {
    let bridge = Bridge::new(cfg.port, Some(cfg.token.clone()), cfg.compact, cfg.core);
    pump(bridge, None, None, input, output)
}

/// As `run`, but the token comes from `token`: read at the start, and again when the editor
/// refuses it, so a renewed token needs no change in the client's configuration. Without a token
/// yet the bridge still starts and answers the handshake.
pub fn run_following(
    port: u16,
    compact: bool,
    core: bool,
    token: &dyn Fn() -> Option<Secret>,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> io::Result<()> {
    let bridge = Bridge::new(port, token(), compact, core);
    pump(bridge, Some(token), None, input, output)
}

/// `run_following` that also offers `open_project_file` while the editor cannot be reached.
pub fn run_offering(
    port: u16,
    compact: bool,
    core: bool,
    token: &dyn Fn() -> Option<Secret>,
    opener: &mut Opener,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> io::Result<()> {
    let mut bridge = Bridge::new(port, token(), compact, core);
    bridge.offer = true;
    pump(bridge, Some(token), Some(opener), input, output)
}

fn pump(
    mut bridge: Bridge,
    mut reload: Option<&dyn Fn() -> Option<Secret>>,
    mut opener: Option<&mut Opener>,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> io::Result<()> {
    while let Some(line) = read_line(input, MAX_LINE)? {
        let reply = match line {
            None => Some(bridge_error(None, "the message is too large")),
            Some(bytes) => {
                if bytes.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                match serde_json::from_slice::<J>(&bytes) {
                    Ok(msg) if msg.is_object() => {
                        let mut asks = bridge.offer && msg["method"] == "tools/call" && msg["params"]["name"] == OPEN_TOOL;
                        if asks {
                            // the editor may have come up since: then the call is the editor's
                            bridge.catch_up();
                            asks = bridge.local_init.is_some();
                        }
                        match (&mut opener, msg.get("id")) {
                            (Some(open), Some(id)) if asks => {
                                let answer = bridge.open(id, &msg["params"]["arguments"], &mut **open);
                                // the token of a started server replaces the editor's
                                if !bridge.offer {
                                    reload = None;
                                }
                                Some(answer)
                            }
                            _ => bridge.forward(&msg, reload),
                        }
                    }
                    _ => Some(bridge_error(None, "the line is not one JSON-RPC message")),
                }
            }
        };
        // serialized here so that a reply cannot hold a line break
        for r in reply.into_iter().chain(std::mem::take(&mut bridge.notes)) {
            writeln!(output, "{r}")?;
            output.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_lines_are_skipped_whole_and_reading_goes_on() {
        let raw = b"abc\nxxxxxxxxxx\nde";
        let mut input: &[u8] = raw;
        assert_eq!(
            read_line(&mut input, 5).unwrap(),
            Some(Some(b"abc\n".to_vec()))
        );
        assert_eq!(read_line(&mut input, 5).unwrap(), Some(None));
        assert_eq!(
            read_line(&mut input, 5).unwrap(),
            Some(Some(b"de".to_vec()))
        );
        assert_eq!(read_line(&mut input, 5).unwrap(), None);
    }
}
