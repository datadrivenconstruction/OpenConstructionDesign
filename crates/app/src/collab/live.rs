// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Live session of an editor: own edits show at once and rebase on the relay's order
//! (`ddc_model::live::Peer`); the shell calls `tick` every frame. Live edits are not on the
//! editor's undo stack: in a shared session undo takes back own edits only (`Live::undo`).

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::Duration;

use web_time::Instant;

use ddc_model::live::{Identity, Lost, Peer, Resume, Role};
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

/// Between attempts to get a lost connection back.
const RETRY: Duration = Duration::from_secs(3);

type Opened = Result<(ddc_model::live_wire::Out, Receiver<String>), String>;

pub struct Live {
    peer: Peer,
    user: String,
    /// The connection being opened off the UI thread.
    opening: Option<Receiver<Opened>>,
    tried: Option<Instant>,
    /// Where edits not yet sent are kept: next to the project; none while it has no file.
    keep: Option<PathBuf>,
    /// Edits last written there.
    kept: usize,
    /// A kept file this session could not take up, moved out of the way.
    set_aside: Option<PathBuf>,
}

/// The file holding the edits of `project` that wait for the relay.
pub fn waiting_file(project: &Path) -> PathBuf {
    let mut p = project.as_os_str().to_owned();
    p.push(".live");
    PathBuf::from(p)
}

/// FNV-1a of the name: the same colour slot on every machine.
pub fn color_slot(user: &str, slots: usize) -> usize {
    let h = user.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    (h % slots.max(1) as u64) as usize
}

impl Live {
    /// `ws://` / `wss://` relay URL (or `tcp://host:port`).
    pub fn join_url(url: &str, token: &str, user: &str, since: u64) -> Result<Live, String> {
        Ok(Live::over(Peer::connect_url(url, token, user, since)?, user))
    }

    pub fn join(addr: SocketAddr, token: &str, user: &str, since: u64) -> Result<Live, String> {
        Ok(Live::over(Peer::connect(addr, token, user, since)?, user))
    }

    fn over(peer: Peer, user: &str) -> Live {
        Live { peer, user: user.into(), opening: None, tried: None, keep: None, kept: 0, set_aside: None }
    }

    /// Joins with the open project: only the same project in the same state is let in, and every
    /// edit of the editor travels. Edits kept from a lost connection to this relay are taken up.
    /// Nothing is written when refused.
    pub fn join_project(url: &str, token: &str, user: &str, ed: &mut Editor, since: u64) -> Result<Live, String> {
        let mut id: Identity = ed.model.live_identity().map_err(|e| e.to_string())?;
        let path = ed.project.path().map(|p| p.to_path_buf());
        id.copy = format!("{user}|{}", path.as_ref().map(|p| p.display().to_string()).unwrap_or_default());
        let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH);
        id.tab = now.map_or(0, |d| d.as_nanos()).to_string();
        let keep = path.as_deref().map(waiting_file);
        let found = keep.as_ref().is_some_and(|k| k.exists());
        let waiting: Option<Resume> = keep
            .as_ref()
            .and_then(|k| std::fs::read(k).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .filter(|r: &Resume| r.url == url);
        // usable: the file holds the edits already, or it is still where the session began
        let waiting = waiting.filter(|r| id.state == r.seen || id.state == r.state);
        let mut taken = None;
        if let Some(r) = &waiting {
            let replay = id.state != r.seen;
            let mut old = id.clone();
            (old.state, old.copy, old.author, old.epoch) = (r.state.clone(), r.copy.clone(), r.author.clone(), r.epoch);
            match Peer::connect_for(url, token, user, if replay { 0 } else { r.applied }, &old) {
                Ok(p) => taken = Some((p, replay)),
                // the relay was restarted: its log is gone for good
                Err(e) if e == "history-lost" => {}
                Err(e) => return Err(e),
            }
        }
        let used = taken.is_some();
        let mut peer = match taken {
            Some((mut p, replay)) => {
                if let Some(r) = &waiting {
                    p.restore(&mut ed.model, r, replay);
                }
                p
            }
            None => {
                let mut p = Peer::connect_for(url, token, user, since, &id)?;
                p.send_own(&mut ed.model, &[]);
                p
            }
        };
        ed.reload().map_err(|e| e.to_string())?;
        let mut set_aside = None;
        let mut keep = keep;
        // never written over: what it holds was not taken up
        if found && !used {
            if let Some(k) = &keep {
                let to = k.with_extension(format!("live-{}", id.tab));
                match std::fs::rename(k, &to) {
                    Ok(()) => set_aside = Some(to),
                    Err(_) => keep = None,
                }
            }
        }
        let mut live = Live::over(peer, user);
        live.keep = keep;
        live.set_aside = set_aside;
        live.kept = live.peer.pending_rows();
        Ok(live)
    }

    /// The kept file of an earlier session that was not taken up.
    pub fn set_aside(&self) -> Option<&Path> {
        self.set_aside.as_deref()
    }

    /// Writes the waiting edits next to the project, or removes the file when none wait.
    pub fn keep_waiting(&mut self, ed: &Editor) -> Result<(), String> {
        let Some(path) = &self.keep else { return Ok(()) };
        let n = self.peer.pending_rows();
        if n == 0 {
            if self.kept > 0 {
                let _ = std::fs::remove_file(path);
                self.kept = 0;
            }
            return Ok(());
        }
        let mut r = self.peer.resume_state();
        r.seen = format!("{:016x}", ed.model.content_hash().map_err(|e| e.to_string())?);
        let tmp = path.with_extension("live.tmp");
        let bytes = serde_json::to_vec(&r).map_err(|e| e.to_string())?;
        std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path)).map_err(|e| e.to_string())?;
        self.kept = n;
        Ok(())
    }

    /// Opens the connection again, off the UI thread where there are threads.
    fn retry(&mut self) {
        if let Some(rx) = &self.opening {
            match rx.try_recv() {
                Ok(Ok((out, lines))) => {
                    self.peer.attach(out, lines);
                    self.opening = None;
                }
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => self.opening = None,
                Err(TryRecvError::Empty) => {}
            }
            return;
        }
        if !self.peer.lost_link() || self.tried.is_some_and(|t| t.elapsed() < RETRY) {
            return;
        }
        self.tried = Some(Instant::now());
        let url = self.peer.url().to_string();
        let (tx, rx) = channel();
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || {
            let _ = tx.send(ddc_model::live_wire::open(&url));
        });
        #[cfg(target_arch = "wasm32")]
        let _ = tx.send(ddc_model::live_wire::open(&url));
        self.opening = Some(rx);
    }

    /// Edits waiting for the relay.
    pub fn waiting(&self) -> usize {
        self.peer.pending_rows()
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
        if self.peer.shares_edits() {
            self.retry();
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
            None => {
                let n = self.peer.pending_rows();
                // on disk while they cannot leave, and until they are gone
                if (self.peer.lost_link() && n != self.kept) || (n == 0 && self.kept > 0) {
                    self.keep_waiting(ed)?;
                }
                Ok(refused)
            }
        }
    }

    /// Takes back this person's newest edit in the session; it leaves the model when the relay
    /// orders the undo (next `tick`), with everyone's later edits re-applied over it.
    pub fn undo(&mut self, ed: &mut Editor) -> Result<bool, String> {
        // in a shared session an undo is an own edit like any other, sent with the next tick
        if self.peer.shares_edits() {
            let before = ed.model.change_head();
            ed.undo();
            return Ok(ed.model.change_head() != before);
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
