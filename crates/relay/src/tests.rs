// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use super::*;

fn relay() -> (Arc<Mutex<Hub>>, Arc<Tokens>) {
    let t = Tokens::from([("ed".to_string(), Role::Editor), ("view".to_string(), Role::Viewer)]);
    (Arc::new(Mutex::new(Hub::default())), Arc::new(t))
}

struct Tcp(TcpStream, std::io::Lines<BufReader<TcpStream>>);
impl Tcp {
    fn open(a: SocketAddr, token: &str, user: &str) -> Tcp {
        let s = TcpStream::connect(a).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut t = Tcp(s.try_clone().unwrap(), BufReader::new(s).lines());
        t.up(json!({"t": "hello", "token": token, "user": user, "since": 0}));
        t
    }
    fn up(&mut self, v: Value) {
        writeln!(self.0, "{v}").unwrap();
    }
    fn down(&mut self) -> Down<Value> {
        serde_json::from_str(&self.1.next().unwrap().unwrap()).unwrap()
    }
    /// Next frame of the wanted kind, skipping claim and presence updates.
    fn next_seq_or_refusal(&mut self) -> Down<Value> {
        loop {
            match self.down() {
                d @ (Down::Seq { .. } | Down::Refused { .. }) => return d,
                _ => {}
            }
        }
    }
}

#[test]
fn tcp_orders_for_everyone_and_refuses_viewers_and_claims() {
    let (hub, tokens) = relay();
    let a = serve_tcp("127.0.0.1:0", hub, tokens).unwrap();
    let mut bad = Tcp::open(a, "x", "x");
    assert_eq!(bad.down(), Down::Denied { reason: "bad token".into() });
    let mut p = Tcp::open(a, "ed", "p");
    let mut q = Tcp::open(a, "ed", "q");
    let mut v = Tcp::open(a, "view", "v");
    assert_eq!(v.down(), Down::Welcome { role: Role::Viewer, top: 0, slot: 0 });
    p.up(json!({"t": "submit", "local": 1, "claims": ["wall:1"], "env": {"n": 1}}));
    let want = Down::Seq { seq: 1, user: "p".into(), local: 1, env: json!({"n": 1}) };
    for c in [&mut p, &mut q, &mut v] {
        assert_eq!(c.next_seq_or_refusal(), want);
    }
    q.up(json!({"t": "submit", "local": 1, "claims": ["wall:1"], "env": {"n": 2}}));
    assert_eq!(q.next_seq_or_refusal(), Down::Refused { local: 1, reason: "locked: wall:1".into() });
    v.up(json!({"t": "submit", "local": 1, "claims": [], "env": {"n": 3}}));
    assert_eq!(v.next_seq_or_refusal(), Down::Refused { local: 1, reason: "viewer".into() });
    drop(p);
    while q.down() != (Down::Left { user: "p".into() }) {}
    // the author left: its claim is free again
    q.up(json!({"t": "submit", "local": 2, "claims": ["wall:1"], "env": {"n": 4}}));
    let got = q.next_seq_or_refusal();
    assert_eq!(got, Down::Seq { seq: 2, user: "q".into(), local: 2, env: json!({"n": 4}) });
}

#[cfg(feature = "ws")]
#[test]
fn websocket_peer_sees_tcp_peers_edits_in_the_same_order() {
    use tungstenite::Message;
    let (hub, tokens) = relay();
    let t = serve_tcp("127.0.0.1:0", hub.clone(), tokens.clone()).unwrap();
    let w = ws::serve_ws("127.0.0.1:0", hub, tokens).unwrap();
    let (mut sock, _) = tungstenite::connect(format!("ws://{w}")).unwrap();
    if let tungstenite::stream::MaybeTlsStream::Plain(s) = sock.get_mut() {
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    }
    let hello = json!({"t": "hello", "token": "ed", "user": "w", "since": 0});
    sock.send(Message::text(hello.to_string())).unwrap();
    type Ws = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>;
    fn read(sock: &mut Ws) -> Down<Value> {
        loop {
            let m = sock.read().unwrap();
            let d: Down<Value> = serde_json::from_str(m.to_text().unwrap()).unwrap();
            if matches!(d, Down::Seq { .. } | Down::Welcome { .. }) {
                return d;
            }
        }
    }
    assert_eq!(read(&mut sock), Down::Welcome { role: Role::Editor, top: 0, slot: 0 });
    let mut p = Tcp::open(t, "ed", "p");
    p.up(json!({"t": "submit", "local": 1, "claims": [], "env": "a"}));
    sock.send(Message::text(json!({"t": "submit", "local": 1, "claims": [], "env": "b"}).to_string()))
        .unwrap();
    let on_tcp = vec![p.next_seq_or_refusal(), p.next_seq_or_refusal()];
    let on_ws = vec![read(&mut sock), read(&mut sock)];
    assert_eq!(on_ws, on_tcp);
    assert!(matches!(on_ws[1], Down::Seq { seq: 2, .. }), "{on_ws:?}");
}

#[test]
fn a_named_copy_gets_its_number_back_after_a_drop() {
    let (hub, tokens) = relay();
    let a = serve_tcp("127.0.0.1:0", hub, tokens).unwrap();
    let join = |copy: &str, tab: &str| -> (Tcp, u16) {
        let s = TcpStream::connect(a).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut t = Tcp(s.try_clone().unwrap(), BufReader::new(s).lines());
        t.up(json!({"t": "hello", "token": "ed", "user": "u", "since": 0, "copy": copy, "tab": tab}));
        match t.down() {
            Down::Welcome { slot, .. } => (t, slot),
            d => panic!("{d:?}"),
        }
    };
    let (mut p, one) = join("file", "tab 1");
    p.up(json!({"t": "submit", "local": 1, "claims": [], "env": 1}));
    p.next_seq_or_refusal();
    p.0.shutdown(std::net::Shutdown::Both).unwrap();
    let (_q, two) = join("other", "tab 2");
    assert_ne!(one, two);
    let (_p, again) = join("file", "tab 1");
    assert_eq!((one, again), (1, 1));
}
