// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Live co-editing over the command journal. A relay gives every submitted envelope one global
//! sequence number and sends it to all peers (the author included); every peer applies the
//! envelopes strictly in that order, so equal starting models converge. An envelope the model
//! refuses is refused on every peer alike. Element claims are exclusive per peer until released.
//! Transport: newline-delimited JSON over TCP (std only); TLS terminates in front of the relay.
//!
//! Design (slices after this one build on the same frames):
//! - Transport: the relay is one small process (no database, the log is the sequenced envelopes;
//!   fits a 3 GB VPS); WebSocket framing and TLS (reverse proxy) wrap these same JSON lines; on a
//!   LAN any app instance can host the relay for the others.
//! - Ordering: the relay's seq is the only order. A peer shows its own pending edits optimistically
//!   on top of the last applied seq and, on each incoming seq, rebases them as intents (envelopes
//!   use names/refs, not row ids); an intent the model refuses after rebase is reported, not forced.
//! - Conflicts: element claims (keys like `wall:<guid>`) are exclusive per peer; a submit touching
//!   another peer's claim is refused before sequencing; claims drop on release or disconnect.
//! - Presence: cursor and selection frames are relayed unsequenced; claims show who edits what.
//! - Offline/reconnect: a peer keeps `applied`; Hello{since} replays the missed seqs; offline edits
//!   queue locally and are submitted (rebased) after the catch-up.
//! - Permissions: the token decides the role; viewers receive everything and submit nothing.
//! - Security: per-project tokens (later signed, expiring); TLS mandatory beyond localhost.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use ddc_ops::Envelope;
use serde::{Deserialize, Serialize};

use crate::Model;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Viewer,
    Editor,
}

/// Peer → relay.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Up {
    /// First frame. `since`: the last global seq this peer already applied (reconnect).
    Hello { token: String, user: String, since: u64 },
    /// `claims`: element keys this edit needs exclusively; kept until `Release`.
    Submit { local: u64, claims: Vec<String>, env: Envelope },
    Release { claims: Vec<String> },
    /// Cursor / selection; relayed to the others, never sequenced.
    Presence { cursor: [f64; 3], selection: Vec<String> },
}

/// Relay → peer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Down {
    Welcome { role: Role, top: u64 },
    Seq { seq: u64, user: String, local: u64, env: Envelope },
    Refused { local: u64, reason: String },
    Presence { user: String, cursor: [f64; 3], selection: Vec<String> },
    Denied { reason: String },
}

#[derive(Default)]
struct Hub {
    log: Vec<(String, u64, Envelope)>,
    peers: Vec<(usize, TcpStream)>,
    locks: HashMap<String, usize>,
    next_id: usize,
}

fn send(s: &mut TcpStream, d: &Down) -> bool {
    let mut line = serde_json::to_string(d).unwrap_or_default();
    line.push('\n');
    s.write_all(line.as_bytes()).is_ok()
}

impl Hub {
    fn broadcast(&mut self, d: &Down, except: Option<usize>) {
        self.peers
            .retain_mut(|(id, s)| Some(*id) == except || send(s, d));
    }
}

/// A self-hostable relay: tokens map to roles; nothing else is stored but the sequenced log.
pub struct Relay {
    pub addr: SocketAddr,
}

impl Relay {
    pub fn start(bind: &str, tokens: BTreeMap<String, Role>) -> std::io::Result<Relay> {
        let listener = TcpListener::bind(bind)?;
        let addr = listener.local_addr()?;
        let hub = Arc::new(Mutex::new(Hub::default()));
        let tokens = Arc::new(tokens);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (hub, tokens) = (hub.clone(), tokens.clone());
                thread::spawn(move || serve(stream, &hub, &tokens));
            }
        });
        Ok(Relay { addr })
    }
}

fn serve(stream: TcpStream, hub: &Mutex<Hub>, tokens: &BTreeMap<String, Role>) {
    let Ok(mut out) = stream.try_clone() else { return };
    let mut lines = BufReader::new(stream).lines();
    let Some(Ok(first)) = lines.next() else { return };
    let Ok(Up::Hello { token, user, since }) = serde_json::from_str(&first) else {
        send(&mut out, &Down::Denied { reason: "hello expected".into() });
        return;
    };
    let Some(&role) = tokens.get(&token) else {
        send(&mut out, &Down::Denied { reason: "bad token".into() });
        return;
    };
    let id = {
        let mut h = hub.lock().unwrap();
        let id = h.next_id;
        h.next_id += 1;
        let top = h.log.len() as u64;
        send(&mut out, &Down::Welcome { role, top });
        // catch-up and joining the broadcast list happen under one lock: no seq is lost
        for (i, (u, local, env)) in h.log.iter().enumerate().skip(since as usize) {
            let d = Down::Seq { seq: i as u64 + 1, user: u.clone(), local: *local, env: env.clone() };
            send(&mut out, &d);
        }
        let Ok(s) = out.try_clone() else { return };
        h.peers.push((id, s));
        id
    };
    for line in lines {
        let Ok(line) = line else { break };
        let Ok(up) = serde_json::from_str::<Up>(&line) else { continue };
        let mut h = hub.lock().unwrap();
        match up {
            Up::Hello { .. } => {}
            Up::Submit { local, .. } if role != Role::Editor => {
                send(&mut out, &Down::Refused { local, reason: "viewer".into() });
            }
            Up::Submit { local, claims, env } => {
                if let Some(c) = claims.iter().find(|c| h.locks.get(c.as_str()).is_some_and(|o| *o != id)) {
                    send(&mut out, &Down::Refused { local, reason: format!("locked: {c}") });
                    continue;
                }
                for c in claims {
                    h.locks.insert(c, id);
                }
                h.log.push((user.clone(), local, env.clone()));
                let seq = h.log.len() as u64;
                h.broadcast(&Down::Seq { seq, user: user.clone(), local, env }, None);
            }
            Up::Release { claims } => {
                for c in claims {
                    if h.locks.get(&c) == Some(&id) {
                        h.locks.remove(&c);
                    }
                }
            }
            Up::Presence { cursor, selection } => {
                let d = Down::Presence { user: user.clone(), cursor, selection };
                h.broadcast(&d, Some(id));
            }
        }
    }
    let mut h = hub.lock().unwrap();
    h.peers.retain(|(p, _)| *p != id);
    h.locks.retain(|_, o| *o != id);
}

/// One editing session's connection. Applies sequenced envelopes to the caller's model.
pub struct Peer {
    out: TcpStream,
    rx: Receiver<Down>,
    pub role: Role,
    /// Last global seq applied to the model (persist it to resume after a reconnect).
    pub applied: u64,
    next_local: u64,
    pub refused: Vec<(u64, String)>,
    pub presence: BTreeMap<String, ([f64; 3], Vec<String>)>,
}

impl Peer {
    pub fn connect(addr: SocketAddr, token: &str, user: &str, since: u64) -> Result<Peer, String> {
        let mut out = TcpStream::connect(addr).map_err(|e| e.to_string())?;
        let hello = Up::Hello { token: token.into(), user: user.into(), since };
        write_up(&mut out, &hello)?;
        let (tx, rx) = channel();
        let inp = out.try_clone().map_err(|e| e.to_string())?;
        thread::spawn(move || {
            for line in BufReader::new(inp).lines() {
                let Ok(line) = line else { break };
                let Ok(d) = serde_json::from_str::<Down>(&line) else { continue };
                if tx.send(d).is_err() {
                    break;
                }
            }
        });
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Down::Welcome { role, .. }) => Ok(Peer {
                out,
                rx,
                role,
                applied: since,
                next_local: 0,
                refused: Vec::new(),
                presence: BTreeMap::new(),
            }),
            Ok(Down::Denied { reason }) => Err(reason),
            other => Err(format!("no welcome: {other:?}")),
        }
    }

    /// Sends an edit; it reaches the model only through [`Peer::pump`], in global order.
    pub fn submit(&mut self, env: &Envelope, claims: &[&str]) -> Result<u64, String> {
        self.next_local += 1;
        let claims = claims.iter().map(|c| c.to_string()).collect();
        let up = Up::Submit { local: self.next_local, claims, env: env.clone() };
        write_up(&mut self.out, &up)?;
        Ok(self.next_local)
    }

    pub fn release(&mut self, claims: &[&str]) -> Result<(), String> {
        let claims = claims.iter().map(|c| c.to_string()).collect();
        write_up(&mut self.out, &Up::Release { claims })
    }

    pub fn presence(&mut self, cursor: [f64; 3], selection: Vec<String>) -> Result<(), String> {
        write_up(&mut self.out, &Up::Presence { cursor, selection })
    }

    /// Applies everything received, waiting up to `wait` until seq `until` has been applied.
    /// Returns the seqs whose envelope the model refused (identically on every peer).
    pub fn pump(&mut self, model: &mut Model, until: u64, wait: Duration) -> Vec<u64> {
        let mut rejected = Vec::new();
        loop {
            let d = if self.applied >= until {
                match self.rx.try_recv() {
                    Ok(d) => d,
                    Err(_) => return rejected,
                }
            } else {
                match self.rx.recv_timeout(wait) {
                    Ok(d) => d,
                    Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                        return rejected
                    }
                }
            };
            match d {
                Down::Seq { seq, env, .. } if seq == self.applied + 1 => {
                    if model.apply_envelope(&env).is_err() {
                        rejected.push(seq);
                    }
                    self.applied = seq;
                }
                Down::Seq { .. } => {}
                Down::Refused { local, reason } => self.refused.push((local, reason)),
                Down::Presence { user, cursor, selection } => {
                    self.presence.insert(user, (cursor, selection));
                }
                Down::Welcome { .. } | Down::Denied { .. } => {}
            }
        }
    }
}

fn write_up(s: &mut TcpStream, up: &Up) -> Result<(), String> {
    let mut line = serde_json::to_string(up).map_err(|e| e.to_string())?;
    line.push('\n');
    s.write_all(line.as_bytes()).map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
