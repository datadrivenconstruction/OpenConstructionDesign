// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Blocking HTTP transport for streaming chat. A reader thread owns the socket, so a
//! stalled server can never hold up cancellation: the caller polls a channel every 50 ms
//! and on stop simply drops the receiver.

use crate::egress::{is_local_url, EgressGuard};
use crate::profile::{header_is_secret, AuthKind, Profile};
use crate::provider::{Effort, 
    image_base64, image_note, images_of, ChatRequest, Flow, Provider, ProviderError, StreamEvent,
};
use crate::gateway::{parse_model_infos, Balance, ModelInfo};
use crate::secret::Secret;
use crate::sse::{SseEvent, SseParser};
use serde_json::Value as J;
use std::collections::{HashMap, HashSet};
use std::io::{self, Read};
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

const POLL: Duration = Duration::from_millis(50);
const CONNECT_TIMEOUT: Duration = crate::limits::HTTP_CONNECT_TIMEOUT.dur();
const WRITE_TIMEOUT: Duration = crate::limits::HTTP_WRITE_TIMEOUT.dur();
const LIST_MODELS_TIMEOUT: Duration = crate::limits::LIST_MODELS_TIMEOUT.dur();
const MAX_ERROR_BODY: u64 = crate::limits::ERROR_BODY.n();
const MAX_ERROR_CHARS: usize = crate::limits::ERROR_CHARS.us();
const MAX_MODELS_BODY: u64 = crate::limits::MODELS_BODY.n();

/// One wire format. A new protocol is one new file implementing this.
pub(crate) trait Wire: Send + Sync {
    fn path(&self) -> &'static str;
    fn encode(&self, req: &ChatRequest<'_>) -> J;
    fn decoder(&self) -> Box<dyn StreamDecoder>;
}

/// `on_sse` returns true when the stream is logically complete.
pub(crate) trait StreamDecoder: Send {
    fn on_sse(&mut self, ev: &SseEvent, out: &mut Vec<StreamEvent>) -> Result<bool, ProviderError>;
    fn finish(&mut self, out: &mut Vec<StreamEvent>) -> Result<(), ProviderError>;
}

/// Errors reported inside an otherwise successful stream or a 4xx body carry only text.
pub(crate) fn classify_error_text(text: &str) -> Option<ProviderError> {
    if let Some(e) = crate::gateway::funds_error(0, text) {
        return Some(e);
    }
    let t = text.to_ascii_lowercase();
    if t.contains("rate_limit") || t.contains("rate limit") || t.contains("overloaded") {
        return Some(ProviderError::RateLimited {
            retry_after_s: None,
        });
    }
    if t.contains("context_length")
        || t.contains("context length")
        || t.contains("maximum context")
        || t.contains("prompt is too long")
    {
        return Some(ProviderError::ContextTooLong);
    }
    if t.contains("tool")
        && (t.contains("not support") || t.contains("unsupported") || t.contains("not available"))
    {
        return Some(ProviderError::NoTools);
    }
    None
}

/// An error object from inside a stream. The text may hold the key: `HttpCfg::clean`
/// scrubs and shortens it on the way out, in that order so a cut cannot split the key.
pub(crate) fn stream_error(err: &J) -> ProviderError {
    let text = match err.get("message").and_then(J::as_str) {
        Some(m) => format!("{} {m}", err.get("type").and_then(J::as_str).unwrap_or("")),
        None => err.to_string(),
    };
    classify_error_text(&text).unwrap_or_else(|| ProviderError::Protocol(text.trim().to_string()))
}

fn cap_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

struct HttpCfg {
    agent: ureq::Agent,
    base: String,
    auth: AuthKind,
    key: Option<Secret>,
    headers: Vec<(String, String)>,
    header_secrets: Vec<String>,
    sends_secret: bool,
    guard: EgressGuard,
}

impl HttpCfg {
    fn authed(&self, mut r: ureq::Request) -> ureq::Request {
        for (k, v) in &self.headers {
            r = r.set(k, v);
        }
        if let Some(key) = &self.key {
            match &self.auth {
                AuthKind::None => {}
                AuthKind::Bearer => r = r.set("Authorization", &format!("Bearer {}", key.expose())),
                AuthKind::Header { name } => r = r.set(name, key.expose()),
                AuthKind::Query { name } => r = r.query(name, key.expose()),
            }
        }
        r
    }

    /// A server may echo the key back in an error body.
    fn scrub(&self, s: &str) -> String {
        let mut out = s.to_string();
        if let Some(k) = self.key.as_ref().filter(|k| !k.expose().is_empty()) {
            out = out.replace(k.expose(), "***");
        }
        for v in self.header_secrets.iter().filter(|v| !v.is_empty()) {
            out = out.replace(v.as_str(), "***");
        }
        // a transport error names the address, where a query key is percent-encoded
        if let AuthKind::Query { name } = &self.auth {
            out = crate::secret::redact_query_param(&out, name);
        }
        crate::secret::redact_url_secrets(&out)
    }

    /// The last stop for every error leaving this provider.
    fn clean(&self, e: ProviderError) -> ProviderError {
        let tidy = |s: String| cap_chars(&self.scrub(&s), MAX_ERROR_CHARS);
        match e {
            ProviderError::Network(s) => ProviderError::Network(tidy(s)),
            ProviderError::Protocol(s) => ProviderError::Protocol(tidy(s)),
            ProviderError::Blocked(s) => ProviderError::Blocked(tidy(s)),
            ProviderError::KeyLimit(s) => ProviderError::KeyLimit(tidy(s)),
            ProviderError::NoCredit(s) => ProviderError::NoCredit(tidy(s)),
            ProviderError::Http { status, body } => ProviderError::Http {
                status,
                body: tidy(body),
            },
            other => other,
        }
    }

    fn status_error(&self, code: u16, resp: ureq::Response) -> ProviderError {
        let retry_after_s = resp
            .header("retry-after")
            .and_then(|h| h.trim().parse::<u32>().ok());
        let mut raw = Vec::new();
        let _ = resp
            .into_reader()
            .take(MAX_ERROR_BODY)
            .read_to_end(&mut raw);
        let body = self.scrub(&String::from_utf8_lossy(&raw));
        // money first: a spent key comes as 403 and an empty account as 402 or 429
        if let Some(e) = crate::gateway::funds_error(code, &body) {
            return e;
        }
        match code {
            401 | 403 => ProviderError::Auth,
            // Busy servers, like `overloaded` inside a stream: worth waiting and repeating.
            429 | 503 | 529 => ProviderError::RateLimited { retry_after_s },
            400..=499 => match classify_error_text(&body) {
                Some(e @ (ProviderError::ContextTooLong | ProviderError::NoTools)) => e,
                _ => ProviderError::Http {
                    status: code,
                    body: cap_chars(&body, MAX_ERROR_CHARS),
                },
            },
            _ => ProviderError::Http {
                status: code,
                body: cap_chars(&body, MAX_ERROR_CHARS),
            },
        }
    }

    fn call_error(&self, e: ureq::Error) -> ProviderError {
        match e {
            ureq::Error::Status(code, resp) => self.status_error(code, resp),
            other => ProviderError::Network(self.scrub(&other.to_string())),
        }
    }
}

pub(crate) struct HttpProvider {
    cfg: Arc<HttpCfg>,
    wire: Box<dyn Wire>,
    no_effort: NoEffort,
}

/// Models of one connection that refused the thinking setting.
type NoEffort = Arc<Mutex<HashSet<String>>>;

/// Kept for the run of the program: a provider is built anew for each conversation.
fn no_effort_of(profile: &str, base: &str) -> NoEffort {
    static ALL: OnceLock<Mutex<HashMap<(String, String), NoEffort>>> = OnceLock::new();
    let all = ALL.get_or_init(Default::default);
    match all.lock() {
        Ok(mut m) => m.entry((profile.to_string(), base.to_string())).or_default().clone(),
        Err(_) => NoEffort::default(),
    }
}

fn names_effort(body: &str) -> bool {
    let b = body.to_ascii_lowercase();
    ["effort", "reasoning", "output_config", "thinking"].iter().any(|w| b.contains(w))
}

impl HttpProvider {
    pub fn new(
        p: &Profile,
        key: Option<Secret>,
        guard: EgressGuard,
        wire: Box<dyn Wire>,
    ) -> Result<Self, ProviderError> {
        let base = p.base_url.trim_end_matches('/').to_string();
        let header_secrets: Vec<String> = p
            .extra_headers
            .iter()
            .filter(|(k, v)| header_is_secret(k, v))
            .map(|(_, v)| v.clone())
            .collect();
        // a key still in the address (the store refused it on load) is a secret on the wire too
        let sends_secret = (key.is_some() && p.auth != AuthKind::None)
            || !header_secrets.is_empty()
            || crate::profile::split_url_secret(&base).is_some();
        let agent = build_agent(is_local_url(&base), sends_secret)?;
        let no_effort = no_effort_of(&p.id, &base);
        let cfg = HttpCfg {
            agent,
            base,
            auth: p.auth.clone(),
            key,
            headers: p.extra_headers.clone(),
            header_secrets,
            sends_secret,
            guard,
        };
        Ok(HttpProvider {
            cfg: Arc::new(cfg),
            wire,
            no_effort,
        })
    }

    /// The text of the "what was sent" window: the body from the wire, except that image
    /// data becomes a size note and the key is gone.
    fn sent_text(&self, req: &ChatRequest<'_>, mut doc: J) -> String {
        let images = images_of(req.messages);
        if !images.is_empty() {
            let notes: HashMap<String, String> = images
                .iter()
                .map(|i| (image_base64(i), image_note(i)))
                .collect();
            redact_images(&mut doc, &notes);
        }
        self.cfg
            .scrub(&serde_json::to_string(&doc).unwrap_or_default())
    }

    fn stream_inner(
        &self,
        req: &ChatRequest<'_>,
        sink: &mut dyn FnMut(StreamEvent) -> Flow,
    ) -> Result<(), ProviderError> {
        let url = format!("{}/{}", self.cfg.base, self.wire.path());
        self.cfg.guard.check_send(&url, self.cfg.sends_secret)?;
        let doc = self.wire.encode(req);
        let body =
            serde_json::to_string(&doc).map_err(|e| ProviderError::Protocol(e.to_string()))?;
        let mut sent = Some(self.sent_text(req, doc));
        let (tx, rx) = mpsc::sync_channel::<Chunk>(64);
        let cfg = self.cfg.clone();
        thread::Builder::new()
            .name("ai-http".to_string())
            .spawn(move || read_stream(&cfg, &url, &body, &tx))
            .map_err(|e| ProviderError::Network(e.to_string()))?;

        let mut parser = SseParser::new();
        let mut decoder = self.wire.decoder();
        let mut out = Vec::new();
        loop {
            match rx.recv_timeout(POLL) {
                Ok(Chunk::Started) => {
                    if let Some(text) = sent.take() {
                        out.push(StreamEvent::Sent(text));
                        deliver(&mut out, sink)?;
                    }
                }
                Ok(Chunk::Bytes(bytes)) => {
                    for ev in parser.feed(&bytes) {
                        let done = decoder.on_sse(&ev, &mut out)?;
                        deliver(&mut out, sink)?;
                        if done {
                            return Ok(());
                        }
                    }
                    if parser.overflowed() {
                        return Err(ProviderError::Protocol(
                            "stream event is too large".to_string(),
                        ));
                    }
                    // A server sending only comments must not starve cancellation either.
                    heartbeat(sink)?;
                }
                Ok(Chunk::End) => {
                    for ev in parser.finish() {
                        let done = decoder
                            .on_sse(&ev, &mut out)
                            .map_err(|e| cut_short(&ev, e))?;
                        deliver(&mut out, sink)?;
                        if done {
                            return Ok(());
                        }
                    }
                    decoder.finish(&mut out)?;
                    return deliver(&mut out, sink);
                }
                Ok(Chunk::Fail(e)) => return Err(e),
                Err(RecvTimeoutError::Timeout) => heartbeat(sink)?,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(ProviderError::Network(
                        "connection reader stopped".to_string(),
                    ))
                }
            }
        }
    }

    fn list_models_inner(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        self.get_json("models").map(|doc| parse_model_infos(&doc))
    }

    /// Each part on its own: a server without one of the two paths still reports the other.
    fn balance_inner(&self) -> Option<Balance> {
        let ask = |path: &str, read: fn(&J) -> Option<f64>| self.get_json(path).ok().and_then(|d| read(&d));
        let b = Balance {
            account: ask(crate::gateway::CREDITS_PATH, crate::gateway::parse_credits),
            key: ask(crate::gateway::KEY_PATH, crate::gateway::parse_key_left),
        };
        (!b.is_empty()).then_some(b)
    }

    fn get_json(&self, path: &str) -> Result<J, ProviderError> {
        let url = format!("{}/{path}", self.cfg.base);
        self.cfg.guard.check_send(&url, self.cfg.sends_secret)?;
        // No cancel path here, so the whole call gets one short deadline.
        let req = self
            .cfg
            .authed(self.cfg.agent.get(&url))
            .timeout(LIST_MODELS_TIMEOUT);
        let resp = req.call().map_err(|e| self.cfg.call_error(e))?;
        let status = resp.status();
        if !(200..300).contains(&status) {
            return Err(self.cfg.status_error(status, resp));
        }
        let mut raw = Vec::new();
        resp.into_reader()
            .take(MAX_MODELS_BODY)
            .read_to_end(&mut raw)
            .map_err(|e| ProviderError::Network(e.to_string()))?;
        let doc: J = serde_json::from_slice(&raw)
            .map_err(|e| ProviderError::Protocol(format!("{path}: {e}")))?;
        Ok(doc)
    }
}

fn redact_images(v: &mut J, notes: &HashMap<String, String>) {
    match v {
        J::String(s) => {
            let data = s.rsplit_once(";base64,").map_or(s.as_str(), |(_, d)| d);
            let head = s.len() - data.len();
            if let Some(note) = notes.get(data) {
                s.truncate(head);
                s.push_str(note);
            }
        }
        J::Array(items) => items.iter_mut().for_each(|x| redact_images(x, notes)),
        J::Object(fields) => fields.values_mut().for_each(|x| redact_images(x, notes)),
        _ => {}
    }
}

/// A connection cut inside the last line reads as a broken chunk, but it is a network
/// failure, and early ones are retried.
fn cut_short(ev: &SseEvent, e: ProviderError) -> ProviderError {
    match e {
        ProviderError::Protocol(_) if serde_json::from_str::<J>(ev.data.trim()).is_err() => {
            ProviderError::Network("stream ended early".to_string())
        }
        other => other,
    }
}

/// TLS and roots come from the OS (corporate networks). A local address never goes
/// through a proxy: that would send local traffic off the machine. `https_only` repeats
/// the guard's rule for keys, so one forgotten check cannot leak one.
#[cfg(target_arch = "wasm32")]
fn build_agent(_local: bool, _sends_secret: bool) -> Result<ureq::Agent, ProviderError> {
    // the browser build has no sockets: AI calls go through the host (ERP AI profile)
    Err(ProviderError::Network("AI providers are reached through the ERP in the browser".into()))
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn build_agent(local: bool, sends_secret: bool) -> Result<ureq::Agent, ProviderError> {
    let tls =
        native_tls::TlsConnector::new().map_err(|e| ProviderError::Network(format!("tls: {e}")))?;
    let builder = ureq::AgentBuilder::new()
        .tls_connector(Arc::new(tls))
        .redirects(0)
        .timeout_connect(CONNECT_TIMEOUT)
        .timeout_read(if local {
            crate::limits::HTTP_READ_TIMEOUT_LOCAL.get_dur()
        } else {
            crate::limits::HTTP_READ_TIMEOUT.get_dur()
        })
        .timeout_write(WRITE_TIMEOUT)
        .try_proxy_from_env(!local)
        .https_only(sends_secret && !local);
    Ok(if local {
        builder.resolver(loopback_only).build()
    } else {
        builder.build()
    })
}

/// `localhost` passes as local by name, and the OS decides what it means: a hosts file
/// or a resolver must not be able to turn it into an outside address.
fn loopback_only(netloc: &str) -> io::Result<Vec<SocketAddr>> {
    let addrs: Vec<SocketAddr> = netloc
        .to_socket_addrs()?
        .filter(|a| a.ip().is_loopback())
        .collect();
    if addrs.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::AddrNotAvailable,
            "local address is not on this machine",
        ));
    }
    Ok(addrs)
}

enum Chunk {
    /// The connection is up and the body is about to leave.
    Started,
    Bytes(Vec<u8>),
    End,
    Fail(ProviderError),
}

/// The HTTP client reads this only after connecting and writing the headers, which is
/// what makes `Chunk::Started` true. If the caller has cancelled by then, the body stays.
struct BodyReader<'a> {
    data: &'a [u8],
    tx: &'a SyncSender<Chunk>,
    started: bool,
}

impl Read for BodyReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if !self.started {
            self.started = true;
            if self.tx.send(Chunk::Started).is_err() {
                return Err(io::Error::other("cancelled"));
            }
        }
        self.data.read(buf)
    }
}

fn read_stream(cfg: &HttpCfg, url: &str, body: &str, tx: &SyncSender<Chunk>) {
    // An explicit length keeps the body identical to `send_string`: not chunked.
    let req = cfg
        .authed(cfg.agent.post(url))
        .set("Content-Type", "application/json")
        .set("Accept", "text/event-stream")
        .set("Content-Length", &body.len().to_string());
    let resp = match req.send(BodyReader {
        data: body.as_bytes(),
        tx,
        started: false,
    }) {
        Ok(r) => r,
        Err(e) => {
            let _ = tx.send(Chunk::Fail(cfg.call_error(e)));
            return;
        }
    };
    // Redirects are off, so a 3xx arrives here as a plain response.
    let status = resp.status();
    if !(200..300).contains(&status) {
        let _ = tx.send(Chunk::Fail(cfg.status_error(status, resp)));
        return;
    }
    let mut reader = resp.into_reader();
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => {
                let _ = tx.send(Chunk::End);
                return;
            }
            Ok(n) => {
                if tx.send(Chunk::Bytes(buf[..n].to_vec())).is_err() {
                    return;
                }
            }
            Err(e) => {
                let _ = tx.send(Chunk::Fail(ProviderError::Network(
                    cfg.scrub(&e.to_string()),
                )));
                return;
            }
        }
    }
}

fn deliver(
    out: &mut Vec<StreamEvent>,
    sink: &mut dyn FnMut(StreamEvent) -> Flow,
) -> Result<(), ProviderError> {
    for e in out.drain(..) {
        if sink(e) == Flow::Stop {
            return Err(ProviderError::Cancelled);
        }
    }
    Ok(())
}

fn heartbeat(sink: &mut dyn FnMut(StreamEvent) -> Flow) -> Result<(), ProviderError> {
    match sink(StreamEvent::TextDelta(String::new())) {
        Flow::Continue => Ok(()),
        Flow::Stop => Err(ProviderError::Cancelled),
    }
}

impl Provider for HttpProvider {
    fn stream(
        &self,
        req: &ChatRequest<'_>,
        sink: &mut dyn FnMut(StreamEvent) -> Flow,
    ) -> Result<(), ProviderError> {
        let plain = ChatRequest { effort: Effort::Auto, ..*req };
        let asks = !req.effort.is_auto();
        let known = asks && self.no_effort.lock().is_ok_and(|s| s.contains(req.model));
        let first = if known { &plain } else { req };
        let res = match self.stream_inner(first, sink) {
            Err(ProviderError::Http { status: 400, body }) if asks && !known && names_effort(&body) => {
                // this model does not take the setting: ask again without it, and remember
                if let Ok(mut s) = self.no_effort.lock() {
                    s.insert(req.model.to_string());
                }
                self.stream_inner(&plain, sink)
            }
            r => r,
        };
        res.map_err(|e| self.cfg.clean(e))
    }

    fn list_models(&self) -> Result<Vec<String>, ProviderError> {
        self.list_model_infos()
            .map(|l| l.into_iter().map(|m| m.id).collect())
    }

    fn list_model_infos(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        self.list_models_inner().map_err(|e| self.cfg.clean(e))
    }

    /// Informational only: a refused or unknown path is "not reported", never a failure.
    fn balance(&self) -> Result<Option<Balance>, ProviderError> {
        let base = format!("{}/", self.cfg.base);
        self.cfg.guard.check_send(&base, self.cfg.sends_secret)?;
        Ok(self.balance_inner())
    }
}

/// Servers list models as `data[].id` or `models[].{name,id}`.
#[cfg(test)]
fn parse_models(doc: &J) -> Vec<String> {
    parse_model_infos(doc).into_iter().map(|m| m.id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake;
    use crate::profile::{build_provider, Protocol};
    use crate::provider::{FinishReason, ImageData, Message, Part, Role, ToolSchema, Usage};
    use std::io::Write;
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use web_time::Instant;

    const KEY: &str = "sk-test-123";

    struct Server {
        base: String,
        hits: Arc<AtomicUsize>,
        seen: Arc<Mutex<Vec<String>>>,
    }

    fn read_request(s: &mut TcpStream) -> String {
        let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
        let mut data = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let head_end = data.windows(4).position(|w| w == b"\r\n\r\n");
            if let Some(end) = head_end {
                let head = String::from_utf8_lossy(&data[..end]).to_ascii_lowercase();
                let len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if data.len() >= end + 4 + len {
                    break;
                }
            }
            match s.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => data.extend_from_slice(&buf[..n]),
            }
        }
        String::from_utf8_lossy(&data).into_owned()
    }

    fn serve(response: Vec<u8>, stall_ms: u64) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (h, sn) = (hits.clone(), seen.clone());
        thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut s) = conn else { return };
                h.fetch_add(1, Ordering::SeqCst);
                let req = read_request(&mut s);
                sn.lock().unwrap().push(req);
                let _ = s.write_all(&response);
                let _ = s.flush();
                if stall_ms > 0 {
                    thread::sleep(Duration::from_millis(stall_ms));
                }
            }
        });
        Server {
            base: format!("http://127.0.0.1:{port}/v1"),
            hits,
            seen,
        }
    }

    fn response(status: &str, extra: &str, body: &[u8]) -> Vec<u8> {
        let head = format!("HTTP/1.1 {status}\r\nContent-Type: text/event-stream\r\n{extra}Connection: close\r\nContent-Length: {}\r\n\r\n", body.len());
        let mut out = head.into_bytes();
        out.extend_from_slice(body);
        out
    }

    fn provider(base: &str, protocol: Protocol) -> Arc<dyn Provider> {
        let mut p = fake::profile();
        p.base_url = base.to_string();
        p.protocol = protocol;
        p.auth = AuthKind::Bearer;
        build_provider(&p, Some(Secret::new(KEY)), EgressGuard::default()).unwrap()
    }

    fn run(p: &dyn Provider) -> (Result<(), ProviderError>, Vec<StreamEvent>) {
        let msgs = vec![Message::text(Role::User, "hi")];
        let tools: Vec<ToolSchema> = Vec::new();
        let req = ChatRequest {
            model: "m",
            messages: &msgs,
            tools: &tools,
            max_output_tokens: 100,
            temperature: None,
            effort: Default::default(),
        };
        let mut events = Vec::new();
        let r = p.stream(&req, &mut |e| {
            if e != StreamEvent::TextDelta(String::new()) && !matches!(e, StreamEvent::Sent(_)) {
                events.push(e);
            }
            Flow::Continue
        });
        (r, events)
    }

    fn run_sent(
        p: &dyn Provider,
        msgs: &[Message],
        tools: &[ToolSchema],
    ) -> (Result<(), ProviderError>, Vec<String>) {
        let req = ChatRequest {
            model: "m",
            messages: msgs,
            tools,
            max_output_tokens: 100,
            temperature: None,
            effort: Default::default(),
        };
        let mut sent = Vec::new();
        let r = p.stream(&req, &mut |e| {
            if let StreamEvent::Sent(s) = e {
                sent.push(s);
            }
            Flow::Continue
        });
        (r, sent)
    }

    fn wire_body(srv: &Server) -> String {
        let seen = srv.seen.lock().unwrap();
        seen[0].split_once("\r\n\r\n").unwrap().1.to_string()
    }

    fn one_tool() -> Vec<ToolSchema> {
        vec![ToolSchema {
            name: "find_x".to_string(),
            description: "finds x".to_string(),
            input_schema: serde_json::json!({ "type": "object" }),
        }]
    }

    /// Answers the first request with `first`, the later ones with `then`.
    fn serve_two(first: Vec<u8>, then: Vec<u8>) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (h, sn) = (hits.clone(), seen.clone());
        thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut s) = conn else { return };
                let n = h.fetch_add(1, Ordering::SeqCst);
                let req = read_request(&mut s);
                sn.lock().unwrap().push(req);
                let _ = s.write_all(if n == 0 { &first } else { &then });
                let _ = s.flush();
            }
        });
        Server { base: format!("http://127.0.0.1:{port}/v1"), hits, seen }
    }

    fn run_effort(p: &dyn Provider, effort: Effort) -> Result<(), ProviderError> {
        let msgs = vec![Message::text(Role::User, "hi")];
        let req = ChatRequest { model: "m", messages: &msgs, tools: &[], max_output_tokens: 100, temperature: None, effort };
        p.stream(&req, &mut |_| Flow::Continue)
    }

    fn body(srv: &Server, i: usize) -> J {
        let seen = srv.seen.lock().unwrap();
        serde_json::from_str(seen[i].split_once("\r\n\r\n").unwrap().1).unwrap()
    }

    const EFFORT_CASES: [(Protocol, &[u8], &str); 2] = [
        (Protocol::ChatCompletions, include_bytes!("../tests/data/chat_text.sse"), "/reasoning_effort"),
        (Protocol::ContentBlocks, include_bytes!("../tests/data/blocks_text.sse"), "/output_config/effort"),
    ];

    #[test]
    fn effort_goes_out_in_each_protocol_and_auto_sends_nothing() {
        for (protocol, stream, at) in EFFORT_CASES {
            for e in Effort::ALL {
                let srv = serve(response("200 OK", "", stream), 0);
                let p = provider(&srv.base, protocol);
                assert_eq!(run_effort(p.as_ref(), e), Ok(()));
                assert_eq!(body(&srv, 0).pointer(at).and_then(J::as_str), e.wire());
                if e.is_auto() {
                    let b = body(&srv, 0);
                    assert!(["reasoning", "reasoning_effort", "output_config"].iter().all(|k| b.get(*k).is_none()), "{b}");
                }
            }
        }
    }

    #[test]
    fn a_refused_effort_is_dropped_once_and_remembered() {
        for (protocol, stream, at) in EFFORT_CASES {
            let msg = format!("{{\"error\":{{\"message\":\"Unknown field {}\"}}}}", at.trim_start_matches('/'));
            let srv = serve_two(response("400 Bad Request", "", msg.as_bytes()), response("200 OK", "", stream));
            assert_eq!(run_effort(provider(&srv.base, protocol).as_ref(), Effort::High), Ok(()));
            assert!(body(&srv, 0).pointer(at).is_some() && body(&srv, 1).pointer(at).is_none());
            // a new provider of the same connection does not ask again
            assert_eq!(run_effort(provider(&srv.base, protocol).as_ref(), Effort::Low), Ok(()));
            assert_eq!(srv.hits.load(Ordering::SeqCst), 3);
            assert!(body(&srv, 2).pointer(at).is_none());
        }
    }

    #[test]
    fn another_400_is_not_repeated() {
        let srv = serve(response("400 Bad Request", "", b"bad messages"), 0);
        let p = provider(&srv.base, Protocol::ChatCompletions);
        assert!(run_effort(p.as_ref(), Effort::High).is_err());
        assert_eq!(srv.hits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn sent_is_the_wire_body_verbatim() {
        let srv = serve(
            response("200 OK", "", include_bytes!("../tests/data/chat_text.sse")),
            0,
        );
        let p = provider(&srv.base, Protocol::ChatCompletions);
        let (r, sent) = run_sent(p.as_ref(), &[Message::text(Role::User, "hi")], &one_tool());
        assert_eq!(r, Ok(()));
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0], wire_body(&srv));
        assert!(
            sent[0].contains("finds x") && sent[0].contains("\"stream\":true"),
            "{}",
            sent[0]
        );
    }

    #[test]
    fn sent_never_shows_the_key() {
        let srv = serve(
            response("200 OK", "", include_bytes!("../tests/data/chat_text.sse")),
            0,
        );
        let p = provider(&srv.base, Protocol::ChatCompletions);
        let (_, sent) = run_sent(
            p.as_ref(),
            &[Message::text(Role::User, format!("my key is {KEY}"))],
            &[],
        );
        assert!(!sent[0].contains(KEY), "{}", sent[0]);
        assert!(sent[0].contains("my key is ***"), "{}", sent[0]);
        assert!(wire_body(&srv).contains(KEY));
    }

    #[test]
    fn sent_shows_images_as_a_note_in_both_protocols() {
        let png = ImageData {
            mime: "image/png",
            bytes: Arc::new(vec![1, 2, 3]),
            width: 4,
            height: 5,
        };
        let msgs = vec![Message {
            role: Role::User,
            parts: vec![Part::Text("hi".to_string()), Part::Image(png)],
        }];
        let cases: [(Protocol, &[u8]); 2] = [
            (
                Protocol::ChatCompletions,
                include_bytes!("../tests/data/chat_text.sse"),
            ),
            (
                Protocol::ContentBlocks,
                include_bytes!("../tests/data/blocks_text.sse"),
            ),
        ];
        for (protocol, stream) in cases {
            let srv = serve(response("200 OK", "", stream), 0);
            let p = provider(&srv.base, protocol);
            let (r, sent) = run_sent(p.as_ref(), &msgs, &[]);
            assert_eq!(r, Ok(()));
            assert!(wire_body(&srv).contains("AQID"));
            assert!(!sent[0].contains("AQID"), "{}", sent[0]);
            assert!(sent[0].contains("[image 4x5, 3 bytes]"), "{}", sent[0]);
        }
    }

    #[test]
    fn json_in_text_sent_shows_what_really_went_out() {
        let srv = serve(
            response("200 OK", "", include_bytes!("../tests/data/chat_text.sse")),
            0,
        );
        let mut pf = fake::profile();
        pf.base_url = srv.base.clone();
        pf.tool_calling = crate::profile::ToolCalling::JsonInText;
        let p = build_provider(&pf, None, EgressGuard::default()).unwrap();
        let (r, sent) = run_sent(p.as_ref(), &[Message::text(Role::User, "hi")], &one_tool());
        assert_eq!(r, Ok(()));
        assert_eq!(sent[0], wire_body(&srv));
        assert!(sent[0].contains("find_x: finds x"), "{}", sent[0]);
        assert!(!sent[0].contains("\"tools\""), "{}", sent[0]);
    }

    #[test]
    fn nothing_counts_as_sent_when_nothing_left() {
        let mut pf = fake::profile();
        pf.base_url = "https://api.example.invalid/v1".to_string();
        let guard = EgressGuard {
            local_only: true,
            consented_host: None,
        };
        let p = build_provider(&pf, None, guard).unwrap();
        let (r, sent) = run_sent(p.as_ref(), &[Message::text(Role::User, "hi")], &[]);
        assert!(matches!(r, Err(ProviderError::Blocked(_))));
        assert!(sent.is_empty());

        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let p = provider(
            &format!("http://127.0.0.1:{port}/v1"),
            Protocol::ChatCompletions,
        );
        let (r, sent) = run_sent(p.as_ref(), &[Message::text(Role::User, "hi")], &[]);
        assert!(matches!(r, Err(ProviderError::Network(_))), "{r:?}");
        assert!(sent.is_empty());
    }

    /// A transport error names the address: a query key of any name is masked, also when
    /// percent-encoded (it no longer matches the raw key).
    #[test]
    fn a_query_key_in_an_error_address_is_masked() {
        let cfg = HttpCfg {
            agent: ureq::AgentBuilder::new().build(),
            base: "https://h.test/v1".into(),
            auth: AuthKind::Query { name: "x-pass".into() },
            key: Some(Secret::new("fake/SECRET+r107=")),
            headers: vec![],
            header_secrets: vec![],
            sends_secret: true,
            guard: EgressGuard::default(),
        };
        let e = "https://h.test/v1/models?x-pass=fake%2FSECRET%2Br107%3D&v=2: dns failed";
        let out = cfg.scrub(e);
        assert_eq!(out, "https://h.test/v1/models?x-pass=***&v=2: dns failed");
        let u = cfg.scrub("https://me:fake-SECRET-r107u@h.test/v1: refused");
        assert!(!u.contains("SECRET"), "{u}");
    }

    /// A key lifted from `?api_key=` of a bearer profile goes back as that parameter only.
    #[test]
    fn a_lifted_query_key_is_not_sent_as_bearer() {
        let mut p = crate::fake::profile();
        p.auth = AuthKind::Bearer;
        p.base_url = "https://h.test/v1?api_key=fake-SECRET-r107c".into();
        let key = crate::profile::lift_url_secret(&mut p);
        let cfg = HttpCfg {
            agent: ureq::AgentBuilder::new().build(),
            base: p.base_url.clone(),
            auth: p.auth.clone(),
            key,
            headers: vec![],
            header_secrets: vec![],
            sends_secret: true,
            guard: EgressGuard::default(),
        };
        let r = cfg.authed(cfg.agent.get(&format!("{}/models", cfg.base)));
        assert!(r.header("Authorization").is_none());
        for n in r.header_names() {
            assert!(!r.header(&n).unwrap_or("").contains("SECRET"), "{n}");
        }
        let u = r.request_url().unwrap();
        assert_eq!(u.query_pairs(), vec![("api_key", "fake-SECRET-r107c")]);
        let e = cfg.scrub(&format!("{}: refused", r.url()));
        assert!(!e.contains("SECRET"), "{e}");
    }

    /// A key held in the address (the store refused it) never goes out over plain http.
    #[test]
    fn a_key_left_in_the_address_counts_as_a_secret() {
        let mut p = crate::fake::profile();
        p.auth = AuthKind::Bearer;
        p.base_url = "http://h.test/v1?key=fake-SECRET-r111".into();
        let w = Box::new(crate::proto_chat::ChatWire::default());
        let h = HttpProvider::new(&p, None, EgressGuard::default(), w).unwrap();
        assert!(h.cfg.sends_secret);
        p.base_url = "http://h.test/v1".into();
        let w = Box::new(crate::proto_chat::ChatWire::default());
        let h = HttpProvider::new(&p, None, EgressGuard::default(), w).unwrap();
        assert!(!h.cfg.sends_secret, "no key, no secret");
    }

    #[test]
    fn body_reader_announces_once_and_stops_when_cancelled() {
        let (tx, rx) = mpsc::sync_channel::<Chunk>(4);
        let mut buf = [0u8; 8];
        let mut body = BodyReader {
            data: b"abc",
            tx: &tx,
            started: false,
        };
        assert_eq!(body.read(&mut buf).unwrap(), 3);
        assert!(matches!(rx.try_recv(), Ok(Chunk::Started)));
        assert_eq!(body.read(&mut buf).unwrap(), 0);
        assert!(rx.try_recv().is_err());
        drop(rx);
        let mut body = BodyReader {
            data: b"abc",
            tx: &tx,
            started: false,
        };
        assert!(body.read(&mut buf).is_err());
    }

    #[test]
    fn key_is_scrubbed_from_errors_inside_a_stream() {
        let chat = format!("data: {{\"error\":{{\"message\":\"invalid key {KEY}\"}}}}\n\n");
        let blocks = format!(
            "data: {{\"type\":\"error\",\"error\":{{\"message\":\"invalid key {KEY}\"}}}}\n\n"
        );
        for (protocol, body) in [
            (Protocol::ChatCompletions, chat),
            (Protocol::ContentBlocks, blocks),
        ] {
            let srv = serve(response("200 OK", "", body.as_bytes()), 0);
            let p = provider(&srv.base, protocol);
            let (r, _) = run(p.as_ref());
            assert!(matches!(r, Err(ProviderError::Protocol(_))), "{r:?}");
            let shown = format!("{r:?}");
            assert!(
                !shown.contains(KEY) && shown.contains("invalid key ***"),
                "{shown}"
            );
        }
    }

    #[test]
    fn shortening_a_stream_error_cannot_expose_part_of_the_key() {
        let pad = "x".repeat(MAX_ERROR_CHARS - 5);
        let body = format!("data: {{\"error\":{{\"message\":\"{pad}{KEY}\"}}}}\n\n");
        let srv = serve(response("200 OK", "", body.as_bytes()), 0);
        let p = provider(&srv.base, Protocol::ChatCompletions);
        let shown = format!("{:?}", run(p.as_ref()).0);
        assert!(!shown.contains("sk-"), "{shown}");
    }

    #[test]
    fn secret_headers_are_scrubbed_like_the_key() {
        let srv = serve(
            response("500 Internal Server Error", "", b"bad hdr-secret given"),
            0,
        );
        let mut pf = fake::profile();
        pf.base_url = srv.base.clone();
        pf.extra_headers = vec![("x-api-key".to_string(), "hdr-secret".to_string())];
        let p = build_provider(&pf, None, EgressGuard::default()).unwrap();
        let shown = format!("{:?}", run(p.as_ref()).0);
        assert!(
            !shown.contains("hdr-secret") && shown.contains("bad ***"),
            "{shown}"
        );
    }

    #[test]
    fn a_key_is_refused_on_plain_http_off_the_machine() {
        let guard = EgressGuard {
            local_only: false,
            consented_host: Some("http://api.example.invalid".to_string()),
        };
        let mut pf = fake::profile();
        pf.base_url = "http://api.example.invalid/v1".to_string();
        pf.auth = AuthKind::Bearer;
        let p = build_provider(&pf, Some(Secret::new(KEY)), guard.clone()).unwrap();
        let blocked = |r: Result<(), ProviderError>| matches!(r, Err(ProviderError::Blocked(ref m)) if m.contains("plain http"));
        assert!(blocked(run(p.as_ref()).0));
        assert!(blocked(p.list_models().map(|_| ())));

        pf.auth = AuthKind::None;
        pf.extra_headers = vec![("x-api-key".to_string(), KEY.to_string())];
        let p = build_provider(&pf, None, guard).unwrap();
        assert!(blocked(run(p.as_ref()).0));
    }

    #[test]
    fn the_agent_refuses_plain_http_on_its_own_when_it_holds_a_key() {
        let e = build_agent(false, true)
            .unwrap()
            .get("http://127.0.0.1:9/")
            .call()
            .unwrap_err();
        assert!(
            matches!(e.kind(), ureq::ErrorKind::InsecureRequestHttpsOnly),
            "{e}"
        );
    }

    #[test]
    fn local_names_resolve_only_to_this_machine() {
        assert!(loopback_only("127.0.0.1:80")
            .unwrap()
            .iter()
            .all(|a| a.ip().is_loopback()));
        assert!(loopback_only("[::1]:80")
            .unwrap()
            .iter()
            .all(|a| a.ip().is_loopback()));
        assert!(loopback_only("192.0.2.1:80").is_err());
    }

    #[test]
    fn a_cut_inside_the_last_line_is_a_network_error() {
        let srv = serve(response("200 OK", "", b"data: {\"choices\":[{\"de"), 0);
        let p = provider(&srv.base, Protocol::ChatCompletions);
        assert!(matches!(run(p.as_ref()).0, Err(ProviderError::Network(_))));
        // Complete JSON with an error in it stays a server error, not a retryable cut.
        let srv = serve(
            response("200 OK", "", b"data: {\"error\":{\"message\":\"boom\"}}"),
            0,
        );
        let p = provider(&srv.base, Protocol::ChatCompletions);
        assert!(matches!(run(p.as_ref()).0, Err(ProviderError::Protocol(_))));
    }

    #[test]
    fn an_endless_line_is_an_error_not_a_memory_leak() {
        let srv = serve(
            response(
                "200 OK",
                "",
                &vec![b'x'; crate::sse::MAX_EVENT_BYTES + 1024],
            ),
            0,
        );
        let p = provider(&srv.base, Protocol::ChatCompletions);
        assert!(matches!(run(p.as_ref()).0, Err(ProviderError::Protocol(_))));
    }

    #[test]
    fn chat_stream_end_to_end_sends_auth_and_body() {
        let srv = serve(
            response("200 OK", "", include_bytes!("../tests/data/chat_text.sse")),
            0,
        );
        let p = provider(&srv.base, Protocol::ChatCompletions);
        let (r, events) = run(p.as_ref());
        assert_eq!(r, Ok(()));
        let text: String = events
            .iter()
            .filter_map(|e| {
                if let StreamEvent::TextDelta(t) = e {
                    Some(t.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(text, "\u{041d}\u{0430}\u{0439}\u{0434}\u{0435}\u{043d}\u{043e} 412 \u{0434}\u{0432}\u{0435}\u{0440}\u{0435}\u{0439}.");
        assert!(events.contains(&StreamEvent::Usage(Usage {
            input_tokens: 120,
            output_tokens: 9,
            ..Usage::default()
        })));
        assert_eq!(
            events.last(),
            Some(&StreamEvent::Finish(FinishReason::Stop))
        );
        let seen = srv.seen.lock().unwrap();
        assert!(
            seen[0].starts_with("POST /v1/chat/completions "),
            "{}",
            seen[0]
        );
        assert!(seen[0]
            .to_ascii_lowercase()
            .contains(&format!("authorization: bearer {KEY}")));
        assert!(seen[0].contains("\"stream\":true"));
    }

    #[test]
    fn blocks_stream_uses_its_own_path() {
        let srv = serve(
            response(
                "200 OK",
                "",
                include_bytes!("../tests/data/blocks_text.sse"),
            ),
            0,
        );
        let p = provider(&srv.base, Protocol::ContentBlocks);
        let (r, events) = run(p.as_ref());
        assert_eq!(r, Ok(()));
        assert_eq!(
            events.last(),
            Some(&StreamEvent::Finish(FinishReason::Stop))
        );
        assert!(srv.seen.lock().unwrap()[0].starts_with("POST /v1/messages "));
    }

    #[test]
    fn header_auth_and_extra_headers_are_sent() {
        let srv = serve(
            response("200 OK", "", include_bytes!("../tests/data/chat_text.sse")),
            0,
        );
        let mut pf = fake::profile();
        pf.base_url = srv.base.clone();
        pf.auth = AuthKind::Header {
            name: "x-key".to_string(),
        };
        pf.extra_headers = vec![("x-version".to_string(), "7".to_string())];
        let p = build_provider(&pf, Some(Secret::new(KEY)), EgressGuard::default()).unwrap();
        assert_eq!(run(p.as_ref()).0, Ok(()));
        let seen = srv.seen.lock().unwrap()[0].to_ascii_lowercase();
        assert!(seen.contains(&format!("x-key: {KEY}")));
        assert!(seen.contains("x-version: 7"));
        assert!(!seen.contains("authorization:"));
    }

    #[test]
    fn a_blocks_profile_sends_key_version_cached_tools_and_reads_tool_calls() {
        let srv = serve(
            response("200 OK", "", include_bytes!("../tests/data/blocks_tools.sse")),
            0,
        );
        let mut pf = fake::profile();
        pf.protocol = Protocol::ContentBlocks;
        pf.auth = AuthKind::Header { name: "x-api-key".to_string() };
        pf.extra_headers = vec![("x-api-version".to_string(), "2026-10-21".to_string())];
        pf.model = "m-1".to_string();
        pf.base_url = srv.base.clone();
        let p = build_provider(&pf, Some(Secret::new(KEY)), EgressGuard::default()).unwrap();
        let msgs = vec![
            Message::text(Role::System, "be brief"),
            Message::text(Role::User, "find doors"),
            Message { role: Role::Assistant, parts: vec![Part::ToolCall { id: "c0".into(), name: "find_x".into(), args: serde_json::json!({"q": 1}) }] },
            Message { role: Role::Tool, parts: vec![Part::ToolResult { id: "c0".into(), content: "none".into(), images: vec![], is_error: false }] },
        ];
        let tools = one_tool();
        let req = ChatRequest { model: &pf.model, messages: &msgs, tools: &tools, max_output_tokens: 100, temperature: None, effort: Default::default() };
        let mut events = Vec::new();
        let r = p.stream(&req, &mut |e| {
            events.push(e);
            Flow::Continue
        });
        assert_eq!(r, Ok(()));
        let raw = srv.seen.lock().unwrap()[0].clone();
        let head = raw.split_once("\r\n\r\n").unwrap().0.to_ascii_lowercase();
        assert!(head.starts_with("post /v1/messages "), "{head}");
        assert!(head.contains(&format!("x-api-key: {KEY}")));
        assert!(head.contains("x-api-version: 2026-10-21"));
        assert!(!head.contains("authorization:"));
        let body: J = serde_json::from_str(&wire_body(&srv)).unwrap();
        assert_eq!(body["model"], "m-1");
        assert_eq!(body["tools"][0]["input_schema"]["type"], "object");
        assert_eq!(body["tools"][0]["cache_control"]["type"], "ephemeral");
        assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
        let blocks: Vec<&str> = body["messages"].as_array().unwrap().iter()
            .flat_map(|m| m["content"].as_array().unwrap().iter().map(|b| b["type"].as_str().unwrap_or("")))
            .collect();
        assert_eq!(blocks, ["text", "tool_use", "tool_result"]);
        let started: Vec<&str> = events.iter().filter_map(|e| match e {
            StreamEvent::ToolStart { name, .. } => Some(name.as_str()),
            _ => None,
        }).collect();
        assert_eq!(started, ["query_elements", "get_context"]);
        assert_eq!(events.last(), Some(&StreamEvent::Finish(FinishReason::ToolCalls)));
    }

    #[test]
    fn statuses_map_to_typed_errors() {
        let cases: Vec<(Vec<u8>, ProviderError)> = vec![
            (response("401 Unauthorized", "", b"no"), ProviderError::Auth),
            (response("403 Forbidden", "", b"no"), ProviderError::Auth),
            (
                response("429 Too Many Requests", "Retry-After: 7\r\n", b"slow"),
                ProviderError::RateLimited {
                    retry_after_s: Some(7),
                },
            ),
            (
                response("429 Too Many Requests", "", b"slow"),
                ProviderError::RateLimited {
                    retry_after_s: None,
                },
            ),
            (
                response("503 Service Unavailable", "Retry-After: 3\r\n", b"busy"),
                ProviderError::RateLimited {
                    retry_after_s: Some(3),
                },
            ),
            (
                response("529 Overloaded", "", b"busy"),
                ProviderError::RateLimited {
                    retry_after_s: None,
                },
            ),
            (
                response("400 Bad Request", "", b"maximum context length is 10"),
                ProviderError::ContextTooLong,
            ),
            (
                response("400 Bad Request", "", b"this model does not support tools"),
                ProviderError::NoTools,
            ),
            (
                response("404 Not Found", "", b"nope"),
                ProviderError::Http {
                    status: 404,
                    body: "nope".to_string(),
                },
            ),
        ];
        for (resp, want) in cases {
            let srv = serve(resp, 0);
            let p = provider(&srv.base, Protocol::ChatCompletions);
            assert_eq!(run(p.as_ref()).0, Err(want));
        }
    }

    #[test]
    fn key_is_scrubbed_from_error_bodies() {
        let body = format!("bad key {KEY} given");
        let srv = serve(
            response("500 Internal Server Error", "", body.as_bytes()),
            0,
        );
        let p = provider(&srv.base, Protocol::ChatCompletions);
        let (r, _) = run(p.as_ref());
        let shown = format!("{:?} {}", r, r.clone().unwrap_err());
        assert!(!shown.contains(KEY), "{shown}");
        assert!(shown.contains("bad key ***"), "{shown}");
    }

    #[test]
    fn redirect_is_not_followed() {
        let target = serve(
            response("200 OK", "", include_bytes!("../tests/data/chat_text.sse")),
            0,
        );
        let hop = format!("Location: {}/chat/completions\r\n", target.base);
        let srv = serve(response("302 Found", &hop, b""), 0);
        let p = provider(&srv.base, Protocol::ChatCompletions);
        assert!(matches!(
            run(p.as_ref()).0,
            Err(ProviderError::Http { status: 302, .. })
        ));
        assert_eq!(target.hits.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn guard_blocks_before_any_connection() {
        let mut pf = fake::profile();
        pf.base_url = "http://api.example.invalid/v1".to_string();
        let guard = EgressGuard {
            local_only: true,
            consented_host: None,
        };
        let p = build_provider(&pf, None, guard).unwrap();
        assert!(matches!(run(p.as_ref()).0, Err(ProviderError::Blocked(_))));
        assert!(matches!(p.list_models(), Err(ProviderError::Blocked(_))));
    }

    #[test]
    fn stalled_server_is_cancelled_promptly() {
        let head = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\n".to_vec();
        let srv = serve(head, 5000);
        let p = provider(&srv.base, Protocol::ChatCompletions);
        let msgs = vec![Message::text(Role::User, "hi")];
        let req = ChatRequest {
            model: "m",
            messages: &msgs,
            tools: &[],
            max_output_tokens: 10,
            temperature: None,
            effort: Default::default(),
        };
        let cancel_at = Instant::now() + Duration::from_millis(300);
        let r = p.stream(&req, &mut |_| {
            if Instant::now() >= cancel_at {
                Flow::Stop
            } else {
                Flow::Continue
            }
        });
        assert_eq!(r, Err(ProviderError::Cancelled));
        // The contract is 100 ms; the margin here is for loaded test machines.
        assert!(Instant::now().duration_since(cancel_at) < Duration::from_millis(500));
    }

    #[test]
    fn truncated_stream_is_a_network_error() {
        let srv = serve(
            response(
                "200 OK",
                "",
                b"data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\n",
            ),
            0,
        );
        let p = provider(&srv.base, Protocol::ChatCompletions);
        let (r, events) = run(p.as_ref());
        assert!(matches!(r, Err(ProviderError::Network(_))), "{r:?}");
        assert_eq!(events, vec![StreamEvent::TextDelta("x".to_string())]);
    }

    #[test]
    fn list_models_reads_both_shapes() {
        let srv = serve(
            response("200 OK", "", br#"{"data":[{"id":"b"},{"id":"a"}]}"#),
            0,
        );
        let p = provider(&srv.base, Protocol::ChatCompletions);
        assert_eq!(
            p.list_models().unwrap(),
            vec!["a".to_string(), "b".to_string()]
        );
        assert!(srv.seen.lock().unwrap()[0].starts_with("GET /v1/models "));
        let doc = serde_json::json!({ "models": [{ "name": "local:1" }] });
        assert_eq!(parse_models(&doc), vec!["local:1".to_string()]);
        assert!(parse_models(&serde_json::json!({})).is_empty());
    }
    /// Answers by request path: the first route whose prefix the request line starts with.
    fn serve_routes(routes: Vec<(&'static str, Vec<u8>)>) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (h, sn) = (hits.clone(), seen.clone());
        thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut s) = conn else { return };
                h.fetch_add(1, Ordering::SeqCst);
                let req = read_request(&mut s);
                let body = routes
                    .iter()
                    .find(|(p, _)| req.starts_with(p))
                    .map(|(_, r)| r.clone())
                    .unwrap_or_else(|| response("404 Not Found", "", b"{}"));
                sn.lock().unwrap().push(req);
                let _ = s.write_all(&body);
                let _ = s.flush();
            }
        });
        Server {
            base: format!("http://127.0.0.1:{port}/v1"),
            hits,
            seen,
        }
    }

    #[test]
    fn a_spent_key_is_not_reported_as_a_rejected_key() {
        let body = br#"{"error":{"code":403,"message":"Key limit exceeded"}}"#;
        let srv = serve(response("403 Forbidden", "", body), 0);
        let (r, _) = run(provider(&srv.base, Protocol::ChatCompletions).as_ref());
        assert!(matches!(r, Err(ProviderError::KeyLimit(_))), "{r:?}");
        let srv = serve(response("403 Forbidden", "", br#"{"error":"forbidden"}"#), 0);
        let (r, _) = run(provider(&srv.base, Protocol::ChatCompletions).as_ref());
        assert_eq!(r, Err(ProviderError::Auth));
    }

    #[test]
    fn an_empty_account_is_its_own_error_and_not_retried_as_busy() {
        let body = br#"{"error":{"code":402,"message":"Insufficient credits"}}"#;
        let srv = serve(response("402 Payment Required", "", body), 0);
        let (r, _) = run(provider(&srv.base, Protocol::ChatCompletions).as_ref());
        assert!(matches!(r, Err(ProviderError::NoCredit(_))), "{r:?}");
        let body = br#"{"error":{"type":"insufficient_quota","message":"quota"}}"#;
        let srv = serve(response("429 Too Many Requests", "", body), 0);
        let (r, _) = run(provider(&srv.base, Protocol::ChatCompletions).as_ref());
        assert!(matches!(r, Err(ProviderError::NoCredit(_))), "{r:?}");
    }

    #[test]
    fn model_list_carries_prices_when_the_server_reports_them() {
        let body = br#"{"data":[{"id":"m1","context_length":32000,"pricing":{"prompt":"0.000001","completion":"0.000002"}}]}"#;
        let srv = serve(response("200 OK", "", body), 0);
        let p = provider(&srv.base, Protocol::ChatCompletions);
        let l = p.list_model_infos().unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].price_in_per_mtok, l[0].price_out_per_mtok), (Some(1.0), Some(2.0)));
        assert_eq!(l[0].context_tokens, Some(32_000));
        assert_eq!(p.list_models().unwrap(), vec!["m1".to_string()]);
    }

    #[test]
    fn balance_from_account_and_key_paths_and_none_when_not_reported() {
        let srv = serve_routes(vec![
            ("GET /v1/credits ", response("200 OK", "", br#"{"data":{"total_credits":5,"total_usage":1.5}}"#)),
            ("GET /v1/key ", response("200 OK", "", br#"{"data":{"limit_remaining":2}}"#)),
        ]);
        let b = provider(&srv.base, Protocol::ChatCompletions).balance().unwrap().unwrap();
        assert_eq!(b, Balance { account: Some(3.5), key: Some(2.0) });
        let seen = srv.seen.lock().unwrap();
        assert!(seen.iter().all(|r| r.contains("authorization: bearer") || r.contains("Authorization: Bearer")));
        drop(seen);
        let srv = serve_routes(vec![]);
        assert_eq!(provider(&srv.base, Protocol::ChatCompletions).balance().unwrap(), None);
    }
}
