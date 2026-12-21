// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Relay for live co-editing. Every submitted envelope gets one global sequence number and is
//! sent to all peers, the author included; peers apply strictly in that order and converge.
//! The relay never parses envelopes (opaque JSON) and keeps nothing but the sequenced log.
//! Frames are JSON objects, one per line on TCP and one per text message on WebSocket.
//! Element claims are exclusive per peer until released or until the peer disconnects.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[cfg(feature = "ws")]
pub mod ws;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Viewer,
    Editor,
}

/// Access tokens and the role each one grants.
pub type Tokens = BTreeMap<String, Role>;

/// Peer → relay. `E` is the envelope: opaque here, typed in the editor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Up<E> {
    /// First frame. `since`: the last global seq this peer already applied (reconnect).
    Hello { token: String, user: String, since: u64 },
    /// `claims`: element keys this edit needs exclusively; kept until `Release`.
    Submit { local: u64, claims: Vec<String>, env: E },
    Release { claims: Vec<String> },
    /// Cursor and selection; relayed to the others, never sequenced.
    Presence {
        cursor: [f64; 3],
        selection: Vec<String>,
        /// Colour slot the person chose; none: derived from the name.
        #[serde(default)]
        color: Option<u32>,
    },
}

/// Relay → peer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Down<E> {
    Welcome { role: Role, top: u64 },
    Seq { seq: u64, user: String, local: u64, env: E },
    Refused { local: u64, reason: String },
    Presence {
        user: String,
        cursor: [f64; 3],
        selection: Vec<String>,
        #[serde(default)]
        color: Option<u32>,
    },
    /// Claims changed: element key → user, all current claims.
    Claims { held: BTreeMap<String, String> },
    Left { user: String },
    Denied { reason: String },
}

#[derive(Default)]
pub struct Hub {
    log: Vec<(String, u64, Value)>,
    peers: Vec<(usize, String, Sender<String>)>,
    locks: HashMap<String, usize>,
    next_id: usize,
}

fn line(d: &Down<Value>) -> String {
    serde_json::to_string(d).unwrap_or_default()
}

impl Hub {
    fn broadcast(&mut self, d: &Down<Value>, except: Option<usize>) {
        let l = line(d);
        self.peers.retain(|(id, _, tx)| Some(*id) == except || tx.send(l.clone()).is_ok());
    }

    fn claims(&mut self) {
        let user = |id: &usize| self.peers.iter().find(|p| p.0 == *id).map(|p| p.1.clone());
        let held = self
            .locks
            .iter()
            .map(|(k, id)| (k.clone(), user(id).unwrap_or_default()))
            .collect();
        self.broadcast(&Down::Claims { held }, None);
    }
}

/// One connection: `frames` yields incoming frames until the peer leaves; `out` takes outgoing ones.
pub fn session(frames: impl Iterator<Item = String>, out: Sender<String>, hub: &Mutex<Hub>, tokens: &Tokens) {
    let mut frames = frames;
    let deny = |reason: &str| {
        let _ = out.send(line(&Down::Denied { reason: reason.into() }));
    };
    let Some(first) = frames.next() else { return };
    let Ok(Up::Hello { token, user, since }) = serde_json::from_str::<Up<Value>>(&first) else {
        return deny("hello expected");
    };
    let Some(&role) = tokens.get(&token) else {
        return deny("bad token");
    };
    let id = {
        let mut h = hub.lock().unwrap();
        let id = h.next_id;
        h.next_id += 1;
        let _ = out.send(line(&Down::Welcome { role, top: h.log.len() as u64 }));
        // catch-up and joining the broadcast list under one lock: no seq is lost in between
        for (i, (u, local, env)) in h.log.iter().enumerate().skip(since as usize) {
            let d = Down::Seq { seq: i as u64 + 1, user: u.clone(), local: *local, env: env.clone() };
            let _ = out.send(line(&d));
        }
        h.peers.push((id, user.clone(), out.clone()));
        h.claims();
        id
    };
    for f in frames {
        let Ok(up) = serde_json::from_str::<Up<Value>>(&f) else { continue };
        let mut h = hub.lock().unwrap();
        match up {
            Up::Hello { .. } => {}
            Up::Submit { local, .. } if role != Role::Editor => {
                let _ = out.send(line(&Down::Refused { local, reason: "viewer".into() }));
            }
            Up::Submit { local, claims, env } => {
                if let Some(c) = claims.iter().find(|c| h.locks.get(c.as_str()).is_some_and(|o| *o != id)) {
                    let _ = out.send(line(&Down::Refused { local, reason: format!("locked: {c}") }));
                    continue;
                }
                let fresh = claims.iter().any(|c| !h.locks.contains_key(c));
                for c in claims {
                    h.locks.insert(c, id);
                }
                h.log.push((user.clone(), local, env.clone()));
                let seq = h.log.len() as u64;
                h.broadcast(&Down::Seq { seq, user: user.clone(), local, env }, None);
                if fresh {
                    h.claims();
                }
            }
            Up::Release { claims } => {
                let before = h.locks.len();
                for c in claims {
                    if h.locks.get(&c) == Some(&id) {
                        h.locks.remove(&c);
                    }
                }
                if h.locks.len() != before {
                    h.claims();
                }
            }
            Up::Presence { cursor, selection, color } => {
                let d = Down::Presence { user: user.clone(), cursor, selection, color };
                h.broadcast(&d, Some(id));
            }
        }
    }
    let mut h = hub.lock().unwrap();
    h.peers.retain(|p| p.0 != id);
    h.locks.retain(|_, o| *o != id);
    h.broadcast(&Down::Left { user }, None);
    h.claims();
}

/// Serves newline-delimited frames on `bind` (LAN, tests; TLS via a stream proxy). Returns the
/// bound address; `hub` may be shared with a WebSocket listener.
pub fn serve_tcp(bind: &str, hub: Arc<Mutex<Hub>>, tokens: Arc<Tokens>) -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind(bind)?;
    let addr = listener.local_addr()?;
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (hub, tokens) = (hub.clone(), tokens.clone());
            thread::spawn(move || tcp_conn(stream, &hub, &tokens));
        }
    });
    Ok(addr)
}

fn tcp_conn(stream: TcpStream, hub: &Mutex<Hub>, tokens: &Tokens) {
    let Ok(mut w) = stream.try_clone() else { return };
    let (tx, rx) = channel::<String>();
    thread::spawn(move || {
        for mut l in rx {
            l.push('\n');
            if w.write_all(l.as_bytes()).is_err() {
                break;
            }
        }
        let _ = w.shutdown(std::net::Shutdown::Both);
    });
    let frames = BufReader::new(stream).lines().map_while(Result::ok);
    session(frames, tx, hub, tokens);
}

#[cfg(test)]
mod tests;
