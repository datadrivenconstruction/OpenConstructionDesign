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

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::mpsc::Receiver;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ddc_ops::Envelope;
pub use ddc_relay::{Role, Tokens};
pub use sync::{Identity, Lost, Resume, WireDelta};

#[path = "live_sync.rs"]
mod sync;

use crate::Model;

/// What the relay orders: an edit, or taking back one of the sender's own earlier edits.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum LiveEdit {
    /// Global seq of the edit to take back; peers ignore it unless the sender made that edit.
    Undo { undo: u64 },
    /// Rows the author's editor changed, on the state after seq `rows_base`.
    Rows { rows_base: u64, by: String, delta: sync::WireDelta },
    Env(Envelope),
}

pub type Up = ddc_relay::Up<LiveEdit>;
pub type Down = ddc_relay::Down<LiveEdit>;

/// One ordered entry as this peer applied it.
struct Entry {
    user: String,
    edit: LiveEdit,
    /// In the model now.
    on: bool,
    undone: bool,
}

/// An in-process relay on TCP (LAN host, tests); `ddc-relay` serves the same hub on WebSocket.
#[cfg(not(target_arch = "wasm32"))]
pub struct Relay {
    pub addr: SocketAddr,
}

#[cfg(not(target_arch = "wasm32"))]
impl Relay {
    pub fn start(bind: &str, tokens: Tokens) -> std::io::Result<Relay> {
        let hub = Arc::new(Mutex::new(ddc_relay::Hub::default()));
        let addr = ddc_relay::serve_tcp(bind, hub, Arc::new(tokens))?;
        Ok(Relay { addr })
    }
}

/// One editing session's connection. Applies sequenced envelopes to the caller's model.
pub struct Peer {
    out: crate::live_wire::Out,
    /// Raw incoming frames; parsed as they are pumped.
    rx: Receiver<String>,
    /// The relay refused the token (seen while pumping in the browser, where joining does not block).
    denied: Option<String>,
    pub role: Role,
    /// Last global seq applied to the model (persist it to resume after a reconnect).
    pub applied: u64,
    next_local: u64,
    user: String,
    /// Own edits shown before the relay ordered them: (local id, envelope, applied now).
    pending: Vec<(u64, Envelope, bool)>,
    pub refused: Vec<(u64, String)>,
    pub presence: BTreeMap<String, ([f64; 3], Vec<String>)>,
    /// Element key → user holding it.
    pub claims: BTreeMap<String, String>,
    /// Colour slots people chose (sent with their presence).
    pub colors: BTreeMap<String, u32>,
    /// Own chosen colour slot, sent with every presence frame.
    pub color: Option<u32>,
    /// Ordered entries after `base` (the `since` this peer joined with).
    log: Vec<Entry>,
    base: u64,
    /// Own entries an undo was already sent for.
    undo_sent: Vec<u64>,
    /// The relay has let this peer in.
    welcomed: bool,
    /// The connection ended.
    lost_link: bool,
    sync: sync::Sync,
    url: String,
    token: String,
}

impl Peer {
    /// Newline-delimited TCP to `addr` (LAN, in-process relays).
    pub fn connect(addr: SocketAddr, token: &str, user: &str, since: u64) -> Result<Peer, String> {
        Peer::connect_url(&format!("tcp://{addr}"), token, user, since)
    }

    /// `ws://` / `wss://` (TLS) URL of a relay, or `tcp://host:port`. Check
    /// [`crate::live_wire::insecure`] first: the token travels in the first frame.
    pub fn connect_url(url: &str, token: &str, user: &str, since: u64) -> Result<Peer, String> {
        Peer::open(url, token, user, since, None)
    }

    /// [`Peer::connect_url`] for a project: the relay lets in only the same project in the same
    /// state, and ordinary edits travel ([`Peer::send_own`]).
    pub fn connect_for(url: &str, token: &str, user: &str, since: u64, id: &Identity) -> Result<Peer, String> {
        Peer::open(url, token, user, since, Some(id))
    }

    fn open(url: &str, token: &str, user: &str, since: u64, id: Option<&Identity>) -> Result<Peer, String> {
        let (mut out, lines) = crate::live_wire::open(url)?;
        let mut i = id.cloned().unwrap_or_default();
        if i.author.is_empty() {
            i.author = format!("{}|{}", i.copy, i.tab);
        }
        let hello = Up::Hello {
            token: token.into(),
            user: user.into(),
            since,
            copy: i.copy.clone(),
            tab: i.tab.clone(),
            project: i.project.clone(),
            state: i.state.clone(),
            epoch: i.epoch,
        };
        write_up(&mut out, &hello)?;
        let mut peer = Peer {
            out,
            rx: lines,
            denied: None,
            role: Role::Viewer,
            applied: since,
            next_local: 0,
            user: user.into(),
            pending: Vec::new(),
            refused: Vec::new(),
            presence: BTreeMap::new(),
            claims: BTreeMap::new(),
            colors: BTreeMap::new(),
            color: None,
            log: Vec::new(),
            base: since,
            undo_sent: Vec::new(),
            welcomed: false,
            lost_link: false,
            sync: sync::Sync { on: id.is_some(), id: i, ..Default::default() },
            url: url.into(),
            token: token.into(),
        };
        // the browser cannot block: its welcome (or denial) arrives with a later pump
        if cfg!(target_arch = "wasm32") {
            return Ok(peer);
        }
        match peer.next(Some(Duration::from_secs(10))) {
            Some(Down::Welcome { role, slot, top }) => {
                peer.role = role;
                peer.sync.slot = slot;
                peer.sync.top = top;
                peer.welcomed = true;
                Ok(peer)
            }
            Some(Down::Denied { reason }) => Err(reason),
            other => Err(format!("no welcome: {other:?}")),
        }
    }

    /// Why the relay refused this peer, once it has said so.
    pub fn denied(&self) -> Option<&str> {
        self.denied.as_deref()
    }

    /// Next well-formed frame: waits up to `wait` where threads may block, else only what is in.
    fn next(&mut self, wait: Option<Duration>) -> Option<Down> {
        loop {
            #[cfg(not(target_arch = "wasm32"))]
            let line = match wait {
                Some(w) => match self.rx.recv_timeout(w) {
                    Ok(l) => l,
                    Err(e) => {
                        self.lost_link |= e == std::sync::mpsc::RecvTimeoutError::Disconnected;
                        return None;
                    }
                },
                None => match self.rx.try_recv() {
                    Ok(l) => l,
                    Err(e) => {
                        self.lost_link |= e == std::sync::mpsc::TryRecvError::Disconnected;
                        return None;
                    }
                },
            };
            #[cfg(target_arch = "wasm32")]
            let line = {
                let _ = wait;
                self.rx.try_recv().ok()?
            };
            if let Ok(d) = serde_json::from_str::<Down>(&line) {
                return Some(d);
            }
        }
    }

    /// Whether the connection ended.
    pub fn lost_link(&self) -> bool {
        self.lost_link
    }

    /// Sends an edit; it reaches the model only through [`Peer::pump`], in global order.
    pub fn submit(&mut self, env: &Envelope, claims: &[&str]) -> Result<u64, String> {
        self.next_local += 1;
        let claims = claims.iter().map(|c| c.to_string()).collect();
        let up = Up::Submit { local: self.next_local, claims, env: LiveEdit::Env(env.clone()) };
        write_up(&mut self.out, &up)?;
        Ok(self.next_local)
    }

    /// Optimistic edit: applied to `model` at once, sent to the relay, and rebased as an intent
    /// over every earlier edit the relay orders first. Not applied (and not sent) if refused now.
    pub fn edit(&mut self, model: &mut Model, env: &Envelope, claims: &[&str]) -> Result<u64, String> {
        model.apply_envelope(env).map_err(|e| e.to_string())?;
        match self.submit(env, claims) {
            Ok(local) => {
                self.pending.push((local, env.clone(), true));
                Ok(local)
            }
            Err(e) => {
                let _ = model.undo();
                Err(e)
            }
        }
    }

    /// Takes back this peer's newest ordered edit not yet taken back: everyone undoes it in the
    /// relay's order and re-applies the later edits of all users over it. `None`: nothing to undo.
    pub fn undo_mine(&mut self) -> Result<Option<u64>, String> {
        let me = self.user.clone();
        let Some(i) = self.log.iter().rposition(|e| {
            e.user == me && !e.undone && matches!(e.edit, LiveEdit::Env(_))
        }).filter(|i| !self.undo_sent.contains(&(self.base + *i as u64 + 1))) else {
            return Ok(None);
        };
        let target = self.base + i as u64 + 1;
        self.next_local += 1;
        let up = Up::Submit { local: self.next_local, claims: vec![], env: LiveEdit::Undo { undo: target } };
        write_up(&mut self.out, &up)?;
        self.undo_sent.push(target);
        Ok(Some(target))
    }

    /// Applies one ordered entry under the (already rewound) pending edits; false: refused.
    fn apply_ordered(&mut self, model: &mut Model, user: String, edit: LiveEdit) -> bool {
        let ok = match &edit {
            LiveEdit::Env(env) => model.apply_envelope(env).is_ok(),
            LiveEdit::Undo { undo } => self.take_back(model, &user, *undo),
            // only a session with an identity takes rows
            LiveEdit::Rows { .. } => false,
        };
        let on = ok && matches!(edit, LiveEdit::Env(_));
        self.log.push(Entry { user, edit, on, undone: false });
        ok
    }

    /// Undoes entry `seq` and everything after it, then re-applies the later ones as intents.
    fn take_back(&mut self, model: &mut Model, user: &str, seq: u64) -> bool {
        let Some(i) = seq.checked_sub(self.base + 1).map(|i| i as usize) else { return false };
        let ok = self.log.get(i).is_some_and(|e| {
            e.user == user && !e.undone && matches!(e.edit, LiveEdit::Env(_))
        });
        if !ok {
            return false;
        }
        for e in self.log[i..].iter_mut().rev() {
            if e.on {
                let _ = model.undo();
                e.on = false;
            }
        }
        self.log[i].undone = true;
        for e in self.log[i + 1..].iter_mut() {
            if let (LiveEdit::Env(env), false) = (&e.edit, e.undone) {
                e.on = model.apply_envelope(env).is_ok();
            }
        }
        true
    }

    /// Own edits not yet ordered by the relay.
    pub fn pending(&self) -> usize {
        self.pending.len() + self.pending_rows()
    }

    fn rewind(&mut self, model: &mut Model) {
        for (_, _, on) in self.pending.iter_mut().rev() {
            if *on {
                let _ = model.undo();
                *on = false;
            }
        }
    }

    fn reapply(&mut self, model: &mut Model) {
        for (_, env, on) in self.pending.iter_mut() {
            *on = model.apply_envelope(env).is_ok();
        }
    }

    pub fn release(&mut self, claims: &[&str]) -> Result<(), String> {
        let claims = claims.iter().map(|c| c.to_string()).collect();
        write_up(&mut self.out, &Up::Release { claims })
    }

    pub fn presence(&mut self, cursor: [f64; 3], selection: Vec<String>) -> Result<(), String> {
        write_up(&mut self.out, &Up::Presence { cursor, selection, color: self.color })
    }

    /// Applies everything received, waiting up to `wait` until seq `until` has been applied.
    /// Returns the seqs whose envelope the model refused (identically on every peer).
    pub fn pump(&mut self, model: &mut Model, until: u64, wait: Duration) -> Vec<u64> {
        let mut rejected = Vec::new();
        self.send_own(model, &[]);
        loop {
            // another project may be open now: nothing of the others goes into it
            if self.sync.broken.is_some() {
                return rejected;
            }
            let Some(d) = self.next((self.applied < until).then_some(wait)) else { return rejected };
            match d {
                Down::Seq { seq, user, local, env } if seq == self.applied + 1 && self.sync.on => {
                    self.send_own(model, &[]);
                    if self.sync.broken.is_some() {
                        return rejected;
                    }
                    if !self.ordered(model, seq, &user, local, &env) {
                        rejected.push(seq);
                    }
                    self.log.push(Entry { user, edit: env, on: false, undone: false });
                    self.applied = seq;
                    self.release_held(model);
                    self.flush();
                }
                Down::Seq { seq, user, local, env } if seq == self.applied + 1 => {
                    // the ordered edit goes under the own pending ones, which then rebase on it
                    self.rewind(model);
                    let mine = user == self.user;
                    if !self.apply_ordered(model, user, env) {
                        rejected.push(seq);
                    }
                    if mine && self.pending.first().is_some_and(|p| p.0 == local) {
                        self.pending.remove(0);
                    }
                    self.reapply(model);
                    self.applied = seq;
                }
                Down::Seq { .. } => {}
                Down::Refused { local, reason } => {
                    self.refused_own(model, local, &reason);
                    if self.pending.iter().any(|p| p.0 == local) {
                        self.rewind(model);
                        self.pending.retain(|p| p.0 != local);
                        self.reapply(model);
                    }
                    self.refused.push((local, reason));
                }
                Down::Presence { user, cursor, selection, color } => {
                    match color {
                        Some(c) => self.colors.insert(user.clone(), c),
                        None => self.colors.remove(&user),
                    };
                    self.presence.insert(user, (cursor, selection));
                }
                Down::Claims { held } => self.claims = held,
                Down::Left { user } => {
                    self.presence.remove(&user);
                }
                Down::Session { epoch } => self.sync.id.epoch = epoch,
                Down::Welcome { role, slot, top } => {
                    self.role = role;
                    self.sync.slot = slot;
                    self.sync.top = top;
                    self.welcomed = true;
                    self.send_own(model, &[]);
                }
                Down::Denied { reason } => self.denied = Some(reason),
            }
        }
    }
}

fn write_up(s: &mut crate::live_wire::Out, up: &Up) -> Result<(), String> {
    let line = serde_json::to_string(up).map_err(|e| e.to_string())?;
    s.send(&line)
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "live_sync_tests.rs"]
mod sync_tests;
