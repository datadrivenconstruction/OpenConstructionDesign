// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Live session of an editor: own edits show at once and rebase on the relay's order
//! (`ddc_model::live::Peer`); the shell calls `tick` every frame. Live edits are not on the
//! editor's undo stack: in a shared session undo takes back own edits only (`Live::undo`).

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::Duration;

use ddc_model::live::{Identity, Lost, Peer, Role};
use ddc_ops::Envelope;

use crate::editor::Editor;

/// One person in the session as the presence panel shows them.
#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub user: String,
    /// Stable per name: index into the theme's collaborator colours.
    pub slot: usize,
    pub cursor: [f64; 3],
    pub selection: Vec<String>,
    /// Elements this person holds; others' edits to them are refused.
    pub claims: Vec<String>,
}

pub struct Live {
    peer: Peer,
    user: String,
}

/// FNV-1a of the name: the same colour slot on every machine.
pub fn color_slot(user: &str, slots: usize) -> usize {
    let h = user.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    (h % slots.max(1) as u64) as usize
}

impl Live {
    /// `ws://` / `wss://` relay URL (or `tcp://host:port`).
    pub fn join_url(url: &str, token: &str, user: &str, since: u64) -> Result<Live, String> {
        Ok(Live { peer: Peer::connect_url(url, token, user, since)?, user: user.into() })
    }

    pub fn join(addr: SocketAddr, token: &str, user: &str, since: u64) -> Result<Live, String> {
        Ok(Live { peer: Peer::connect(addr, token, user, since)?, user: user.into() })
    }

    /// Joins with the open project: only the same project in the same state is let in, and every
    /// edit of the editor travels. Nothing is written when refused.
    pub fn join_project(url: &str, token: &str, user: &str, ed: &mut Editor, since: u64) -> Result<Live, String> {
        let mut id: Identity = ed.model.live_identity().map_err(|e| e.to_string())?;
        let path = ed.project.path().map(|p| p.display().to_string()).unwrap_or_default();
        id.copy = format!("{user}|{path}");
        let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH);
        id.tab = now.map_or(0, |d| d.as_nanos()).to_string();
        let mut peer = Peer::connect_for(url, token, user, since, &id)?;
        peer.send_own(&mut ed.model, &[]);
        ed.shared_undo = Some(0);
        Ok(Live { peer, user: user.into() })
    }

    /// What did not get into the shared model since the last call.
    pub fn take_lost(&mut self) -> Vec<Lost> {
        self.peer.take_lost()
    }

    pub fn lost_link(&self) -> bool {
        self.peer.lost_link()
    }

    /// Stops noting edits and gives the editor its own undo back.
    pub fn end(ed: &mut Editor) {
        ed.shared_undo = None;
        let _ = ed.model.live_unwatch();
    }

    pub fn role(&self) -> Role {
        self.peer.role
    }

    /// Last relay seq in the model: keep it with the file to resume after a reconnect.
    pub fn applied(&self) -> u64 {
        self.peer.applied
    }

    pub fn pending(&self) -> usize {
        self.peer.pending()
    }

    /// Own edit: in the model and on screen now, ordered by the relay later.
    pub fn edit(&mut self, ed: &mut Editor, env: &Envelope, claims: &[&str]) -> Result<u64, String> {
        let local = if self.peer.shares_edits() {
            self.peer.send_own(&mut ed.model, &[]);
            ed.model.apply_envelope(env).map_err(|e| e.to_string())?;
            self.peer.send_own(&mut ed.model, claims);
            0
        } else {
            self.peer.edit(&mut ed.model, env, claims)?
        };
        ed.reload().map_err(|e| e.to_string())?;
        Ok(local)
    }

    /// Takes in what arrived, waiting up to `wait` until seq `until` is applied; reloads the
    /// editor when the model changed. Returns seqs the model refused (alike on every peer).
    pub fn tick(&mut self, ed: &mut Editor, until: u64, wait: Duration) -> Result<Vec<u64>, String> {
        // an edit half done is not sent, and nothing is put under it
        if !ed.model.sql().is_autocommit() || crate::ai::apply_job::away() {
            return Ok(vec![]);
        }
        if let Some(n) = ed.shared_undo.as_mut().map(std::mem::take) {
            for _ in 0..n {
                self.peer.send_own(&mut ed.model, &[]);
                self.peer.undo_rows(&ed.model)?;
            }
        }
        let head = ed.model.change_head();
        let refused = self.peer.pump(&mut ed.model, until, wait);
        if let Some(why) = self.peer.denied() {
            return Err(why.to_string());
        }
        if ed.model.change_head() != head {
            ed.reload().map_err(|e| e.to_string())?;
        }
        match self.peer.broken() {
            Some(why) => Err(why.to_string()),
            None => Ok(refused),
        }
    }

    /// Takes back this person's newest edit in the session; it leaves the model when the relay
    /// orders the undo (next `tick`), with everyone's later edits re-applied over it.
    pub fn undo(&mut self, ed: &mut Editor) -> Result<bool, String> {
        if self.peer.shares_edits() {
            self.peer.send_own(&mut ed.model, &[]);
            return self.peer.undo_rows(&ed.model);
        }
        Ok(self.peer.undo_mine()?.is_some())
    }

    pub fn broken(&self) -> bool {
        self.peer.broken().is_some()
    }

    /// Colour slot shown to the others (sent with the next presence); none: from the name.
    pub fn set_color(&mut self, slot: Option<u32>) {
        self.peer.color = slot;
    }

    pub fn user(&self) -> &str {
        &self.user
    }

    pub fn show(&mut self, cursor: [f64; 3], selection: Vec<String>) -> Result<(), String> {
        self.peer.presence(cursor, selection)
    }

    pub fn release(&mut self, claims: &[&str]) -> Result<(), String> {
        self.peer.release(claims)
    }

    /// Edits of this session the relay refused: (local id, reason).
    pub fn denied(&self) -> bool {
        self.peer.denied().is_some()
    }

    pub fn refused(&self) -> &[(u64, String)] {
        &self.peer.refused
    }

    /// Everyone else in the session, by name, with what they point at and hold.
    pub fn people(&self, slots: usize) -> Vec<Person> {
        let mut held: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for (k, u) in &self.peer.claims {
            held.entry(u.as_str()).or_default().push(k.clone());
        }
        let mut names: Vec<&str> = self.peer.presence.keys().map(String::as_str).collect();
        names.extend(held.keys().copied());
        names.sort_unstable();
        names.dedup();
        names
            .into_iter()
            .filter(|n| *n != self.user)
            .map(|n| {
                let (cursor, selection) = self.peer.presence.get(n).cloned().unwrap_or_default();
                Person {
                    user: n.into(),
                    slot: self.peer.colors.get(n).map_or_else(|| color_slot(n, slots), |c| *c as usize % slots.max(1)),
                    cursor,
                    selection,
                    claims: held.get(n).cloned().unwrap_or_default(),
                }
            })
            .collect()
    }

    /// Who holds `key` (an element key such as `wall:12`), when it is not this session.
    pub fn holder(&self, key: &str) -> Option<&str> {
        self.peer.claims.get(key).map(String::as_str).filter(|u| *u != self.user)
    }
}
