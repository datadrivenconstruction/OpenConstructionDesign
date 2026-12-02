// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Model servers on this computer: presets for the three usual ports, an installed-model
//! list that also reads the `/api/tags` form, a clear "nobody answers" error, and a tool
//! fallback for models without native tool calling.

use crate::egress::EgressGuard;
use crate::gateway::{parse_model_infos, ModelInfo};
use crate::profile::{blank, AuthKind, Profile, ToolCalling};
use crate::provider::{ChatRequest, Flow, Provider, ProviderError, StreamEvent};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalKind {
    /// Port 11434.
    Default,
    /// Port 1234.
    Alt,
    /// Port 8080.
    Plain,
}

impl LocalKind {
    pub const ALL: [LocalKind; 3] = [LocalKind::Default, LocalKind::Alt, LocalKind::Plain];

    /// The address the server listens on out of the box; all three speak chat completions
    /// below `/v1`.
    pub const fn default_url(self) -> &'static str {
        match self {
            LocalKind::Default => "http://localhost:11434/v1",
            LocalKind::Alt => "http://localhost:1234/v1",
            LocalKind::Plain => "http://localhost:8080/v1",
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            LocalKind::Default => "local",
            LocalKind::Alt => "local-1234",
            LocalKind::Plain => "local-8080",
        }
    }

    pub fn from_key(s: &str) -> Option<LocalKind> {
        Self::ALL.into_iter().find(|k| k.key() == s)
    }
}

/// A new connection to a local server: address filled, no key, no images (most local models
/// are text only), tools native until the server says the model has none.
pub fn profile(kind: LocalKind, id: String, name: String) -> Profile {
    let mut p = blank(id, name);
    p.base_url = kind.default_url().to_string();
    p.auth = AuthKind::None;
    p.tool_calling = ToolCalling::Native;
    p.images = false;
    p.context_tokens = 32_000;
    p
}

/// `scheme://host:port` of an address, for messages.
pub fn origin(base_url: &str) -> String {
    let (scheme, rest) = base_url.split_once("://").unwrap_or(("http", base_url));
    let end = rest.find('/').unwrap_or(rest.len());
    format!("{scheme}://{}", &rest[..end])
}

/// Installed models: `<base>/models` first (all three servers), then the `/api/tags` form.
/// A server that does not answer is `Network` naming the origin; one with nothing installed
/// is a `Protocol` error, never an empty success.
pub fn list_models(base_url: &str, guard: &EgressGuard) -> Result<Vec<ModelInfo>, ProviderError> {
    let base = base_url.trim().trim_end_matches('/');
    let first = get_models(&format!("{base}/models"), guard);
    let list = match first {
        Ok(l) if !l.is_empty() => l,
        Err(e @ (ProviderError::Network(_) | ProviderError::Blocked(_))) => return Err(e),
        other => {
            let root = base.strip_suffix("/v1").unwrap_or(base);
            match get_models(&format!("{root}/api/tags"), guard) {
                Ok(l) if !l.is_empty() => l,
                Err(e @ ProviderError::Network(_)) => return Err(e),
                _ => other?,
            }
        }
    };
    if list.is_empty() {
        return Err(ProviderError::Protocol("the server lists no models".into()));
    }
    Ok(list)
}

fn get_models(url: &str, guard: &EgressGuard) -> Result<Vec<ModelInfo>, ProviderError> {
    guard.check(url)?;
    let agent = ureq::AgentBuilder::new()
        .timeout(crate::limits::LIST_MODELS_TIMEOUT.dur())
        .build();
    let resp = match agent.get(url).call() {
        Ok(r) => r,
        Err(ureq::Error::Status(code, _)) => {
            return Err(ProviderError::Http {
                status: code,
                body: String::new(),
            })
        }
        Err(_) => {
            return Err(ProviderError::Network(format!(
                "no server answers at {}",
                origin(url)
            )))
        }
    };
    let mut raw = Vec::new();
    resp.into_reader()
        .take(crate::limits::MODELS_BODY.n())
        .read_to_end(&mut raw)
        .map_err(|e| ProviderError::Network(e.to_string()))?;
    let doc: serde_json::Value = serde_json::from_slice(&raw)
        .map_err(|e| ProviderError::Protocol(format!("model list: {e}")))?;
    Ok(parse_model_infos(&doc))
}

/// Tries native tool calling; when the server says the model has none, and nothing of the
/// answer was shown yet, repeats the request through the JSON-in-text wrapper and keeps using
/// it for the rest of the session.
pub(crate) struct AutoToolsProvider {
    native: Arc<dyn Provider>,
    text: Arc<dyn Provider>,
    text_mode: AtomicBool,
}

impl AutoToolsProvider {
    pub fn new(native: Arc<dyn Provider>, text: Arc<dyn Provider>) -> Self {
        AutoToolsProvider {
            native,
            text,
            text_mode: AtomicBool::new(false),
        }
    }
}

impl Provider for AutoToolsProvider {
    fn stream(
        &self,
        req: &ChatRequest<'_>,
        sink: &mut dyn FnMut(StreamEvent) -> Flow,
    ) -> Result<(), ProviderError> {
        if req.tools.is_empty() {
            return self.native.stream(req, sink);
        }
        if self.text_mode.load(Ordering::Relaxed) {
            return self.text.stream(req, sink);
        }
        let mut shown = false;
        let r = self.native.stream(req, &mut |e| {
            shown |= !matches!(&e, StreamEvent::Sent(_))
                && e != StreamEvent::TextDelta(String::new());
            sink(e)
        });
        match r {
            Err(ProviderError::NoTools) if !shown => {
                self.text_mode.store(true, Ordering::Relaxed);
                self.text.stream(req, sink)
            }
            other => other,
        }
    }

    fn list_models(&self) -> Result<Vec<String>, ProviderError> {
        self.native.list_models()
    }

    fn list_model_infos(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        self.native.list_model_infos()
    }

    fn balance(&self) -> Result<Option<crate::provider::Balance>, ProviderError> {
        self.native.balance()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use crate::profile::build_provider;
    use crate::provider::{FinishReason, Message, Role, ToolSchema};
    use std::io::Write;
    use std::net::{TcpListener, TcpStream};
    use std::sync::Mutex;

    type Route = (&'static str, u16, &'static str, String);

    /// A localhost server answering by request-line prefix; `seen` keeps every request.
    fn mock(routes: Vec<Route>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sn = seen.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut s) = conn else { return };
                let req = read_request(&mut s);
                let hit = routes.iter().find(|(p, ..)| req.starts_with(p));
                let (code, ctype, body) = match hit {
                    Some((_, c, t, b)) => (*c, *t, b.clone()),
                    None => (404, "application/json", "{}".to_string()),
                };
                sn.lock().unwrap().push(req);
                reply(&mut s, code, ctype, &body);
            }
        });
        (format!("http://127.0.0.1:{port}/v1"), seen)
    }

    fn reply(s: &mut TcpStream, code: u16, ctype: &str, body: &str) {
        let head = format!(
            "HTTP/1.1 {code} X\r\nContent-Type: {ctype}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let _ = s.write_all(head.as_bytes());
        let _ = s.write_all(body.as_bytes());
        let _ = s.flush();
    }

    fn read_request(s: &mut TcpStream) -> String {
        let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
        let mut data = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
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

    fn json(p: &'static str, code: u16, body: &str) -> Route {
        (p, code, "application/json", body.to_string())
    }

    fn sse(p: &'static str, body: &str) -> Route {
        (p, 200, "text/event-stream", body.to_string())
    }

    fn local_provider(base: &str) -> Arc<dyn Provider> {
        let mut p = profile(LocalKind::Default, "p1".into(), "L".into());
        p.base_url = base.to_string();
        p.model = "m".into();
        build_provider(&p, None, EgressGuard::default()).unwrap()
    }

    fn chat(p: &dyn Provider) -> (Result<(), ProviderError>, Vec<StreamEvent>) {
        let msgs = vec![Message::text(Role::User, "find it")];
        let tools = vec![ToolSchema {
            name: "find_x".into(),
            description: "finds x".into(),
            input_schema: serde_json::json!({"type": "object"}),
        }];
        let req = ChatRequest {
            model: "m",
            messages: &msgs,
            tools: &tools,
            max_output_tokens: 100,
            temperature: None,
        };
        let mut ev = Vec::new();
        let r = p.stream(&req, &mut |e| {
            if !matches!(e, StreamEvent::Sent(_)) && e != StreamEvent::TextDelta(String::new()) {
                ev.push(e);
            }
            Flow::Continue
        });
        (r, ev)
    }

    #[test]
    fn presets_fill_the_usual_address_without_a_key() {
        let urls: Vec<&str> = LocalKind::ALL.iter().map(|k| k.default_url()).collect();
        assert_eq!(
            urls,
            [
                "http://localhost:11434/v1",
                "http://localhost:1234/v1",
                "http://localhost:8080/v1"
            ]
        );
        for k in LocalKind::ALL {
            let p = profile(k, "a".into(), "n".into());
            assert_eq!(p.auth, AuthKind::None);
            assert!(crate::egress::is_local_url(&p.base_url));
            assert_eq!(LocalKind::from_key(k.key()), Some(k));
        }
    }

    #[test]
    fn model_list_comes_from_v1_models() {
        let (base, seen) = mock(vec![json(
            "GET /v1/models ",
            200,
            r#"{"data":[{"id":"model-b:7b"},{"id":"model-a"}]}"#,
        )]);
        let l = list_models(&base, &EgressGuard::default()).unwrap();
        let ids: Vec<&str> = l.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["model-a", "model-b:7b"]);
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn model_list_falls_back_to_api_tags() {
        let (base, seen) = mock(vec![json(
            "GET /api/tags ",
            200,
            r#"{"models":[{"name":"model-c:2b"}]}"#,
        )]);
        let l = list_models(&base, &EgressGuard::default()).unwrap();
        assert_eq!(l[0].id, "model-c:2b");
        assert!(seen.lock().unwrap()[0].starts_with("GET /v1/models "));
    }

    #[test]
    fn an_empty_list_is_an_error_not_a_success() {
        let (base, _) = mock(vec![
            json("GET /v1/models ", 200, r#"{"data":[]}"#),
            json("GET /api/tags ", 200, r#"{"models":[]}"#),
        ]);
        let e = list_models(&base, &EgressGuard::default()).unwrap_err();
        assert!(matches!(e, ProviderError::Protocol(_)), "{e:?}");
    }

    #[test]
    fn an_unreachable_server_names_the_address() {
        // a port that was open a moment ago and is closed now
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let base = format!("http://127.0.0.1:{port}/v1");
        match list_models(&base, &EgressGuard::default()) {
            Err(ProviderError::Network(m)) => {
                assert!(m.contains(&format!("127.0.0.1:{port}")), "{m}");
                assert!(!m.contains("/v1"), "{m}");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_remote_address_is_refused_in_local_only_mode() {
        let g = EgressGuard {
            local_only: true,
            consented_host: None,
        };
        let e = list_models("https://models.example.test/v1", &g).unwrap_err();
        assert!(matches!(e, ProviderError::Blocked(_)), "{e:?}");
    }

    #[test]
    fn chat_with_a_native_tool_call() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"type\":\"function\",\"function\":{\"name\":\"find_x\",\"arguments\":\"{\\\"a\\\":1}\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let (base, seen) = mock(vec![sse("POST /v1/chat/completions ", body)]);
        let (r, ev) = chat(local_provider(&base).as_ref());
        assert_eq!(r, Ok(()));
        assert!(ev.contains(&StreamEvent::ToolStart {
            id: "c1".into(),
            name: "find_x".into()
        }));
        assert!(ev.contains(&StreamEvent::Finish(FinishReason::ToolCalls)));
        let sent = seen.lock().unwrap()[0].clone();
        assert!(sent.contains("\"tools\""), "{sent}");
    }

    #[test]
    fn a_model_without_tools_gets_the_json_fallback() {
        let text = "data: {\"choices\":[{\"delta\":{\"content\":\"```tool\\n{\\\"name\\\":\\\"find_x\\\",\\\"args\\\":{\\\"a\\\":2}}\\n```\"}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        let refusal = r#"{"error":{"message":"library/model-c:2b does not support tools"}}"#;
        // a request that carries tools is refused; one without them is answered
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sn = seen.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut s) = conn else { return };
                let req = read_request(&mut s);
                let has_tools = req.contains("\"tools\"");
                sn.lock().unwrap().push(req);
                if has_tools {
                    reply(&mut s, 400, "application/json", refusal);
                } else {
                    reply(&mut s, 200, "text/event-stream", text);
                }
            }
        });
        let p = local_provider(&format!("http://127.0.0.1:{port}/v1"));
        let (r, ev) = chat(p.as_ref());
        assert_eq!(r, Ok(()));
        assert!(ev.contains(&StreamEvent::ToolStart {
            id: "t1".into(),
            name: "find_x".into()
        }));
        assert!(ev.contains(&StreamEvent::ToolArgsDelta {
            id: "t1".into(),
            json: "{\"a\":2}".into()
        }));
        assert!(ev.contains(&StreamEvent::Finish(FinishReason::ToolCalls)));
        // the next request goes straight to the fallback: one more request, none with tools
        let (r2, _) = chat(p.as_ref());
        assert_eq!(r2, Ok(()));
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 3);
        assert!(!seen[2].contains("\"tools\""));
    }

    #[test]
    fn a_malformed_fallback_block_becomes_a_tool_error_not_an_answer() {
        let text = "data: {\"choices\":[{\"delta\":{\"content\":\"```tool\\n{not json}\\n```\"}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        let (base, _) = mock(vec![sse("POST /v1/chat/completions ", text)]);
        let mut p = profile(LocalKind::Plain, "p1".into(), "L".into());
        p.base_url = base;
        p.tool_calling = ToolCalling::JsonInText;
        let prov = build_provider(&p, None, EgressGuard::default()).unwrap();
        let (_, ev) = chat(prov.as_ref());
        assert!(
            ev.iter().any(|e| matches!(e, StreamEvent::ToolStart { name, .. } if name == "invalid_tool_block")),
            "{ev:?}"
        );
    }

    #[test]
    fn a_native_failure_other_than_no_tools_is_not_retried() {
        let (base, seen) = mock(vec![json(
            "POST /v1/chat/completions ",
            500,
            r#"{"error":"boom"}"#,
        )]);
        let (r, _) = chat(local_provider(&base).as_ref());
        assert!(matches!(r, Err(ProviderError::Http { status: 500, .. })), "{r:?}");
        assert_eq!(seen.lock().unwrap().len(), 1);
    }
}
