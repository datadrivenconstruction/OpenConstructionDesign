// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A session joined with the project's [`Identity`]: ordinary edits travel as changed rows, an
//! undo being an edit like any other. The relay's order decides: of two edits that meet, made
//! without seeing each other, the first one stays on every peer and the author of the other is
//! told ([`Lost`]). Own edits not yet sent wait here and can be kept on disk ([`Resume`]).

use std::collections::BTreeMap;
use std::sync::mpsc::Receiver;

use rusqlite::types::Value;
use serde::{Deserialize, Serialize};

use super::{write_up, LiveEdit, Peer, Role, Up};
use crate::live_rows::{RowDelta, RowEdit};
use crate::{Error, Model};

/// What a relay compares before it lets a peer in, and what numbers its new elements.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    /// `meta.project_uid`: the same for every copy of one project.
    pub project: String,
    /// Content hash of the state the session started from.
    pub state: String,
    /// This person's saved copy and running program ([`ddc_relay::slots`]).
    pub copy: String,
    pub tab: String,
    /// Tells this participant's edits from others', names being free to repeat.
    pub author: String,
    /// The relay's log, when joining it again.
    pub epoch: u64,
}

impl Model {
    /// Project and state of this model; `copy` and `tab` are the caller's to fill.
    pub fn live_identity(&mut self) -> Result<Identity, Error> {
        self.live_prepare()?;
        let project = self.db.query_row(
            "SELECT CAST(value AS TEXT) FROM meta WHERE key='project_uid'",
            [],
            |r| r.get(0),
        )?;
        let state = format!("{:016x}", self.content_hash()?);
        Ok(Identity {
            project,
            state,
            ..Identity::default()
        })
    }
}

/// A change of this person that did not get into the shared model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lost {
    /// Someone else (`by`) changed the same first.
    Conflict { by: String, items: Vec<String> },
    /// The relay refused it, or a session does not share what was changed.
    NotShared { items: Vec<String>, why: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Cell {
    N,
    I(i64),
    R(f64),
    T(String),
    B(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WireRow {
    t: String,
    r: i64,
    old: Option<Vec<Cell>>,
    new: Option<Vec<Cell>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WireDelta {
    cols: BTreeMap<String, Vec<String>>,
    rows: Vec<WireRow>,
}

fn cells(v: &Option<Vec<Value>>) -> Result<Option<Vec<Cell>>, String> {
    let Some(v) = v else { return Ok(None) };
    v.iter()
        .map(|x| match x {
            Value::Null => Ok(Cell::N),
            Value::Integer(i) => Ok(Cell::I(*i)),
            // JSON has no such number: the peers would drop the whole frame
            Value::Real(f) if !f.is_finite() => Err("a number is infinite".to_string()),
            Value::Real(f) => Ok(Cell::R(*f)),
            Value::Text(t) => Ok(Cell::T(t.clone())),
            Value::Blob(b) => Ok(Cell::B(b.clone())),
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

fn values(v: &Option<Vec<Cell>>) -> Option<Vec<Value>> {
    v.as_ref().map(|v| {
        v.iter()
            .map(|x| match x {
                Cell::N => Value::Null,
                Cell::I(i) => Value::Integer(*i),
                Cell::R(f) => Value::Real(*f),
                Cell::T(t) => Value::Text(t.clone()),
                Cell::B(b) => Value::Blob(b.clone()),
            })
            .collect()
    })
}

fn encode(d: &RowDelta) -> Result<WireDelta, String> {
    let rows = d
        .rows
        .iter()
        .map(|r| {
            Ok(WireRow {
                t: r.table.clone(),
                r: r.rowid,
                old: cells(&r.old)?,
                new: cells(&r.new)?,
            })
        })
        .collect::<Result<_, String>>()?;
    Ok(WireDelta {
        cols: d.cols.clone(),
        rows,
    })
}

fn decode(w: &WireDelta) -> RowDelta {
    let rows = w
        .rows
        .iter()
        .map(|r| RowEdit {
            table: r.t.clone(),
            rowid: r.r,
            old: values(&r.old),
            new: values(&r.new),
        })
        .collect();
    RowDelta {
        cols: w.cols.clone(),
        rows,
        refused: Default::default(),
    }
}

/// `table #id` of the rows of an edit, for a message.
fn items(d: &RowDelta) -> Vec<String> {
    let mut v: Vec<String> = d
        .rows
        .iter()
        .filter(|r| r.table != "meta")
        .map(|r| format!("{} #{}", r.table, r.rowid))
        .collect();
    v.truncate(6);
    v
}

/// Whether the two edits write the same; an unreadable pair counts as meeting.
fn meet(model: &Model, a: &RowDelta, b: &RowDelta) -> bool {
    model.live_meet(a, b).map_or(true, |v| !v.is_empty())
}

/// Writes `d`; false and nothing changed when it cannot be applied or would leave a row pointing
/// at one that is gone.
fn put(model: &mut Model, d: &RowDelta) -> bool {
    model.live_unlocked(|m| {
        if m.live_put(d).is_err() {
            return false;
        }
        if m.live_dangles(d).unwrap_or(true) {
            let _ = m.live_put(&d.inverse());
            return false;
        }
        true
    })
}

/// An own edit the relay has not ordered yet.
struct Own {
    local: u64,
    /// The last seq applied when it was made.
    base: u64,
    claims: Vec<String>,
    delta: RowDelta,
    /// In the model now.
    on: bool,
    /// Written to the present connection.
    sent: bool,
    /// Waits for the log to reach `base` before it goes back into the model.
    held: bool,
}

/// An ordered row edit.
struct Done {
    author: String,
    user: String,
    delta: RowDelta,
    kept: bool,
}

/// What must survive a closed program: the own edits not yet ordered and where the log stood.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Resume {
    pub url: String,
    pub epoch: u64,
    /// Content hash the session started from, and of the model holding these edits.
    pub state: String,
    pub seen: String,
    pub copy: String,
    pub author: String,
    pub applied: u64,
    next_local: u64,
    pending: Vec<(u64, u64, WireDelta)>,
    done: Vec<(u64, String, String, bool, WireDelta)>,
}

#[derive(Default)]
pub(super) struct Sync {
    /// Joined with an identity.
    pub on: bool,
    pub id: Identity,
    /// Participant number of the relay; 0: none.
    pub slot: u16,
    /// Newest seq the relay had when it let this peer in.
    pub top: u64,
    watching: bool,
    pending: Vec<Own>,
    done: BTreeMap<u64, Done>,
    lost: Vec<Lost>,
    /// The model was replaced or cannot be noted: the session cannot go on.
    pub broken: Option<String>,
}

impl Sync {
    pub(super) fn new(on: bool, id: Identity) -> Sync {
        Sync { on, id, ..Sync::default() }
    }
}

impl Peer {
    /// Whether ordinary edits travel in this session.
    pub fn shares_edits(&self) -> bool {
        self.sync.on
    }

    /// Why the session cannot go on. Nothing more is written to the model once it is set.
    pub fn broken(&self) -> Option<&str> {
        self.sync.broken.as_deref()
    }

    /// What did not get into the shared model since the last call.
    pub fn take_lost(&mut self) -> Vec<Lost> {
        std::mem::take(&mut self.sync.lost)
    }

    /// Takes what the model was changed by since the last call and sends what can be sent; the
    /// first call starts noting.
    pub fn send_own(&mut self, model: &mut Model, claims: &[&str]) {
        if !self.sync.on || self.sync.broken.is_some() {
            return;
        }
        if !self.sync.watching {
            if !self.welcomed {
                return;
            }
            let viewer = self.role != Role::Editor;
            let slot = (self.sync.slot > 0).then_some(self.sync.slot);
            let started = model.live_watch(slot).and_then(|()| {
                if viewer {
                    model.live_view_only()
                } else {
                    Ok(())
                }
            });
            match started {
                Ok(()) => self.sync.watching = true,
                Err(e) => self.sync.broken = Some(e.to_string()),
            }
            self.flush();
            return;
        }
        if !model.live_watching() {
            self.sync.broken = Some("replaced".into());
            return;
        }
        let taken = model
            .live_take()
            .and_then(|d| model.live_note_mine(&d).map(|()| d));
        let d = match taken {
            Ok(d) => d,
            Err(e) => {
                self.sync.broken = Some(e.to_string());
                return;
            }
        };
        if !d.refused.is_empty() {
            let items = d.refused.iter().cloned().collect();
            self.sync.lost.push(Lost::NotShared {
                items,
                why: String::new(),
            });
        }
        if !d.rows.is_empty() {
            self.next_local += 1;
            let claims = claims.iter().map(|c| c.to_string()).collect();
            self.sync.pending.push(Own {
                local: self.next_local,
                base: self.applied,
                claims,
                delta: d,
                on: true,
                sent: false,
                held: false,
            });
        }
        self.flush();
    }

    /// Sends the waiting edits, in order, once the log is caught up.
    pub(super) fn flush(&mut self) {
        if self.lost_link || !self.welcomed || self.applied < self.sync.top {
            return;
        }
        let author = self.sync.id.author.clone();
        let mut bad = vec![];
        for p in self.sync.pending.iter_mut().filter(|p| p.on && !p.sent) {
            let delta = match encode(&p.delta) {
                Ok(w) => w,
                Err(why) => {
                    bad.push((p.local, why));
                    continue;
                }
            };
            let env = LiveEdit::Rows {
                rows_base: p.base,
                by: author.clone(),
                delta,
            };
            if write_up(
                &mut self.out,
                &Up::Submit {
                    local: p.local,
                    claims: p.claims.clone(),
                    env,
                },
            )
            .is_err()
            {
                self.lost_link = true;
                break;
            }
            p.sent = true;
        }
        for (local, why) in bad {
            if let Some(i) = self.sync.pending.iter().position(|p| p.local == local) {
                let p = self.sync.pending.remove(i);
                self.sync.lost.push(Lost::NotShared {
                    items: items(&p.delta),
                    why,
                });
            }
        }
        // dropped by a conflict before it left: reported then, nothing to wait for
        self.sync.pending.retain(|p| p.on || p.sent || p.held);
    }

    /// Drops the connection; edits go on being noted.
    pub fn cut(&mut self) {
        struct Gone;
        impl crate::live_wire::Wire for Gone {
            fn send(&mut self, _: &str) -> Result<(), String> {
                Err("connection closed".into())
            }
        }
        self.out = Box::new(Gone);
        self.rx = std::sync::mpsc::channel().1;
        self.lost_link = true;
        self.welcomed = false;
    }

    /// Takes a new connection to the same relay: the rest of the log comes, then the waiting
    /// edits go out.
    pub fn attach(&mut self, out: crate::live_wire::Out, rx: Receiver<String>) {
        self.out = out;
        self.rx = rx;
        self.lost_link = false;
        self.welcomed = false;
        for p in &mut self.sync.pending {
            p.sent = false;
        }
        let id = &self.sync.id;
        let hello = Up::Hello {
            token: self.token.clone(),
            user: self.user.clone(),
            since: self.applied,
            copy: id.copy.clone(),
            tab: id.tab.clone(),
            project: id.project.clone(),
            state: id.state.clone(),
            epoch: id.epoch,
        };
        if write_up(&mut self.out, &hello).is_err() {
            self.lost_link = true;
        }
    }

    pub fn reconnect(&mut self) -> Result<(), String> {
        let (out, rx) = crate::live_wire::open(&self.url)?;
        self.attach(out, rx);
        Ok(())
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Own edits waiting and where the log stands; `seen` is the caller's to fill.
    pub fn resume_state(&self) -> Resume {
        let pending = self.sync.pending.iter().filter(|p| p.on || p.held);
        let pending: Vec<_> = pending
            .filter_map(|p| Some((p.local, p.base, encode(&p.delta).ok()?)))
            .collect();
        let oldest = pending.iter().map(|p| p.1).min().unwrap_or(self.applied);
        let done = self.sync.done.range(oldest.saturating_add(1)..);
        let done = done.filter_map(|(s, e)| {
            Some((
                *s,
                e.author.clone(),
                e.user.clone(),
                e.kept,
                encode(&e.delta).ok()?,
            ))
        });
        Resume {
            url: self.url.clone(),
            epoch: self.sync.id.epoch,
            state: self.sync.id.state.clone(),
            seen: String::new(),
            copy: self.sync.id.copy.clone(),
            author: self.sync.id.author.clone(),
            applied: self.applied,
            next_local: self.next_local,
            pending,
            done: done.collect(),
        }
    }

    /// Takes up the edits of `r` before anything is pumped. `replay`: the model is at the start
    /// of the session, so the edits are written again and the whole log comes under them;
    /// otherwise the model already holds them.
    pub fn restore(&mut self, model: &mut Model, r: &Resume, replay: bool) {
        self.send_own(model, &[]);
        self.next_local = r.next_local;
        if !replay {
            for (seq, author, user, kept, w) in &r.done {
                let e = Done {
                    author: author.clone(),
                    user: user.clone(),
                    delta: decode(w),
                    kept: *kept,
                };
                self.sync.done.insert(*seq, e);
            }
        }
        for (local, base, w) in &r.pending {
            self.sync.pending.push(Own {
                local: *local,
                base: *base,
                claims: vec![],
                delta: decode(w),
                on: !replay,
                sent: false,
                held: replay,
            });
        }
        self.release_held(model);
    }

    /// Puts back the kept edits whose turn has come: an edit goes over the log it was made on,
    /// which may hold what it edits.
    pub(super) fn release_held(&mut self, model: &mut Model) {
        for p in self
            .sync
            .pending
            .iter_mut()
            .filter(|p| p.held && p.base <= self.applied)
        {
            p.held = false;
            p.on = put(model, &p.delta);
            if !p.on {
                self.sync.lost.push(Lost::NotShared {
                    items: items(&p.delta),
                    why: String::new(),
                });
            }
        }
    }

    fn rewind_own(&mut self, model: &mut Model) {
        for p in self.sync.pending.iter().rev().filter(|p| p.on) {
            if let Err(e) = model.live_unlocked(|m| m.live_put(&p.delta.inverse())) {
                self.sync.broken = Some(e.to_string());
            }
        }
    }

    /// Puts the own pending edits back over `theirs`; those that meet it, or one of their own
    /// that did, stay out.
    fn reapply_own(&mut self, model: &mut Model, by: &str, theirs: Option<&RowDelta>) {
        for i in 0..self.sync.pending.len() {
            if !self.sync.pending[i].on {
                continue;
            }
            let p = &self.sync.pending[i].delta;
            let clash = theirs.is_some_and(|t| meet(model, p, t))
                || self.sync.pending[..i]
                    .iter()
                    .any(|q| !q.on && !q.held && meet(model, p, &q.delta));
            if clash || !put(model, p) {
                self.sync.lost.push(Lost::Conflict {
                    by: by.to_string(),
                    items: items(p),
                });
                self.sync.pending[i].on = false;
            }
        }
    }

    /// Applies another's edit under the own pending ones.
    /// `others`: false for an own edit ordered before, which the waiting ones do not rival.
    fn under_own(&mut self, model: &mut Model, by: &str, d: &RowDelta, others: bool) -> bool {
        self.rewind_own(model);
        let ok = put(model, d);
        if ok {
            if let Err(e) = model.live_note_theirs(by, d) {
                self.sync.broken = Some(e.to_string());
            }
        }
        self.reapply_own(model, by, (ok && others).then_some(d));
        ok
    }

    /// Who made an edit this one meets without having seen it. Alike on every peer.
    fn rival(&self, model: &Model, base: u64, author: &str, d: &RowDelta) -> Option<String> {
        self.sync
            .done
            .range(base.saturating_add(1)..)
            .find(|(_, e)| (e.kept != (e.author == author)) && meet(model, d, &e.delta))
            .map(|(_, e)| e.user.clone())
    }

    /// The edit ordered as `seq`; false: kept out on every peer.
    pub(super) fn ordered(
        &mut self,
        model: &mut Model,
        seq: u64,
        user: &str,
        local: u64,
        edit: &LiveEdit,
    ) -> bool {
        match edit {
            LiveEdit::Rows {
                rows_base,
                by,
                delta,
            } => {
                let d = decode(delta);
                let rival = self.rival(model, *rows_base, by, &d);
                let mine = *by == self.sync.id.author
                    && self.sync.pending.first().is_some_and(|p| p.local == local);
                let kept = if mine {
                    let on = self.sync.pending[0].on;
                    match (on, &rival) {
                        (true, Some(other)) => {
                            self.rewind_own(model);
                            self.sync.pending.remove(0);
                            self.reapply_own(model, other, Some(&d));
                            self.sync.lost.push(Lost::Conflict {
                                by: other.clone(),
                                items: items(&d),
                            });
                        }
                        _ => {
                            self.sync.pending.remove(0);
                        }
                    }
                    on && rival.is_none()
                } else {
                    let others = *by != self.sync.id.author;
                    rival.is_none() && self.under_own(model, user, &d, others)
                };
                self.sync.done.insert(
                    seq,
                    Done {
                        author: by.clone(),
                        user: user.into(),
                        delta: d,
                        kept,
                    },
                );
                kept
            }
            // a shared session takes an undo as the rows it wrote
            LiveEdit::Undo { .. } => false,
            LiveEdit::Env(env) => {
                self.rewind_own(model);
                let ok = model.live_unlocked(|m| {
                    let ok = m.apply_envelope(env).is_ok();
                    // noted like an edit of this person: it is not one
                    if m.live_watching() {
                        let _ = m.live_take();
                    }
                    ok
                });
                self.reapply_own(model, user, None);
                ok
            }
        }
    }

    /// The relay refused an own edit.
    pub(super) fn refused_own(&mut self, model: &mut Model, local: u64, why: &str) {
        let Some(i) = self.sync.pending.iter().position(|p| p.local == local) else {
            return;
        };
        self.rewind_own(model);
        let p = self.sync.pending.remove(i);
        self.reapply_own(model, "", None);
        // undoing the step it left behind would write rows the others never got
        if let Err(e) = model.live_note_theirs("", &p.delta) {
            self.sync.broken = Some(e.to_string());
        }
        self.sync.lost.push(Lost::NotShared {
            items: items(&p.delta),
            why: why.into(),
        });
    }

    pub fn pending_rows(&self) -> usize {
        self.sync.pending.len()
    }
}
