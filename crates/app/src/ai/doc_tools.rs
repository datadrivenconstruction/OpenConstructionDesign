// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `read_pdf` and `read_web`: the text of a PDF page by page, and of a web page, so a
//! value can be cited as url or file + page + quote. The web tool runs only when the
//! person allowed it (`egress.web`); unanswered, it asks.

use super::fmt::Out;
use super::session::{Core, Done, Handler};
use ddc_ai::CallCx;
use ddc_io::attach::{self, Extracted, Kind};
use serde_json::{json, Value as J};

pub const HANDLERS: [(&str, Handler); 2] = [("read_pdf", read_pdf), ("read_web", read_web)];

/// Project policy: "1" the AI may read the internet, "0" never, unset asks.
pub const WEB_KEY: &str = "egress.web";

const PAGES_PER_CALL: usize = ddc_ai::limits::ATTACH_READ_PAGES.us();
/// Characters of a web page text handed to the model; the rest is reported as cut.
const WEB_TEXT_MAX: usize = ddc_ai::limits::WEB_TEXT_MAX.us();
const WEB_BYTES_MAX: usize = ddc_ai::limits::WEB_BYTES_MAX.us();
const WEB_SECS: u64 = 20;
const WEB_HOPS: usize = 5;
const NO_TEXT: &str = "(no text on this page: a scan or a drawing)";

// ---- read_pdf ------------------------------------------------------------------------

fn read_pdf(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let (name, ex) = match (a["id"].as_u64(), a["path"].as_str()) {
        (Some(_), Some(_)) | (None, None) => return Err("give `id` of an attached PDF or `path` of a PDF file, not both".into()),
        (Some(id), None) => {
            let f = super::attach::shared(c, u32::try_from(id).map_err(|_| "id must be an attachment id")?)?;
            if f.kind != Kind::Pdf {
                return Err(format!("attachment {id} is not a PDF: use attachments_read"));
            }
            (f.name.clone(), f.ex.clone())
        }
        (None, Some(p)) => pdf_from_path(p, c.project_file().as_deref())?,
    };
    pages_reply(c.max_chars, &name, &ex, &a["pages"])
}

#[cfg(target_arch = "wasm32")]
fn pdf_from_path(_p: &str, _project: Option<&std::path::Path>) -> Result<(String, Extracted), String> {
    Err("a path is not available in the browser: attach the file and give its `id`".into())
}

#[cfg(not(target_arch = "wasm32"))]
fn pdf_from_path(p: &str, project: Option<&std::path::Path>) -> Result<(String, Extracted), String> {
    if !p.to_ascii_lowercase().ends_with(".pdf") {
        return Err("path must name a .pdf file".into());
    }
    let path = super::tools_write::local_file_arg(p, project)?;
    let len = std::fs::metadata(&path).map_err(|e| format!("cannot read the file: {e}"))?.len();
    if len > attach::MAX_BYTES {
        return Err(format!("file is too big ({} MB at most)", attach::MAX_BYTES >> 20));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("cannot read the file: {e}"))?;
    let name = path.file_name().map_or_else(|| "file.pdf".into(), |n| n.to_string_lossy().into_owned());
    if attach::detect(&name, &bytes) != Some(Kind::Pdf) {
        return Err("the file is not a PDF".into());
    }
    Ok((name, attach::extract(Kind::Pdf, &bytes)?))
}

/// `pages`: one page `n`, or `[from, to]`, 1-based; at most `PAGES_PER_CALL` pages, the
/// first ones when left out.
fn page_range(v: &J, available: usize) -> Result<(usize, usize), String> {
    let (from, to) = match v {
        J::Null => (1, PAGES_PER_CALL),
        J::Number(n) => {
            let p = n.as_u64().unwrap_or(0) as usize;
            (p, p)
        }
        J::Array(a) if !a.is_empty() && a.len() <= 2 => {
            let from = a[0].as_u64().unwrap_or(0) as usize;
            (from, a.get(1).map_or(from, |t| t.as_u64().unwrap_or(0) as usize))
        }
        _ => return Err("`pages` is a page number or [from, to]".into()),
    };
    if from == 0 || to < from {
        return Err("pages are 1-based and `to` is not before `from`".into());
    }
    if from > available {
        return Err(format!("pages run from 1 to {available}"));
    }
    Ok((from, to.min(from + PAGES_PER_CALL - 1).min(available)))
}

/// Text of the asked pages as `p<N>` fields, so a quote can be cited with its page.
fn pages_reply(max_chars: usize, source: &str, ex: &Extracted, range: &J) -> Result<Done, String> {
    if ex.pages.is_empty() {
        return Err("no text could be read from this file".into());
    }
    let (from, to) = page_range(range, ex.pages.len())?;
    let mut o = Out::new(max_chars);
    o.put("source", &json!(source));
    o.put("pages_total", &json!(ex.page_count));
    o.put("pages", &json!([from, to]));
    for p in from..=to {
        let t = ex.pages[p - 1].trim();
        o.put_text(&format!("p{p}"), if t.is_empty() { NO_TEXT } else { t });
    }
    if to < ex.pages.len() {
        o.put("next_page", &json!(to + 1));
    }
    if ex.pages.len() < ex.page_count {
        o.put("read_limit", &json!(format!("only the first {} pages are read", ex.pages.len())));
    }
    if !ex.notes.is_empty() {
        o.put("notes", &json!(ex.notes));
    }
    o.put("cite", &json!("cite as source, page, and a short exact quote from that page"));
    Ok(Done {
        reply: o.finish(),
        images: vec![],
    })
}

// ---- read_web -----------------------------------------------------------------------

/// What the person's settings allow: `local_only` is the project's switch for keeping
/// everything on the machine, `web` the answer to "AI may access the internet".
pub fn web_gate(local_only: bool, web: Option<&str>) -> Result<(), String> {
    if local_only {
        return Err("not allowed: this project keeps everything on this machine (local only)".into());
    }
    match web {
        Some("1" | "on" | "true") => Ok(()),
        Some(_) => Err("not allowed: the person turned off \"AI may access the internet\". Do not retry; work from the files and ask them for the document".into()),
        None => Err("not allowed yet: the person has not answered \"AI may access the internet\". Ask them to turn it on in the AI settings, or to attach the document".into()),
    }
}

fn read_web(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let url = a["url"].as_str().ok_or("`url` is required")?;
    let local_only = super::ui::connect::policy_flag(&c.ed.model, "egress.local_only", false);
    web_gate(local_only, c.ed.model.ai_policy(WEB_KEY).ok().flatten().as_deref())?;
    let got = fetch(url, &WebLimits::default())?;
    if !got.pages.is_empty() {
        let ex = Extracted {
            page_count: got.pages.len(),
            pages: got.pages,
            ..Default::default()
        };
        return pages_reply(c.max_chars, &got.final_url, &ex, &a["pages"]);
    }
    let mut o = Out::new(c.max_chars);
    o.put("url", &json!(got.final_url));
    o.put("status", &json!(got.status));
    o.put("content_type", &json!(got.content_type));
    if let Some(t) = &got.title {
        o.put("title", &json!(t));
    }
    if got.truncated {
        o.put("truncated", &json!(true));
    }
    o.put_text("text", &got.text);
    o.put("cite", &json!("cite as url and a short exact quote from the text"));
    Ok(Done {
        reply: o.finish(),
        images: vec![],
    })
}

pub struct WebLimits {
    pub max_bytes: usize,
    pub max_chars: usize,
    pub secs: u64,
    /// Local and private addresses: refused for the model, open for tests.
    pub allow_local: bool,
}

impl Default for WebLimits {
    fn default() -> Self {
        WebLimits {
            max_bytes: WEB_BYTES_MAX,
            max_chars: WEB_TEXT_MAX,
            secs: WEB_SECS,
            allow_local: false,
        }
    }
}

#[derive(Debug, Default)]
pub struct Fetched {
    pub final_url: String,
    pub status: u16,
    pub content_type: String,
    pub title: Option<String>,
    pub text: String,
    /// A PDF: text per page.
    pub pages: Vec<String>,
    pub truncated: bool,
}

#[cfg(target_arch = "wasm32")]
pub fn fetch(_url: &str, _lim: &WebLimits) -> Result<Fetched, String> {
    Err("read_web is not available in the browser build: a page cannot read other sites (CORS). Use the desktop editor, or attach the document".into())
}

/// The target must be http(s) on a public host, at every redirect.
#[cfg(not(target_arch = "wasm32"))]
fn check_target(url: &str, allow_local: bool) -> Result<(), String> {
    let key = ddc_ai::egress::consent_key(url).map_err(|e| e.to_string())?;
    let authority = key.split_once("://").map_or("", |t| t.1);
    let host = match authority.strip_prefix('[') {
        Some(r) => r.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    };
    if !allow_local && is_private_host(host) {
        return Err(format!("refused: {host} is a local or private address"));
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn is_private_host(host: &str) -> bool {
    use std::net::IpAddr;
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified(),
        Ok(IpAddr::V6(ip)) => {
            let s0 = ip.segments()[0];
            ip.is_loopback() || ip.is_unspecified() || s0 & 0xfe00 == 0xfc00 || s0 & 0xffc0 == 0xfe80
        }
        Err(_) => host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") || host.ends_with(".internal"),
    }
}

/// One GET per hop, redirects followed by hand so each hop is checked; no cookies are kept.
#[cfg(not(target_arch = "wasm32"))]
pub fn fetch(url: &str, lim: &WebLimits) -> Result<Fetched, String> {
    use std::io::Read;
    use std::time::Duration;
    let tls = native_tls::TlsConnector::new().map_err(|e| format!("tls: {e}"))?;
    let agent = ureq::AgentBuilder::new()
        .tls_connector(std::sync::Arc::new(tls))
        .redirects(0)
        .timeout(Duration::from_secs(lim.secs))
        .user_agent("ddc-editor")
        .build();
    let mut cur = url.trim().to_string();
    for _ in 0..=WEB_HOPS {
        check_target(&cur, lim.allow_local)?;
        let resp = match agent.get(&cur).set("Accept", "text/html, text/plain, application/pdf;q=0.9, */*;q=0.1").call() {
            Ok(r) => r,
            Err(ureq::Error::Status(code, _)) => return Err(format!("HTTP {code}")),
            Err(e) => return Err(format!("request failed: {e}")),
        };
        let status = resp.status();
        if (300..400).contains(&status) {
            let to = resp.header("location").ok_or("redirect without a location")?;
            cur = join_location(&cur, to)?;
            continue;
        }
        let content_type = resp.content_type().to_ascii_lowercase();
        let mut bytes = Vec::new();
        resp.into_reader()
            .take(lim.max_bytes as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("read failed: {e}"))?;
        let mut cut = bytes.len() > lim.max_bytes;
        bytes.truncate(lim.max_bytes);
        let mut out = Fetched {
            final_url: cur,
            status,
            content_type: content_type.clone(),
            ..Default::default()
        };
        if content_type.contains("pdf") || bytes.starts_with(b"%PDF") {
            if cut {
                return Err(format!("the PDF is larger than {} MB", lim.max_bytes >> 20));
            }
            out.pages = attach::extract(Kind::Pdf, &bytes)?.pages;
            return Ok(out);
        }
        let textual = content_type.is_empty()
            || content_type.starts_with("text/")
            || ["json", "xml", "xhtml"].iter().any(|t| content_type.contains(t));
        if !textual {
            return Err(format!("not a readable document: {content_type}"));
        }
        let raw = attach::decode_text(&bytes);
        let (title, text) = if content_type.contains("html") || (content_type.is_empty() && raw.trim_start().starts_with('<')) {
            html_to_text(&raw)
        } else {
            (None, raw)
        };
        out.title = title;
        out.text = if text.chars().count() > lim.max_chars {
            cut = true;
            text.chars().take(lim.max_chars).collect()
        } else {
            text
        };
        out.truncated = cut;
        return Ok(out);
    }
    Err("too many redirects".into())
}

#[cfg(not(target_arch = "wasm32"))]
fn join_location(base: &str, to: &str) -> Result<String, String> {
    if to.contains("://") {
        return Ok(to.to_string());
    }
    let (scheme, rest) = base.split_once("://").ok_or("bad address")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let root = format!("{scheme}://{}", &rest[..end]);
    if let Some(p) = to.strip_prefix("//") {
        return Ok(format!("{scheme}://{p}"));
    }
    if to.starts_with('/') {
        return Ok(format!("{root}{to}"));
    }
    let path = rest[end..].split(['?', '#']).next().unwrap_or("");
    let dir = path.rfind('/').map_or("/", |i| &path[..=i]);
    Ok(format!("{root}{dir}{to}"))
}

/// Readable text of an HTML page: no scripts or styles, blocks on their own lines.
pub fn html_to_text(html: &str) -> (Option<String>, String) {
    let lower = html.to_ascii_lowercase();
    let title = lower.find("<title").and_then(|i| {
        let s = html[i..].find('>')? + i + 1;
        let e = lower[s..].find("</title")? + s;
        Some(collapse(&decode_entities(&html[s..e]))).filter(|t| !t.is_empty())
    });
    let mut out = String::with_capacity(html.len() / 2);
    let mut i = 0;
    while i < html.len() {
        let Some(lt) = html[i..].find('<') else {
            out.push_str(&html[i..]);
            break;
        };
        out.push_str(&html[i..i + lt]);
        i += lt;
        if html[i..].starts_with("<!--") {
            i = html[i..].find("-->").map_or(html.len(), |e| i + e + 3);
            continue;
        }
        let Some(gt) = html[i..].find('>') else { break };
        let tag = lower[i + 1..i + gt].trim_start_matches('/');
        let name: String = tag.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        i += gt + 1;
        if matches!(name.as_str(), "script" | "style" | "title" | "noscript" | "svg" | "head" | "template") && !lower[..i].ends_with("/>") {
            let close = format!("</{name}");
            i = lower[i..].find(&close).map_or(html.len(), |e| i + e);
            i = html[i..].find('>').map_or(html.len(), |e| i + e + 1);
        } else if matches!(
            name.as_str(),
            "p" | "div" | "br" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "section" | "article" | "table" | "ul" | "ol" | "pre" | "hr" | "header" | "footer"
        ) {
            out.push('\n');
        } else if matches!(name.as_str(), "td" | "th") {
            out.push(' ');
        }
    }
    let text = decode_entities(&out);
    let lines: Vec<String> = text.lines().map(collapse).filter(|l| !l.is_empty()).collect();
    (title, lines.join("\n"))
}

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let decoded = rest.find(';').filter(|&e| e <= 10).and_then(|e| {
            let ch = match &rest[1..e] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => ' ',
                n if n.starts_with("#x") || n.starts_with("#X") => char::from_u32(u32::from_str_radix(&n[2..], 16).ok()?)?,
                n if n.starts_with('#') => char::from_u32(n[1..].parse().ok()?)?,
                _ => return None,
            };
            Some((ch, e + 1))
        });
        match decoded {
            Some((ch, n)) => {
                out.push(ch);
                rest = &rest[n..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// Two pages, Helvetica, one line each.
    pub(crate) fn two_page_pdf() -> Vec<u8> {
        let stream = |t: &str| format!("BT /F1 12 Tf 60 700 Td ({t}) Tj ET");
        let (s1, s2) = (stream("Concrete C30/37 page one"), stream("Rebar B500B page two"));
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 /MediaBox [0 0 595 842] >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F1 7 0 R >> >> >>".to_string(),
            format!("<< /Length {} >>\nstream\n{s1}\nendstream", s1.len()),
            "<< /Type /Page /Parent 2 0 R /Contents 6 0 R /Resources << /Font << /F1 7 0 R >> >> >>".to_string(),
            format!("<< /Length {} >>\nstream\n{s2}\nendstream", s2.len()),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offs = vec![];
        for (i, o) in objs.iter().enumerate() {
            offs.push(out.len());
            write!(out, "{} 0 obj\n{o}\nendobj\n", i + 1).unwrap();
        }
        let x = out.len();
        write!(out, "xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).unwrap();
        for o in offs {
            write!(out, "{o:010} 00000 n \n").unwrap();
        }
        write!(out, "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n", objs.len() + 1).unwrap();
        out
    }

    /// Serves `routes` (path -> (status, extra headers, content type, body)) and records
    /// each request head; stops after `n` requests.
    fn serve(n: usize, routes: Vec<(&'static str, u16, &'static str, &'static str, Vec<u8>)>) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(vec![]));
        let log = seen.clone();
        std::thread::spawn(move || {
            for _ in 0..n {
                let Ok((mut s, _)) = l.accept() else { return };
                let mut buf = [0u8; 4096];
                let k = s.read(&mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..k]).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                log.lock().unwrap().push(head);
                let (code, hdr, ct, body) = routes
                    .iter()
                    .find(|r| r.0 == path)
                    .map_or((404, "", "text/plain", &b"no"[..]), |r| (r.1, r.2, r.3, &r.4[..]));
                let _ = write!(s, "HTTP/1.1 {code} X\r\n{hdr}Content-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(body);
            }
        });
        (base, seen)
    }

    fn local() -> WebLimits {
        WebLimits {
            allow_local: true,
            ..Default::default()
        }
    }

    #[test]
    fn pdf_pages_come_back_with_their_numbers() {
        let ex = attach::extract(Kind::Pdf, &two_page_pdf()).unwrap();
        assert_eq!(ex.pages.len(), 2);
        assert!(ex.pages[0].contains("Concrete C30/37") && !ex.pages[0].contains("Rebar"), "{:?}", ex.pages);
        assert!(ex.pages[1].contains("Rebar B500B") && !ex.pages[1].contains("Concrete"), "{:?}", ex.pages);
        let r = pages_reply(20_000, "spec.pdf", &ex, &J::Null).unwrap().reply.text;
        let v: J = serde_json::from_str(&r).unwrap();
        assert_eq!(v["pages_total"], json!(2));
        assert!(v["p1"].as_str().unwrap().contains("Concrete"), "{r}");
        assert!(v["p2"].as_str().unwrap().contains("Rebar"), "{r}");
        let one = pages_reply(20_000, "spec.pdf", &ex, &json!(2)).unwrap().reply.text;
        assert!(one.contains("p2") && !one.contains("\"p1\""), "{one}");
        assert!(pages_reply(20_000, "spec.pdf", &ex, &json!(3)).is_err());
        assert!(pages_reply(20_000, "spec.pdf", &ex, &json!([2, 1])).is_err());
    }

    #[test]
    fn a_page_range_is_capped_per_call() {
        assert_eq!(page_range(&J::Null, 50).unwrap(), (1, PAGES_PER_CALL));
        assert_eq!(page_range(&json!([5, 100]), 50).unwrap(), (5, 5 + PAGES_PER_CALL - 1));
        assert_eq!(page_range(&json!([48, 60]), 50).unwrap(), (48, 50));
    }

    #[test]
    fn the_gate_refuses_unless_the_person_said_yes() {
        assert!(web_gate(false, Some("1")).is_ok());
        assert!(web_gate(false, None).unwrap_err().contains("not answered"));
        assert!(web_gate(false, Some("0")).unwrap_err().contains("turned off"));
        assert!(web_gate(true, Some("1")).unwrap_err().contains("local only"));
    }

    #[test]
    fn html_becomes_readable_text() {
        let h = "<html><head><title>Fire &amp; code</title><style>p{}</style></head><body><script>var a='<p>';</script>\
                 <h1>Clause 5</h1><p>Width   <b>1,2</b> m &#177; 0.1</p><!-- hidden --><ul><li>one</li><li>two</li></ul></body></html>";
        let (title, text) = html_to_text(h);
        assert_eq!(title.as_deref(), Some("Fire & code"));
        assert_eq!(text, "Clause 5\nWidth 1,2 m \u{b1} 0.1\none\ntwo");
    }

    #[test]
    fn fetch_reads_a_page_follows_a_redirect_and_keeps_no_cookies() {
        let (base, seen) = serve(
            5,
            vec![
                ("/old", 302, "Location: /page\r\nSet-Cookie: s=1\r\n", "text/plain", vec![]),
                ("/page", 200, "Set-Cookie: t=2\r\n", "text/html; charset=utf-8", b"<title>Norm</title><p>Door width 0.9 m</p>".to_vec()),
                ("/big", 200, "", "text/plain", vec![b'x'; 5000]),
                ("/bin", 200, "", "image/png", vec![1, 2, 3]),
            ],
        );
        let got = fetch(&format!("{base}/old"), &local()).unwrap();
        assert_eq!(got.final_url, format!("{base}/page"));
        assert_eq!(got.title.as_deref(), Some("Norm"));
        assert_eq!(got.text, "Door width 0.9 m");
        assert!(!got.truncated);
        let big = fetch(&format!("{base}/big"), &WebLimits { max_bytes: 1000, ..local() }).unwrap();
        assert!(big.truncated && big.text.len() == 1000);
        let chars = fetch(&format!("{base}/page"), &WebLimits { max_chars: 5, ..local() }).unwrap();
        assert!(chars.truncated && chars.text == "Door ");
        assert!(fetch(&format!("{base}/bin"), &local()).unwrap_err().contains("image/png"));
        let heads = seen.lock().unwrap().join("\n").to_ascii_lowercase();
        assert!(!heads.contains("cookie:"), "no cookie goes back: {heads}");
    }

    #[test]
    fn fetch_reads_a_pdf_by_page_and_errors_are_plain() {
        let (base, _) = serve(2, vec![("/spec.pdf", 200, "", "application/pdf", two_page_pdf())]);
        let got = fetch(&format!("{base}/spec.pdf"), &local()).unwrap();
        assert_eq!(got.pages.len(), 2);
        assert!(got.pages[1].contains("Rebar B500B"));
        assert_eq!(fetch(&format!("{base}/nope"), &local()).unwrap_err(), "HTTP 404");
    }

    #[test]
    fn the_model_cannot_reach_local_or_private_hosts() {
        let (base, seen) = serve(1, vec![("/", 200, "", "text/plain", b"secret".to_vec())]);
        for u in [base.as_str(), "http://localhost:1/", "http://192.168.1.1/", "http://169.254.169.254/", "http://[::1]/", "ftp://example.com/", "http://a@example.com/"] {
            assert!(fetch(u, &WebLimits::default()).is_err(), "{u}");
        }
        assert!(seen.lock().unwrap().is_empty(), "nothing was sent");
    }

    #[test]
    fn a_relative_redirect_joins_the_current_address() {
        assert_eq!(join_location("http://h:1/a/b?q=1", "/c").unwrap(), "http://h:1/c");
        assert_eq!(join_location("http://h/a/b", "c").unwrap(), "http://h/a/c");
        assert_eq!(join_location("http://h", "c").unwrap(), "http://h/c");
        assert_eq!(join_location("https://h/a", "//x/y").unwrap(), "https://x/y");
        assert_eq!(join_location("http://h/a", "https://z/").unwrap(), "https://z/");
    }
}
