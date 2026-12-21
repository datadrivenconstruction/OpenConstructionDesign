// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Hand placement of the marks a saved view derives by itself (room tags, level marks, grid
//! bubbles of a section or an elevation): the shift from the automatic place is kept per view and
//! mark, and applied where the view's drawing is finished, so the view, the sheet and every
//! rebuild show the same place. A mark the model no longer makes leaves its row unused.

#![allow(dead_code)]
use crate::phases::ViewKey;
use crate::{Error, Model, ViewPrim};
use rusqlite::{params, Connection};
use std::collections::BTreeMap;

type P = (f64, f64);

pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS view_hand(vkind TEXT NOT NULL, ref INTEGER NOT NULL, key TEXT NOT NULL,
            dx REAL NOT NULL, dy REAL NOT NULL, PRIMARY KEY(vkind, ref, key));",
    )?;
    Ok(())
}

/// The marks of `p` that can be placed by hand: (key, where it stands now).
pub fn view_handles(p: &ViewPrim) -> Vec<(String, P)> {
    match p {
        ViewPrim::RoomTag { room, pos, .. } => vec![(format!("room:{room}"), *pos)],
        ViewPrim::Level { name, b, .. } => vec![(format!("level:{name}"), *b)],
        ViewPrim::Grid { label, a, b, bubbles } => {
            let mut v = vec![];
            if bubbles.0 {
                v.push((format!("grid:{label}:a"), *a));
            }
            if bubbles.1 {
                v.push((format!("grid:{label}:b"), *b));
            }
            v
        }
        _ => vec![],
    }
}

fn shift(p: &mut ViewPrim, hands: &BTreeMap<String, P>) {
    let mv = |q: &mut P, k: String| {
        if let Some(d) = hands.get(&k) {
            q.0 += d.0;
            q.1 += d.1;
        }
    };
    match p {
        ViewPrim::RoomTag { room, pos, .. } => mv(pos, format!("room:{room}")),
        ViewPrim::Level { name, b, .. } => mv(b, format!("level:{name}")),
        ViewPrim::Grid { label, a, b, bubbles } => {
            if bubbles.0 {
                mv(a, format!("grid:{label}:a"));
            }
            if bubbles.1 {
                mv(b, format!("grid:{label}:b"));
            }
        }
        _ => {}
    }
}

impl Model {
    /// The hand shifts of a view, by mark key (m, added to the automatic place).
    pub fn view_hands(&self, v: ViewKey) -> Result<BTreeMap<String, P>, Error> {
        let (k, id) = v.parts();
        let mut st = self.db.prepare("SELECT key, dx, dy FROM view_hand WHERE vkind=?1 AND ref=?2")?;
        let rows = st.query_map(params![k, id], |r| Ok((r.get::<_, String>(0)?, (r.get::<_, f64>(1)?, r.get::<_, f64>(2)?))))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Without the fix: marks stay where the program put them.
    pub fn place_view_hands(&self, _v: ViewKey, _prims: &mut [ViewPrim]) -> Result<(), Error> {
        Ok(())
    }

    /// Sets the shift of marks of a view in one undo step: `None` gives a mark back to the
    /// program, a zero shift too. Returns how many marks changed.
    pub fn set_view_hands(&mut self, _v: ViewKey, _items: &[(String, Option<P>)]) -> Result<usize, Error> {
        Ok(0)
    }
}

#[cfg(test)]
#[path = "view_hand_tests.rs"]
mod tests;
