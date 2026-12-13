// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The simple page of the AI settings: a provider from a list and its key, or a model server
//! found on this computer. Every address, protocol and model comes from the table below.

use ddc_ai::gateway::ModelInfo;
use ddc_ai::{AuthKind, Profile, Protocol, ToolCalling};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

/// Which page of the settings is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Simple,
    Advanced,
}

/// A popular service with the values that work for it out of the box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vendor {
    pub id: &'static str,
    /// Shown as is: a product name needs no translation.
    pub name: &'static str,
    pub base_url: &'static str,
    pub protocol: Protocol,
    /// `None`: Bearer; `Some(name)`: the key goes in this header.
    pub key_header: Option<&'static str>,
    pub headers: &'static [(&'static str, &'static str)],
    pub model: &'static str,
    /// Where a person gets a key; opened only on click.
    pub key_page: &'static str,
}

/// Anthropic API version sent as `anthropic-version` (the only place it is spelled).
pub const ANTHROPIC_VERSION: &str = "2026-10-21";

pub const VENDORS: [Vendor; 9] = [
    Vendor {
        id: "anthropic",
        name: "Anthropic (Claude)",
        base_url: "https://api.anthropic.com/v1",
        protocol: Protocol::ContentBlocks,
        key_header: Some("x-api-key"),
        headers: &[("anthropic-version", ANTHROPIC_VERSION)],
        model: "claude-sonnet-5-5",
        key_page: "https://platform.claude.com/keys/api-keys",
    },
    Vendor {
        id: "deepseek",
        name: "DeepSeek",
        base_url: "https://api.deepseek.com",
        protocol: Protocol::ChatCompletions,
        key_header: None,
        headers: &[],
        model: "deepseek-flash",
        key_page: "https://platform.deepseek.com/api_keys",
    },
    Vendor {
        id: "gemini",
        name: "Google Gemini",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        protocol: Protocol::ChatCompletions,
        key_header: None,
        headers: &[],
        model: "gemini-3.8-flash",
        key_page: "https://aistudio.google.com/apikey",
    },
    Vendor {
        id: "groq",
        name: "Groq",
        base_url: "https://api.groq.com/openai/v1",
        protocol: Protocol::ChatCompletions,
        key_header: None,
        headers: &[],
        model: "openai/gpt-oss-120b",
        key_page: "https://console.groq.com/keys",
    },
    Vendor {
        id: "mistral",
        name: "Mistral",
        base_url: "https://api.mistral.ai/v1",
        protocol: Protocol::ChatCompletions,
        key_header: None,
        headers: &[],
        model: "mistral-large-4-0",
        key_page: "https://console.mistral.ai/api-keys",
    },
    Vendor {
        id: "openai",
        name: "OpenAI",
        base_url: "https://api.openai.com/v1",
        protocol: Protocol::ChatCompletions,
        key_header: None,
        headers: &[],
        model: "gpt-6-luna",
        key_page: "https://platform.openai.com/api-keys",
    },
    Vendor {
        id: "openrouter",
        name: "OpenRouter",
        base_url: ddc_ai::gateway::GATEWAY_URL,
        protocol: Protocol::ChatCompletions,
        key_header: None,
        headers: &[],
        model: "openrouter/auto",
        key_page: "https://openrouter.ai/keys",
    },
    Vendor {
        id: "together",
        name: "Together AI",
        base_url: "https://api.together.ai/v1",
        protocol: Protocol::ChatCompletions,
        key_header: None,
        headers: &[],
        model: "MiniMaxAI/MiniMax-M3.1-Flash",
        key_page: "https://api.together.ai/settings/projects/~current/api-keys",
    },
    Vendor {
        id: "xai",
        name: "xAI (Grok)",
        base_url: "https://api.x.ai/v1",
        protocol: Protocol::ChatCompletions,
        key_header: None,
        headers: &[],
        model: "grok-4.7",
        key_page: "https://console.x.ai",
    },
];

impl Vendor {
    pub fn auth(&self) -> AuthKind {
        match self.key_header {
            Some(n) => AuthKind::Header { name: n.to_string() },
            None => AuthKind::Bearer,
        }
    }

    /// Points `p` at this service; name, id, prices and limits stay.
    pub fn apply(&self, p: &mut Profile) {
        p.base_url = self.base_url.to_string();
        p.protocol = self.protocol;
        p.auth = self.auth();
        p.extra_headers = self.headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        p.tool_calling = ToolCalling::Native;
        p.model = self.model.to_string();
    }
}

fn same_url(a: &str, b: &str) -> bool {
    a.trim().trim_end_matches('/').eq_ignore_ascii_case(b.trim_end_matches('/'))
}

/// The service a profile is set up for, when it is one of the table unchanged but for the model.
pub fn vendor_of(p: &Profile) -> Option<&'static Vendor> {
    VENDORS.iter().find(|v| {
        same_url(&p.base_url, v.base_url)
            && p.protocol == v.protocol
            && p.auth == v.auth()
            && p.extra_headers.len() == v.headers.len()
            && v.headers.iter().all(|(k, val)| {
                p.extra_headers.iter().any(|(pk, pv)| pk.eq_ignore_ascii_case(k) && pv == val)
            })
    })
}

/// A model server that runs on this computer, at its usual port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalServer {
    Ollama,
    LmStudio,
}

impl LocalServer {
    pub const ALL: [LocalServer; 2] = [LocalServer::Ollama, LocalServer::LmStudio];

    pub const fn name(self) -> &'static str {
        match self {
            LocalServer::Ollama => "Ollama",
            LocalServer::LmStudio => "LM Studio",
        }
    }

    pub const fn port(self) -> u16 {
        match self {
            LocalServer::Ollama => 11434,
            LocalServer::LmStudio => 1234,
        }
    }

    /// The path that lists models; Ollama's own one tells it apart from other servers.
    pub const fn list_path(self) -> &'static str {
        match self {
            LocalServer::Ollama => "/api/tags",
            LocalServer::LmStudio => "/v1/models",
        }
    }

    pub fn base_url(self) -> String {
        format!("http://localhost:{}/v1", self.port())
    }

    /// Points `p` at this server with `model`; no key.
    pub fn apply(self, p: &mut Profile, model: &str) {
        p.base_url = self.base_url();
        p.protocol = Protocol::ChatCompletions;
        p.auth = AuthKind::None;
        p.extra_headers.clear();
        p.model = model.to_string();
    }
}

fn local_server_of(p: &Profile) -> Option<LocalServer> {
    let url = p.base_url.trim().trim_end_matches('/').to_ascii_lowercase();
    LocalServer::ALL.into_iter().find(|s| {
        let port = s.port();
        p.auth == AuthKind::None
            && p.extra_headers.is_empty()
            && p.protocol == Protocol::ChatCompletions
            && (url == format!("http://localhost:{port}/v1") || url == format!("http://127.0.0.1:{port}/v1"))
    })
}

/// The simple page can show this connection without hiding anything set on it.
pub fn fits_simple(p: &Profile) -> bool {
    let plain = p.executor.as_ref().is_none_or(|e| e.model.trim().is_empty());
    plain && (vendor_of(p).is_some() || local_server_of(p).is_some())
}

/// The page a settings window opens on: Advanced as soon as one connection needs it.
pub fn mode_for(profiles: &[Profile]) -> Mode {
    if profiles.iter().all(fits_simple) {
        Mode::Simple
    } else {
        Mode::Advanced
    }
}

/// A server that answered, with the models that chat on this computer.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub server: LocalServer,
    pub models: Vec<String>,
}

/// The JSON body of a raw HTTP/1.x answer, when the status is 200; chunked bodies are joined.
pub fn http_body(raw: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(raw);
    let (head, body) = text.split_once("\r\n\r\n")?;
    let status = head.lines().next()?;
    if status.split_whitespace().nth(1) != Some("200") {
        return None;
    }
    let chunked = head
        .lines()
        .any(|l| l.to_ascii_lowercase().replace(' ', "") == "transfer-encoding:chunked");
    if !chunked {
        return Some(body.to_string());
    }
    let mut out = String::new();
    let mut rest = body;
    loop {
        let (size, after) = rest.split_once("\r\n")?;
        let n = usize::from_str_radix(size.split(';').next()?.trim(), 16).ok()?;
        if n == 0 {
            return Some(out);
        }
        out.push_str(after.get(..n)?);
        rest = after.get(n..)?.strip_prefix("\r\n")?;
    }
}

/// Model names from a server's list (`{"models":[{"name"}]}` or `{"data":[{"id"}]}`); models
/// that only embed, sort or speak are left out.
pub fn parse_models(body: &str, chats: impl Fn(&str) -> bool) -> Option<Vec<String>> {
    let doc: serde_json::Value = serde_json::from_str(body).ok()?;
    if doc.get("models").is_none() && doc.get("data").is_none() {
        return None;
    }
    let list: Vec<ModelInfo> = ddc_ai::gateway::parse_model_infos(&doc);
    Some(list.into_iter().map(|m| m.id).filter(|id| chats(id)).collect())
}

/// Asks every known server through `fetch(port, path)`; a silent port is no error.
pub fn detect_with(
    fetch: impl Fn(u16, &str) -> Option<Vec<u8>>,
    chats: impl Fn(&str) -> bool + Copy,
) -> Vec<Found> {
    LocalServer::ALL
        .into_iter()
        .filter_map(|server| {
            let raw = fetch(server.port(), server.list_path())?;
            let models = parse_models(&http_body(&raw)?, chats)?;
            Some(Found { server, models })
        })
        .collect()
}

const DETECT_TIMEOUT: Duration = ddc_ai::limits::LOCAL_DETECT_TIMEOUT.dur();

/// One GET to the loopback address: nothing leaves this computer.
pub fn loopback_get(port: u16, path: &str) -> Option<Vec<u8>> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, DETECT_TIMEOUT).ok()?;
    s.set_read_timeout(Some(DETECT_TIMEOUT)).ok()?;
    s.set_write_timeout(Some(DETECT_TIMEOUT)).ok()?;
    let req = format!("GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\nAccept: application/json\r\nConnection: close\r\n\r\n");
    s.write_all(req.as_bytes()).ok()?;
    let mut out = Vec::new();
    // a server that keeps the line open still gave its answer before the timeout
    let _ = s.take(4 << 20).read_to_end(&mut out);
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::ui::connect;

    fn blank() -> Profile {
        connect::blank_profile("p1".into(), "n".into())
    }

    fn all(_: &str) -> bool {
        true
    }

    // Retired or moved according to each provider's official docs.
    #[test]
    fn no_vendor_points_at_a_retired_model_or_a_moved_page() {
        let gone = [
            "deepseek-chat",
            "gemini-2.5-flash",
            "llama-3.3-70b-versatile",
            "gpt-4.1",
            "grok-4",
            "mistral-large-latest",
            "meta-llama/Llama-3.3-70B-Instruct-Turbo",
            "https://console.anthropic.com/settings/keys",
            "https://api.together.xyz/v1",
            "https://api.deepseek.com/v1",
            "https://api.together.ai/settings/api-keys",
        ];
        for v in VENDORS.iter() {
            for s in [v.model, v.key_page, v.base_url] {
                assert!(!gone.contains(&s), "{} still uses {s}", v.id);
            }
        }
    }

    #[test]
    fn every_vendor_maps_to_its_endpoint_protocol_and_auth() {
        let want: [(&str, &str, Protocol, AuthKind); 9] = [
            ("anthropic", "https://api.anthropic.com/v1", Protocol::ContentBlocks, AuthKind::Header { name: "x-api-key".into() }),
            ("deepseek", "https://api.deepseek.com", Protocol::ChatCompletions, AuthKind::Bearer),
            ("gemini", "https://generativelanguage.googleapis.com/v1beta/openai", Protocol::ChatCompletions, AuthKind::Bearer),
            ("groq", "https://api.groq.com/openai/v1", Protocol::ChatCompletions, AuthKind::Bearer),
            ("mistral", "https://api.mistral.ai/v1", Protocol::ChatCompletions, AuthKind::Bearer),
            ("openai", "https://api.openai.com/v1", Protocol::ChatCompletions, AuthKind::Bearer),
            ("openrouter", "https://openrouter.ai/api/v1", Protocol::ChatCompletions, AuthKind::Bearer),
            ("together", "https://api.together.ai/v1", Protocol::ChatCompletions, AuthKind::Bearer),
            ("xai", "https://api.x.ai/v1", Protocol::ChatCompletions, AuthKind::Bearer),
        ];
        for (id, url, proto, auth) in want {
            let v = VENDORS.iter().find(|v| v.id == id).unwrap();
            let mut p = blank();
            v.apply(&mut p);
            assert_eq!((p.base_url.as_str(), p.protocol, &p.auth), (url, proto, &auth), "{id}");
            assert!(!p.model.is_empty(), "{id} has a model");
            assert!(v.key_page.starts_with("https://"), "{id}");
            assert_eq!(vendor_of(&p).map(|v| v.id), Some(id));
            // the form can test and save it with only a key
            assert_eq!(connect::missing(&p, true), Vec::<&str>::new(), "{id}");
            assert_eq!(connect::missing(&p, false), vec!["ai.settings.need_key"], "{id}");
        }
    }

    #[test]
    fn every_named_provider_preset_has_its_address_and_needs_a_key() {
        let want = [
            ("OpenAI", "https://api.openai.com/v1", "platform.openai.com"),
            ("Anthropic (Claude)", "https://api.anthropic.com/v1", "platform.claude.com"),
            ("Google Gemini", "https://generativelanguage.googleapis.com/v1beta/openai", "aistudio.google.com"),
            ("Mistral", "https://api.mistral.ai/v1", "console.mistral.ai"),
            ("DeepSeek", "https://api.deepseek.com", "platform.deepseek.com"),
            ("Groq", "https://api.groq.com/openai/v1", "console.groq.com"),
            ("OpenRouter", "https://openrouter.ai/api/v1", "openrouter.ai"),
        ];
        let cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
        let menu = connect::Preset::menu();
        for (name, url, domain) in want {
            let preset = menu
                .iter()
                .copied()
                .find(|p| p.title(&cat) == name)
                .unwrap_or_else(|| panic!("{name} is in the add menu"));
            let p = connect::preset_profile(preset, "a".into(), name.into());
            assert_eq!(p.base_url, url, "{name}");
            assert!(!p.model.is_empty(), "{name} has a default model");
            assert_eq!(connect::missing(&p, true), Vec::<&str>::new(), "{name}");
            assert_eq!(connect::missing(&p, false), vec!["ai.settings.need_key"], "{name}");
            let page = vendor_of(&p).unwrap_or_else(|| panic!("{name} is a known provider")).key_page;
            let host = page.strip_prefix("https://").unwrap_or_else(|| panic!("{name}: key page is https")).split('/').next().unwrap();
            assert!(host == domain || host.ends_with(&format!(".{domain}")), "{name}: {host}");
        }
        for g in connect::Preset::ALL {
            assert!(menu.contains(&g), "generic {g:?} stays");
        }
    }

    #[test]
    fn anthropic_sends_its_version_header_and_no_key_in_headers() {
        let mut p = blank();
        VENDORS[0].apply(&mut p);
        assert_eq!(p.extra_headers, vec![("anthropic-version".to_string(), "2026-10-21".to_string())]);
        assert_eq!(ANTHROPIC_VERSION, "2026-10-21");
        let text = crate::ai::ui::logic::headers_text(&p.extra_headers);
        assert_eq!(crate::ai::ui::keys::save_block(&text), None);
    }

    #[test]
    fn vendors_are_in_alphabetical_order_with_unique_ids() {
        let ids: Vec<&str> = VENDORS.iter().map(|v| v.id).collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(ids, sorted);
    }

    #[test]
    fn new_users_and_preset_configs_open_simple() {
        assert_eq!(mode_for(&[]), Mode::Simple);
        let mut a = blank();
        VENDORS[5].apply(&mut a);
        a.model = "another-model".into();
        let mut b = blank();
        LocalServer::LmStudio.apply(&mut b, "chat");
        let local = connect::preset_profile(connect::Preset::Local, "l".into(), "l".into());
        assert_eq!(mode_for(&[a, b, local]), Mode::Simple);
    }

    #[test]
    fn a_custom_endpoint_or_changed_preset_opens_advanced() {
        let mut custom = blank();
        custom.base_url = "https://llm.example.internal/v1".into();
        custom.auth = AuthKind::Bearer;
        custom.model = "m".into();
        let mut ok = blank();
        VENDORS[1].apply(&mut ok);
        assert_eq!(mode_for(&[ok.clone(), custom]), Mode::Advanced);

        let mut extra = ok.clone();
        extra.extra_headers.push(("x-trace".into(), "1".into()));
        assert_eq!(mode_for(&[extra]), Mode::Advanced);

        let mut proto = ok.clone();
        proto.protocol = Protocol::ContentBlocks;
        assert_eq!(mode_for(&[proto]), Mode::Advanced);

        let mut exec = ok;
        exec.executor = Some(ddc_ai::Executor { model: "small".into(), ..Default::default() });
        assert_eq!(mode_for(&[exec]), Mode::Advanced);

        let mut odd_port = blank();
        odd_port.base_url = "http://localhost:8080/v1".into();
        odd_port.auth = AuthKind::None;
        assert_eq!(mode_for(&[odd_port]), Mode::Advanced);
    }

    #[test]
    fn a_trailing_slash_or_case_does_not_count_as_custom() {
        let mut p = blank();
        VENDORS[4].apply(&mut p);
        p.base_url = "HTTPS://api.mistral.ai/v1/".into();
        assert_eq!(vendor_of(&p).map(|v| v.id), Some("mistral"));
    }

    const OLLAMA: &str = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 99\r\n\r\n{\"models\":[{\"name\":\"chat:8b\",\"size\":1},{\"name\":\"nomic-embed-text:latest\"},{\"name\":\"big:120b-cloud\"}]}";
    const LMSTUDIO_CHUNKED: &str = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n14\r\n{\"data\":[{\"id\":\"chat\r\n15\r\n-7b\"},{\"id\":\"tiny\"}]}\r\n0\r\n\r\n";

    #[test]
    fn detection_reads_both_servers_and_drops_models_that_do_not_chat() {
        let fetch = |port: u16, path: &str| match (port, path) {
            (11434, "/api/tags") => Some(OLLAMA.as_bytes().to_vec()),
            (1234, "/v1/models") => Some(LMSTUDIO_CHUNKED.as_bytes().to_vec()),
            _ => None,
        };
        let chats = |id: &str| !id.contains("embed") && !id.ends_with("-cloud");
        let found = detect_with(fetch, chats);
        assert_eq!(
            found,
            vec![
                Found { server: LocalServer::Ollama, models: vec!["chat:8b".into()] },
                Found { server: LocalServer::LmStudio, models: vec!["chat-7b".into(), "tiny".into()] },
            ]
        );
    }

    #[test]
    fn silent_ports_errors_and_foreign_answers_find_nothing() {
        assert!(detect_with(|_, _| None, all).is_empty());
        let err = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec();
        assert!(detect_with(|_, _| Some(err.clone()), all).is_empty());
        let html = b"HTTP/1.1 200 OK\r\n\r\n<html>router</html>".to_vec();
        assert!(detect_with(|_, _| Some(html.clone()), all).is_empty());
        let other_json = b"HTTP/1.1 200 OK\r\n\r\n{\"status\":\"ok\"}".to_vec();
        assert!(detect_with(|_, _| Some(other_json.clone()), all).is_empty());
        // a server with no models yet is still found: the page says to pull one
        let empty = b"HTTP/1.1 200 OK\r\n\r\n{\"models\":[]}".to_vec();
        let f = detect_with(|p, _| (p == 11434).then(|| empty.clone()), all);
        assert_eq!(f, vec![Found { server: LocalServer::Ollama, models: vec![] }]);
    }

    #[test]
    fn a_truncated_chunked_body_is_refused() {
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nff\r\n{\"data\":[]}";
        assert_eq!(http_body(raw), None);
    }

    #[test]
    fn a_found_server_makes_a_profile_that_needs_nothing_more() {
        let mut p = blank();
        LocalServer::Ollama.apply(&mut p, "chat:8b");
        assert_eq!(p.base_url, connect::LOCAL_URL);
        assert!(connect::is_local(&p));
        assert!(connect::missing(&p, false).is_empty());
        assert!(fits_simple(&p));
    }
}
