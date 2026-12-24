// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a storey carries when a level moves: rooms as high as the storey and wall tops on a
//! roof. What does not follow by itself is named by [`Model::storey_leftovers`].

use std::collections::BTreeMap;

use rusqlite::{params, Connection, OptionalExtension};

use crate::ops::Inv;
use crate::{Error, Model};

const SAME: f64 = 1e-3;

const TYPED: &str = "SELECT ref FROM prop WHERE kind='room_height' AND key='typed'";
/// Rooms up to this id were made before typed heights were marked: they cannot be told apart.
const UNMARKED: &str = "COALESCE((SELECT value FROM meta WHERE key='rooms_unmarked'),0)";

pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    db.execute("INSERT OR IGNORE INTO meta(key, value) SELECT 'rooms_unmarked', COALESCE(MAX(id),0) FROM room", [])?;
    Ok(())
}

/// Before room `id` gets `height`: a height that changes by hand is marked and stays from then on.
pub(crate) fn mark_typed(db: &Connection, id: i64, height: f64, inv: Inv) -> Result<Inv, Error> {
    let old: Option<f64> = db.query_row("SELECT height FROM room WHERE id=?1", [id], |r| r.get(0)).optional()?;
    if old.is_none_or(|h| (h - height).abs() <= SAME) {
        return Ok(inv);
    }
    let sql = "INSERT OR IGNORE INTO prop(kind,ref,key,value,unit) VALUES ('room_height',?1,'typed',1,'')";
    if db.execute(sql, [id])? == 0 {
        return Ok(inv);
    }
    Ok(inv.sql("DELETE FROM prop WHERE kind='room_height' AND ref=?1", vec![id.into()]))
}

/// A height set while a room is being made is part of making it, not a change by hand.
pub(crate) fn unmark_new(db: &Connection, id: i64) -> Result<(), Error> {
    db.execute("DELETE FROM prop WHERE kind='room_height' AND ref=?1", [id])?;
    Ok(())
}

/// Level elevations by id.
pub type Elevations = BTreeMap<i64, f64>;

pub(crate) fn elevations(db: &Connection) -> Result<Elevations, Error> {
    let mut st = db.prepare_cached("SELECT id, elevation FROM level")?;
    let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    Ok(v)
}

/// From this level to the next one above, or nothing for the top one.
fn storey(z: &Elevations, id: i64) -> Option<f64> {
    let own = *z.get(&id)?;
    z.values().map(|v| v - own).filter(|d| *d > SAME).reduce(f64::min)
}

/// Levels whose storey height changed: (level, old, new).
fn changed(before: &Elevations, after: &Elevations) -> Vec<(i64, f64, Option<f64>)> {
    before
        .keys()
        .filter_map(|&id| {
            let old = storey(before, id)?;
            let new = storey(after, id);
            new.is_none_or(|n| (n - old).abs() > SAME).then_some((id, old, new))
        })
        .collect()
}

pub(crate) fn follow(db: &Connection, before: &Elevations, mut inv: Inv) -> Result<Inv, Error> {
    let after = elevations(db)?;
    if after == *before {
        return Ok(inv);
    }
    for (level, old, new) in changed(before, &after) {
        let Some(new) = new else { continue };
        let sql = format!("SELECT id FROM room WHERE level=?1 AND abs(height-?2)<?3 AND id>{UNMARKED} AND id NOT IN ({TYPED})");
        let mut st = db.prepare_cached(&sql)?;
        let rooms: Vec<i64> = st.query_map(params![level, old, SAME], |r| r.get(0))?.collect::<Result<_, _>>()?;
        for id in rooms {
            inv = inv.restore(db, "room", "id", id)?;
            db.execute("UPDATE room SET height=?2 WHERE id=?1", params![id, new])?;
        }
    }
    // hand attachments to a roof are stored from the wall base: set them again from the roof
    let mut st = db.prepare("SELECT DISTINCT top_roof FROM wall WHERE top_roof IS NOT NULL AND top_auto<>1")?;
    let roofs: Vec<i64> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for r in roofs {
        inv = crate::roofs::reattach_soft(db, r, inv)?;
    }
    crate::roof_auto::sync(db, inv, None)
}

impl Model {
    pub fn level_elevations(&self) -> Result<Elevations, Error> {
        elevations(&self.db)
    }

    /// Elements of the storeys changed since `before` that now stand higher than their storey,
    /// or lost their roof top: `(table, id, height, storey height)`.
    pub fn storey_leftovers(&self, before: &Elevations) -> Result<Vec<(&'static str, i64, f64, f64)>, Error> {
        let after = elevations(&self.db)?;
        let mut out = vec![];
        for (level, old, new) in changed(before, &after) {
            let Some(new) = new else { continue };
            // a raised storey leaves short the walls that ended at the old one
            if new > old {
                let sql = "SELECT id, base_offset+height FROM wall WHERE level=?1 AND abs(base_offset+height-?2)<?3 \
                           AND top_roof IS NULL AND top_profile IS NULL ORDER BY id";
                let mut st = self.db.prepare(sql)?;
                for row in st.query_map(params![level, old, SAME], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)))? {
                    let (id, h) = row?;
                    out.push(("wall", id, h, new));
                }
            }
            // an old room as high as the storey was: typed or not, so it is left and named
            let sql = format!("SELECT id, height FROM room WHERE level=?1 AND abs(height-?2)<?3 AND id<={UNMARKED} AND id NOT IN ({TYPED}) ORDER BY id");
            let mut st = self.db.prepare(&sql)?;
            for row in st.query_map(params![level, old, SAME], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)))? {
                let (id, h) = row?;
                out.push(("room", id, h, new));
            }
            // a door or window that no longer fits under its wall's flat top
            let mut st = self.db.prepare(
                "SELECT o.id, o.sill+o.height FROM opening o JOIN wall w ON w.id=o.wall \
                 WHERE w.level=?1 AND w.top_profile IS NULL AND o.sill+o.height>w.height+?2 ORDER BY o.id",
            )?;
            for row in st.query_map(params![level, SAME], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)))? {
                let (id, top) = row?;
                out.push(("opening", id, top, new));
            }
            for (table, sql) in [
                ("room", "SELECT id, height FROM room WHERE level=?1 AND height>?2 ORDER BY id"),
                ("wall", "SELECT id, base_offset+height FROM wall WHERE level=?1 AND base_offset+height>?2 AND top_roof IS NULL AND top_profile IS NULL ORDER BY id"),
                ("wall", "SELECT id, base_offset+height FROM wall WHERE level=?1 AND ?2>0 AND top_roof IS NOT NULL AND top_profile IS NULL ORDER BY id"),
            ] {
                let mut st = self.db.prepare(sql)?;
                let rows = st.query_map(params![level, new + SAME], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)))?;
                for row in rows {
                    let (id, h) = row?;
                    out.push((table, id, h, new));
                }
            }
        }
        // a stair whose well was left as it was: edited by hand, or the stair does not lay out
        for (stair, rise) in self.welled_rises()? {
            let sql = "SELECT level, top_level, top_offset-base_offset FROM stair WHERE id=?1";
            let (a, b, off): (i64, i64, f64) = self.db.query_row(sql, [stair], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            let (Some(za), Some(zb)) = (before.get(&a), before.get(&b)) else { continue };
            if (zb - za + off - rise).abs() < SAME {
                continue;
            }
            if self.stair_layout(stair).is_err() || self.well_edited(stair, &self.stair_wells(stair)?)? {
                out.push(("stair", stair, rise, storey(&after, a).unwrap_or(rise)));
            }
        }
        out.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
        out.dedup_by_key(|x| (x.0, x.1));
        Ok(out)
    }
}
