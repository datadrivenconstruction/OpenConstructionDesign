// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The real `ddc-relay` binary with a tokens file, two WebSocket clients: both see one order,
//! a wrong token is denied, and the TCP option serves the same session.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde_json::{json, Value};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

struct Relay(Child);
impl Drop for Relay {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn start() -> (Relay, String, String) {
    let dir = std::env::temp_dir().join(format!("ddc_relay_bin_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let toks = dir.join("tokens.txt");
    std::fs::write(&toks, "# test\nsecret-ed editor\nsecret-view viewer\n").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_ddc-relay"))
        .args(["--ws", "127.0.0.1:0", "--tcp", "127.0.0.1:0", "--tokens"])
        .arg(&toks)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut addr = |want: &str| {
        let mut l = String::new();
        out.read_line(&mut l).unwrap();
        l.trim().strip_prefix(want).unwrap_or_else(|| panic!("{l}")).to_string()
    };
    let ws = addr("ws listening on ");
    let tcp = addr("tcp listening on ");
    (Relay(child), ws, tcp)
}

fn client(ws: &str, token: &str, user: &str) -> Ws {
    let (mut s, _) = tungstenite::connect(format!("ws://{ws}")).unwrap();
    if let MaybeTlsStream::Plain(t) = s.get_mut() {
        t.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    }
    s.send(Message::text(json!({"t": "hello", "token": token, "user": user, "since": 0}).to_string())).unwrap();
    s
}

/// Next frame of kind `t`.
fn next(s: &mut Ws, t: &str) -> Value {
    loop {
        let m = s.read().unwrap();
        let v: Value = serde_json::from_str(m.to_text().unwrap()).unwrap();
        if v["t"] == t {
            return v;
        }
    }
}

#[test]
fn the_binary_orders_edits_for_websocket_and_tcp_clients() {
    let (_relay, ws, tcp) = start();
    let mut bad = client(&ws, "wrong", "x");
    assert_eq!(next(&mut bad, "denied")["reason"], "bad token");
    let mut a = client(&ws, "secret-ed", "a");
    let mut b = client(&ws, "secret-ed", "b");
    assert_eq!(next(&mut a, "welcome")["role"], "editor");
    assert_eq!(next(&mut b, "welcome")["role"], "editor");
    let mut t = TcpStream::connect(&tcp).unwrap();
    t.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    writeln!(t, "{}", json!({"t": "hello", "token": "secret-view", "user": "v", "since": 0})).unwrap();
    let mut tl = BufReader::new(t.try_clone().unwrap()).lines();
    for (s, n) in [(&mut a, 1), (&mut b, 2)] {
        s.send(Message::text(json!({"t": "submit", "local": 1, "claims": [], "env": {"n": n}}).to_string())).unwrap();
    }
    let on_a = [next(&mut a, "seq"), next(&mut a, "seq")];
    let on_b = [next(&mut b, "seq"), next(&mut b, "seq")];
    assert_eq!(on_a, on_b);
    assert_eq!((on_a[0]["seq"].as_u64(), on_a[1]["seq"].as_u64()), (Some(1), Some(2)));
    let mut seen = Vec::new();
    while seen.len() < 2 {
        let v: Value = serde_json::from_str(&tl.next().unwrap().unwrap()).unwrap();
        if v["t"] == "seq" {
            seen.push(v);
        }
    }
    assert_eq!(seen, on_a.to_vec(), "the TCP viewer sees the same order");
}
