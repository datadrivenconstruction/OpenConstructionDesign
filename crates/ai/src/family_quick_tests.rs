// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Recorded replies over both wire protocols on a local socket: no key, no network.

use super::*;
use crate::family_draft::draft;
use crate::profile::{build_provider, Protocol};
use crate::EgressGuard;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Mutex;

const DESK: &str = "family Desk\ncategory furniture\nparam Width length type 1200mm\ntype \"Desk\" Width=1200mm\nextrude Board rect(0, 0, Width, 600mm) z(0, 40mm) mat(\"Oak\")\n";
const PROTOCOLS: [Protocol; 2] = [Protocol::ChatCompletions, Protocol::ContentBlocks];

fn sse(p: &Protocol, text: &str, stop: &str) -> String {
    let t = J::from(text);
    match p {
        Protocol::ChatCompletions => format!(
            "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":{t}}},\"finish_reason\":null}}]}}\n\n\
             data: {{\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"{stop}\"}}]}}\n\n\
             data: {{\"choices\":[],\"usage\":{{\"prompt_tokens\":1200,\"completion_tokens\":300}}}}\n\ndata: [DONE]\n\n"
        ),
        Protocol::ContentBlocks => format!(
            "event: message_start\ndata: {{\"type\":\"message_start\",\"message\":{{\"id\":\"m\",\"usage\":{{\"input_tokens\":1200,\"output_tokens\":1}}}}}}\n\n\
             event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"text\",\"text\":\"\"}}}}\n\n\
             event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":{t}}}}}\n\n\
             event: content_block_stop\ndata: {{\"type\":\"content_block_stop\",\"index\":0}}\n\n\
             event: message_delta\ndata: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"{stop}\"}},\"usage\":{{\"output_tokens\":300}}}}\n\n\
             event: message_stop\ndata: {{\"type\":\"message_stop\"}}\n\n"
        ),
    }
}

/// The body of one request; `None`: the client went away.
fn body_of(s: &mut std::net::TcpStream) -> Option<J> {
    let mut data = vec![];
    let mut buf = [0u8; 4096];
    loop {
        let n = s.read(&mut buf).ok().filter(|n| *n > 0)?;
        data.extend_from_slice(&buf[..n]);
        let Some(h) = data.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
        let head = String::from_utf8_lossy(&data[..h]).to_ascii_lowercase();
        let len: usize = head
            .lines()
            .find_map(|l| l.strip_prefix("content-length:").and_then(|v| v.trim().parse().ok()))
            .unwrap_or(0);
        if data.len() >= h + 4 + len {
            return serde_json::from_slice(&data[h + 4..h + 4 + len]).ok();
        }
    }
}

/// A server that plays `replies` in order; the request bodies as they came.
fn serve(p: &Protocol, replies: &[(&str, &str)]) -> (Link, Arc<Mutex<Vec<J>>>) {
    let replies: Vec<String> = replies.iter().map(|(t, s)| sse(p, t, s)).collect();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}/v1", l.local_addr().unwrap().port());
    let seen = Arc::new(Mutex::new(vec![]));
    let log = seen.clone();
    std::thread::spawn(move || {
        for body in replies {
            let Ok((mut s, _)) = l.accept() else { return };
            let Some(req) = body_of(&mut s) else { return };
            log.lock().unwrap().push(req);
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            let _ = s.write_all(head.as_bytes());
            let _ = s.write_all(body.as_bytes());
        }
    });
    let mut profile = crate::fake::profile();
    profile.base_url = base;
    profile.protocol = p.clone();
    profile.price_in_per_mtok = Some(1.0);
    profile.price_out_per_mtok = Some(5.0);
    let provider = build_provider(&profile, None, EgressGuard::default()).unwrap();
    (Link { provider, profile }, seen)
}

fn check(text: &str) -> Result<Drafted, Refusal> {
    draft(&json!({ "text": text }), &|_| None)
}

fn ask() -> Ask {
    Ask { brief: "a desk".into(), materials: vec!["Oak".into()], ..Ask::default() }
}

fn go(link: &Link) -> Ran {
    run(link, &ask(), &check, &CancelToken::new(), &mut |_| {})
}

fn end_word(p: &Protocol) -> &'static str {
    match p {
        Protocol::ChatCompletions => "stop",
        Protocol::ContentBlocks => "end_turn",
    }
}

fn bad_desk() -> String {
    DESK.replace("z(0, 40mm)", "z(0, Thick)")
}

#[test]
fn one_request_makes_a_draft_in_both_protocols() {
    for p in &PROTOCOLS {
        let fenced = format!("Here it is:\n```text\n{DESK}```\n");
        let (link, seen) = serve(p, &[(&fenced, end_word(p))]);
        let r = go(&link);
        assert_eq!(r.end.expect("a draft").text.trim(), DESK.trim(), "{p:?}");
        assert_eq!(r.steps.len(), 1);
        let s = &r.steps[0];
        assert_eq!((s.usage.input_tokens, s.usage.output_tokens), (1200, 300), "{p:?}");
        assert!((s.cost.unwrap() - 0.0027).abs() < 1e-9, "{s:?}");
        let body = seen.lock().unwrap()[0].clone();
        assert!(body["tools"].as_array().is_none_or(Vec::is_empty), "no tool list: {body}");
        assert!(body.to_string().contains("a desk"));
    }
}

#[test]
fn one_short_repair_edits_lines_in_both_protocols() {
    for p in &PROTOCOLS {
        let edit = "<<<<\n5| extrude Board rect(0, 0, Width, 600mm) z(0, Thick) mat(\"Oak\")\n====\nextrude Board rect(0, 0, Width, 600mm) z(0, 40mm) mat(\"Oak\")\n>>>>";
        let (link, seen) = serve(p, &[(&bad_desk(), end_word(p)), (edit, end_word(p))]);
        let r = go(&link);
        assert_eq!(r.end.expect("repaired").text.trim(), DESK.trim(), "{p:?}");
        assert_eq!(r.steps.len(), 2);
        let repair = seen.lock().unwrap()[1].to_string();
        assert!(repair.contains("unknown_ref") && repair.contains("Thick"), "{repair}");
        assert!(!repair.contains("a desk"), "the brief is not sent again: {repair}");
    }
}

#[test]
fn a_failed_repair_stops_after_two_requests_and_says_why() {
    for p in &PROTOCOLS {
        let same = "<<<<\ncategory furniture\n====\ncategory furniture\n>>>>";
        let (link, seen) = serve(p, &[(&bad_desk(), end_word(p)), (same, end_word(p)), (DESK, end_word(p))]);
        let r = go(&link);
        let why = r.end.unwrap_err();
        assert!(matches!(why, Why::Invalid(_)), "{why:?}");
        assert!(why.words().contains("unknown_ref"), "{}", why.words());
        assert_eq!((r.steps.len(), seen.lock().unwrap().len()), (2, 2), "never a third request");
    }
}

#[test]
fn a_cut_answer_is_not_a_draft() {
    for (p, stop) in [(Protocol::ChatCompletions, "length"), (Protocol::ContentBlocks, "max_tokens")] {
        let (link, _) = serve(&p, &[(DESK, stop)]);
        let r = go(&link);
        assert_eq!(r.end.unwrap_err(), Why::Cut);
        assert_eq!(r.steps.len(), 1, "the paid request is still counted");
    }
}

#[test]
fn no_answer_is_not_counted() {
    let provider = crate::fake::ScriptedProvider::new(vec![]);
    let r = go(&Link { provider, profile: crate::fake::profile() });
    assert!(r.end.is_err(), "{r:?}");
}

#[test]
fn the_request_stays_in_its_token_budget() {
    let long = |n: usize| (0..n).map(|i| format!("Material number {i} {}", "x".repeat(200))).collect::<Vec<_>>();
    let full = Ask { brief: "b".repeat(2000), materials: long(500), target: long(500), base: None };
    let small = tokens(&messages(&ask()));
    assert!(small <= 1800, "the bare request is {small} tokens");
    let most = tokens(&messages(&full));
    assert!(most <= 4000, "a project with many names makes it {most} tokens");
    let text = DESK.repeat(40);
    let findings = json!([{ "code": "unknown_ref", "msg": "no Thick", "hint": "", "excerpt": [{ "line": 5, "text": "extrude" }] }]);
    let fix = tokens(&repair_messages(&text, &findings));
    assert!(fix <= small + 150, "the repair is {fix} tokens");
}

#[test]
fn recipe_syntax_is_sent_when_it_is_needed() {
    let sent = |ask: &Ask| format!("{:?}", messages(ask)[0]).contains("Recipes and rights");
    assert!(!sent(&ask()));
    assert!(sent(&Ask { brief: "a desk, and add a recipe for it".into(), ..ask() }));
    assert!(sent(&Ask { base: Some("ddcf 3\nlicense CC0-1.0\nauthor \"A\"\nfamily Desk".into()), ..ask() }));
}

#[test]
fn edits_must_fit_exactly_once() {
    let t = "a\nb\nb\n";
    let e = |old: &str, new: &str| format!("<<<<\n{old}\n====\n{new}\n>>>>");
    assert_eq!(apply_edits(t, &e("a", "x\ny")).as_deref(), Some("x\ny\nb\nb\n"));
    assert_eq!(apply_edits(t, &e("b", "x")), None, "twice in the text");
    assert_eq!(apply_edits(t, &e("c", "x")), None, "not in the text");
    assert_eq!(apply_edits(t, "I fixed it"), None);
    assert_eq!(apply_edits(t, "<<<<\na\n====\nx"), None, "not closed");
    assert_eq!(apply_edits(t, &e("a\nb", "z")).as_deref(), Some("z\nb\n"));
}
