// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Hand placement of the marks a saved view derives by itself (room tags, level marks, grid
//! bubbles of a section or an elevation): the shift from the automatic place is kept per view and
//! mark, and applied where the view's drawing is finished, so the view, the sheet and every
//! rebuild show the same place. A mark the model no longer makes leaves its row unused.

use crate::ops::Inv;
use crate::phases::ViewKey;
use crate::{Error, Model, ViewPrim};
use rusqlite::types::Value;
use rusqlite::{params, Connection};
use std::collections::BTreeMap;

type P = (f64, f64);
type Rows = BTreeMap<(String, i64, String), P>;

const PUT: &str = "INSERT OR REPLACE INTO view_hand(vkind, ref, key, dx, dy) VALUES (?1,?2,?3,?4,?5)";
const DROP: &str = "DELETE FROM view_hand WHERE vkind=?1 AND ref=?2 AND key=?3";

fn rows_of(db: &Connection, schema: &str) -> Result<Rows, Error> {
    let there: i64 = db.query_row(
        &format!("SELECT count(*) FROM {schema}.sqlite_master WHERE type='table' AND name='view_hand'"),
        [],
        |r| r.get(0),
    )?;
    if there == 0 {
        return Ok(Rows::new());
    }
    let mut st = db.prepare(&format!("SELECT vkind, ref, key, dx, dy FROM {schema}.view_hand"))?;
    let rows = st.query_map([], |r| Ok(((r.get(0)?, r.get(1)?, r.get(2)?), (r.get(3)?, r.get(4)?))))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Shifts of a deleted view, and of the tag of a deleted room, go with it, so that whatever takes
/// the number next is not moved. Undo restores them.
pub(crate) fn prune(db: &Connection) -> Result<Inv, Error> {
    let mut inv = Inv::default();
    if !crate::rebar::has_table(db, "view_hand")? {
        return Ok(inv);
    }
    let gone: Vec<(String, i64, String, f64, f64)> = db
        .prepare_cached(
            "DELETE FROM view_hand WHERE (vkind='level' AND ref NOT IN (SELECT id FROM level)) \
             OR (vkind='view_def' AND ref NOT IN (SELECT id FROM view_def)) \
             OR (key LIKE 'room:%' AND CAST(substr(key, 6) AS INTEGER) NOT IN (SELECT id FROM room)) \
             RETURNING vkind, ref, key, dx, dy",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<Result<_, _>>()?;
    for (k, id, key, dx, dy) in gone {
        inv = inv.sql(PUT, vec![Value::Text(k), Value::Integer(id), Value::Text(key), Value::Real(dx), Value::Real(dy)]);
    }
    Ok(inv)
}

/// The view of a mark, and the room of a room tag, are the same element here and in the common base.
fn shared(db: &Connection, vkind: &str, id: i64, key: &str) -> Result<bool, Error> {
    let both = |table: &str, id: i64| -> Result<bool, Error> {
        Ok(db.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM main.{table} WHERE id=?1) AND EXISTS(SELECT 1 FROM base.{table} WHERE id=?1)"),
            [id],
            |r| r.get(0),
        )?)
    };
    let view = match vkind {
        "level" => both("level", id)?,
        "view_def" => both("view_def", id)?,
        _ => true,
    };
    Ok(match key.strip_prefix("room:").and_then(|r| r.parse().ok()) {
        Some(room) => view && both("room", room)?,
        None => view,
    })
}

/// Three-way merge of the marks of the attached `their` against `base`: (taken, not taken, inverse).
pub(crate) fn merge(db: &Connection, mut inv: Inv) -> Result<(usize, usize, Inv), Error> {
    let (mine, base, their) = (rows_of(db, "main")?, rows_of(db, "base")?, rows_of(db, "their")?);
    let keys: std::collections::BTreeSet<_> = base.keys().chain(their.keys()).collect();
    let (mut taken, mut left) = (0, 0);
    for k in keys {
        let (b, t, m) = (base.get(k), their.get(k), mine.get(k));
        if t == b || t == m {
            continue;
        }
        let (vkind, id, key) = k;
        // both changed it, or its view or room is not the same here: mine stays
        if m != b || (t.is_some() && !shared(db, vkind, *id, key)?) {
            left += 1;
            continue;
        }
        let at = vec![Value::Text(vkind.clone()), Value::Integer(*id), Value::Text(key.clone())];
        inv = match m {
            Some(o) => inv.sql(PUT, [at, vec![Value::Real(o.0), Value::Real(o.1)]].concat()),
            None => inv.sql(DROP, at),
        };
        match t {
            Some(d) => db.execute(PUT, params![vkind, id, key, d.0, d.1])?,
            None => db.execute(DROP, params![vkind, id, key])?,
        };
        taken += 1;
    }
    Ok((taken, left, inv))
}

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

    /// Puts the marks of a drawing where the hands left them (the view's own drawing and the
    /// sheet's both come through here, once).
    pub fn place_view_hands(&self, v: ViewKey, prims: &mut [ViewPrim]) -> Result<(), Error> {
        let hands = self.view_hands(v)?;
        if !hands.is_empty() {
            prims.iter_mut().for_each(|p| shift(p, &hands));
        }
        Ok(())
    }

    /// Sets the shift of marks of a view in one undo step: `None` gives a mark back to the
    /// program, a zero shift too. Returns how many marks changed.
    pub fn set_view_hands(&mut self, v: ViewKey, items: &[(String, Option<P>)]) -> Result<usize, Error> {
        if items.iter().any(|(_, o)| o.is_some_and(|d| !d.0.is_finite() || !d.1.is_finite())) {
            return Err(Error::Invalid("view mark shift must be finite".into()));
        }
        let now = self.view_hands(v)?;
        let real = |d: &P| d.0.abs() > 1e-9 || d.1.abs() > 1e-9;
        if items.iter().all(|(key, to)| to.filter(real) == now.get(key).copied()) {
            return Ok(0);
        }
        let items = items.to_vec();
        self.op("view_hand", move |db| {
            let (k, id) = v.parts();
            let mut inv = Inv::default();
            let mut n = 0;
            for (key, to) in &items {
                let old: Option<P> = db
                    .query_row(
                        "SELECT dx, dy FROM view_hand WHERE vkind=?1 AND ref=?2 AND key=?3",
                        params![k, id, key],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .ok();
                let to = to.filter(real);
                if old == to {
                    continue;
                }
                inv = match old {
                    Some(o) => inv.sql(
                        "INSERT OR REPLACE INTO view_hand(vkind, ref, key, dx, dy) VALUES (?1,?2,?3,?4,?5)",
                        vec![Value::Text(k.to_string()), Value::Integer(id), Value::Text(key.clone()), Value::Real(o.0), Value::Real(o.1)],
                    ),
                    None => inv.sql(
                        "DELETE FROM view_hand WHERE vkind=?1 AND ref=?2 AND key=?3",
                        vec![Value::Text(k.to_string()), Value::Integer(id), Value::Text(key.clone())],
                    ),
                };
                match to {
                    Some(d) => db.execute(
                        "INSERT OR REPLACE INTO view_hand(vkind, ref, key, dx, dy) VALUES (?1,?2,?3,?4,?5)",
                        params![k, id, key, d.0, d.1],
                    )?,
                    None => db.execute(
                        "DELETE FROM view_hand WHERE vkind=?1 AND ref=?2 AND key=?3",
                        params![k, id, key],
                    )?,
                };
                n += 1;
            }
            Ok((n, id, inv))
        })
    }
}

#[cfg(test)]
#[path = "view_hand_tests.rs"]
mod tests;
