// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A session joined with the project's [`Identity`]: ordinary edits travel as changed rows. The
//! relay's order decides: of two edits that meet, made without seeing each other, the first one
//! stays on every peer and the author of the other is told ([`Lost`]).

use std::collections::BTreeMap;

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
    /// Content hash: the same model state.
    pub state: String,
    /// This person's saved copy and running program ([`ddc_relay::slots`]).
    pub copy: String,
    pub tab: String,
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
    /// An undo refused: the same was changed since.
    Undo { items: Vec<String> },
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

fn dangling(model: &Model) -> i64 {
    model
        .sql()
        .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| {
            r.get(0)
        })
        .unwrap_or(0)
}

/// Writes `d`; false and nothing changed when it cannot be applied or would leave a row pointing
/// at one that is gone.
fn put(model: &mut Model, d: &RowDelta) -> bool {
    let before = dangling(model);
    if model.live_put(d).is_err() {
        return false;
    }
    if dangling(model) > before {
        let _ = model.live_put(&d.inverse());
        return false;
    }
    true
}

/// An own edit the relay has not ordered yet.
struct Own {
    local: u64,
    delta: RowDelta,
    /// In the model now.
    on: bool,
}

/// An ordered row edit.
struct Done {
    user: String,
    delta: RowDelta,
    kept: bool,
    undone: bool,
    undoable: bool,
}

#[derive(Default)]
pub(super) struct Sync {
    /// Joined with an identity.
    pub on: bool,
    /// Participant number of the relay; 0: none.
    pub slot: u16,
    watching: bool,
    pending: Vec<Own>,
    done: BTreeMap<u64, Done>,
    undo_sent: Vec<u64>,
    lost: Vec<Lost>,
    /// The model was replaced or cannot be noted: the session cannot go on.
    broken: Option<String>,
}

impl Peer {
    /// Whether ordinary edits travel in this session.
    pub fn shares_edits(&self) -> bool {
        self.sync.on
    }

    /// Why the session cannot go on.
    pub fn broken(&self) -> Option<&str> {
        self.sync.broken.as_deref()
    }

    /// What did not get into the shared model since the last call.
    pub fn take_lost(&mut self) -> Vec<Lost> {
        std::mem::take(&mut self.sync.lost)
    }

    /// Sends what the model was changed by since the last call; the first call starts noting.
    pub fn send_own(&mut self, model: &mut Model, claims: &[&str]) {
        if !self.sync.on || self.sync.broken.is_some() || !self.welcomed {
            return;
        }
        if !self.sync.watching {
            let slot = (self.sync.slot > 0).then_some(self.sync.slot);
            match model.live_watch(slot) {
                Ok(()) => self.sync.watching = true,
                Err(e) => self.sync.broken = Some(e.to_string()),
            }
            return;
        }
        if !model.live_watching() {
            self.sync.broken = Some("replaced".into());
            return;
        }
        let d = match model.live_take() {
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
        if d.rows.is_empty() {
            return;
        }
        if self.role != Role::Editor {
            self.sync.lost.push(Lost::NotShared {
                items: items(&d),
                why: "viewer".into(),
            });
            return;
        }
        let delta = match encode(&d) {
            Ok(w) => w,
            Err(why) => {
                self.sync.lost.push(Lost::NotShared {
                    items: items(&d),
                    why,
                });
                return;
            }
        };
        self.next_local += 1;
        let claims = claims.iter().map(|c| c.to_string()).collect();
        let env = LiveEdit::Rows {
            rows_base: self.applied,
            delta,
        };
        if write_up(
            &mut self.out,
            &Up::Submit {
                local: self.next_local,
                claims,
                env,
            },
        )
        .is_err()
        {
            self.lost_link = true;
        }
        self.sync.pending.push(Own {
            local: self.next_local,
            delta: d,
            on: true,
        });
    }

    /// Takes back this person's newest kept edit, when nothing later changed the same.
    pub fn undo_rows(&mut self, model: &Model) -> Result<bool, String> {
        let me = self.user.as_str();
        let target = self.sync.done.iter().rev().find(|(seq, e)| {
            e.user == me && e.kept && e.undoable && !e.undone && !self.sync.undo_sent.contains(seq)
        });
        let Some((&seq, e)) = target else {
            return Ok(false);
        };
        if self
            .sync
            .done
            .range(seq + 1..)
            .any(|(_, l)| l.kept && meet(model, &e.delta, &l.delta))
        {
            let items = items(&e.delta);
            self.sync.lost.push(Lost::Undo { items });
            return Ok(false);
        }
        self.next_local += 1;
        let up = Up::Submit {
            local: self.next_local,
            claims: vec![],
            env: LiveEdit::Undo { undo: seq },
        };
        write_up(&mut self.out, &up)?;
        self.sync.undo_sent.push(seq);
        Ok(true)
    }

    fn rewind_own(&mut self, model: &mut Model) {
        for p in self.sync.pending.iter().rev().filter(|p| p.on) {
            if let Err(e) = model.live_put(&p.delta.inverse()) {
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
                    .any(|q| !q.on && meet(model, p, &q.delta));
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
    fn under_own(&mut self, model: &mut Model, by: &str, d: &RowDelta) -> bool {
        self.rewind_own(model);
        let ok = put(model, d);
        self.reapply_own(model, by, ok.then_some(d));
        ok
    }

    /// Who made an edit this one meets without having seen it. Alike on every peer.
    fn rival(&self, model: &Model, base: u64, user: &str, d: &RowDelta) -> Option<String> {
        self.sync
            .done
            .range(base.saturating_add(1)..)
            .find(|(_, e)| (e.kept != (e.user == user)) && meet(model, d, &e.delta))
            .map(|(_, e)| e.user.clone())
    }

    /// The row edit or undo ordered as `seq`; false: kept out on every peer.
    pub(super) fn ordered(
        &mut self,
        model: &mut Model,
        seq: u64,
        user: &str,
        local: u64,
        edit: &LiveEdit,
    ) -> bool {
        match edit {
            LiveEdit::Rows { rows_base, delta } => {
                let d = decode(delta);
                let rival = self.rival(model, *rows_base, user, &d);
                let mine = user == self.user
                    && self.sync.pending.first().is_some_and(|p| p.local == local);
                let kept = if mine {
                    let on = self.sync.pending[0].on;
                    if let (true, Some(by)) = (on, &rival) {
                        self.rewind_own(model);
                        self.sync.pending.remove(0);
                        self.reapply_own(model, by, Some(&d));
                        self.sync.lost.push(Lost::Conflict {
                            by: by.clone(),
                            items: items(&d),
                        });
                    } else {
                        self.sync.pending.remove(0);
                    }
                    on && rival.is_none()
                } else {
                    rival.is_none() && self.under_own(model, user, &d)
                };
                self.sync.done.insert(
                    seq,
                    Done {
                        user: user.into(),
                        delta: d,
                        kept,
                        undone: false,
                        undoable: true,
                    },
                );
                kept
            }
            LiveEdit::Undo { undo } => {
                let inverse = self.sync.done.get(undo).filter(|e| {
                    e.user == user
                        && e.kept
                        && e.undoable
                        && !e.undone
                        && !self
                            .sync
                            .done
                            .range(undo + 1..)
                            .any(|(_, l)| l.kept && meet(model, &e.delta, &l.delta))
                });
                let inverse = inverse.map(|e| e.delta.inverse());
                let kept = inverse
                    .as_ref()
                    .is_some_and(|d| self.under_own(model, user, d));
                if kept {
                    if let Some(e) = self.sync.done.get_mut(undo) {
                        e.undone = true;
                    }
                } else if user == self.user {
                    let items = self
                        .sync
                        .done
                        .get(undo)
                        .map(|e| items(&e.delta))
                        .unwrap_or_default();
                    self.sync.lost.push(Lost::Undo { items });
                }
                if let Some(delta) = inverse {
                    self.sync.done.insert(
                        seq,
                        Done {
                            user: user.into(),
                            delta,
                            kept,
                            undone: false,
                            undoable: false,
                        },
                    );
                }
                kept
            }
            LiveEdit::Env(env) => {
                self.rewind_own(model);
                let ok = model.apply_envelope(env).is_ok();
                // noted like an edit of this person: it is not one
                if self.sync.watching {
                    let _ = model.live_take();
                }
                self.reapply_own(model, user, None);
                ok
            }
        }
    }

    /// The relay refused an own row edit.
    pub(super) fn refused_own(&mut self, model: &mut Model, local: u64, why: &str) {
        let Some(i) = self.sync.pending.iter().position(|p| p.local == local) else {
            return;
        };
        self.rewind_own(model);
        let p = self.sync.pending.remove(i);
        self.reapply_own(model, "", None);
        self.sync.lost.push(Lost::NotShared {
            items: items(&p.delta),
            why: why.into(),
        });
    }

    pub(super) fn pending_rows(&self) -> usize {
        self.sync.pending.len()
    }
}
